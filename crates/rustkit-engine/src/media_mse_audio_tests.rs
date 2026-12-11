//! MSE audio (MEDIA-AVF M2): an attached MediaSource's AAC plays out through
//! `rustkit_media::audio_sync::AacOutput` (AVSampleBufferAudioRenderer under a render
//! synchronizer) in step with the element's position: started at the position on play,
//! stopped on pause, flushed and restarted at the target after a seek. Only with a media
//! host (the app): a headless capture or test with none plays no sound.
//!
//! RustKit only: Chrome's audio output is not observable from the page, so the check is
//! that the output's clock follows `currentTime` (both on real time here: the page is
//! pumped with `pump_live_real`). The element is muted (the recorder's video is), so the
//! run is silent. Run by the headless engine suite (`cargo test -p rustkit-engine --lib
//! --features headless media_mse_audio_tests`).

use crate::media_mse_attach_tests::Page;
use rustkit_media::host::{Command, MediaBackend, PlayerId, Snapshot};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How far the output's clock and `currentTime` may be apart: the position waits for
/// the output to start (it takes about 0.15 s, more under load), as a pipeline clocked
/// by its audio does, so they differ only by a tick and the reads.
pub(crate) const IN_STEP: f64 = 0.06;

/// A host that runs nothing: the engine has one (as in the app), no `<video src>` here.
struct NoPlayers;

impl MediaBackend for NoPlayers {
    fn send(&self, _: Command) {}
    fn drain(&self, _: PlayerId) -> Vec<Snapshot> {
        Vec::new()
    }
}

thread_local! {
    /// The engine this thread last pumped (its address), when, and the fraction of a
    /// millisecond its page's clock is owed. Another engine starts afresh.
    static PUMPED: std::cell::Cell<Option<(usize, Instant, f64)>> = const { std::cell::Cell::new(None) };
}

/// Pump on real time for `ms`. The page's clock (the timers' clock, which an MSE
/// element's position runs on) is given all the real time since the last pump, as the
/// app's content loop gives it: the time the test spent between two `run`s (reading the
/// page) and the sub-millisecond remainders are not dropped. Dropping them put the
/// position behind the audio output's real-time clock by up to 0.17 s under load.
pub(crate) fn run(page: &mut Page, ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        let now = Instant::now();
        let engine = &page.engine as *const _ as usize;
        let owed = PUMPED.with(|p| match p.get() {
            Some((pumped, at, carry)) if pumped == engine => {
                (now - at).as_secs_f64() * 1000.0 + carry
            }
            _ => 1.0,
        });
        let elapsed = owed.floor();
        PUMPED.with(|p| p.set(Some((engine, now, owed - elapsed))));
        page.rt
            .block_on(page.engine.pump_live_real(page.view, elapsed as u64));
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// Pump on real time until `expr` reads "true", for up to 10 s.
fn until(page: &mut Page, expr: &str) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        run(page, 20);
        if page.read(expr) == "true" {
            return;
        }
    }
    panic!("never: {expr}");
}

fn position(page: &mut Page) -> f64 {
    page.read("__rig.v.currentTime").parse().unwrap()
}

/// The audio output's clock and whether it renders.
fn audio(page: &Page) -> Option<(f64, bool)> {
    page.engine.views[&page.view].media.mse_audio()
}

#[test]
fn the_audio_clock_follows_play_pause_and_seek() {
    let mut page = Page::open_with(Some(Arc::new(NoPlayers)));
    page.engine
        .execute_script(
            page.view,
            "window.__ready = false; (async () => { const r = new Rig(); window.__rig = r; \
             await r.open(); r.add('video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"'); \
             for (const s of ['init.mp4', 'seg1.m4s', 'seg2.m4s', 'seg3.m4s', 'seg4.m4s']) \
             await r.append(0, '/av/' + s); r.ms.endOfStream(); window.__ready = true; })(); 0",
        )
        .expect("case");
    until(&mut page, "window.__ready");

    page.engine
        .execute_script(page.view, "__rig.v.play(); 0")
        .expect("play");
    run(&mut page, 1000);
    let t = position(&mut page);
    let (a, rendering) = audio(&page).expect("an audio output while playing");
    assert!(rendering, "the renderer renders");
    // The position waits for the output to start (up to 0.5 s, `MSE_AUDIO_START_WAIT`;
    // 0.44 s seen at load 34), then moves at 1x.
    assert!(t > 0.45, "played to {t}");
    // Load-independent: the wait ended because the output's clock moved, not because the
    // cap ran out (after which the output would be re-anchored, its sound jumping).
    assert_eq!(
        crate::media::AUDIO_START_ENDS.with(|e| e.get()),
        (1, 0),
        "(heard, capped) start waits"
    );
    assert!((a - t).abs() < IN_STEP, "audio {a} vs position {t}");

    page.engine
        .execute_script(page.view, "__rig.v.pause(); 0")
        .expect("pause");
    run(&mut page, 100);
    let (paused_at, _) = audio(&page).expect("audio");
    run(&mut page, 400);
    let (later, _) = audio(&page).expect("audio");
    assert!(
        (later - paused_at).abs() < 0.02,
        "audio ran on paused: {paused_at} -> {later}"
    );

    page.engine
        .execute_script(page.view, "__rig.v.currentTime = 3; 0")
        .expect("seek");
    until(&mut page, "!__rig.v.seeking");
    page.engine
        .execute_script(page.view, "__rig.v.play(); 0")
        .expect("play");
    run(&mut page, 500);
    let t = position(&mut page);
    let (a, _) = audio(&page).expect("audio");
    assert!(t > 3.2, "played on from 3 to {t}");
    assert!(
        (a - t).abs() < IN_STEP,
        "after the seek: audio {a} vs position {t}"
    );
}

/// #1795 R2: an output whose clock never moves (no device, no data, a synchronizer that
/// holds its rate) is waited for once, at most `MSE_AUDIO_START_WAIT` (0.5 s), and then
/// the position moves on the page's clock at the element's rate. The drift check that
/// re-anchors the output must not start the wait again (it did: the video moved 0.25 s
/// in every 0.75 s, a third of its speed).
#[test]
fn a_stuck_audio_clock_does_not_slow_the_picture() {
    crate::media::FROZEN_AUDIO_CLOCK.with(|f| f.set(true));
    let mut page = Page::open_with(Some(Arc::new(NoPlayers)));
    page.engine
        .execute_script(
            page.view,
            "window.__ready = false; (async () => { const r = new Rig(); window.__rig = r; \
             await r.open(); r.add('video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"'); \
             for (const s of ['init.mp4', 'seg1.m4s', 'seg2.m4s', 'seg3.m4s', 'seg4.m4s']) \
             await r.append(0, '/av/' + s); r.ms.endOfStream(); window.__ready = true; })(); 0",
        )
        .expect("case");
    until(&mut page, "window.__ready");
    page.engine
        .execute_script(page.view, "__rig.v.play(); 0")
        .expect("play");
    // Past the one wait.
    run(&mut page, 700);
    let (from, at) = (position(&mut page), Instant::now());
    run(&mut page, 1500);
    let moved = position(&mut page) - from;
    let real = at.elapsed().as_secs_f64();
    let (clock, _) = audio(&page).expect("an audio output");
    assert!(clock < 0.01, "the output's clock stayed put: {clock}");
    assert!(
        moved > 0.85 * real,
        "the picture moved {moved:.3} s in {real:.3} s of play"
    );
}

/// R2 on #1832: a rate change while playing (a speed control) restarts the sound at the
/// new rate at once. The output kept its old rate until the 0.25 s drift check
/// re-anchored it, so for the first half second at 2x the sound fell 0.05 s behind the
/// picture every 0.1 s.
#[test]
fn a_rate_change_while_playing_moves_the_sound_with_the_picture() {
    let mut page = Page::open_with(Some(Arc::new(NoPlayers)));
    page.engine
        .execute_script(
            page.view,
            "window.__ready = false; (async () => { const r = new Rig(); window.__rig = r; \
             await r.open(); r.add('video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"'); \
             for (const s of ['init.mp4', 'seg1.m4s', 'seg2.m4s', 'seg3.m4s', 'seg4.m4s']) \
             await r.append(0, '/av/' + s); r.ms.endOfStream(); window.__ready = true; })(); 0",
        )
        .expect("case");
    until(&mut page, "window.__ready");
    page.engine
        .execute_script(page.view, "__rig.v.play(); 0")
        .expect("play");
    // Past the start wait, in step.
    run(&mut page, 700);
    page.engine
        .execute_script(page.view, "__rig.v.playbackRate = 2; 0")
        .expect("rate");
    for step in 1..=5 {
        run(&mut page, 100);
        let t = position(&mut page);
        let (a, _) = audio(&page).expect("an audio output while playing");
        assert!(
            (a - t).abs() < IN_STEP,
            "{} ms into rate 2: audio {a} vs position {t}",
            step * 100
        );
    }
    // Past the wait for the sound at the new rate (as at a start), the position moves at 2x.
    let (t1, at) = (position(&mut page), Instant::now());
    run(&mut page, 500);
    let moved = position(&mut page) - t1;
    let real = at.elapsed().as_secs_f64();
    assert!(moved > 1.7 * real, "at rate 2 the position moved {moved:.3} s in {real:.3} s");
}
