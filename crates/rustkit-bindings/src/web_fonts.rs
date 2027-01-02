//! `document.fonts` (CSS Font Loading 3), the host side: what the page's script sees of the document's
//! `@font-face` rules, and what it asks to have loaded.
//!
//! Nothing here fetches or matches a font. The engine publishes the rules and their state
//! ([`DomBindings::set_font_faces`]), gives the one function that knows which faces a `font` shorthand and a
//! text use ([`DomBindings::set_font_matcher`]), and takes what script asked to load
//! ([`DomBindings::take_font_loads`]). `web_fonts.js` is the page side.

use crate::{BindingError, DomBindings};
use rustkit_js::JsValue;
use std::cell::RefCell;
use std::rc::Rc;

/// Where a face is in its loading, as `FontFace.status` words it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFaceStatus {
    Unloaded,
    Loading,
    Loaded,
    Error,
}

impl FontFaceStatus {
    fn word(self) -> &'static str {
        match self {
            FontFaceStatus::Unloaded => "unloaded",
            FontFaceStatus::Loading => "loading",
            FontFaceStatus::Loaded => "loaded",
            FontFaceStatus::Error => "error",
        }
    }
}

/// One `@font-face` rule of the document as script sees it: the descriptors as `FontFace` reads them back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFaceInfo {
    /// The engine's number for the face: the same for as long as the document has the rule.
    pub id: u32,
    pub family: String,
    pub style: String,
    pub weight: String,
    pub stretch: String,
    pub unicode_range: String,
    pub display: String,
    pub status: FontFaceStatus,
}

/// Which of `faces` the `font` shorthand uses for `text`, in the order of the shorthand's families: indexes
/// into `faces`. `None` when the shorthand is not one (script gets a `SyntaxError`).
pub type FontMatcher = Box<dyn Fn(&[FontFaceInfo], &str, &str) -> Option<Vec<usize>>>;

#[derive(Default)]
pub(crate) struct FontSet {
    faces: Vec<FontFaceInfo>,
    /// Counts what was published, so the page side reads the faces again only when they changed.
    generation: u32,
    /// The `generation` script was last told of ([`DomBindings::fire_font_face_updates`]).
    told: u32,
    matcher: Option<FontMatcher>,
    /// Faces script asked to load and the engine has not taken yet.
    loads: Vec<u32>,
}

pub(crate) type SharedFontSet = Rc<RefCell<FontSet>>;

fn text_of(args: &[JsValue], i: usize) -> String {
    match args.get(i) {
        Some(JsValue::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// `[1,2,3]` of `ids`.
fn id_list(ids: impl Iterator<Item = u32>) -> String {
    let ids: Vec<String> = ids.map(|id| id.to_string()).collect();
    format!("[{}]", ids.join(","))
}

/// The one host function of `web_fonts.js`: `(op, a, b)`, answered with a string.
fn host_call(set: &SharedFontSet, args: &[JsValue]) -> JsValue {
    let mut set = set.borrow_mut();
    let answer = match text_of(args, 0).as_str() {
        // Whether an engine is there at all, and how many times it has published.
        "generation" => match set.matcher {
            Some(_) => set.generation.to_string(),
            None => "none".to_string(),
        },
        "faces" => {
            let rows: Vec<serde_json::Value> = set
                .faces
                .iter()
                .map(|f| {
                    serde_json::json!([f.id, f.family, f.style, f.weight, f.stretch, f.unicode_range, f.display, f.status.word()])
                })
                .collect();
            serde_json::Value::Array(rows).to_string()
        }
        // `!` for a shorthand that is not one; else the faces' numbers.
        "match" => {
            let (font, text) = (text_of(args, 1), text_of(args, 2));
            match &set.matcher {
                Some(matcher) => match matcher(&set.faces, &font, &text) {
                    Some(found) => id_list(found.into_iter().filter_map(|i| set.faces.get(i)).map(|f| f.id)),
                    None => "!".to_string(),
                },
                None => "[]".to_string(),
            }
        }
        "load" => {
            let asked: Vec<u32> = serde_json::from_str(&text_of(args, 1)).unwrap_or_default();
            for id in asked {
                if !set.loads.contains(&id) {
                    set.loads.push(id);
                }
            }
            String::new()
        }
        _ => String::new(),
    };
    JsValue::String(answer)
}

pub(crate) fn install(runtime: &mut rustkit_js::JsRuntime, set: &SharedFontSet) -> Result<(), BindingError> {
    let set = set.clone();
    runtime.register_host_function("__rustkit_fonts", 3, Box::new(move |args| host_call(&set, args)))?;
    runtime.install_with_host(include_str!("web_fonts.js"))?;
    Ok(())
}

impl DomBindings {

    /// The engine's font matching for `document.fonts.load` and `check`. Until one is set, the document has no
    /// `@font-face` rule as far as script can tell, and nothing loads.
    pub fn set_font_matcher(&self, matcher: Option<FontMatcher>) {
        self.font_set.borrow_mut().matcher = matcher;
    }

    /// The document's `@font-face` rules and where each is in its loading, in the cascade's order. Runs no
    /// script: script reads them when it next asks the set something, and
    /// [`Self::fire_font_face_updates`] is due while [`Self::font_faces_untold`].
    pub fn set_font_faces(&self, faces: Vec<FontFaceInfo>) {
        let mut set = self.font_set.borrow_mut();
        if set.generation == 0 || set.faces != faces {
            set.faces = faces;
            set.generation += 1;
        }
    }

    /// Whether something was published that [`Self::fire_font_face_updates`] has not told script of.
    pub fn font_faces_untold(&self) -> bool {
        let set = self.font_set.borrow();
        set.told != set.generation
    }

    /// Tell script what [`Self::set_font_faces`] changed: the promises of `load()` settle, then, as a task of
    /// its own, the set leaves `loading` with its `loadingdone` and `loadingerror` events and `ready` resolves.
    /// Runs the page's listeners and promise reactions.
    pub fn fire_font_face_updates(&self) -> Result<(), BindingError> {
        {
            let mut set = self.font_set.borrow_mut();
            set.told = set.generation;
        }
        self.runtime.borrow_mut().evaluate_host_turn("if (__rk.fonts) __rk.fonts.sync()", &[])?;
        self.runtime.borrow_mut().evaluate_host_turn("if (__rk.fonts) __rk.fonts.finish()", &[])?;
        Ok(())
    }

    /// The faces script asked to load since the last call, by their numbers. Runs no script.
    pub fn take_font_loads(&self) -> Vec<u32> {
        std::mem::take(&mut self.font_set.borrow_mut().loads)
    }
}
