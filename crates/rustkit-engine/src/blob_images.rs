//! `blob:` URLs as pictures and stylesheets: what the document's own blob store has behind them, asked as each load starts.

use super::*;
use std::collections::{HashMap, HashSet};

/// The `blob:` pictures of a document. The image caches are the engine's and go by URL; what is behind a `blob:` URL is the
/// document's store's to say, and is asked as each load starts (Chrome 148: `tools/parity_oracle/blob_image_cases.json`).
#[derive(Default)]
pub(crate) struct BlobImages {
    /// What each `<img>` or poster (raw NodeId) asked for and whether the store had it. Script writing a `src` drops the
    /// element, so it asks again; until then it keeps the answer, also when the URL is revoked.
    pub(crate) asked: HashMap<usize, (String, bool)>,
    /// Every URL the store had for one of those.
    pub(crate) had: HashSet<String>,
    /// Every URL the store had when a background or mask was painted with it.
    pub(crate) backgrounds: HashSet<String>,
}

impl BlobImages {
    /// Whether the element `node` may show what the caches have for `url`: `None` when it has not asked yet.
    pub(crate) fn answer(&self, node: usize, url: &str) -> Option<bool> {
        if !is_blob_url(url) {
            return Some(true);
        }
        self.asked.get(&node).filter(|(asked, _)| asked == url).map(|(_, had)| *had)
    }

    /// Keeps the elements that may show what the caches have. Returns those the store had nothing for; one that has not asked
    /// yet is in neither.
    pub(crate) fn keep_answered(&self, elements: &mut Vec<(usize, String, Url)>) -> Vec<usize> {
        let mut nothing = Vec::new();
        elements.retain(|(node, _, url)| {
            let answer = self.answer(*node, url.as_str());
            if answer == Some(false) {
                nothing.push(*node);
            }
            answer == Some(true)
        });
        nothing
    }
}

/// Whether `url`, absolute and as `Url` writes it, is a `blob:` one.
pub(crate) fn is_blob_url(url: &str) -> bool {
    url.starts_with("blob:")
}

/// The URL of an image box that has no picture to show: in no cache, and nothing paints it.
pub(crate) const NO_PICTURE: &str = "blob:";

impl Engine {
    /// What is behind `url` when it is a `blob:` URL this view's document may read: read from the page's blob store now, for
    /// the one request it goes with.
    pub(crate) fn blob_of(&self, id: EngineViewId, url: &Url) -> Option<(bytes::Bytes, String)> {
        if url.scheme() != "blob" {
            return None;
        }
        let (bytes, kind) = self.views.get(&id)?.doc.bindings.as_ref()?.blob_url_record(url.as_str())?;
        Some((bytes.into(), kind))
    }

    /// Asks the store of `id`'s document about each `blob:` URL of `elements` (raw NodeId, source, URL) that has no answer
    /// yet, and leaves out the elements it had nothing for: they name no picture. Returns those, and how many elements the
    /// answer changes the paint of now.
    pub(crate) fn ask_for_blobs(&self, id: EngineViewId, elements: &mut Vec<(usize, String, Url)>) -> (Vec<usize>, usize) {
        let (mut nothing, mut changed) = (Vec::new(), 0);
        let Some(view) = self.views.get(&id).filter(|_| elements.iter().any(|(_, _, url)| url.scheme() == "blob")) else {
            return (nothing, changed);
        };
        let mut blobs = view.lay.blob_images.borrow_mut();
        elements.retain(|(node, _, url)| {
            if let Some(had) = blobs.answer(*node, url.as_str()) {
                if !had {
                    nothing.push(*node);
                }
                return had;
            }
            let had = view.doc.bindings.as_ref().is_some_and(|b| b.has_blob_url(url.as_str()));
            blobs.asked.insert(*node, (url.to_string(), had));
            if had {
                blobs.had.insert(url.to_string());
                changed += usize::from(self.loaded_image_size(url).is_some());
            } else {
                nothing.push(*node);
                changed += usize::from(view.lay.shown_images.borrow().get(node).is_some_and(|image| image.shown.is_some()));
            }
            had
        });
        if changed > 0 {
            // A kept box tree has the sizes from before the answer.
            self.lctx.svg_images.set(self.lctx.svg_images.get() + 1);
        }
        (nothing, changed)
    }

    /// Whether `view`'s document may paint `url`, absolute: a `blob:` one only if its store had it, for an element or, when a
    /// background or a mask first names it, now.
    pub(crate) fn may_paint(&self, id: EngineViewId, url: &str, background: bool) -> bool {
        if !is_blob_url(url) {
            return true;
        }
        let Some(view) = self.views.get(&id) else { return false };
        let mut blobs = view.lay.blob_images.borrow_mut();
        if !background {
            return blobs.had.contains(url);
        }
        let had = blobs.backgrounds.contains(url) || view.doc.bindings.as_ref().is_some_and(|b| b.has_blob_url(url));
        if had {
            blobs.backgrounds.insert(url.to_string());
        }
        had
    }

    /// [`Self::blob_of`] each of `urls` that has one.
    pub(crate) fn blobs_of<'u>(
        &self,
        id: EngineViewId,
        urls: impl IntoIterator<Item = &'u Url>,
    ) -> HashMap<Url, (bytes::Bytes, String)> {
        urls.into_iter().filter_map(|url| Some((url.clone(), self.blob_of(id, url)?))).collect()
    }
}
