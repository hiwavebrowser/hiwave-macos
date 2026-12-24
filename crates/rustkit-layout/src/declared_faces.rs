//! The `@font-face` rules of one document.

use crate::text::{FontCacheKey, FontDisplay, FontLoader, LoadedFont};
use rustkit_text::webfonts::{self, Wanted, WebFontFace};
use std::collections::HashMap;

/// The faces one document declares, in the order of its rules, then those script added to
/// `document.fonts`: what its text is matched against, whether their files are here or not. Where
/// two faces of a family cover one character the later one wins.
#[derive(Default)]
pub struct DeclaredFaces {
    /// Names this list of faces; 0 is the empty one.
    version: u64,
    rules: Vec<RuleFace>,
    /// Script's `FontFace` objects, the ones in `document.fonts` in the order they were added.
    script: Vec<ScriptFace>,
}

struct RuleFace {
    id: u64,
    key: FontCacheKey,
    display: FontDisplay,
    wanted: Wanted,
}

struct ScriptFace {
    id: u64,
    key: FontCacheKey,
    wanted: Wanted,
    file: ScriptFile,
    /// In `document.fonts`.
    member: bool,
}

/// The file of a face script made. It is the document's own, not the loader's.
enum ScriptFile {
    NotAsked,
    Out,
    Here(LoadedFont),
    Dead,
}

/// Where a face's file is: `FontFace.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceState {
    Unloaded,
    Loading,
    Loaded,
    Error,
}

/// One `@font-face` rule as `document.fonts` shows it.
pub struct RuleFaceView<'a> {
    pub id: u64,
    pub key: &'a FontCacheKey,
    pub display: FontDisplay,
}

/// What the files of one document's script faces may add up to, and how many there may be.
const MAX_SCRIPT_BYTES: usize = 256 * 1024 * 1024;
const MAX_SCRIPT_FACES: usize = 10_000;

fn next_number() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl RuleFace {
    fn state(&self, loader: &FontLoader) -> FaceState {
        if loader.is_loaded_key(&self.key) {
            FaceState::Loaded
        } else if loader.is_failed(&self.key) {
            FaceState::Error
        } else if self.wanted.is_set() {
            FaceState::Loading
        } else {
            FaceState::Unloaded
        }
    }
}

impl ScriptFace {
    fn state(&self) -> FaceState {
        match self.file {
            ScriptFile::Here(_) => FaceState::Loaded,
            ScriptFile::Dead => FaceState::Error,
            ScriptFile::Out => FaceState::Loading,
            ScriptFile::NotAsked if self.wanted.is_set() => FaceState::Loading,
            ScriptFile::NotAsked => FaceState::Unloaded,
        }
    }
}

/// The face the text stack matches: `data`, or `wanted` while the file is not here.
fn web_face(key: &FontCacheKey, wanted: &Wanted, data: Option<LoadedFont>) -> WebFontFace {
    WebFontFace {
        family: key.family.clone(),
        weight: key.weight,
        weights: key.weights,
        stretches: key.stretches,
        variations: key
            .variations
            .as_deref()
            .and_then(rustkit_css::font_options::parse_font_variation_settings)
            .unwrap_or_default(),
        italic: key.style != "Normal",
        wanted: data.is_none().then(|| wanted.clone()),
        data: data.unwrap_or_default(),
        unicode_range: webfonts::parse_unicode_range(&key.unicode_range),
    }
}

impl DeclaredFaces {
    /// Take `rules` as the document's `@font-face` rules. False when they are the ones it had.
    pub fn declare(&mut self, rules: Vec<(FontCacheKey, FontDisplay)>) -> bool {
        // A rule written twice counts where it stands last.
        let mut seen = std::collections::HashSet::new();
        let mut kept: Vec<_> = rules.into_iter().rev().filter(|(key, _)| seen.insert(key.clone())).collect();
        kept.reverse();
        if kept.iter().map(|(key, _)| key).eq(self.rules.iter().map(|face| &face.key)) {
            return false;
        }
        let mut before: HashMap<_, _> =
            self.rules.drain(..).map(|face| (face.key, (face.id, face.wanted))).collect();
        self.rules = kept
            .into_iter()
            .map(|(key, display)| {
                let (id, wanted) = before.remove(&key).unwrap_or_else(|| (next_number(), Wanted::default()));
                RuleFace { id, key, display, wanted }
            })
            .collect();
        self.renew();
        true
    }

    /// The faces text is matched against changed.
    fn renew(&mut self) {
        let any = !self.rules.is_empty() || self.script.iter().any(|face| face.member);
        self.version = if any { next_number() } else { 0 };
    }

    /// The faces whose files are here.
    pub fn loaded(&self, loader: &FontLoader) -> usize {
        self.rules.iter().filter(|face| loader.is_loaded_key(&face.key)).count()
            + self.members().filter(|face| face.state() == FaceState::Loaded).count()
    }

    fn members(&self) -> impl Iterator<Item = &ScriptFace> {
        self.script.iter().filter(|face| face.member)
    }

    /// The rules' faces text asked for whose files are neither here nor known to be dead.
    pub fn wanted<'a>(&'a self, loader: &'a FontLoader) -> impl Iterator<Item = &'a FontCacheKey> {
        self.rules.iter().filter(|face| face.state(loader) == FaceState::Loading).map(|face| &face.key)
    }

    /// Make these the faces this thread's text resolves to. Returns how many the platform refused.
    pub fn install(&self, loader: &FontLoader) -> usize {
        let dead = self.rules.iter().filter(|face| loader.is_failed(&face.key)).count()
            + self.members().filter(|face| face.state() == FaceState::Error).count();
        let tag = format!("{}#{}#{dead}", self.version, self.loaded(loader));
        if webfonts::is_current(&tag) {
            return 0;
        }
        let rules = self
            .rules
            .iter()
            .filter(|face| !loader.is_failed(&face.key))
            .map(|face| web_face(&face.key, &face.wanted, loader.data(&face.key)));
        let script = self.members().filter_map(|face| match &face.file {
            ScriptFile::Dead => None,
            ScriptFile::Here(data) => Some(web_face(&face.key, &face.wanted, Some(data.clone()))),
            _ => Some(web_face(&face.key, &face.wanted, None)),
        });
        let faces: Vec<_> = rules.chain(script).collect();
        faces.len() - webfonts::install(&tag, &faces)
    }

    // ---- document.fonts and FontFace ----

    pub fn rules(&self) -> impl Iterator<Item = RuleFaceView<'_>> {
        self.rules.iter().map(|face| RuleFaceView { id: face.id, key: &face.key, display: face.display })
    }

    /// Every face's state, the rules' first.
    pub fn states(&self, loader: &FontLoader) -> Vec<(u64, FaceState)> {
        let rules = self.rules.iter().map(|face| (face.id, face.state(loader)));
        rules.chain(self.script.iter().map(|face| (face.id, face.state()))).collect()
    }

    /// A face script made, with its file when script gave one. None when the document has no room.
    pub fn make(&mut self, key: FontCacheKey, file: Option<Vec<u8>>) -> Option<u64> {
        if self.script.len() >= MAX_SCRIPT_FACES || !self.has_room(file.as_ref().map_or(0, Vec::len)) {
            return None;
        }
        let id = next_number();
        let file = file.map_or(ScriptFile::NotAsked, |bytes| ScriptFile::Here(bytes.into()));
        self.script.push(ScriptFace { id, key, wanted: Wanted::default(), file, member: false });
        Some(id)
    }

    fn has_room(&self, more: usize) -> bool {
        let here = |face: &ScriptFace| if let ScriptFile::Here(data) = &face.file { data.len() } else { 0 };
        self.script.iter().map(here).sum::<usize>().saturating_add(more) <= MAX_SCRIPT_BYTES
    }

    /// The key of a face script made.
    pub fn script_key(&self, id: u64) -> Option<&FontCacheKey> {
        self.script.iter().find(|face| face.id == id).map(|face| &face.key)
    }

    /// Script changed a face's descriptors.
    pub fn set_script_key(&mut self, id: u64, key: FontCacheKey) {
        let Some(face) = self.script.iter_mut().find(|face| face.id == id) else { return };
        face.key = key;
        if face.member {
            self.renew();
        }
    }

    /// `document.fonts.add` and `delete` of a face script made; an added one goes last.
    pub fn set_member(&mut self, id: u64, member: bool) {
        let Some(at) = self.script.iter().position(|face| face.id == id && face.member != member) else { return };
        let mut face = self.script.remove(at);
        face.member = member;
        self.script.push(face);
        self.renew();
    }

    /// Ask for these faces' files.
    pub fn ask(&self, ids: &[u64]) {
        let rules = self.rules.iter().map(|face| (face.id, &face.wanted));
        let all = rules.chain(self.script.iter().map(|face| (face.id, &face.wanted)));
        all.filter(|(id, _)| ids.contains(id)).for_each(|(_, wanted)| wanted.ask());
    }

    /// The faces `text` in these families would be drawn from, wherever their files are (CSS Font
    /// Loading §3.1, "find the matching font faces").
    pub fn find(&self, families: &[String], style: (u16, bool, f32), text: &str) -> Vec<u64> {
        let rules = self.rules.iter().map(|face| (face.id, web_face(&face.key, &face.wanted, None)));
        let members = self.members().map(|face| (face.id, web_face(&face.key, &face.wanted, None)));
        let (ids, faces): (Vec<u64>, Vec<WebFontFace>) = rules.chain(members).unzip();
        let mut found = Vec::new();
        for family in families {
            for at in webfonts::faces_for(&faces, family, style, text) {
                if !found.contains(&ids[at]) {
                    found.push(ids[at]);
                }
            }
        }
        found
    }

    /// The script faces whose files were asked for and are not out yet; they are from here on.
    pub fn take_script_wanted(&mut self) -> Vec<(u64, FontCacheKey)> {
        let wanted = self.script.iter_mut().filter(|f| matches!(f.file, ScriptFile::NotAsked) && f.wanted.is_set());
        wanted
            .map(|face| {
                face.file = ScriptFile::Out;
                (face.id, face.key.clone())
            })
            .collect()
    }

    /// A script face's fetch ended. True when text may be drawn otherwise now.
    pub fn script_file(&mut self, id: u64, file: Option<Vec<u8>>) -> bool {
        let file = file.filter(|bytes| self.has_room(bytes.len()));
        let Some(face) = self.script.iter_mut().find(|face| face.id == id) else { return false };
        face.file = file.map_or(ScriptFile::Dead, |bytes| ScriptFile::Here(bytes.into()));
        face.member
    }

    /// The document is gone, and its script's faces with it.
    pub fn drop_script(&mut self) {
        self.script.clear();
        self.renew();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{FontFaceRule, TopLevelSite};
    use rustkit_css::{FontStretch, FontStyle, FontWeight};

    fn key(site: &TopLevelSite, family: &str) -> FontCacheKey {
        let rule = FontFaceRule {
            family: family.into(),
            src: "/x.ttf".into(),
            weight: FontWeight::NORMAL,
            weights: None,
            stretches: None,
            variations: None,
            style: FontStyle::Normal,
            stretch: FontStretch::Normal,
            unicode_range: None,
            display: FontDisplay::Swap,
        };
        FontCacheKey::new(site.clone(), &rule)
    }

    #[test]
    fn a_documents_faces_are_named_anew_only_when_its_rules_change() {
        let site = TopLevelSite::from_host("example.com");
        let keys = |names: &[&str]| -> Vec<_> {
            names.iter().map(|n| (key(&site, n), FontDisplay::Swap)).collect()
        };
        let mut faces = DeclaredFaces::default();
        let order = |f: &DeclaredFaces| f.rules.iter().map(|face| face.key.family.clone()).collect::<Vec<_>>();
        assert!(!faces.declare(Vec::new()), "no rules before or after");
        assert!(faces.declare(keys(&["Mid", "Zeta", "Alpha"])));
        assert_eq!(order(&faces), ["Mid", "Zeta", "Alpha"], "as the sheets have them");
        let first = faces.version;
        assert!(!faces.declare(keys(&["Mid", "Zeta", "Alpha"])));
        assert_eq!(faces.version, first);
        assert!(faces.declare(keys(&["Mid", "Alpha", "Zeta", "Mid"])));
        assert_eq!(order(&faces), ["Alpha", "Zeta", "Mid"], "a rule written twice counts where it stands last");
        assert_ne!(faces.version, first);
        assert!(faces.declare(Vec::new()));
        assert_eq!(faces.version, 0, "every document without faces is one set");
    }

    #[test]
    fn a_script_face_is_matched_while_it_is_in_the_set() {
        let site = TopLevelSite::from_host("example.com");
        let (loader, mut faces) = (FontLoader::new(), DeclaredFaces::default());
        faces.declare(vec![(key(&site, "Css"), FontDisplay::Auto)]);
        let made = faces.make(key(&site, "Late"), None).expect("room");
        let find = |f: &DeclaredFaces| f.find(&["late".into()], (400, false, 100.0), "a");
        assert_eq!(find(&faces), [0; 0], "not added yet");
        let before = faces.version;
        faces.set_member(made, true);
        assert_ne!(faces.version, before);
        assert_eq!(find(&faces), [made]);

        let state = |f: &DeclaredFaces| f.states(&loader).last().unwrap().1;
        assert_eq!(state(&faces), FaceState::Unloaded);
        faces.ask(&[made]);
        assert_eq!(state(&faces), FaceState::Loading);
        assert_eq!(faces.take_script_wanted().len(), 1);
        assert_eq!(faces.take_script_wanted().len(), 0, "asked for once");
        assert_eq!(state(&faces), FaceState::Loading);
        assert!(faces.script_file(made, Some(vec![1])), "it is in the set");
        assert_eq!((state(&faces), faces.loaded(&loader)), (FaceState::Loaded, 1));

        faces.set_member(made, false);
        assert_eq!((find(&faces), faces.loaded(&loader)), (vec![], 0));
        faces.drop_script();
        assert_eq!(faces.states(&loader).len(), 1);
    }
}
