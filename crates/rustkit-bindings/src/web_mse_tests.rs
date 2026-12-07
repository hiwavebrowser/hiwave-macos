//! MediaSource, SourceBuffer, SourceBufferList and navigator.mediaCapabilities
//! (web_mse.js, MEDIA-AVF Milestone 2) before any element attaches a MediaSource.
//! Expected values are Chrome for Testing 148.0.7778.216's, from
//! `docs/diagnostics/2026-12-07/media_mse_cft148.json`
//! (`tools/parity_oracle/media_mse_log.mjs`), except where a test says RustKit answers
//! for what it decodes. Run by `cargo test -p rustkit-bindings --lib` (crate suite).

use super::*;
use serde_json::Value;

const RECEIPT: &str = include_str!("../../../docs/diagnostics/2026-12-07/media_mse_cft148.json");

fn chrome(path: &[&str]) -> Value {
    let mut v: Value = serde_json::from_str(RECEIPT).unwrap();
    v = v["cases"].clone();
    for p in path {
        v = v[*p].clone();
    }
    v
}

/// A page whose engine plays what AVFoundation would: every MP4 type with codecs.
fn bindings() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_media_can_play(Some(Box::new(|mime: &str| {
        if mime.contains("mp4") {
            "probably"
        } else {
            ""
        }
    })));
    b
}

fn ev(bindings: &DomBindings, script: &str) -> String {
    match bindings.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        JsValue::Boolean(b) => b.to_string(),
        JsValue::Number(n) => {
            if n.is_nan() {
                "NaN".into()
            } else if n.fract() == 0.0 {
                format!("{}", n as i64)
            } else {
                n.to_string()
            }
        }
        JsValue::Null => "null".to_string(),
        JsValue::Undefined => "undefined".to_string(),
        other => panic!("{script} evaluated to {other:?}"),
    }
}

fn err(b: &DomBindings, script: &str) -> String {
    ev(b, &format!("(function () {{ try {{ {script}; return 'no throw'; }} catch (e) {{ return e.name; }} }})()"))
}

#[test]
fn the_interfaces_are_chromes() {
    let b = bindings();
    for pair in chrome(&["type", "interfaces"]).as_array().unwrap() {
        let name = pair[0].as_str().unwrap();
        assert_eq!(
            ev(&b, &format!("typeof {name}")),
            pair[1].as_str().unwrap(),
            "{name}"
        );
    }
    assert_eq!(
        ev(&b, "typeof navigator.mediaCapabilities"),
        chrome(&["type", "mediaCapabilities"]).as_str().unwrap()
    );
    assert_eq!(
        ev(
            &b,
            "navigator.mediaCapabilities instanceof MediaCapabilities"
        ),
        "true"
    );
    assert_eq!(err(&b, "new SourceBuffer()"), "TypeError");
    assert_eq!(err(&b, "new SourceBufferList()"), "TypeError");
    assert_eq!(err(&b, "MediaSource()"), "TypeError");
    assert_eq!(ev(&b, "new MediaSource() instanceof EventTarget"), "true");
    assert_eq!(
        ev(&b, "Object.prototype.toString.call(new MediaSource())"),
        "[object MediaSource]"
    );
    // Chrome says true; RustKit has no MediaSource in workers, so it says false and
    // pages keep the main-thread path.
    assert_eq!(
        chrome(&["type", "canConstructInDedicatedWorker"]),
        Value::Bool(true)
    );
    assert_eq!(ev(&b, "MediaSource.canConstructInDedicatedWorker"), "false");
}

#[test]
fn a_closed_media_source_is_chromes() {
    let b = bindings();
    let before = chrome(&["open", "before"]);
    b.evaluate("var ms = new MediaSource();").unwrap();
    assert_eq!(
        ev(&b, "ms.readyState"),
        before["readyState"].as_str().unwrap()
    );
    assert_eq!(ev(&b, "ms.duration"), before["duration"].as_str().unwrap());
    assert_eq!(
        ev(&b, "ms.sourceBuffers.length"),
        before["sourceBuffers"].to_string()
    );
    assert_eq!(
        ev(
            &b,
            "ms.activeSourceBuffers.length + ',' + (ms.sourceBuffers instanceof SourceBufferList)"
        ),
        "0,true"
    );
    assert_eq!(
        err(
            &b,
            "ms.addSourceBuffer('video/mp4; codecs=\"avc1.42E01E\"')"
        ),
        chrome(&["open", "closedAdd"]).as_str().unwrap()
    );
    assert_eq!(err(&b, "ms.endOfStream()"), "InvalidStateError");
    assert_eq!(err(&b, "ms.duration = 5"), "InvalidStateError");
    assert_eq!(
        err(&b, "ms.setLiveSeekableRange(0, 1)"),
        "InvalidStateError"
    );
    assert_eq!(
        ev(
            &b,
            "ms.onsourceopen === null && ms.onsourceended === null && ms.onsourceclose === null"
        ),
        "true"
    );
}

/// Chrome checks the type before the state: these throw the same while closed as the
/// receipt's open MediaSource does.
#[test]
fn add_source_buffer_checks_the_type_first() {
    let b = bindings();
    let x = chrome(&["exceptions"]);
    b.evaluate("var ms = new MediaSource();").unwrap();
    assert_eq!(
        err(&b, "ms.addSourceBuffer('')"),
        x["empty"].as_str().unwrap()
    );
    assert_eq!(
        err(&b, "ms.addSourceBuffer('video/mp4; codecs=\"bogus\"')"),
        x["bogus"].as_str().unwrap()
    );
    assert_eq!(
        err(&b, "ms.addSourceBuffer('video/mp4')"),
        x["no_codecs"].as_str().unwrap()
    );
    assert_eq!(
        err(&b, "ms.duration = -1"),
        x["duration_negative"].as_str().unwrap()
    );
    assert_eq!(err(&b, "ms.addSourceBuffer()"), "TypeError");
}

/// MediaSource.isTypeSupported says yes only to what RustKit demuxes and decodes:
/// fragmented MP4 with H.264 and AAC, and HEVC when the engine's decoder plays it.
/// Where Chrome agrees, the answer is Chrome's; Chrome's yes to VP9, AV1, Opus and
/// WebM is a no here, so players pick H.264.
#[test]
fn is_type_supported_answers_for_what_rustkit_decodes() {
    let b = bindings();
    let types = chrome(&["type", "types"]);
    let ours = |t: &str| {
        let t = t.to_ascii_lowercase();
        (t.starts_with("video/mp4") || t.starts_with("audio/mp4"))
            && ["avc1", "mp4a.40.2", "mp4a.40.5", "hvc1", "hev1"]
                .iter()
                .any(|c| t.contains(c))
            && !t.contains("bogus")
    };
    for (t, answers) in types.as_object().unwrap() {
        let chrome_says = answers["isTypeSupported"].as_bool().unwrap();
        let want = chrome_says && ours(t);
        let js = serde_json::to_string(t).unwrap();
        assert_eq!(
            ev(&b, &format!("MediaSource.isTypeSupported({js})")),
            want.to_string(),
            "{t}"
        );
    }
    assert_eq!(err(&b, "MediaSource.isTypeSupported()"), "TypeError");
    // Without a media backend nothing decodes, so nothing is supported.
    let bare = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    assert_eq!(
        ev(
            &bare,
            "MediaSource.isTypeSupported('video/mp4; codecs=\"avc1.42E01E\"')"
        ),
        "false"
    );
}

#[test]
fn decoding_info_answers_from_the_same_table() {
    let b = bindings();
    b.evaluate(
        "var got = [];
         function ask(c) { navigator.mediaCapabilities.decodingInfo(c).then(
             function (r) { got.push([c.type, (c.video || c.audio).contentType, r.supported, r.smooth, r.powerEfficient, typeof r.configuration === 'object'].join('|')); },
             function (e) { got.push('rejected ' + e.name); }); }
         ask({ type: 'media-source', video: { contentType: 'video/mp4; codecs=\"avc1.4d401f\"', width: 1920, height: 1080, bitrate: 2000000, framerate: 30 } });
         ask({ type: 'media-source', video: { contentType: 'video/mp4; codecs=\"bogus\"', width: 640, height: 360, bitrate: 2000000, framerate: 30 } });
         ask({ type: 'media-source', audio: { contentType: 'audio/mp4; codecs=\"mp4a.40.2\"', channels: '2', bitrate: 128000, samplerate: 44100 } });
         ask({ type: 'file', video: { contentType: 'video/mp4; codecs=\"avc1.42E01E\"', width: 640, height: 360, bitrate: 2000000, framerate: 30 } });
         ask({ type: 'media-source' });",
    )
    .unwrap();
    let caps = chrome(&["type", "decodingInfo"]);
    let row = |i: usize| {
        let c = &caps[i];
        format!(
            "{}|{}|{}|{}|{}|true",
            c["type"].as_str().unwrap(),
            c["contentType"].as_str().unwrap(),
            c["supported"],
            c["smooth"],
            c["powerEfficient"]
        )
    };
    let want = [
        row(0),
        row(4),
        row(5),
        row(7),
        format!(
            "rejected {}",
            chrome(&["type", "decodingInfo_no_stream"])
                .as_str()
                .unwrap()
        ),
    ];
    assert_eq!(ev(&b, "got.join('\\n')"), want.join("\n"));
}
