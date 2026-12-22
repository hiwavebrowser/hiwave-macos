use crate::{layout_ctx, Engine};
use url::Url;

impl Engine {
    /// Only an explicit source write can retry an attempted URL. Consume
    /// those writes once, including retries the shared cache can satisfy.
    pub(super) fn take_image_retries(
        &self,
        lay: &layout_ctx::ViewLayout,
        elements: &[(usize, String, Url)],
    ) -> std::collections::HashSet<Url> {
        let mut retry_urls = std::collections::HashSet::new();
        let mut failed = lay.failed_images.borrow_mut();
        if failed.retries.is_empty() {
            return retry_urls;
        }
        for (node, _, url) in elements {
            if !failed.retries.contains(node) {
                continue;
            }
            // An explicit retry supersedes this view's URL failure
            // even if another view filled the shared cache, leaving
            // no pending fetch below. Keep each sibling's own result.
            if failed.urls.remove(url.as_str()) {
                retry_urls.insert(url.clone());
                failed.due = true;
            }
            if lay.shown_images.borrow().get(node)
                .is_some_and(|image| image.shown.is_none() && image.wanted == url.as_str())
                && (self.lctx.image_manager.is_cached(url) || self.lctx.svg_cache.borrow().contains_key(url.as_str()))
            {
                failed.reveal_cached = true;
            }
        }
        failed.retries.clear();
        retry_urls
    }
}
