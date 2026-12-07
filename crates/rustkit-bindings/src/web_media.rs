//! The host side of HTMLMediaElement (MEDIA-AVF M1.2, `docs/design/MEDIA_AVF.md` §3.5).
//!
//! The element's state lives in the engine, which pushes it with each event it fires
//! ([`crate::DomBindings::fire_media_event`]; the getters are in dom.rs). Script reaches
//! the engine through one host function, `__rk.mediaCall(gen, id, op, ...)`:
//! - `load`: the element asks to run its load algorithm again; the engine takes the
//!   requests with [`crate::DomBindings::take_media_loads`].
//! - `canPlayType`: answered by the engine's [`MediaCanPlay`] (AVFoundation's), `""`
//!   without one.
//! - `mseType`: `MediaSource.isTypeSupported` (web_mse.js), yes only to what RustKit
//!   demuxes and decodes ([`mse_type_supported`]).

use crate::dom::{DomHost, SharedDomHost};
use rustkit_js::{JsError, JsRuntime, JsValue};
use std::cell::RefCell;
use std::rc::Rc;

/// `canPlayType`'s answer for a MIME type: `""`, `"maybe"` or `"probably"`.
pub type MediaCanPlay = Box<dyn Fn(&str) -> &'static str>;

#[derive(Default)]
pub(crate) struct MediaStore {
    /// Elements (raw NodeIds) whose `load()` script called, in call order.
    pub(crate) loads: Vec<usize>,
    pub(crate) can_play: Option<MediaCanPlay>,
}

pub(crate) type SharedMedia = Rc<RefCell<MediaStore>>;

pub(crate) fn install(
    runtime: &mut JsRuntime,
    store: &SharedMedia,
    host: &SharedDomHost,
) -> Result<(), JsError> {
    let (s, h) = (store.clone(), host.clone());
    runtime.register_host_function_by_op(
        "__rustkit_media",
        4,
        2,
        Box::new(move |args| {
            let op = match args.get(2) {
                Some(JsValue::String(op)) => op.as_str(),
                _ => return JsValue::Undefined,
            };
            match op {
                "load" => {
                    if let Some(node) = DomHost::node_of(&h, args) {
                        s.borrow_mut().loads.push(node);
                    }
                    JsValue::Undefined
                }
                "canPlayType" => {
                    let mime = match args.get(3) {
                        Some(JsValue::String(t)) => t.as_str(),
                        _ => "",
                    };
                    let answer = s.borrow().can_play.as_ref().map_or("", |f| f(mime));
                    JsValue::String(answer.into())
                }
                "mseType" => {
                    let mime = match args.get(3) {
                        Some(JsValue::String(t)) => t.as_str(),
                        _ => "",
                    };
                    let store = s.borrow();
                    JsValue::Boolean(
                        store
                            .can_play
                            .as_ref()
                            .is_some_and(|f| mse_type_supported(mime, f)),
                    )
                }
                _ => JsValue::Undefined,
            }
        }),
    )?;
    runtime.evaluate_with_host(
        "__rk.mediaCall = globalThis.__rustkit_media; delete globalThis.__rustkit_media;",
    )?;
    // MediaSource, SourceBuffer, SourceBufferList, navigator.mediaCapabilities.
    runtime.evaluate_with_host(include_str!("web_mse.js"))?;
    Ok(())
}

/// `MediaSource.isTypeSupported(mime)`: fragmented MP4 whose every codec RustKit
/// demuxes (rustkit_media::fmp4) and decodes: H.264 (`avc1` / `avc3`), AAC-LC and HE-AAC
/// (`mp4a.40.2` / `.5` / `.29`), and HEVC (`hvc1` / `hev1`) when the engine's decoder
/// plays it. A type without codecs is not supported (as in Chrome). Other parameters
/// (width, framerate, channels) do not change the answer (as in Chrome).
pub(crate) fn mse_type_supported(mime: &str, can_play: &MediaCanPlay) -> bool {
    let lower = mime.trim().to_ascii_lowercase();
    let mut parts = lower.split(';');
    let container = parts.next().unwrap_or("").trim();
    if container != "video/mp4" && container != "audio/mp4" {
        return false;
    }
    let Some(codecs) = parts.find_map(|p| p.trim().strip_prefix("codecs=").map(str::to_owned))
    else {
        return false;
    };
    let codecs: Vec<&str> = codecs
        .trim_matches('"')
        .split(',')
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .collect();
    if codecs.is_empty() {
        return false;
    }
    let one = |c: &str| can_play(&format!("{container}; codecs=\"{c}\"")) != "";
    let ours = codecs.iter().all(|c| {
        if let Some(p) = c.strip_prefix("avc1.").or_else(|| c.strip_prefix("avc3.")) {
            p.len() == 6 && p.bytes().all(|b| b.is_ascii_hexdigit())
        } else if c.starts_with("hvc1.") || c.starts_with("hev1.") {
            one(c)
        } else {
            matches!(
                *c,
                "mp4a.40.2" | "mp4a.40.02" | "mp4a.40.5" | "mp4a.40.05" | "mp4a.40.29"
            )
        }
    });
    ours && can_play(&format!("{container}; codecs=\"{}\"", codecs.join(","))) != ""
}
