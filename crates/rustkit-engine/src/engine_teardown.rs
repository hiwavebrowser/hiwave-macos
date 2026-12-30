use std::rc::Rc;

use crate::{forget_load_stop, media, Engine, EngineViewId};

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

    /// Release engine-level per-document caches when `id` navigates away or empties.
    pub(crate) fn cleanup_for_navigation(&mut self, id: EngineViewId) {
        self.destroy_frame_subtree(id);
        self.page_commits.remove(&id);
        if let Some(view) = self.views.get(&id) {
            let mut svgs = self.lctx.svg_cache.borrow_mut();
            view.lay
                .svg_transient_keys
                .take()
                .iter()
                .for_each(|key| drop(svgs.remove(key)));
            if svgs.len() > 256 {
                svgs.clear();
                svgs.shrink_to_fit();
                if let Ok(mut map) = self.lctx.canvas_svgs.lock() {
                    map.clear();
                }
            }
        }
        *self.lctx.svg_paint_styles.borrow_mut() = Rc::default();
        *self.lctx.svg_prepass.borrow_mut() = crate::svg_prepass::SvgPrepass::default();
        crate::rule_index::LAST_RULE_INDEX.with(|c| c.borrow_mut().clear());
    }
}
