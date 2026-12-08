//! The host side of HTMLMediaElement (MEDIA-AVF M1.2, `docs/design/MEDIA_AVF.md` §3.5).
//!
//! The element's state lives in the engine, which pushes it with each event it fires
//! ([`crate::DomBindings::fire_media_event`]; the getters are in dom.rs). Script reaches
//! the engine through one host function, `__rk.mediaCall(gen, id, op, ...)`:
//! - `load`: the element asks to run its load algorithm again; the engine takes the
//!   requests with [`crate::DomBindings::take_media_loads`].
//! - `canPlayType`: answered by the engine's [`MediaCanPlay`] (AVFoundation's), `""`
//!   without one.
//! - `defaultMuted`: whether the element was made with a `muted` attribute (its `muted`
//!   starts true; rustkit-dom `Document::default_muted`).
//! - M1.4: `play` (answers `"ok"`, `"blocked"` by the autoplay policy, or `"none"` when
//!   the engine has no player host), `pause`, `seek`, `rate`, `volume` and `event`
//!   (`volumechange` / `ratechange`, fired at the engine's turn): queued in
//!   call order for the engine ([`crate::DomBindings::take_media_calls`]), which runs
//!   them at its next turn and fires their events.
//!
//! The autoplay policy is desktop Chrome's (`document-user-activation-required`): a
//! muted element plays, an unmuted one only once the document has had a user
//! activation (sticky: [`MediaStore::activated`]).

use crate::dom::{DomHost, SharedDomHost};
use rustkit_js::{JsError, JsRuntime, JsValue};
use std::cell::RefCell;
use std::rc::Rc;

/// `canPlayType`'s answer for a MIME type: `""`, `"maybe"` or `"probably"`.
pub type MediaCanPlay = Box<dyn Fn(&str) -> &'static str>;

/// A playback call script made on a media element (M1.4).
#[derive(Clone, Debug, PartialEq)]
pub enum MediaCall {
    /// `play()`, with whether the element is muted as script reads it: the engine
    /// holds the autoplay policy too (#1766 R1).
    Play(bool),
    Pause,
    /// `currentTime = t`.
    Seek(f64),
    /// `playbackRate = r`.
    Rate(f64),
    /// `defaultPlaybackRate = r`: what the load algorithm sets `playbackRate` back to.
    DefaultRate(f64),
    /// The output volume: `volume`, or 0 when muted; and `muted`.
    Volume(f64, bool),
    /// Fire `volumechange` or `ratechange` at the engine's next turn (after the
    /// script, as Chrome does).
    Event(&'static str),
}

#[derive(Default)]
pub(crate) struct MediaStore {
    /// Elements (raw NodeIds) whose `load()` script called, in call order.
    pub(crate) loads: Vec<usize>,
    pub(crate) can_play: Option<MediaCanPlay>,
    /// Playback calls, in call order, by element.
    pub(crate) calls: Vec<(usize, MediaCall)>,
    /// The engine has a player host: media can play.
    pub(crate) playback: bool,
    /// The document has had a user activation (sticky activation, HTML §6.4.1).
    pub(crate) activated: bool,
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
                "play" | "pause" | "seek" | "rate" | "defaultRate" | "volume" | "event" => {
                    let Some(node) = DomHost::node_of(&h, args) else {
                        return JsValue::Undefined;
                    };
                    let num = |i: usize| match args.get(i) {
                        Some(JsValue::Number(n)) => *n,
                        _ => f64::NAN,
                    };
                    let flag = |i: usize| matches!(args.get(i), Some(JsValue::Boolean(true)));
                    let mut store = s.borrow_mut();
                    let call = match op {
                        "play" => {
                            if !store.playback {
                                return JsValue::String("none".into());
                            }
                            // args[3]: the element is muted.
                            if !flag(3) && !store.activated {
                                return JsValue::String("blocked".into());
                            }
                            MediaCall::Play(flag(3))
                        }
                        "pause" => MediaCall::Pause,
                        "seek" => MediaCall::Seek(num(3)),
                        "rate" => MediaCall::Rate(num(3)),
                        "defaultRate" => MediaCall::DefaultRate(num(3)),
                        "volume" => MediaCall::Volume(num(3), flag(4)),
                        _ => match args.get(3) {
                            Some(JsValue::String(e)) if e.as_str() == "volumechange" => {
                                MediaCall::Event("volumechange")
                            }
                            Some(JsValue::String(e)) if e.as_str() == "ratechange" => {
                                MediaCall::Event("ratechange")
                            }
                            _ => return JsValue::Undefined,
                        },
                    };
                    store.calls.push((node, call));
                    JsValue::String("ok".into())
                }
                "defaultMuted" => JsValue::Boolean(
                    DomHost::node_of(&h, args).is_some_and(|node| h.borrow().default_muted(node)),
                ),
                "canPlayType" => {
                    let mime = match args.get(3) {
                        Some(JsValue::String(t)) => t.as_str(),
                        _ => "",
                    };
                    let answer = s.borrow().can_play.as_ref().map_or("", |f| f(mime));
                    JsValue::String(answer.into())
                }
                _ => JsValue::Undefined,
            }
        }),
    )?;
    runtime.evaluate_with_host(
        "__rk.mediaCall = globalThis.__rustkit_media; delete globalThis.__rustkit_media;",
    )?;
    Ok(())
}
