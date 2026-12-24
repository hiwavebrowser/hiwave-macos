//! The clipping boxes between a stacking context and the boxes it orders. An overflow clip is no stacking
//! context, so the positioned boxes under one are ordered with the rest of the context above; the painter
//! and the hit test put the clip and the scroll around those it contains.

use super::*;

/// No clipping box (`StackEntry::clip`).
pub(crate) const NO_CLIP: u32 = u32::MAX;

/// What the boxes from a stacking context down to a box in `lift_into`'s walk hold.
#[derive(Debug, Clone, Copy)]
pub(super) struct HeldBy {
    /// A box below the context holds absolute boxes.
    pub(super) any: bool,
    /// The context is on the containing block chain of an in-flow child here.
    flow: bool,
    /// The same for an absolute child.
    absolute: bool,
    /// The innermost clipping box below the context that contains an in-flow child here.
    clip: u32,
    /// The same for an absolute child.
    absolute_clip: u32,
}

impl HeldBy {
    /// What `context` holds itself.
    pub(super) fn by(context: &LayoutBox) -> Self {
        HeldBy { any: false, flow: true, absolute: context.holds_absolute_boxes(), clip: NO_CLIP, absolute_clip: NO_CLIP }
    }

    pub(super) fn holds(self, child: &LayoutBox) -> bool {
        if child.position == Position::Absolute { self.absolute } else { self.flow }
    }

    /// `StackEntry::clip` of `child`.
    pub(super) fn clip_of(self, child: &LayoutBox) -> u32 {
        match child.position {
            Position::Fixed => NO_CLIP,
            Position::Absolute => self.absolute_clip,
            _ => self.clip,
        }
    }

    /// `StackEntry::own_clip` of `child`.
    pub(super) fn own_clip_of(self, child: &LayoutBox) -> u32 {
        if child.holds_absolute_boxes() { self.clip_of(child) } else { self.absolute_clip }
    }

    /// The same for what is inside `child`, the last box of `path`.
    pub(super) fn under(self, child: &LayoutBox, path: &[(u32, u32)], order: &mut StackOrder) -> Self {
        let (flow, mut clip) = (self.holds(child), self.clip_of(child));
        if child.clips_what_it_holds() {
            order.clips.push((clip, path[path.len() - 1].0));
            clip = (order.clips.len() - 1) as u32;
        }
        if child.holds_absolute_boxes() {
            HeldBy { any: true, flow, absolute: flow, clip, absolute_clip: clip }
        } else {
            HeldBy { flow, clip, ..self }
        }
    }
}

impl LayoutBox {
    /// Whether the context above orders the positioned boxes under this box, when it is no context itself:
    /// not under a `clip` rectangle or a `clip-path`, which cut everything under them. Such a box orders
    /// what it holds itself.
    pub(crate) fn is_lifted_from(&self) -> bool {
        self.style.clip.is_none() && self.style.clip_path.is_empty()
    }

    /// A clip with more under it than one run of text.
    fn clips_what_it_holds(&self) -> bool {
        self.clips_for_stacking()
            && !matches!(self.children.as_slice(), [] | [LayoutBox { box_type: BoxType::Text(_), .. }])
    }
}

impl StackOrder {
    /// Gives the boxes of `path` their nodes, the first time one under them is taken.
    pub(super) fn name_path(&mut self, path: &mut [(u32, u32)]) {
        for k in 1..path.len() {
            if path[k].0 == NO_NODE {
                path[k].0 = self.node(path[k - 1].0, path[k].1);
            }
        }
    }

    /// A clipping box, the last of `path`, needs its node before anything under it is taken.
    pub(super) fn name_clipper(&mut self, child: &LayoutBox, path: &mut [(u32, u32)]) {
        if child.clips_what_it_holds() {
            self.name_path(path);
        }
    }

    /// The clipping boxes from `clip` in, the outermost first: each one's link and node.
    fn clips_in(&self, clip: u32) -> Vec<(u32, u32)> {
        let (mut chain, mut at) = (Vec::new(), clip);
        while let Some(&(out, node)) = self.clips.get(at as usize) {
            chain.push((at, node));
            at = out;
        }
        chain.reverse();
        chain
    }

    /// `clips_in`, with the boxes (`boxes`), for the painter.
    pub(crate) fn clip_chain<'a>(&self, clip: u32, boxes: &[&'a LayoutBox]) -> Vec<(u32, &'a LayoutBox)> {
        self.clips_in(clip).into_iter().map(|(link, node)| (link, boxes[node as usize])).collect()
    }

    /// Takes the point of the hit test, the scroll its absolute boxes escape and the clips on it
    /// (`hit_test_internal`) from the context's space into that of `entry`, through the clipping boxes
    /// that contain it.
    pub(super) fn enter_clips(
        &self,
        entry: &StackEntry<'_>,
        boxes: &[Option<&LayoutBox>],
        at: &mut (f32, f32),
        escaped: &mut (f32, f32),
        clipped: &mut (bool, bool, bool),
    ) {
        let mut own = entry.own_clip != NO_CLIP;
        for (link, node) in self.clips_in(entry.clip) {
            let Some(b) = boxes[node as usize] else { continue };
            clipped.0 |= !b.dimensions.padding_box().contains(at.0, at.1);
            let scroll = b.element_scroll.get();
            *at = (at.0 + scroll.0, at.1 + scroll.1);
            if own {
                clipped.1 = clipped.0;
                own = link != entry.own_clip;
            } else {
                *escaped = (escaped.0 + scroll.0, escaped.1 + scroll.1);
            }
        }
    }
}
