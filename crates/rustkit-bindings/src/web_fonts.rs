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
/// into `faces`. `None` when the shorthand is not one (script gets a `SyntaxError`). `faces` are the document's
/// rules, then the faces script added to the set (their `id` is 0, and their descriptors are as script wrote
/// them: `bold`, `condensed`).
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

/// The most faces script added that one `load()` or `check()` is matched against; a set with more is matched
/// by its first ones.
const ADDED_FACES_MATCHED: usize = 4096;

/// `[text, [[family, style, weight, stretch, unicodeRange], ...]]` as `web_fonts.js` sends it: the text asked
/// for, and the faces script added to the set as it describes them (unloaded: the page side knows their state).
fn text_and_added(sent: &str) -> (String, Vec<FontFaceInfo>) {
    let sent: serde_json::Value = serde_json::from_str(sent).unwrap_or_default();
    let word = |value: Option<&serde_json::Value>| match value {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let added = sent.get(1).and_then(|list| list.as_array()).map(Vec::as_slice).unwrap_or_default();
    let added = added
        .iter()
        .take(ADDED_FACES_MATCHED)
        .map(|face| FontFaceInfo {
            id: 0,
            family: word(face.get(0)),
            style: word(face.get(1)),
            weight: word(face.get(2)),
            stretch: word(face.get(3)),
            unicode_range: word(face.get(4)),
            display: String::new(),
            status: FontFaceStatus::Unloaded,
        })
        .collect();
    (word(sent.get(0)), added)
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
        // `(font, [text, faces script added])`. `!` for a shorthand that is not one; else the faces: a rule's
        // by its number, one script added by its place in that list, counted down from -1.
        "match" => {
            let font = text_of(args, 1);
            let (text, added) = text_and_added(&text_of(args, 2));
            let rules = set.faces.len();
            let found = match &set.matcher {
                Some(matcher) if added.is_empty() => matcher(&set.faces, &font, &text),
                Some(matcher) => {
                    let all: Vec<FontFaceInfo> = set.faces.iter().cloned().chain(added).collect();
                    matcher(&all, &font, &text)
                }
                None => Some(Vec::new()),
            };
            match found {
                Some(found) => {
                    let places: Vec<String> = found
                        .into_iter()
                        .map(|i| match set.faces.get(i) {
                            Some(face) => face.id.to_string(),
                            None => format!("-{}", i - rules + 1),
                        })
                        .collect();
                    format!("[{}]", places.join(","))
                }
                None => "!".to_string(),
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
    ///
    /// The second task runs whatever became of the first: a reaction that is stopped, or throws, must not leave
    /// the set `loading` and `ready` unresolved for good. The first failure is the answer.
    pub fn fire_font_face_updates(&self) -> Result<(), BindingError> {
        let generation = self.font_set.borrow().generation;
        let synced = self.runtime.borrow_mut().evaluate_host_turn("if (__rk.fonts) __rk.fonts.sync()", &[]);
        let finished = self.runtime.borrow_mut().evaluate_host_turn("if (__rk.fonts) __rk.fonts.finish()", &[]);
        self.font_set.borrow_mut().told = generation;
        synced?;
        finished?;
        Ok(())
    }

    /// Whether the engine has published the document's faces at all ([`Self::set_font_faces`]).
    pub fn font_faces_published(&self) -> bool {
        self.font_set.borrow().generation != 0
    }

    /// The faces script asked to load since the last call, by their numbers. Runs no script.
    pub fn take_font_loads(&self) -> Vec<u32> {
        std::mem::take(&mut self.font_set.borrow_mut().loads)
    }
}
