//! `document.fonts` and `FontFace` (CSS Font Loading): the engine's half. Script asks through the
//! handler [`font_host`] gives the bindings (`web_font_loading.js`), in JSON; the files script or
//! text asks for are fetched as the `@font-face` rules' are (`engine_fonts`), and
//! [`Engine::tell_font_states`] tells the page what became of them.

use super::*;
use crate::layout_ctx::{LayoutCtx, ViewLayout};
use rustkit_css::{font_face_of, font_face_takes};
use rustkit_layout::{FaceState, FontCacheKey};
use serde::Deserialize;
use serde_json::{json, Value};

/// What script asks. Descriptors are (CSS name, value) pairs.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Ask {
    /// The `@font-face` rules' faces.
    Rules,
    /// Whether each descriptor takes its value.
    Takes { descriptors: Vec<(String, String)> },
    /// A new face, `file` in base64 when script has the bytes.
    Make { descriptors: Vec<(String, String)>, file: Option<String> },
    /// All descriptors of a face script made, after one changed.
    Describe { id: u64, descriptors: Vec<(String, String)> },
    Member { id: u64, on: bool },
    Load { ids: Vec<u64> },
    /// The faces a `font` value and a text would be drawn from.
    Find { font: String, text: String },
}

fn state_name(state: FaceState) -> &'static str {
    match state {
        FaceState::Unloaded => "unloaded",
        FaceState::Loading => "loading",
        FaceState::Loaded => "loaded",
        FaceState::Error => "error",
    }
}

fn takes(name: &str, value: &str) -> bool {
    match name {
        "unicode-range" => rustkit_text::webfonts::parse_unicode_range(value).len() == value.split(',').count(),
        _ => font_face_takes(name, value),
    }
}

/// The key of a face with these descriptors. No partition: its file is the document's own.
fn key_of(descriptors: &[(String, String)]) -> FontCacheKey {
    let rule = font_face_of(descriptors.iter().map(|(name, value)| (name.as_str(), value.as_str())));
    FontCacheKey::new(rustkit_layout::TopLevelSite::opaque(), &Engine::layout_font_face(&rule))
}

/// A range of hundredths of a percent as `font-stretch` writes it.
fn stretch_text((low, high): (u32, u32)) -> String {
    let one = |v: u32| format!("{}%", f64::from(v) / 100.0);
    if low == high { one(low) } else { format!("{} {}", one(low), one(high)) }
}

fn weight_text((low, high): (u16, u16)) -> String {
    if low == high { low.to_string() } else { format!("{low} {high}") }
}

/// A `unicode-range` as Chrome writes it.
fn range_text(declared: &str) -> String {
    let ranges = rustkit_text::webfonts::parse_unicode_range(declared);
    let one = |&(low, high): &(u32, u32)| if low == high { format!("U+{low:X}") } else { format!("U+{low:X}-{high:X}") };
    match ranges.is_empty() {
        true => "U+0-10FFFF".to_string(),
        false => ranges.iter().map(one).collect::<Vec<_>>().join(", "),
    }
}

/// The families, and the style (weight, italic, stretch in percent), of a `font` value.
fn asked_for(font: &str) -> Option<(Vec<String>, (u16, bool, f32))> {
    let parts = split_font_shorthand(font)?;
    let (mut weight, mut italic, mut stretch) = (400, false, 100.0);
    for word in parts.prefix.iter().map(|word| word.to_ascii_lowercase()) {
        match word.as_str() {
            "italic" | "oblique" => italic = true,
            "bold" | "bolder" => weight = 700,
            "lighter" => weight = 100,
            word => match (word.parse::<f32>(), rustkit_css::font_stretch_percent(word)) {
                (Ok(number), _) => weight = number.round() as u16,
                (_, Some(percent)) => stretch = percent,
                _ => {}
            },
        }
    }
    let list = parse_font_family_list(&parts.family);
    let families = list.split(',').map(|f| f.trim().trim_matches(['"', '\'']).to_string()).collect();
    Some((families, (weight, italic, stretch)))
}

/// Answers script's questions about one view's faces. `null` when there is no answer.
pub(crate) fn font_host(lctx: Rc<LayoutCtx>, lay: Rc<ViewLayout>) -> rustkit_bindings::FontHost {
    Rc::new(move |asked: &str| {
        let Ok(ask) = serde_json::from_str::<Ask>(asked) else { return "null".to_string() };
        lay.fonts_watched.set(true);
        answer(&lctx, &lay, ask).unwrap_or(Value::Null).to_string()
    })
}

fn answer(lctx: &LayoutCtx, lay: &ViewLayout, ask: Ask) -> Option<Value> {
    let mut faces = lay.font_faces.try_borrow_mut().ok()?;
    let loader = &lctx.font_loader;
    let states = |faces: &rustkit_layout::DeclaredFaces| -> Vec<(u64, &'static str)> {
        faces.states(loader).into_iter().map(|(id, state)| (id, state_name(state))).collect()
    };
    Some(match ask {
        Ask::Rules => {
            let states: HashMap<u64, &str> = states(&faces).into_iter().collect();
            let rules = faces.rules().map(|face| {
                json!({
                    "id": face.id,
                    "status": states.get(&face.id),
                    "family": face.key.family,
                    "weight": face.key.weights.map_or("normal".into(), weight_text),
                    "style": face.key.style.to_ascii_lowercase(),
                    "stretch": face.key.stretches.map_or("normal".into(), stretch_text),
                    "unicodeRange": range_text(&face.key.unicode_range),
                    "variationSettings": face.key.variations.as_deref().unwrap_or("normal"),
                    "display": format!("{:?}", face.display).to_ascii_lowercase(),
                })
            });
            rules.collect()
        }
        Ask::Takes { descriptors } => descriptors.iter().map(|(name, value)| takes(name, value)).collect(),
        Ask::Make { descriptors, file } => {
            let file = match file {
                Some(text) => {
                    use base64::Engine as _;
                    let bytes = base64::engine::general_purpose::STANDARD.decode(text).ok()?;
                    rustkit_text::webfonts::inspect(&bytes).ok()?;
                    Some(bytes)
                }
                None => None,
            };
            json!(faces.make(key_of(&descriptors), file)?)
        }
        Ask::Describe { id, descriptors } => {
            faces.set_script_key(id, key_of(&descriptors));
            Value::Null
        }
        Ask::Member { id, on } => {
            faces.set_member(id, on);
            Value::Null
        }
        Ask::Load { ids } => {
            faces.ask(&ids);
            json!(states(&faces))
        }
        Ask::Find { font, text } => {
            let (families, style) = asked_for(&font)?;
            json!(faces.find(&families, style, &text))
        }
    })
}

impl Engine {
    /// Tell a page that uses `document.fonts` which faces' files are out, here or lost since it was
    /// last told. Returns whether its listeners changed the document.
    pub(crate) fn tell_font_states(&mut self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get_mut(&id).filter(|view| view.lay.fonts_watched.get()) else { return false };
        let states = view.lay.font_faces.borrow().states(&self.lctx.font_loader);
        if states == *view.lay.fonts_told.borrow() {
            return false;
        }
        let named: Vec<_> = states.iter().map(|&(face, state)| (face, state_name(state))).collect();
        *view.lay.fonts_told.borrow_mut() = states;
        let Some(bindings) = view.doc.bindings.as_ref().filter(|_| !view.doc.script_retired) else { return false };
        let (told, _) = with_script_js(bindings, || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                bindings.deliver_font_states(&json!(named).to_string())
            }))
        });
        if told.is_err() {
            warn!(?id, "A font listener's turn panicked; the view's script is retired");
            view.doc.script_retired = true;
        }
        match self.flush_script_dom_writes(id, Some(RelayoutCause::Other("font_event"))) {
            Ok(wrote) => wrote,
            Err(e) => {
                debug!(?id, error = %e, "relayout after font listeners failed");
                false
            }
        }
    }
}
