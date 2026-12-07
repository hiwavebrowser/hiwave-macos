//! SVG-USE-EXTERNAL: the external sprite documents `<use href="file.svg#id">`
//! names, per document.
//!
//! The image pass (`Engine::plan_image_loads`) finds each `<use>` whose href
//! names another file, resolves it against the view's URL and records the
//! result here under (document, path as written). A same-origin http(s)
//! sprite is fetched once per document, as Chrome does (one `same-origin`
//! request for `sprite.svg#a` and `/sprite.svg#b` together); a cross-origin
//! or `data:` one is never requested and paints nothing, as in Chrome 148.
//!
//! The pre-pass then appends, to an inline svg's markup, the sprite
//! elements its uses name (`rustkit_svg::sprite_defs`), so the markup, and
//! the cache key hashed from it, change when a sprite arrives: the svg is
//! parsed again with the icon in. Until then the use paints nothing, as
//! Chrome's does while its sprite loads.

use std::collections::HashMap;
use std::rc::{Rc, Weak};

use rustkit_dom::Node;
use url::Url;

/// A sprite document's state in one document.
pub(crate) enum Sprite {
    /// Requested; not in yet.
    Pending,
    /// The sprite's markup.
    Loaded(Rc<str>),
    /// The request failed, or the response was not the sprite's origin.
    Failed,
}

/// The document `node` is in, as a key: its tree's root, through any
/// shadow root to its host's tree.
pub(crate) fn document_of(node: &Rc<Node>) -> Rc<Node> {
    let mut root = crate::svg_prepass::tree_root(node);
    while let Some(host) = root.shadow_host() {
        root = crate::svg_prepass::tree_root(&host);
    }
    root
}

fn key(document: &Rc<Node>) -> usize {
    Rc::as_ptr(document) as usize
}

#[derive(Default)]
pub(crate) struct SvgSprites {
    /// The documents keyed here (by root pointer), held weakly: one that is
    /// gone is dropped with everything it held (`prune`), so a pointer reused
    /// by a later document finds nothing.
    documents: HashMap<usize, Weak<Node>>,
    /// (document, path as the markup has it) → the sprite's URL, or `None`
    /// when it is not one this engine fetches (cross-origin, `data:`).
    refs: HashMap<(usize, String), Option<Url>>,
    /// (document, sprite URL) → its state.
    files: HashMap<(usize, Url), Sprite>,
}

/// An external `<use>` reference: its path and fragment as the inline svg's
/// markup has them (the serializer writes `"` as `&quot;`, and rustkit-svg
/// reads the markup undecoded).
pub(crate) fn external_href(node: &Node) -> Option<(String, String)> {
    if !node.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("use")) {
        return None;
    }
    let href = node.get_attribute("href").or_else(|| node.get_attribute("xlink:href"))?;
    let (path, fragment) = href.trim().split_once('#')?;
    if path.is_empty() || fragment.is_empty() {
        return None;
    }
    Some((path.replace('"', "&quot;"), fragment.replace('"', "&quot;")))
}

/// The sprite `path` names for a document at `document_url`, when one is
/// fetched: http(s), resolved against the document's URL, and of its origin.
/// Chrome requests external `<use>` resources in `same-origin` mode and
/// sends nothing for a cross-origin one, CORS headers or not.
pub(crate) fn sprite_url(document_url: Option<&Url>, path: &str) -> Option<Url> {
    let path = path.replace("&quot;", "\"");
    let document_url = document_url?;
    let mut url = document_url.join(&path).ok()?;
    url.set_fragment(None);
    let fetched = matches!(url.scheme(), "http" | "https") && url.origin() == document_url.origin();
    fetched.then_some(url)
}

impl SvgSprites {
    /// Record what `path` in `document` resolves to. Returns the URL when it
    /// is to be fetched now: first named in this document.
    pub(crate) fn note_ref(&mut self, document: &Rc<Node>, path: &str, url: Option<Url>) -> Option<Url> {
        self.documents.entry(key(document)).or_insert_with(|| Rc::downgrade(document));
        let document = key(document);
        self.refs.entry((document, path.to_string())).or_insert_with(|| url.clone());
        let url = url?;
        if self.files.contains_key(&(document, url.clone())) {
            return None;
        }
        self.files.insert((document, url.clone()), Sprite::Pending);
        Some(url)
    }

    /// Whether `path` in `document` has been resolved already.
    pub(crate) fn knows(&self, document: &Rc<Node>, path: &str) -> bool {
        self.refs.contains_key(&(key(document), path.to_string()))
    }

    /// A fetch came back: every document waiting on `url` takes it.
    /// Returns whether one was waiting.
    pub(crate) fn arrived(&mut self, url: &Url, markup: Option<Rc<str>>) -> bool {
        let mut any = false;
        for ((_, at), sprite) in self.files.iter_mut() {
            if at == url && matches!(sprite, Sprite::Pending) {
                *sprite = match &markup {
                    Some(m) => Sprite::Loaded(m.clone()),
                    None => Sprite::Failed,
                };
                any = true;
            }
        }
        any
    }

    /// The loaded markup of the sprite `path` names in `document`.
    pub(crate) fn markup(&self, document: &Rc<Node>, path: &str) -> Option<Rc<str>> {
        let document = key(document);
        let url = self.refs.get(&(document, path.to_string()))?.as_ref()?;
        match self.files.get(&(document, url.clone()))? {
            Sprite::Loaded(markup) => Some(markup.clone()),
            _ => None,
        }
    }

    /// Drop what the documents that are gone held.
    pub(crate) fn prune(&mut self) {
        let before = self.documents.len();
        self.documents.retain(|_, doc| doc.strong_count() > 0);
        if self.documents.len() != before {
            let documents = &self.documents;
            self.refs.retain(|(doc, _), _| documents.contains_key(doc));
            self.files.retain(|(doc, _), _| documents.contains_key(doc));
        }
    }
}

/// The trailing markup that brings in, for the svg made of `nodes`, every
/// element its external uses name from sprites already in: one `<defs>` per
/// sprite. Empty when it has none.
pub(crate) fn sprite_markup(nodes: &[Rc<Node>], sprites: &SvgSprites) -> String {
    let mut wanted: Vec<(Rc<Node>, String, Vec<String>)> = Vec::new();
    for node in nodes {
        let Some((path, fragment)) = external_href(node) else {
            continue;
        };
        let document = document_of(node);
        match wanted.iter_mut().find(|(d, p, _)| Rc::ptr_eq(d, &document) && *p == path) {
            Some((_, _, fragments)) => {
                if !fragments.contains(&fragment) {
                    fragments.push(fragment);
                }
            }
            None => wanted.push((document, path, vec![fragment])),
        }
    }
    let mut out = String::new();
    for (document, path, fragments) in wanted {
        let Some(markup) = sprites.markup(&document, &path) else {
            continue;
        };
        let fragments: Vec<&str> = fragments.iter().map(String::as_str).collect();
        out.push_str("<defs>");
        out.push_str(&rustkit_svg::sprite_defs(&markup, &path, &fragments));
        out.push_str("</defs>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{sprite_url, SvgSprites};
    use url::Url;

    #[test]
    fn only_a_same_origin_http_sprite_is_fetched() {
        let page = Url::parse("https://a.example/app/page").unwrap();
        let at = |p: &str| sprite_url(Some(&page), p).map(|u| u.to_string());
        assert_eq!(at("icons.svg").as_deref(), Some("https://a.example/app/icons.svg"));
        assert_eq!(at("/s.svg?v=2").as_deref(), Some("https://a.example/s.svg?v=2"));
        assert_eq!(at("https://b.example/s.svg"), None, "cross-origin: Chrome sends nothing");
        assert_eq!(at("http://a.example/s.svg"), None, "another scheme is another origin");
        assert_eq!(at("data:image/svg+xml,%3Csvg%3E"), None);
        assert_eq!(sprite_url(None, "s.svg"), None);
    }

    #[test]
    fn a_sprite_is_requested_once_per_document() {
        let one = rustkit_dom::Document::parse_html("<p>1</p>").unwrap().root().clone();
        let two = rustkit_dom::Document::parse_html("<p>2</p>").unwrap().root().clone();
        let mut sprites = SvgSprites::default();
        let url = Url::parse("https://a.example/s.svg").unwrap();
        assert_eq!(sprites.note_ref(&one, "s.svg", Some(url.clone())), Some(url.clone()));
        assert_eq!(sprites.note_ref(&one, "/s.svg", Some(url.clone())), None, "same file, other spelling");
        assert_eq!(sprites.note_ref(&two, "s.svg", Some(url.clone())), Some(url.clone()), "another document");
        assert!(sprites.markup(&one, "s.svg").is_none(), "pending");
        assert!(sprites.arrived(&url, Some("<svg/>".into())));
        assert_eq!(sprites.markup(&one, "/s.svg").as_deref(), Some("<svg/>"));
        assert_eq!(sprites.markup(&two, "s.svg").as_deref(), Some("<svg/>"));
        assert!(!sprites.arrived(&url, None), "nothing waits any more");
        drop(two);
        sprites.prune();
        assert_eq!(sprites.files.len(), 1, "the dropped document's sprite goes with it");
    }
}
