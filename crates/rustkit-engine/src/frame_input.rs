//! The user's input in frames: a pointer event over an iframe goes to the document it shows, in that
//! document's own coordinates, and the keys go to the document with the focus. Each entry point of
//! `engine_input.rs` asks here first, so a frame inside a frame is one more step of the same.
//!
//! What the page hears of it is Chrome 148's (tools/parity_oracle/frame_input_cases.json): the page the
//! iframe is in hears the pointer cross the iframe's edge and nothing of what happens inside.

use super::*;

/// Where a step of Tab starts in a document.
#[derive(Clone, Copy)]
pub(crate) enum TabFrom {
    /// The focused element.
    Current,
    /// An iframe the focus is leaving.
    Frame(usize),
    /// Outside: the first stop, or the last one going backward.
    Edge,
}

impl Engine {
    /// The view of view `id`'s frame `node`, while the document that has the iframe is still shown.
    pub(crate) fn frame_view(&self, id: EngineViewId, node: usize) -> Option<EngineViewId> {
        let view = self.views.get(&id).filter(|v| v.frames_nav == v.nav_id)?;
        view.frames.get(&node).map(|f| f.view)
    }

    /// The view and iframe that show view `id`, when it is a frame's.
    pub(crate) fn frame_parent(&self, id: EngineViewId) -> Option<(EngineViewId, usize)> {
        self.views.iter().find_map(|(pid, v)| v.frames.iter().find(|(_, f)| f.view == id).map(|(node, _)| (*pid, *node)))
    }

    /// View `id` and every frame below it.
    pub(crate) fn frame_tree(&self, id: EngineViewId) -> Vec<EngineViewId> {
        let mut tree = vec![id];
        let mut at = 0;
        while at < tree.len() {
            if let Some(view) = self.views.get(&tree[at]) {
                tree.extend(view.frames.values().map(|f| f.view));
            }
            at += 1;
        }
        tree
    }

    /// The frame whose document is at a VIEWPORT point of view `id`: its iframe, its view and the point
    /// in it. `None` over the iframe's border or padding, which are the page's.
    pub(crate) fn frame_at(&self, id: EngineViewId, x: f32, y: f32) -> Option<(usize, EngineViewId, f32, f32)> {
        let view = self.views.get(&id).filter(|v| !v.frames.is_empty())?;
        let hit = Self::hit_at(view, x, y)?;
        let node = hit.node_id?;
        let frame = self.frame_view(id, node)?;
        let fx = hit.local_x - (hit.content_box.x - hit.border_box.x);
        let fy = hit.local_y - (hit.content_box.y - hit.border_box.y);
        let inside = fx >= 0.0 && fy >= 0.0 && fx < hit.content_box.width && fy < hit.content_box.height;
        inside.then_some((node, frame, fx, fy))
    }

    /// The document that has the focus in the tree of view `id`: where its keys go.
    pub fn focused_view(&self, id: EngineViewId) -> EngineViewId {
        let mut at = id;
        while let Some(frame) = self
            .views
            .get(&at)
            .filter(|v| !v.frames.is_empty())
            .and_then(|v| v.live_bindings())
            .and_then(|b| b.focused_frame())
            .and_then(|node| self.frame_view(at, node))
        {
            at = frame;
        }
        at
    }

    /// The frame that has view `id`'s keys, if one has.
    pub(crate) fn key_frame(&self, id: EngineViewId) -> Option<EngineViewId> {
        Some(self.focused_view(id)).filter(|to| *to != id)
    }

    /// A press at a VIEWPORT point of view `id`: the frame that takes it, which then has the pointer
    /// until the release. An open drop-down of another document closes.
    pub(crate) fn press_frame(&mut self, id: EngineViewId, x: f32, y: f32) -> Option<(EngineViewId, f32, f32)> {
        if self.select_popup_open(id) {
            return None;
        }
        let to = self.frame_at(id, x, y);
        let view = self.views.get_mut(&id)?;
        view.pointer_capture = to.map(|(node, _, fx, fy)| (node, x - fx, y - fy));
        let others: Vec<_> = view.frames.values().map(|f| f.view).filter(|f| Some(*f) != to.map(|t| t.1)).collect();
        let others: Vec<_> = others.into_iter().flat_map(|f| self.frame_tree(f)).collect();
        for other in others {
            self.close_select_popup(other);
        }
        let (_, frame, fx, fy) = to?;
        if let Some(view) = self.views.get_mut(&frame) {
            view.pointer_captured = true;
        }
        Some((frame, fx, fy))
    }

    /// The release of a press: the frame that has the pointer, wherever it is now; with no press, the
    /// frame under the point.
    pub(crate) fn release_frame(&mut self, id: EngineViewId, x: f32, y: f32) -> Option<(usize, EngineViewId, f32, f32)> {
        let view = self.views.get_mut(&id)?;
        let captured = view.pointer_capture.take();
        let own = view.primary_button_down;
        if let Some((node, dx, dy)) = captured {
            if let Some(frame) = self.frame_view(id, node) {
                return Some((node, frame, x - dx, y - dy));
            }
        }
        if own || self.select_popup_open(id) {
            return None;
        }
        self.frame_at(id, x, y)
    }

    /// A pointer move of view `id` that a frame takes: true when the page has nothing left to do.
    pub(crate) fn frame_pointer_moved(&mut self, id: EngineViewId, x: f32, y: f32) -> bool {
        let Some(view) = self.views.get(&id) else { return false };
        if view.frames.is_empty() || view.primary_button_down || view.drag.dragging() || self.select_popup_open(id) {
            return false;
        }
        let captured = view.pointer_capture.and_then(|(node, dx, dy)| Some((node, self.frame_view(id, node)?, x - dx, y - dy)));
        let was = view.pointer_frame;
        let to = captured.or_else(|| self.frame_at(id, x, y));
        if was.is_some_and(|(node, ..)| Some(node) != to.map(|t| t.0)) {
            self.leave_pointer_frame(id, Some((x, y)));
        }
        let Some((node, frame, fx, fy)) = to else { return false };
        if let Some(view) = self.views.get_mut(&id) {
            view.pointer_frame = Some((node, x - fx + view.scroll_offset.0, y - fy + view.scroll_offset.1));
        }
        // The page hears the pointer reach the iframe, and no move in it; nothing while a press has it.
        if captured.is_none() {
            self.pointer_moved(id, x, y, true, true);
        }
        self.mouse_move_at_point(frame, fx, fy);
        self.after_frame_input(id);
        true
    }

    /// The pointer left the frame of view `id` it was in, to `at` (a point of this view; `None`: where
    /// it was last seen).
    pub(crate) fn leave_pointer_frame(&mut self, id: EngineViewId, at: Option<(f32, f32)>) {
        let Some(view) = self.views.get_mut(&id) else { return };
        let Some((node, dx, dy)) = view.pointer_frame.take() else { return };
        // The frame has moved with the page since (a wheel scrolled it).
        let (dx, dy) = (dx - view.scroll_offset.0, dy - view.scroll_offset.1);
        let Some(frame) = self.frame_view(id, node) else { return };
        let at = at.map(|(x, y)| (x - dx, y - dy));
        self.leave_pointer_frame(frame, at);
        if let Some((x, y)) = at.or_else(|| self.views.get(&frame).and_then(|v| v.pointer_at)) {
            self.pointer_moved(frame, x, y, false, false);
        }
        if let Some(view) = self.views.get_mut(&frame) {
            view.pointer_at = None;
        }
        self.after_frame_input(id);
    }

    /// A wheel of view `id` for the frame under it: whether one took it (scrolled, or a listener in it
    /// cancelled it), and else whether its document heard the wheel (the page then scrolls and hears
    /// nothing).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame_wheel(
        &mut self,
        id: EngineViewId,
        (x, y): (f32, f32),
        (delta_x, delta_y): (f32, f32),
        gesture: bool,
        began: bool,
    ) -> Result<Option<bool>, EngineError> {
        let Some(view) = self.views.get(&id).filter(|v| !v.frames.is_empty()) else { return Ok(None) };
        // A swipe that is scrolling the page goes on scrolling it over a frame.
        let holds = !began
            && gesture
            && view.wheel_gesture.is_some_and(|g| {
                g.gesture && g.last.elapsed() < WHEEL_GESTURE_HOLD && Self::wheel_moves(view, g.target, delta_x, delta_y)
            });
        if holds || self.select_popup_open(id) {
            return Ok(None);
        }
        let Some((_, frame, fx, fy)) = self.frame_at(id, x, y) else { return Ok(None) };
        if let Some(view) = self.views.get_mut(&frame) {
            view.wheel_cancelled = false;
        }
        let scrolled = self.wheel_with_commit(frame, fx, fy, delta_x, delta_y, gesture, began, None, |_| {})?;
        let cancelled = self.views.get_mut(&frame).is_some_and(|v| std::mem::take(&mut v.wheel_cancelled));
        if cancelled {
            if let Some(view) = self.views.get_mut(&id) {
                view.wheel_cancelled = true;
            }
        }
        self.after_frame_input(id);
        Ok(Some(scrolled || cancelled))
    }

    /// Scroll for a key or the window's own request: the document with the focus, or the nearest one
    /// above it that can move.
    pub fn scroll_focused(
        &mut self,
        id: EngineViewId,
        delta_x: f32,
        delta_y: f32,
        publish: impl FnOnce(&mut Self),
    ) -> Result<bool, EngineError> {
        let mut at = self.focused_view(id);
        while at != id {
            let moved = self.scroll_view(at, delta_x, delta_y)?;
            let Some((parent, _)) = self.frame_parent(at) else { break };
            if moved {
                while let Some((parent, _)) = self.frame_parent(at) {
                    self.after_frame_input(parent);
                    at = parent;
                }
                return Ok(true);
            }
            at = parent;
        }
        self.scroll_view_with_commit(id, delta_x, delta_y, None, publish)
    }

    /// The frame `node` of view `id` goes to `url`: a link or a form in it was used. The next live turn
    /// loads it.
    pub(crate) fn navigate_frame(&mut self, id: EngineViewId, node: usize, url: &str) {
        // Sent as a GET it would lose its body: a form's POST waits for FRAME-NAV.
        let post = self.frame_view(id, node).and_then(|f| self.views.get(&f)).is_some_and(|v| v.armed_post.borrow_mut().take().is_some());
        if post {
            info!(?id, url = %console_log::brief_place(url), "Form POST in a frame not sent: not supported yet");
            return;
        }
        if let Some(bindings) = self.views.get(&id).and_then(|v| v.live_bindings()) {
            bindings.request_frame(node, url);
        }
        script_net::poke_live_turn();
    }

    /// A key went to `to`, a frame below view `id`: lay out and paint every document above it.
    pub(crate) fn after_frame_key(&mut self, id: EngineViewId, to: EngineViewId) {
        let mut at = to;
        while at != id {
            let Some((parent, _)) = self.frame_parent(at) else { break };
            self.after_frame_input(parent);
            at = parent;
        }
    }

    /// Input went to a frame of view `id`: lay out what its listeners wrote here and in the other frames
    /// (the focus may have left one), and paint this view again when a frame's paint changed.
    pub(crate) fn after_frame_input(&mut self, id: EngineViewId) {
        for at in self.frame_tree(id) {
            if let Err(e) = self.flush_script_dom_writes(at, Some(RelayoutCause::Input)) {
                debug!(?at, error = %e, "relayout after input in a frame failed");
            }
            self.settle_pointer_restyle(at);
        }
        let behind = self.views.get(&id).is_some_and(|v| {
            v.frames.values().any(|f| self.views.get(&f.view).is_some_and(|shown| f.painted != Some((shown.frame_generation, shown.scroll_offset))))
        });
        if behind && !matches!(self.repaint_over_layout(id), Ok(true)) {
            if let Err(e) = self.relayout_for(id, RelayoutCause::Input) {
                debug!(?id, error = %e, "the paint after input in a frame failed");
            }
        }
    }

    /// The top left of view `id`'s frame `node` in this view, as it is scrolled (transforms aside).
    pub(crate) fn frame_origin(&self, id: EngineViewId, node: usize) -> Option<(f32, f32)> {
        let view = self.views.get(&id)?;
        let content = box_of_node(view.layout.as_deref()?, node)?.dimensions.content;
        Some((content.x - view.scroll_offset.0, content.y - view.scroll_offset.1))
    }
}
