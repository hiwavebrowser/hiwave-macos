//! MSE element attach (MEDIA-AVF M2): a MediaSource reaches a `<video>` through an object
//! URL, opens, and the element's state follows its SourceBuffers: `loadstart`, then
//! `sourceopen`; the init segment brings the metadata (`durationchange`, `resize`,
//! `loadedmetadata`); buffered data the readyState; a new load detaches it
//! (`removesourcebuffer`, `sourceclose`). `srcObject` takes no MediaSource; a revoked URL,
//! or the URL of a MediaSource already attached, fails the load.
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through
//! `tools/parity_oracle/media_mse_log.mjs`, receipt
//! `docs/diagnostics/2026-12-07/media_mse_cft148.json`. The page runs the oracle's own
//! recorder (`tools/parity_oracle/media_mse_rig.js`) on the same fixtures
//! (`fixtures/media/mse/av`), and the case scripts below are the oracle's. `v:progress`
//! lines are left out of both logs: Chrome fires `progress` on a ~350 ms timer, so whether
//! one lands between two appends is timing (a rerun of `append` gained one).
//!
//! Run by the headless engine suite (`cargo test -p rustkit-engine --lib --features
//! headless media_mse_attach_tests`).

use super::*;
use crate::media_fetch_tests::{needs_decoder, serve_media};

const RECEIPT: &str = include_str!("../../../../docs/diagnostics/2026-12-07/media_mse_cft148.json");
const RIG: &str = include_str!("../../../../tools/parity_oracle/media_mse_rig.js");
const AV: &str = "video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"";

fn fixture(name: &str) -> Vec<u8> {
    fixture_in("av", name)
}

/// A file of fixture set `dir` (fixtures/media/mse/`dir`).
fn fixture_in(dir: &str, name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../fixtures/media/mse/{dir}/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture")
}

pub(crate) struct Page {
    pub(crate) engine: Engine,
    pub(crate) view: EngineViewId,
    pub(crate) rt: tokio::runtime::Runtime,
    _server: crate::media_fetch_tests::MediaServer,
}

impl Page {
    pub(crate) fn open() -> Page {
        Page::open_with(None)
    }

    /// [`Page::open`] on an engine with media host `backend` (the app's case: audio out).
    pub(crate) fn open_with(
        backend: Option<std::sync::Arc<dyn rustkit_media::host::MediaBackend>>,
    ) -> Page {
        let mut routes: Vec<(&'static str, &'static str, Vec<u8>)> =
            vec![("/", "text/html", b"<!doctype html><body></body>".to_vec())];
        for name in [
            "init.mp4", "seg1.m4s", "seg2.m4s", "seg3.m4s", "seg4.m4s", "seg5.m4s",
        ] {
            let path: &'static str = Box::leak(format!("/av/{name}").into_boxed_str());
            routes.push((path, "application/octet-stream", fixture(name)));
        }
        for path in ["/color-steps.mp4", "/color-steps.mp4?1", "/color-steps.mp4?2"] {
            routes.push((path, "video/mp4", fixture_in("..", "color-steps.mp4")));
        }
        // The video-only sets (64x48 and 128x96, the cases that corrupt slices and the
        // quality switch), the audio-only sets (44.1 kHz mono, 22.05 kHz stereo).
        for dir in ["v64", "v128", "a", "a22s"] {
            for name in ["init.mp4", "seg1.m4s", "seg2.m4s", "seg3.m4s", "seg4.m4s"] {
                let path: &'static str = Box::leak(format!("/{dir}/{name}").into_boxed_str());
                routes.push((path, "application/octet-stream", fixture_in(dir, name)));
            }
        }
        let server = serve_media(routes);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        engine.set_media_backend(backend);
        let view = engine
            .create_headless_view(Bounds {
                x: 0,
                y: 0,
                width: 200,
                height: 200,
            })
            .expect("view");
        let url = url::Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        engine.execute_script(view, RIG).expect("rig");
        Page {
            engine,
            view,
            rt,
            _server: server,
        }
    }

    pub(crate) fn read(&mut self, expr: &str) -> String {
        let value = self
            .engine
            .execute_script(self.view, &format!("String({expr})"))
            .unwrap();
        value
            .strip_prefix("String(\"")
            .and_then(|v| v.strip_suffix("\")"))
            .unwrap_or(&value)
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    }

    /// Run an oracle case (an async function body taking `AV`) to its result, pumping the
    /// live loop for up to a minute (a case that never ends fails; a slow machine does not).
    pub(crate) fn case(&mut self, body: &str) -> serde_json::Value {
        self.case_within(body, 60)
    }

    /// [`Page::case`], pumping for up to `secs`. Every turn moves the page's clock, on which its timers
    /// and its media run, 16 ms, however long the turn took: a slow machine changes nothing the page can
    /// time with them. `performance.now()` is real time and says nothing about the media here;
    /// `window.__clock_ms` is the page time given so far.
    pub(crate) fn case_within(&mut self, body: &str, secs: u64) -> serde_json::Value {
        needs_decoder();
        self.run_case(body, secs)
    }

    /// [`Page::case`] for a body that adds no media (no `addSourceBuffer`): every build runs it.
    pub(crate) fn case_without_decoder(&mut self, body: &str) -> serde_json::Value {
        self.run_case(body, 60)
    }

    fn run_case(&mut self, body: &str, secs: u64) -> serde_json::Value {
        let script = format!(
            "window.__out = undefined; window.__clock_ms = 0; (async (AV) => {{ {body} }})({AV:?}).then(\
             (r) => {{ window.__out = JSON.stringify(r); }}, \
             (e) => {{ window.__out = JSON.stringify({{ failed: String(e) }}); }}); 0"
        );
        self.engine
            .execute_script(self.view, &script)
            .expect("case");
        let started = std::time::Instant::now();
        let mut clock_ms = 0;
        while started.elapsed() < std::time::Duration::from_secs(secs) {
            clock_ms += 16;
            self.read(&format!("window.__clock_ms = {clock_ms}"));
            self.rt.block_on(self.engine.pump_live(self.view, 16));
            if self.read("window.__out !== undefined") == "true" {
                let out = self.read("window.__out");
                return serde_json::from_str(&out).expect("case result");
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!(
            "the case never finished; log so far: {}",
            self.read("JSON.stringify(window.__rig ? __rig.log : null)")
        );
    }
}

impl Page {
    /// The pixel at (x, y) of the view's frame, presented now.
    pub(crate) fn pixel(&mut self, x: usize, y: usize) -> [u8; 3] {
        let path = std::env::temp_dir().join(format!(
            "rustkit-mse-attach-{}-{:?}.ppm",
            std::process::id(),
            std::thread::current().id(),
        ));
        self.engine
            .capture_frame(self.view, path.to_str().unwrap())
            .expect("capture");
        let ppm = std::fs::read(&path).expect("frame");
        let _ = std::fs::remove_file(&path);
        let mut fields = Vec::new();
        let mut pos = 0;
        while fields.len() < 4 {
            let start = pos;
            while !ppm[pos].is_ascii_whitespace() {
                pos += 1;
            }
            fields.push(std::str::from_utf8(&ppm[start..pos]).unwrap().to_string());
            pos += 1;
        }
        let width: usize = fields[1].parse().unwrap();
        let at = pos + (y * width + x) * 3;
        [ppm[at], ppm[at + 1], ppm[at + 2]]
    }
}

pub(crate) fn chrome(case: &str) -> serde_json::Value {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    receipt["cases"][case].clone()
}

/// A log without its `v:progress` lines (timing; see the module doc).
fn log(value: &serde_json::Value) -> Vec<String> {
    serde_json::from_value::<Vec<String>>(value.clone())
        .expect("log")
        .into_iter()
        .filter(|l| !l.starts_with("v:progress"))
        .collect()
}

/// The events alone: the recorder's step marks (`<…>`) and `sync:` reads left out. A
/// task the bindings queue (`setTimeout(0)`, as web_mse.js runs MSE's queued events)
/// still runs after a fetch the same turn started has resolved, where Chrome's network
/// round trip puts it first (plan row LIVE-TIMER-VS-FETCH): the events keep their order,
/// the marks' place among them does not.
fn events(value: &serde_json::Value) -> Vec<String> {
    log(value)
        .into_iter()
        .filter(|l| !l.starts_with('<') && !l.starts_with("sync:"))
        .collect()
}

/// M-open: `loadstart`, then `sourceopen`; src and currentSrc are the object URL.
#[test]
fn attaching_opens_the_media_source() {
    let mut page = Page::open();
    let ours = page.case(
        "const r = new Rig(); window.__rig = r;
         const before = { readyState: r.ms.readyState, duration: dur(r.ms.duration), sourceBuffers: r.ms.sourceBuffers.length };
         let closedAdd = null;
         try { r.ms.addSourceBuffer('video/mp4; codecs=\"avc1.42E01E\"'); } catch (e) { closedAdd = e.name; }
         await r.open();
         await sleep(100);
         return { before, closedAdd, log: r.log, url_prefix: r.url.slice(0, 5),
           src_is_url: r.v.src === r.url, after: r.state(), activeSourceBuffers: r.ms.activeSourceBuffers.length,
           currentSrc_is_url: r.v.currentSrc === r.url };",
    );
    let want = chrome("open");
    assert_eq!(log(&ours["log"]), log(&want["log"]));
    for key in [
        "before",
        "closedAdd",
        "url_prefix",
        "src_is_url",
        "after",
        "activeSourceBuffers",
        "currentSrc_is_url",
    ] {
        assert_eq!(ours[key], want[key], "{key}");
    }
}

/// M-append: the init segment brings the metadata (rs 1, the 64x48 size, an Infinity
/// duration), buffered data HAVE_ENOUGH_DATA with `loadeddata`, `canplay`,
/// `canplaythrough`; the element's buffered is the SourceBuffer's. Where among the appends
/// `loadeddata` lands is Chrome's decoder pipeline timing (see below), so the element's
/// events are compared in their own order and the MediaSource's in theirs.
#[test]
fn appends_bring_the_metadata_then_the_data() {
    let mut page = Page::open();
    let ours = page.case(
        "const r = new Rig(); window.__rig = r;
         await r.open();
         r.add(AV);
         const steps = {};
         steps.init = await r.append(0, '/av/init.mp4');
         steps.seg1 = await r.append(0, '/av/seg1.m4s');
         steps.seg2 = await r.append(0, '/av/seg2.m4s');
         steps.seg3 = await r.append(0, '/av/seg3.m4s');
         await sleep(100);
         return { log: r.log, steps };",
    );
    let want = chrome("append");
    let (ours_log, want_log) = (log(&ours["log"]), log(&want["log"]));
    // The MediaSource's and SourceBuffers' events, in order.
    let not_element = |l: Vec<String>| -> Vec<String> {
        l.into_iter().filter(|x| !x.starts_with("v:")).collect()
    };
    assert_eq!(
        not_element(events(&ours["log"])),
        not_element(events(&want["log"]))
    );
    // The element's own events, in order.
    let element = |l: &Vec<String>| -> Vec<String> {
        l.iter().filter(|x| x.starts_with("v:")).cloned().collect()
    };
    assert_eq!(element(&ours_log), element(&want_log));
    // The metadata comes with the init segment, before the first media segment.
    let at = |l: &Vec<String>, line: &str| l.iter().position(|x| x == line).expect(line);
    for l in [&ours_log, &want_log] {
        let metadata = at(l, "v:loadedmetadata:rs1:ns2:p1:s0:e0");
        assert!(
            at(l, "<sb0.append /av/init.mp4>") < metadata
                && metadata < at(l, "<sb0.append /av/seg1.m4s>")
        );
    }
    // Buffered, durations and size at each step. The readyState read at an append's
    // updateend is Chrome's pipeline timing (1 after seg1 and seg2 there, 4 after seg3):
    // only the last, settled one is compared.
    for step in ["init", "seg1", "seg2", "seg3"] {
        let (mut a, mut b) = (ours["steps"][step].clone(), want["steps"][step].clone());
        if step != "seg3" {
            a["rs"] = serde_json::Value::Null;
            b["rs"] = serde_json::Value::Null;
        }
        assert_eq!(a, b, "{step}");
    }
}

/// M-close: `load()` with no source detaches it: `abort`, `removesourcebuffer`,
/// `sourceclose`, `emptied`, `timeupdate`.
#[test]
fn a_new_load_detaches_and_closes_it() {
    let mut page = Page::open();
    let ours = page.case(
        "const r = new Rig(); window.__rig = r;
         await r.open();
         r.add(AV);
         await r.append(0, '/av/init.mp4');
         r.mark('removeAttribute(src); load()');
         r.v.removeAttribute('src');
         r.v.load();
         await sleep(200);
         return { log: r.log, ms_state: r.ms.readyState, sourceBuffers: r.ms.sourceBuffers.length };",
    );
    let want = chrome("close");
    assert_eq!(events(&ours["log"]), events(&want["log"]));
    assert_eq!(ours["ms_state"], want["ms_state"]);
    assert_eq!(ours["sourceBuffers"], want["sourceBuffers"]);
}

/// M-attach: `srcObject = mediaSource` throws Chrome's TypeError and attaches nothing.
#[test]
fn src_object_takes_no_media_source() {
    let mut page = Page::open();
    let ours = page.case_without_decoder(
        "const wait = (t, type, ms) => new Promise((r) => { t.addEventListener(type, () => r(true), { once: true }); setTimeout(() => r(false), ms); });
         const v = document.createElement('video'); v.muted = true; document.body.appendChild(v);
         const ms = new MediaSource();
         let out;
         try { v.srcObject = ms; out = { thrown: null }; } catch (e) { out = { thrown: e.name, message: e.message }; }
         const opened = await wait(ms, 'sourceopen', 500);
         Object.assign(out, { opened, same: v.srcObject === ms, srcObject_null: v.srcObject === null, ns: v.networkState,
           err: v.error ? v.error.code : null, ms_state: ms.readyState });
         return out;",
    );
    assert_eq!(ours, chrome("src_object")["src_object"]);
}

/// M-attach: a URL revoked before the load is no MediaSource's: `loadstart`, `error` 4.
#[test]
fn a_revoked_url_fails_the_load() {
    let mut page = Page::open();
    let ours = page.case_without_decoder(
        "const wait = (t, type, ms) => new Promise((r) => { t.addEventListener(type, () => r(true), { once: true }); setTimeout(() => r(false), ms); });
         const v = document.createElement('video'); v.muted = true; document.body.appendChild(v);
         const ms = new MediaSource();
         const url = URL.createObjectURL(ms);
         URL.revokeObjectURL(url);
         const log = [];
         for (const e of ['loadstart', 'error', 'emptied', 'abort']) v.addEventListener(e, () => log.push(e));
         v.src = url;
         const opened = await wait(ms, 'sourceopen', 500);
         return { opened, log, err: v.error ? v.error.code : null, ns: v.networkState, ms_state: ms.readyState };",
    );
    assert_eq!(ours, chrome("src_object")["revoked_before"]);
}

/// M-attach: a second element given an attached MediaSource's URL fails (`error` 4); the
/// first keeps it, and revoking the URL afterwards changes nothing.
#[test]
fn an_attached_media_source_refuses_a_second_element() {
    let mut page = Page::open();
    let ours = page.case_without_decoder(
        "const wait = (t, type, ms) => new Promise((r) => { t.addEventListener(type, () => r(true), { once: true }); setTimeout(() => r(false), ms); });
         const a = document.createElement('video'); a.muted = true; document.body.appendChild(a);
         const b = document.createElement('video'); b.muted = true; document.body.appendChild(b);
         const ms = new MediaSource();
         const url = URL.createObjectURL(ms);
         a.src = url;
         await wait(ms, 'sourceopen', 1000);
         const log = [];
         for (const e of ['loadstart', 'error', 'emptied', 'abort']) b.addEventListener(e, () => log.push(e));
         b.src = url;
         await sleep(500);
         const second = { log, err: b.error ? b.error.code : null, ns: b.networkState, a_err: a.error ? a.error.code : null, ms_state: ms.readyState };
         URL.revokeObjectURL(url);
         await sleep(100);
         return { second, after: { ms_state: ms.readyState, a_src_is_url: a.src === url, a_err: a.error ? a.error.code : null } };",
    );
    let want = chrome("src_object");
    assert_eq!(ours["second"], want["second_element"]);
    assert_eq!(ours["after"], want["revoked_after"]);
}

/// What the element reads at each step of `case` in Chrome, and its events up to `loadedmetadata`.
/// `rs` above HAVE_METADATA and the `readyState` right after an append are its pipeline's timing.
fn metadata_as_chrome(case: &str, body: &str) -> serde_json::Value {
    let mut page = Page::open();
    let ours = page.case(&format!(
        "const V = 'video/mp4; codecs=\"avc1.42E01E\"', A = 'audio/mp4; codecs=\"mp4a.40.2\"';
         const r = new Rig(); window.__rig = r;
         await r.open();
         const steps = {{}};
         {body}
         return {{ log: r.log, steps, threw: steps.threw || null }};"
    ));
    let want = chrome(case);
    assert_eq!(ours["threw"], want["threw"], "{case}");
    for (step, value) in want["steps"].as_object().expect("steps") {
        for key in ["sb", "v", "ms_duration", "v_duration", "rs", "w", "h", "ms_state"] {
            assert_eq!(ours["steps"][step][key], value[key], "{case}: {key} at {step}");
        }
    }
    let element = |l: &serde_json::Value| -> Vec<String> {
        log(l).into_iter().filter(|x| x.starts_with("v:")).collect()
    };
    assert_eq!(element(&ours["log"]), element(&want["log"]), "{case}");
    ours
}

/// Audio first: no metadata, and no 0x0 video, until the video's initialization segment is in.
#[test]
fn the_metadata_waits_for_the_video_when_the_audio_comes_first() {
    let ours = metadata_as_chrome(
        "init_audio_first",
        "r.add(V); r.add(A);
         await r.append(1, '/a/init.mp4');
         await r.append(1, '/a/seg1.m4s');
         await sleep(200);
         steps.a_only = r.state();
         await r.append(0, '/v64/init.mp4');
         await sleep(100);
         steps.both = r.state();
         await r.append(0, '/v64/seg1.m4s');
         await sleep(200);
         steps.end = r.state();",
    );
    assert_eq!((&ours["steps"]["a_only"]["rs"], &ours["steps"]["both"]["w"]), (&0.into(), &64.into()));
}

#[test]
fn the_metadata_waits_for_the_audio_when_the_video_comes_first() {
    metadata_as_chrome(
        "init_video_first",
        "r.add(V); r.add(A);
         await r.append(0, '/v64/init.mp4');
         await r.append(0, '/v64/seg1.m4s');
         await sleep(200);
         steps.v_only = r.state();
         await r.append(1, '/a/init.mp4');
         await sleep(100);
         steps.both = r.state();
         await r.append(1, '/a/seg1.m4s');
         await sleep(200);
         steps.end = r.state();",
    );
}

#[test]
fn an_audio_only_media_source_has_its_metadata_at_once() {
    metadata_as_chrome(
        "init_audio_only",
        "r.add(A);
         await r.append(0, '/a/init.mp4');
         await r.append(0, '/a/seg1.m4s');
         await sleep(200);
         steps.end = r.state();",
    );
}

/// Once the metadata is in, Chrome takes no further SourceBuffer; the metadata stays.
#[test]
fn a_source_buffer_added_after_the_metadata_is_refused() {
    let ours = metadata_as_chrome(
        "init_added_later",
        "r.add(V);
         await r.append(0, '/v64/init.mp4');
         await r.append(0, '/v64/seg1.m4s');
         await sleep(200);
         steps.v = r.state();
         try { r.add(A); } catch (e) { steps.threw = e.name; }
         await sleep(100);
         steps.added = r.state();
         steps.end = r.state();",
    );
    assert_eq!(ours["threw"], "QuotaExceededError");
}

#[test]
fn removing_the_source_buffer_it_waits_for_answers_as_chrome() {
    metadata_as_chrome(
        "init_other_removed",
        "r.add(V); r.add(A);
         await r.append(0, '/v64/init.mp4');
         await r.append(0, '/v64/seg1.m4s');
         await sleep(200);
         steps.before = r.state();
         r.ms.removeSourceBuffer(r.sbs.pop());
         await sleep(200);
         steps.removed = r.state();
         await r.append(0, '/v64/seg2.m4s');
         await sleep(200);
         steps.end = r.state();",
    );
}

#[test]
fn video_inside_shadow_root_opens_media_source_and_builds_controls() {
    let mut page = Page::open();
    let got = page.case_without_decoder(
        r#"
        const host = document.createElement('div');
        document.body.appendChild(host);
        const shadow = host.attachShadow({ mode: 'open' });
        const v = document.createElement('video');
        v.setAttribute('controls', '');
        shadow.appendChild(v);
        const ms = new MediaSource();
        const url = URL.createObjectURL(ms);
        const opened = new Promise(resolve => ms.addEventListener('sourceopen', () => resolve(ms.readyState), { once: true }));
        v.src = url;
        const state = await opened;
        return { state };
        "#,
    );
    assert_eq!(got["state"], "open", "shadow <video> never opened MediaSource: {got:#}");
    let view = page.engine.views.get(&page.view).expect("view");
    let doc = view.document.as_ref().expect("document");
    let shadow_videos = doc.get_elements_by_tag_name_shadow_including("video");
    assert_eq!(shadow_videos.len(), 1, "expected 1 video inside shadow root");
    assert!(
        shadow_videos[0].shadow_root().is_some(),
        "controls UA shadow root should be attached to <video controls> inside an author shadow root"
    );
}

#[test]
fn video_inside_shadow_root_attaches_media_source_and_controls() {
    let mut page = Page::open();
    let got = page.case(
        r#"
        const host = document.createElement('div');
        document.body.appendChild(host);
        const shadow = host.attachShadow({ mode: 'open' });
        const v = document.createElement('video');
        v.setAttribute('controls', '');
        shadow.appendChild(v);
        const ms = new MediaSource();
        const url = URL.createObjectURL(ms);
        const opened = new Promise(resolve => ms.addEventListener('sourceopen', resolve, { once: true }));
        v.src = url;
        await opened;
        const sb = ms.addSourceBuffer('video/mp4; codecs="avc1.42E01E"');
        const append = async (path) => {
            const bytes = await (await fetch(path)).arrayBuffer();
            const done = new Promise(resolve => sb.addEventListener('updateend', resolve, { once: true }));
            sb.appendBuffer(bytes);
            await done;
        };
        await append('/v64/init.mp4');
        await append('/v64/seg1.m4s');
        await sleep(200);
        return { rs: v.readyState, w: v.videoWidth, h: v.videoHeight, buffered: v.buffered.length };
        "#,
    );
    assert!(got["rs"].as_u64().unwrap_or(0) >= 2, "shadow <video> never loaded metadata: {got:#}");
    assert_eq!(got["w"], 64, "shadow <video> videoWidth: {got:#}");
    assert_eq!(got["h"], 48, "shadow <video> videoHeight: {got:#}");
    assert!(got["buffered"].as_u64().unwrap_or(0) >= 1, "shadow <video> buffered: {got:#}");
    let view = page.engine.views.get(&page.view).expect("view");
    let doc = view.document.as_ref().expect("document");
    let shadow_videos = doc.get_elements_by_tag_name_shadow_including("video");
    assert_eq!(shadow_videos.len(), 1, "expected 1 video inside shadow root");
    assert!(
        shadow_videos[0].shadow_root().is_some(),
        "controls UA shadow root should be attached to <video controls> inside an author shadow root"
    );
    assert!(
        view.lay.media_sizes.borrow().contains_key(&shadow_videos[0].id.raw()),
        "media_sizes should track the shadow-root video's dimensions"
    );
}

/// The oracle's function `name` (tools/parity_oracle/media_mse_log.mjs), its body.
fn oracle_body(name: &str) -> String {
    const SCRIPT: &str = include_str!("../../../../tools/parity_oracle/media_mse_log.mjs");
    let start = SCRIPT.find(&format!("\n  {name}: async (AV) => {{\n")).expect(name);
    let body = &SCRIPT[start..];
    let body = &body[body.find("=> {\n").expect("open") + 5..body.find("\n  },\n").expect("close")];
    body.replace("const r = new Rig();", "const r = new Rig(); window.__rig = r;")
}

/// The element's events after `<mark>`; when `timeupdate` and `progress` come is timing.
fn element_events_after(value: &serde_json::Value, mark: &str) -> Vec<String> {
    let all = log(value);
    let from = all.iter().position(|l| *l == format!("<{mark}>")).expect("the mark");
    all[from..].iter().filter(|l| l.starts_with("v:") && !l.starts_with("v:timeupdate")).cloned().collect()
}

/// A `<video>` taken out of the document and put back is paused and nothing else: its
/// MediaSource stays open with its SourceBuffers and data, takes an append, and plays on.
#[test]
fn an_attached_element_taken_out_and_put_back_keeps_its_source() {
    let mut page = Page::open();
    let ours = page.case(&oracle_body("reinsert"));
    let want = chrome("reinsert");
    for key in ["sync", "out", "back", "append", "played", "went_on", "end"] {
        assert_eq!(ours[key], want[key], "{key}: {:#?}", ours["log"]);
    }
    assert_eq!(element_events_after(&ours["log"], "remove"), element_events_after(&want["log"], "remove"));
}

/// While it is out it takes appends and plays, and it plays on when it is put back.
#[test]
fn an_attached_element_outside_the_document_is_still_in_use() {
    let mut page = Page::open();
    let ours = page.case(&oracle_body("reinsert_used_outside"));
    let want = chrome("reinsert_used_outside");
    for key in ["append", "out", "played", "went_on", "paused", "back"] {
        assert_eq!(ours[key], want[key], "{key}: {:#?}", ours["log"]);
    }
    assert_eq!(element_events_after(&ours["log"], "remove"), element_events_after(&want["log"], "remove"));
}

/// Moved in one task it is not even paused.
#[test]
fn an_attached_element_moved_in_one_task_plays_on() {
    let mut page = Page::open();
    let ours = page.case(&oracle_body("reinsert_same_task"));
    let want = chrome("reinsert_same_task");
    assert_eq!(ours["out"], want["out"], "{:#?}", ours["log"]);
    assert_eq!(element_events_after(&ours["log"], "move"), element_events_after(&want["log"], "move"));
}

/// Taken out and put back with no data yet: open all along, one `sourceopen`, no new load
/// (the parts of `reinsert` a build without a decoder can run).
#[test]
fn an_open_source_stays_open_while_its_element_is_out() {
    let mut page = Page::open();
    let out = page.case_without_decoder(
        "const r = new Rig(); window.__rig = r;
         await r.open();
         URL.revokeObjectURL(r.url);
         r.mark('remove');
         r.v.remove();
         await sleep(200);
         const out = r.ms.readyState;
         r.mark('append');
         document.body.appendChild(r.v);
         await sleep(200);
         return { out, back: r.ms.readyState, error: r.v.error, ns: r.v.networkState,
           events: r.log.slice(r.log.indexOf('<remove>')) };",
    );
    let want = serde_json::json!({ "out": "open", "back": "open", "error": null, "ns": 2,
        "events": ["<remove>", "<append>"] });
    assert_eq!(out, want);
}

/// A page whose player has one segment buffered, as pages write one: the MediaSource's
/// listeners name the element and nothing global names either. Buffering needs no decoder,
/// so every build takes the type.
fn page_with_a_player() -> (Page, impl Fn() -> (usize, usize)) {
    page_with_a_player_after("")
}

/// [`page_with_a_player`], running `more` once its SourceBuffer is there.
fn page_with_a_player_after(more: &str) -> (Page, impl Fn() -> (usize, usize)) {
    let mut page = Page::open();
    let held = {
        let bindings = page.engine.views[&page.view].live_bindings().expect("bindings");
        bindings.set_media_can_play(Some(Box::new(|_: &str| "probably")));
        bindings.mse_held_reader()
    };
    let out = page.case_without_decoder(&format!("const MORE = () => {{ {more} }}; {}",
        "const v = document.createElement('video'), ms = new MediaSource(), url = URL.createObjectURL(ms);
         v.muted = true; window.sources = () => ms;
         const opened = new Promise((r) => ms.addEventListener('sourceopen', () => { v.title = 'open'; URL.revokeObjectURL(url); r(); }));
         v.src = url;
         document.body.appendChild(v);
         await opened;
         const sb = ms.addSourceBuffer(AV);
         MORE();
         window.sources = null;
         for (const file of ['init.mp4', 'seg1.m4s']) {
           const data = await (await fetch('/av/' + file)).arrayBuffer();
           const done = new Promise((r) => sb.addEventListener('updateend', r, { once: true }));
           sb.appendBuffer(data);
           await done;
         }
         await sleep(100);
         window.made = new WeakRef(ms);
         return sb.buffered.length;",
    ));
    assert_eq!(out, 1, "one segment is buffered");
    let (bytes, sources) = held();
    assert!(bytes > 1_000 && sources == 1, "{bytes} bytes in {sources} sources");
    (page, held)
}

/// Turns and collections until the page's MediaSources hold nothing, 50 at most.
fn collect_until_let_go(page: &mut Page, held: &impl Fn() -> (usize, usize)) {
    for _ in 0..50 {
        if held() == (0, 0) {
            break;
        }
        page.rt.block_on(page.engine.pump_live(page.view, 16));
        page.read("0");
        rustkit_js::collect();
    }
}

/// The other side of keeping it: a player the page removed and dropped is freed, and its
/// MediaSource and coded frames with it, with no navigation and no layout. One in the
/// document stays, though script holds neither.
#[test]
fn an_attached_element_nothing_holds_lets_its_source_go() {
    let (mut page, held) = page_with_a_player();
    let whole = held();
    collect_until_let_go(&mut page, &held);
    assert_eq!(held(), whole, "in the document it is kept");

    page.read("window.kept = document.querySelector('video'), kept.remove()");
    collect_until_let_go(&mut page, &held);
    assert_eq!(held(), whole, "held by script it is kept");
    assert_eq!(page.read("made.deref().readyState"), "open");

    page.read("window.kept = null");
    collect_until_let_go(&mut page, &held);
    assert_eq!(held(), (0, 0), "its coded frames are kept");
    // The engine's own record of the element, with its decoder, goes at a turn after its node.
    for _ in 0..10 {
        page.rt.block_on(page.engine.pump_live(page.view, 16));
        rustkit_js::collect();
    }
    assert!(page.engine.views[&page.view].media.mse_attached().is_empty(), "the engine keeps it");
}

/// So is one dropped at readyState 0, which may hold frames too: a second SourceBuffer
/// still waits for its initialization segment. Chrome 148 keeps neither element nor source.
#[test]
fn an_element_dropped_before_its_metadata_lets_its_source_go() {
    let (mut page, held) = page_with_a_player_after("sources().addSourceBuffer(AV);");
    assert_eq!(page.read("document.querySelector('video').readyState"), "0");
    page.read("document.querySelector('video').remove()");
    collect_until_let_go(&mut page, &held);
    assert_eq!(held(), (0, 0));
}

/// A navigation lets them go whoever held them, in the document and out of it.
#[test]
fn a_navigation_lets_an_attached_source_go() {
    for script in ["window.kept = made.deref()", "window.kept = document.querySelector('video'), kept.remove()"] {
        let (mut page, held) = page_with_a_player();
        page.read(script);
        page.rt.block_on(page.engine.pump_live(page.view, 16));
        assert!(held().0 > 1_000, "{script}");
        page.engine.load_html(page.view, "<p>next</p>").expect("navigate");
        collect_until_let_go(&mut page, &held);
        assert_eq!(held(), (0, 0), "{script}");
    }
}
