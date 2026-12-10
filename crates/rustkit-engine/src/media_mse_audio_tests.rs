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

/// Pump on real time for `ms`.
fn run(page: &mut Page, ms: u64) {
    let start = Instant::now();
    let mut last = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        let elapsed = last.elapsed().as_millis() as u64;
        last = Instant::now();
        page.rt
            .block_on(page.engine.pump_live_real(page.view, elapsed.max(1)));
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
    assert!(t > 0.7, "played to {t}");
    assert!((a - t).abs() < 0.15, "audio {a} vs position {t}");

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
        (a - t).abs() < 0.15,
        "after the seek: audio {a} vs position {t}"
    );
}
