//! The sound of a MediaSource while the page's thread is busy. Chrome decodes and plays on other
//! threads, so a long task leaves its sound alone; here the page's thread queues the sound, so what
//! is queued has to last, and has to go at once when the page no longer wants it.
//!
//! Chrome's output cannot be read from a page: the checks are on the output's own clock and queue.

use crate::media::{AUDIO_FLUSHES, AUDIO_START_ENDS, FROZEN_AUDIO_CLOCK};
use crate::media_mse_attach_tests::Page;
use crate::media_mse_audio_tests::{in_turn, run, until_start_ended, IN_STEP};
use rustkit_media::host::{Command, MediaBackend, PlayerId, Snapshot};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct NoPlayers;

impl MediaBackend for NoPlayers {
    fn send(&self, _: Command) {}
    fn drain(&self, _: PlayerId) -> Vec<Snapshot> {
        Vec::new()
    }
}

/// A sound-only MediaSource with `[0, 4 * times)` buffered, in `r.sbs[0]`, playing and heard.
fn playing(times: u32) -> Page {
    let mut page = opened(&format!(
        "r.add('audio/mp4; codecs=\"mp4a.40.2\"'); await r.append(0, '/a/init.mp4'); \
         for (let n = 0; n < {times}; n++) {{ r.sbs[0].timestampOffset = 4 * n; \
         for (let s = 1; s <= 4; s++) await r.append(0, '/a/seg' + s + '.m4s'); }}"
    ));
    script(&mut page, "r.v.play()");
    until_start_ended(&mut page, 0);
    run(&mut page, 200);
    assert_eq!(starts(), 1);
    page
}

fn opened(fill: &str) -> Page {
    // Thread-locals: fresh on a test's own thread, not under `--test-threads=1`.
    FROZEN_AUDIO_CLOCK.with(|f| f.set(false));
    AUDIO_START_ENDS.with(|e| e.set((0, 0)));
    AUDIO_FLUSHES.with(|f| f.set(0));
    let mut page = Page::open_with(Some(Arc::new(NoPlayers)));
    script(
        &mut page,
        &format!("window.ready = false; (async () => {{ const r = window.r = new Rig(); await r.open(); {fill}; window.ready = true; }})()"),
    );
    until(&mut page, "ready");
    page
}

/// A video with no sound track, 16 s, playing.
fn silent() -> Page {
    let mut page = opened(
        "r.add('video/mp4; codecs=\"avc1.42E01E\"'); await r.append(0, '/v64/init.mp4'); \
         for (let n = 0; n < 4; n++) { r.sbs[0].timestampOffset = 4 * n; \
         for (let s = 1; s <= 4; s++) await r.append(0, '/v64/seg' + s + '.m4s'); }",
    );
    script(&mut page, "r.v.play()");
    run(&mut page, 200);
    page
}

fn script(page: &mut Page, js: &str) {
    page.engine.execute_script(page.view, &format!("{js}; 0")).expect("script");
}

fn until(page: &mut Page, expr: &str) {
    let start = Instant::now();
    while page.read(expr) != "true" {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {expr}");
        run(page, 20);
    }
}

fn number(page: &mut Page, expr: &str) -> f64 {
    page.read(expr).parse().unwrap()
}

/// (queued up to, the clock runs, muted).
fn queue(page: &Page) -> Option<(f64, bool, bool)> {
    page.engine.views[&page.view].media.mse_audio_queue()
}

fn starts() -> u32 {
    AUDIO_START_ENDS.with(|e| e.get().0 + e.get().1)
}

/// Sound and position are together. An output that is not heard within the time the position waits
/// for it (a loaded machine) may stay behind it by what the feed lets pass, 0.25 s.
fn in_step() {
    let (audio, position) = in_turn();
    let unheard = AUDIO_START_ENDS.with(|e| e.get().1);
    let within = if unheard == 0 { IN_STEP } else { 0.25 + IN_STEP };
    assert!((audio - position).abs() < within, "sound {audio}, position {position}, starts unheard {unheard}");
}

fn flushes() -> u32 {
    AUDIO_FLUSHES.with(|f| f.get())
}

#[test]
fn the_sound_plays_on_while_the_page_is_busy() {
    let mut page = playing(4);
    let before = number(&mut page, "r.v.currentTime");
    let (queued, ..) = queue(&page).expect("an output");
    assert!(queued > before + 9.0, "at {before} sound is queued up to {queued}");
    let held = Instant::now();
    std::thread::sleep(Duration::from_millis(3000));
    let (clock, _) = page.engine.views[&page.view].media.mse_audio().expect("an output");
    assert!(clock > before + 2.8, "the sound went on from {before} to {clock}");
    run(&mut page, 20);
    // The position takes up the sound's time: no jump back, nothing queued again.
    let (audio, position) = in_turn();
    let held = held.elapsed().as_secs_f64();
    assert!((audio - position).abs() < IN_STEP, "sound {audio}, position {position}");
    assert!(position > before + held - 0.3, "{before} -> {position} in {held} s");
    assert_eq!((flushes(), starts()), (0, 1), "(flushed, started)");
}

/// A timer that runs for 700 ms, and the turn after it.
fn long_task(page: &mut Page) {
    script(
        page,
        "window.ready = false; setTimeout(() => { const t = performance.now(); while (performance.now() - t < 700); window.ready = true; }, 0)",
    );
    until(page, "ready");
    run(page, 40);
}

/// The same with the page busy inside a turn, as it is when a timer runs long: the media's step comes at
/// the turn's end.
#[test]
fn a_long_task_in_a_turn_sets_neither_the_sound_nor_the_position_back() {
    let mut page = playing(4);
    for _ in 0..3 {
        let (before, held) = (number(&mut page, "r.v.currentTime"), Instant::now());
        long_task(&mut page);
        let (position, held) = (number(&mut page, "r.v.currentTime"), held.elapsed().as_secs_f64());
        assert_eq!((flushes(), starts()), (0, 1), "(flushed, started), {before} -> {position} in {held} s");
        assert!(position > before + held - 0.2, "{before} -> {position} in {held} s");
        in_step();
    }
}

/// A seek at the end of a long task: the task's time is not added to the position it set, back or forward,
/// with the sound or without any.
#[test]
fn a_seek_at_the_end_of_a_long_task_is_where_the_position_goes_on() {
    for (sound, mut page) in [(true, playing(4)), (false, silent())] {
        for target in [9.0, 1.0] {
            script(
                &mut page,
                &format!(
                    "window.ready = false; setTimeout(() => {{ const t = performance.now(); \
                     while (performance.now() - t < 700); r.v.currentTime = {target}; window.ready = true; }}, 0)"
                ),
            );
            until(&mut page, "ready");
            let after = Instant::now();
            run(&mut page, 250);
            let (position, after) = (number(&mut page, "r.v.currentTime"), after.elapsed().as_secs_f64());
            assert!((target..target + after + 0.1).contains(&position), "{target} -> {position} in {after} s, sound {sound}");
            assert_eq!(page.read("r.v.seeking"), "false");
            if sound {
                in_step();
            }
        }
    }
}

/// A rate set at the end of a long task counts from then on; the task itself ran at the rate before.
#[test]
fn a_rate_set_at_the_end_of_a_long_task_does_not_count_for_the_task() {
    for (sound, mut page) in [(true, playing(4)), (false, silent())] {
        for (old, new) in [(0.0, 1.0), (1.0, 2.0), (2.0, 0.0)] {
            script(&mut page, &format!("r.v.playbackRate = {old}"));
            run(&mut page, 300);
            let (before, held) = (number(&mut page, "r.v.currentTime"), Instant::now());
            script(
                &mut page,
                &format!(
                    "window.ready = false; setTimeout(() => {{ const t = performance.now(); \
                     while (performance.now() - t < 700); r.v.playbackRate = {new}; window.ready = true; }}, 0)"
                ),
            );
            until(&mut page, "ready");
            let (held, after) = (held.elapsed().as_secs_f64(), Instant::now());
            run(&mut page, 250);
            let (moved, after) = (number(&mut page, "r.v.currentTime") - before, after.elapsed().as_secs_f64());
            // The output takes a moment to start at the new rate.
            let (least, most) = (held * old - 0.15, held * old + after * new + 0.15);
            assert!((least..most).contains(&moved), "{old} -> {new}: moved {moved}, held {held} s, then {after} s, sound {sound}");
        }
    }
}

/// The data runs out, and the next turn brings more and holds the page: all of it is heard.
#[test]
fn a_long_task_that_follows_a_stall_is_not_played_over() {
    let mut page = playing(1);
    script(&mut page, "(async () => { window.more = []; for (let s = 1; s <= 4; s++) more.push(...await r.bytes('/a/seg' + s + '.m4s')); more = new Uint8Array(more); })()");
    until(&mut page, "more instanceof Uint8Array");
    script(
        &mut page,
        "window.ready = false; r.v.addEventListener('waiting', () => { r.sbs[0].timestampOffset = 4; r.sbs[0].appendBuffer(more); \
         setTimeout(() => { const t = performance.now(); while (performance.now() - t < 700); window.ready = true; }, 0); }, { once: true })",
    );
    until(&mut page, "ready");
    let after = Instant::now();
    until(&mut page, "r.v.buffered.end(0) > 7 && r.v.readyState >= 3");
    run(&mut page, 250);
    let (position, after) = (number(&mut page, "r.v.currentTime"), after.elapsed().as_secs_f64());
    assert!((3.9..4.1 + after).contains(&position), "at {position}, {after} s after the task");
    in_step();
}

/// The long turn begins while the output is starting: the sound starts in it, and the position is where it is heard.
#[test]
fn a_long_task_while_the_sound_starts_loses_none_of_it() {
    let mut page = opened(
        "r.add('audio/mp4; codecs=\"mp4a.40.2\"'); \
         for (const s of ['init.mp4', 'seg1.m4s', 'seg2.m4s', 'seg3.m4s', 'seg4.m4s']) await r.append(0, '/a/' + s)",
    );
    script(&mut page, "r.v.play()");
    let start = Instant::now();
    while queue(&page).is_none_or(|(_, runs, _)| !runs) {
        assert!(start.elapsed() < Duration::from_secs(5), "never started");
        run(&mut page, 1);
    }
    let (starting, held) = (starts() == 0, Instant::now());
    long_task(&mut page);
    let (position, held) = (number(&mut page, "r.v.currentTime"), held.elapsed().as_secs_f64());
    assert!(starting, "the output was heard before the task began");
    assert_eq!((flushes(), starts()), (0, 1), "(flushed, started), at {position} after {held} s");
    // What the start itself takes is not play.
    assert!((held - 0.4..held + 0.05).contains(&position), "at {position} after {held} s");
    in_step();
}

#[test]
fn removed_sound_is_not_heard() {
    let mut page = playing(3);
    // What was played already may go: the usual upkeep of a player.
    script(&mut page, "r.sbs[0].remove(0, 0.1)");
    run(&mut page, 100);
    assert_eq!(flushes(), 0, "the sound before the position went");
    script(&mut page, "window.cut = r.v.currentTime + 1.2; r.sbs[0].remove(cut, 100)");
    let (cut, start) = (number(&mut page, "cut"), Instant::now());
    // The output gives the sound back or is emptied, whichever, and well before it gets there.
    while start.elapsed() < Duration::from_secs(5) {
        run(&mut page, 1);
        if queue(&page).unwrap().0 < cut + 0.05 && page.engine.views[&page.view].media.mse_audio_settled() {
            break;
        }
    }
    let ((clock, _), (queued, ..)) = (page.engine.views[&page.view].media.mse_audio().unwrap(), queue(&page).unwrap());
    assert!(clock < cut - 0.1, "cut at {cut}: still in the output at {clock}");
    assert!(queued < cut + 0.05, "cut at {cut}, queued up to {queued}");
    // And nothing plays on from there.
    run(&mut page, 1700);
    let (position, (queued, runs, _)) = (number(&mut page, "r.v.currentTime"), queue(&page).expect("an output"));
    assert!(!runs && queued < cut + 0.05 && (position - cut).abs() < 0.1, "cut at {cut}: at {position}, queued up to {queued}, runs {runs}");
}

#[test]
fn replaced_sound_is_not_heard() {
    let mut page = playing(3);
    let (before, ..) = queue(&page).expect("an output");
    // Another rendition over [4, 8) s: what is queued of the first ends there.
    script(
        &mut page,
        "window.ready = false; (async () => { await r.append(0, '/a22s/init.mp4'); r.sbs[0].timestampOffset = 4; \
         for (let s = 1; s <= 4; s++) await r.append(0, '/a22s/seg' + s + '.m4s'); window.ready = true; })()",
    );
    until(&mut page, "ready");
    run(&mut page, 60);
    let (queued, ..) = queue(&page).expect("an output");
    assert!(before > 4.1 && queued < 4.1, "queued up to {before}, then {queued}");
    assert_eq!((flushes(), starts()), (0, 1), "(flushed, started): the sound before it played on");
}

/// Sound taken away well ahead of what is heard, and other sound put there, twice: the output plays on.
#[test]
fn sound_ahead_is_taken_back_without_a_break() {
    let mut page = playing(3);
    for n in 0..2 {
        script(&mut page, "window.cut = r.v.currentTime + 5; r.sbs[0].remove(cut, 100)");
        run(&mut page, 150);
        let (cut, (queued, runs, _)) = (number(&mut page, "cut"), queue(&page).expect("an output"));
        assert!(runs && queued < cut + 0.05, "{n}: cut at {cut}, queued up to {queued}");
        script(
            &mut page,
            "window.ready = false; (async () => { for (const at of [4, 8]) { r.sbs[0].timestampOffset = at; \
             for (let s = 1; s <= 4; s++) await r.append(0, '/a/seg' + s + '.m4s'); } window.ready = true; })()",
        );
        until(&mut page, "ready");
        run(&mut page, 150);
        let (queued, ..) = queue(&page).expect("an output");
        assert!(queued > cut + 2.0, "{n}: queued up to {queued} again");
        assert_eq!((flushes(), starts()), (0, 1), "{n}: (flushed, started)");
        in_step();
    }
}

/// A pause or a seek in the turn after sound was asked back, the answer there or not: what the page has is
/// heard afterwards, all of it.
#[test]
fn a_pause_or_a_seek_while_sound_is_asked_back() {
    for (act, back) in [("r.v.pause()", "r.v.play()"), ("r.v.currentTime = 7", "0"), ("r.v.currentTime = 0.2", "0")] {
        let mut page = playing(3);
        script(&mut page, "r.sbs[0].remove(8, 100)");
        run(&mut page, 1);
        script(&mut page, act);
        run(&mut page, 100);
        script(&mut page, back);
        script(
            &mut page,
            "window.ready = false; (async () => { r.sbs[0].timestampOffset = 8; \
             for (let s = 1; s <= 4; s++) await r.append(0, '/a/seg' + s + '.m4s'); window.ready = true; })()",
        );
        until(&mut page, "ready");
        run(&mut page, 600);
        let (at, (queued, runs, _)) = (number(&mut page, "r.v.currentTime"), queue(&page).expect("an output"));
        let end = number(&mut page, "r.v.buffered.end(0)").min(at + 9.5);
        assert!(runs && queued > end - 0.1, "{act}: at {at}, queued up to {queued} of {end}");
        in_step();
    }
}

#[test]
fn a_removed_source_buffer_takes_its_sound_along() {
    let mut page = opened(
        "r.add('video/mp4; codecs=\"avc1.42E01E\"'); r.add('audio/mp4; codecs=\"mp4a.40.2\"'); \
         for (const s of ['init.mp4', 'seg1.m4s', 'seg2.m4s', 'seg3.m4s', 'seg4.m4s']) { \
         await r.append(0, '/v64/' + s); await r.append(1, '/a/' + s); }",
    );
    script(&mut page, "r.v.play()");
    until_start_ended(&mut page, 0);
    run(&mut page, 100);
    assert!(queue(&page).is_some());
    script(&mut page, "r.ms.removeSourceBuffer(r.sbs[1])");
    run(&mut page, 60);
    assert_eq!(queue(&page), None);
}

/// The page is held past the end of its data: the clock ran on over sound that is not there yet.
/// Once the data comes, all of it is heard.
#[test]
fn sound_that_came_late_is_heard_from_its_start() {
    let mut page = playing(1);
    std::thread::sleep(Duration::from_millis(4500));
    run(&mut page, 60);
    let at = number(&mut page, "r.v.currentTime");
    let end = number(&mut page, "r.v.buffered.end(0)");
    assert!((at - end).abs() < 0.01, "waits at {at}, the data ends at {end}");
    script(
        &mut page,
        "window.ready = false; (async () => { r.sbs[0].timestampOffset = 4; \
         for (let s = 1; s <= 4; s++) await r.append(0, '/a/seg' + s + '.m4s'); window.ready = true; })()",
    );
    until(&mut page, "ready");
    until_start_ended(&mut page, 1);
    assert_eq!(flushes(), 1, "the clock was past {end}: queued again from there");
    in_step();
}

/// The same with the data put in by the task that holds the page.
#[test]
fn sound_added_by_a_long_task_is_heard_from_its_start() {
    let mut page = playing(1);
    script(&mut page, "(async () => { window.more = []; for (let s = 1; s <= 4; s++) more.push(...await r.bytes('/a/seg' + s + '.m4s')); more = new Uint8Array(more); })()");
    until(&mut page, "more instanceof Uint8Array");
    script(
        &mut page,
        "window.ready = false; setTimeout(() => { r.sbs[0].timestampOffset = 4; r.sbs[0].appendBuffer(more); \
         const t = performance.now(); while (performance.now() - t < 4500); window.ready = true; }, 0)",
    );
    until(&mut page, "ready");
    let after = Instant::now();
    until(&mut page, "r.v.buffered.end(0) > 7 && !r.sbs[0].updating && r.v.readyState >= 3");
    run(&mut page, 300);
    let (position, after) = (number(&mut page, "r.v.currentTime"), after.elapsed().as_secs_f64());
    assert!((4.0..4.1 + after).contains(&position), "at {position}, {after} s after the task");
    assert_eq!(flushes(), 1, "queued again from 4");
    in_step();
}

/// Busy from the moment the sound started: the position does not leave the data.
#[test]
fn the_position_stays_in_the_data_when_the_page_is_held_at_the_start() {
    let mut page = opened(
        "r.add('audio/mp4; codecs=\"mp4a.40.2\"'); \
         for (const s of ['init.mp4', 'seg1.m4s', 'seg2.m4s']) await r.append(0, '/a/' + s)",
    );
    script(&mut page, "r.v.play()");
    let start = Instant::now();
    while queue(&page).is_none_or(|(_, runs, _)| !runs) {
        assert!(start.elapsed() < Duration::from_secs(5), "never started");
        run(&mut page, 1);
    }
    std::thread::sleep(Duration::from_millis(3000));
    run(&mut page, 60);
    let (at, end) = (number(&mut page, "r.v.currentTime"), number(&mut page, "r.v.buffered.end(0)"));
    assert!(at < end + 1e-6, "at {at}, the data ends at {end}");
}

/// A page that pauses, seeks or mutes and then goes on working is silent at once, as in Chrome.
#[test]
fn pause_seek_and_mute_do_not_wait_for_the_turn() {
    let mut page = playing(3);
    let runs = |page: &Page| queue(page).expect("an output").1;
    assert!(runs(&page));
    script(&mut page, "r.v.pause()");
    assert!(!runs(&page), "paused");
    run(&mut page, 40);
    script(&mut page, "r.v.play()");
    until_start_ended(&mut page, 1);
    assert!(runs(&page), "plays again");
    // In one turn: nothing changed for the element, and it is heard again.
    script(&mut page, "r.v.pause(); r.v.play()");
    run(&mut page, 400);
    assert!(runs(&page), "paused and played in one turn");
    script(&mut page, "r.v.currentTime = 6");
    assert!(!runs(&page), "seeks");
    until(&mut page, "!r.v.seeking");
    run(&mut page, 400);
    assert!(runs(&page), "plays on from 6");

    page.engine.views[&page.view].bindings.as_ref().unwrap().notify_user_activation();
    script(&mut page, "r.v.volume = 0; r.v.muted = false");
    run(&mut page, 40);
    let muted = |page: &Page| queue(page).expect("an output").2;
    assert!(!muted(&page));
    script(&mut page, "r.v.muted = true");
    assert!(muted(&page), "muted");
    script(&mut page, "r.v.muted = false");
    run(&mut page, 40);
    assert!(!muted(&page), "and heard again");
}

/// A page that goes on to another source, or loads again, does not play the old sound while it works on.
#[test]
fn a_load_and_another_source_do_not_wait_for_the_turn() {
    let runs = |page: &Page| queue(page).expect("an output").1;
    let mut page = playing(3);
    script(&mut page, "r.v.src = URL.createObjectURL(new MediaSource())");
    assert!(!runs(&page), "another source");
    let mut page = playing(3);
    script(&mut page, "r.v.load()");
    assert!(!runs(&page), "load()");
}

/// The tab is closed or muted while the page is busy: the window's thread silences it, and the
/// page's does not start it again before it got to that (`PageSound`; the commands that do this are
/// in `page_sound_tests`).
#[test]
fn the_window_silences_a_busy_page() {
    let mut page = playing(3);
    let runs = |page: &Page| queue(page).expect("an output").1;
    let sound = page.engine.page_sound.clone();
    let window = sound.clone();
    std::thread::spawn(move || window.stop()).join().unwrap();
    assert!(!runs(&page), "silent at once");
    run(&mut page, 300);
    assert!(!runs(&page), "started again");
    sound.got_to_one();
    run(&mut page, 400);
    assert!(runs(&page), "plays on");
    in_step();
}

/// The tab is closed between `play()` and the turn that starts the output.
#[test]
fn a_page_that_is_closed_as_its_sound_starts_stays_silent() {
    let mut page = opened(
        "r.add('audio/mp4; codecs=\"mp4a.40.2\"'); \
         for (const s of ['init.mp4', 'seg1.m4s', 'seg2.m4s']) await r.append(0, '/a/' + s)",
    );
    script(&mut page, "r.v.play()");
    page.engine.page_sound.stop();
    for _ in 0..20 {
        run(&mut page, 20);
        assert!(queue(&page).is_none_or(|(_, runs, _)| !runs), "it plays");
    }
    assert!(queue(&page).is_some(), "the output was made");
}

/// A download link while the sound plays: the page stays, and nothing is started again. The same
/// from a page that was held when it was asked to go: it plays on once the load is over.
#[test]
fn a_download_leaves_the_sound() {
    let mut page = playing(4);
    let runs = |page: &Page| queue(page).expect("an output").1;
    let file = page.read("new URL('/a/seg1.m4s', location).href");
    let load = |page: &mut Page| {
        let url = url::Url::parse(&file).unwrap();
        let Page { engine, view, rt, .. } = page;
        let _ = rt.block_on(engine.load_url(*view, url));
    };
    page.engine.page_sound.stop_if_held();
    page.engine.page_sound.got_to_one();
    load(&mut page);
    assert!(runs(&page));
    run(&mut page, 400);
    assert!(runs(&page));
    assert_eq!((flushes(), starts()), (0, 1), "(flushed, started)");

    page.engine.page_sound.stop_if_held();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!runs(&page), "held");
    page.engine.page_sound.got_to_one();
    load(&mut page);
    run(&mut page, 400);
    assert!(runs(&page), "plays on");
    in_step();
}

/// A video that leaves the page in the task that gives it another source and calls play() is silent, also
/// where the new source is taken back and the one it has stays.
#[test]
fn a_play_for_a_later_load_does_not_sound_out_of_the_page() {
    let mut page = playing(3);
    script(&mut page, "r.v.src = URL.createObjectURL(new MediaSource()); r.v.play().catch(() => {}); r.v.remove()");
    run(&mut page, 200);
    assert_eq!(queue(&page), None, "the old source's output is there");

    let mut page = playing(3);
    script(&mut page, "var was = r.v.src; r.v.src = URL.createObjectURL(new MediaSource()); r.v.play().catch(() => {}); r.v.src = was; r.v.remove()");
    run(&mut page, 200);
    assert!(!queue(&page).is_some_and(|(_, runs, _)| runs), "the clock runs");
    assert!(!page.engine.views[&page.view].media.audible());
}
