use std::rc::Rc;

use rustkit_layout::{BoxType, LayoutBox};

use crate::{forget_load_stop, media, Engine, EngineViewId};

/// Parsed svgs held before any is given up.
const SVGS_KEPT: usize = 256;

impl Engine {
    /// Recursively destroy all nested iframe views rooted under `id` so grandchild and
    /// deeper iframes (and their `DomBindings` / `JsRuntime` heaps) cannot leak when a
    /// parent navigates, empties, or closes.
    pub(crate) fn destroy_frame_subtree(&mut self, id: EngineViewId) {
        let children: Vec<EngineViewId> = self
            .views
            .get_mut(&id)
            .map(|v| v.frames.drain().map(|(_, f)| f.view).collect())
            .unwrap_or_default();
        for fid in children {
            self.destroy_frame_subtree(fid);
            if let Some(mut child) = self.views.remove(&fid) {
                let child_bindings = child.doc.bindings.take();
                child.doc.media = media::MediaElements::default();
                self.lctx.image_manager.forget_view(fid.0);
                self.page_commits.remove(&fid);
                forget_load_stop(fid);
                let mut svgs = self.lctx.svg_cache.borrow_mut();
                child
                    .lay
                    .svg_transient_keys
                    .take()
                    .iter()
                    .for_each(|key| drop(svgs.remove(key)));
                drop(svgs);
                if let (Some(cb), Some(parent)) =
                    (child_bindings, self.views.get(&id).and_then(|v| v.doc.live_bindings()))
                {
                    parent.drop_child(cb);
                }
            }
        }
    }

    /// Forget the parsed svgs no view's layout shows, once more than `svg_trim_at` are held.
    /// The cache is shared: every other view, and the parent of a frame that went, still paints
    /// from it. The limit follows what is in use, so a page of many icons is not walked each time.
    pub(crate) fn trim_svg_cache(&self) {
        let mut svgs = self.lctx.svg_cache.borrow_mut();
        if svgs.len() <= self.lctx.svg_trim_at.get().max(SVGS_KEPT) {
            return;
        }
        let mut used = std::collections::HashSet::new();
        let mut boxes: Vec<&LayoutBox> = self.views.values().filter_map(|v| v.layout.as_deref()).collect();
        while let Some(b) = boxes.pop() {
            if let BoxType::Image { url, .. } = &b.box_type {
                used.insert(url.as_str());
            }
            boxes.extend(&b.children);
        }
        svgs.retain(|key, _| used.contains(key.as_str()));
        svgs.shrink_to_fit();
        self.lctx.svg_trim_at.set(svgs.len() * 2);
        if let Ok(mut map) = self.lctx.canvas_svgs.lock() {
            map.retain(|key, _| svgs.contains_key(key));
        }
        // A layout not shown yet may hold others: the next pass looks at every svg again.
        self.lctx.svg_prepass.borrow_mut().forget_pass();
    }

    /// Release engine-level per-document caches when `id` navigates away or empties.
    pub(crate) fn cleanup_for_navigation(&mut self, id: EngineViewId) {
        self.destroy_frame_subtree(id);
        self.page_commits.remove(&id);
        // A font file that could not be read is tried again (what a fetch failed for is the view's).
        self.lctx.font_loader.forget_failed(&self.font_site(id));
        if let Some(view) = self.views.get(&id) {
            let mut svgs = self.lctx.svg_cache.borrow_mut();
            view.lay
                .svg_transient_keys
                .take()
                .iter()
                .for_each(|key| drop(svgs.remove(key)));
        }
        self.trim_svg_cache();
        *self.lctx.svg_paint_styles.borrow_mut() = Rc::default();
        *self.lctx.svg_prepass.borrow_mut() = crate::svg_prepass::SvgPrepass::default();
        crate::rule_index::LAST_RULE_INDEX.with(|c| c.borrow_mut().clear());
    }
}
