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

/// A host that runs nothing: the engine has one (as in the app), no `<video src>` here.
struct NoPlayers;

impl MediaBackend for NoPlayers {
    fn send(&self, _: Command) {}
    fn drain(&self, _: PlayerId) -> Vec<Snapshot> {
        Vec::new()
    }
}

thread_local! {
    /// The test's page clock, as the app's content loop keeps it ([`crate::page_protocol::LiveClock`]):
    /// each turn is given the whole milliseconds since the last turn's time, the fraction kept, and
    /// the time between `run` calls (reads, asserts) counts too. Truncating every turn's real time
    /// dropped about 4% of it, so `currentTime` fell behind the audio output's clock, which is on
    /// real time.
    static CLOCK: std::cell::RefCell<Option<crate::page_protocol::LiveClock>> = const { std::cell::RefCell::new(None) };
}

/// Pump on real time for `ms`.
fn run(page: &mut Page, ms: u64) {
    let start = Instant::now();
    loop {
        let now = Instant::now();
        let (elapsed, behind) = CLOCK.with(|c| {
            let mut c = c.borrow_mut();
            let clock = c.get_or_insert_with(|| crate::page_protocol::LiveClock::new(now));
            let elapsed = clock.turn(now);
            (elapsed, clock.behind(now).as_secs_f64() * 1000.0)
        });
        page.rt
            .block_on(page.engine.pump_live_real_at(page.view, elapsed, behind));
        if start.elapsed() >= Duration::from_millis(ms) {
            return;
        }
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

/// The position is what is heard: never ahead of the audio output's clock `a` (the bug: the
/// picture ran 0.07-0.23 s ahead of the sound), and behind it by no more than a turn's
/// staleness. The position is set partway through a turn and the clock read after it, so on a
/// loaded machine the clock has run on by the rest of that turn (51 ms seen at load 23).
fn heard(what: &str, a: f64, t: f64) {
    assert!(t <= a + 0.01, "{what}: the position {t} is ahead of the sound {a}");
    assert!(a - t < 0.1, "{what}: the position {t} is behind the sound {a}");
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
    // The output's clock holds while the audio device starts (70-230 ms, longer under
    // load): the position is what is heard from the start, so the picture does not run
    // ahead of the sound (MSE-AUDIO-CLOCK-FLAKE).
    run(&mut page, 250);
    let t = position(&mut page);
    let (a, _) = audio(&page).expect("an audio output while playing");
    heard("as it starts", a, t);
    run(&mut page, 750);
    let t = position(&mut page);
    let (a, rendering) = audio(&page).expect("an audio output while playing");
    assert!(rendering, "the renderer renders");
    assert!(t > 0.5, "played to {t}");
    heard("playing", a, t);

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
    run(&mut page, 250);
    let t = position(&mut page);
    let (a, _) = audio(&page).expect("audio");
    heard("as it starts after the seek", a, t);
    run(&mut page, 500);
    let t = position(&mut page);
    let (a, _) = audio(&page).expect("audio");
    assert!(t > 3.2, "played on from 3 to {t}");
    heard("after the seek", a, t);
}

/// Load the rig's audio-and-video stream, ready to play.
fn ready_page() -> Page {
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
    page
}

/// R2 on #1832: an audio device that never starts (or stops: an output switch, sleep, no
/// device) holds the position for at most the start allowance (400 ms; Chrome 148 holds a
/// first play 160-190 ms), then the page's clock moves it.
#[test]
fn a_stalled_audio_clock_holds_the_position_only_briefly() {
    let mut page = ready_page();
    crate::media::stall_audio_clock(true);
    page.engine
        .execute_script(page.view, "__rig.v.play(); 0")
        .expect("play");
    run(&mut page, 1500);
    crate::media::stall_audio_clock(false);
    let t = position(&mut page);
    assert!(t > 0.9, "the position stood with the stalled sound: {t}");
}

/// R2 on #1832: a rate change while playing (a speed control) moves the position and the
/// sound at the new rate.
#[test]
fn a_rate_change_while_playing_moves_the_position_and_the_sound() {
    let mut page = ready_page();
    page.engine
        .execute_script(page.view, "__rig.v.play(); 0")
        .expect("play");
    run(&mut page, 500);
    let t0 = position(&mut page);
    page.engine
        .execute_script(page.view, "__rig.v.playbackRate = 2; 0")
        .expect("rate");
    run(&mut page, 1000);
    let t1 = position(&mut page);
    let (a, _) = audio(&page).expect("audio");
    assert!(t1 - t0 > 1.6, "at rate 2 for 1 s the position moved {:.3}", t1 - t0);
    heard("at rate 2", a, t1);
}

