//! The `@font-face` rules of one document.

use crate::text::{FontCacheKey, FontLoader};
use std::collections::HashMap;

/// The faces one document declares, in the order of its rules: what its text is matched against,
/// whether their files are here or not. Where two faces of a family cover one character the later
/// rule wins.
#[derive(Default)]
pub struct DeclaredFaces {
    /// Names this list of faces; 0 is the empty one.
    version: u64,
    faces: Vec<(FontCacheKey, rustkit_text::webfonts::Wanted)>,
}

impl DeclaredFaces {
    /// Take `keys` as the document's faces. False when they are the ones it had.
    pub fn declare(&mut self, keys: Vec<FontCacheKey>) -> bool {
        static VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        // A rule written twice counts where it stands last.
        let mut seen = std::collections::HashSet::new();
        let mut kept: Vec<FontCacheKey> = keys.into_iter().rev().filter(|k| seen.insert(k.clone())).collect();
        kept.reverse();
        if kept.iter().eq(self.faces.iter().map(|(key, _)| key)) {
            return false;
        }
        let mut before: HashMap<_, _> = self.faces.drain(..).collect();
        self.faces = kept.into_iter().map(|key| {
            let wanted = before.remove(&key).unwrap_or_default();
            (key, wanted)
        }).collect();
        self.version = match self.faces.is_empty() {
            true => 0,
            false => VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        };
        true
    }

    /// The faces whose files are here.
    pub fn loaded(&self, loader: &FontLoader) -> usize {
        self.faces.iter().filter(|(key, _)| loader.is_loaded_key(key)).count()
    }

    /// The faces text asked for whose files are neither here nor known to be dead.
    pub fn wanted<'a>(&'a self, loader: &'a FontLoader) -> impl Iterator<Item = &'a FontCacheKey> {
        self.faces
            .iter()
            .filter(|(key, wanted)| wanted.is_set() && !loader.is_loaded_key(key) && !loader.is_failed(key))
            .map(|(key, _)| key)
    }

    /// Make these the faces this thread's text resolves to. Returns how many the platform refused.
    pub fn install(&self, loader: &FontLoader) -> usize {
        use rustkit_text::webfonts;
        let dead = self.faces.iter().filter(|(key, _)| loader.is_failed(key)).count();
        let tag = format!("{}#{}#{dead}", self.version, self.loaded(loader));
        if webfonts::is_current(&tag) {
            return 0;
        }
        let faces: Vec<_> = self
            .faces
            .iter()
            .filter(|(key, _)| !loader.is_failed(key))
            .map(|(key, wanted)| {
                let data = loader.data(key);
                webfonts::WebFontFace {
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
            })
            .collect();
        faces.len() - webfonts::install(&tag, &faces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{FontDisplay, FontFaceRule, TopLevelSite};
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
            names.iter().map(|n| key(&site, n)).collect()
        };
        let mut faces = DeclaredFaces::default();
        let order = |f: &DeclaredFaces| f.faces.iter().map(|(k, _)| k.family.clone()).collect::<Vec<_>>();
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
}
