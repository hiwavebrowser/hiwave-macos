//! The clips around the boxes a stacking context takes in from under clipping boxes
//! (`LayoutBox::stack_entries`). Neighbours under the same clips share them.

use super::*;
use crate::hit_test::{StackEntry, StackOrder, NO_CLIP};

type Clip = (Rect, BorderRadius, (f32, f32));

/// The paint order with its boxes, for the clips its entries name.
pub(super) type Lifted<'a> = Option<(std::sync::Arc<StackOrder>, Vec<&'a LayoutBox>)>;

/// The clips open around the entry being painted.
#[derive(Default)]
pub(super) struct OpenClips {
    /// Each with its link in the order.
    chain: Vec<(u32, Option<Clip>)>,
    /// `escapable_clips` outside them.
    outer: Vec<Clip>,
    /// Those are closed: the entry escapes them.
    escaped: bool,
}

impl DisplayList {
    /// Opens the clips `entry` is painted under, from those open now.
    pub(super) fn turn_to(&mut self, open: &mut OpenClips, lifted: &Lifted<'_>, entry: &StackEntry<'_>) {
        let Some((order, boxes)) = lifted.as_ref().filter(|_| entry.clip != NO_CLIP) else {
            self.close_clips(open);
            self.next_keeps_clips = entry.held_on_path;
            self.next_escapes = entry.escapes;
            return;
        };
        if open.escaped != entry.escapes {
            self.close_clips(open);
        }
        if open.chain.is_empty() {
            open.outer = std::mem::take(&mut self.escapable_clips);
            open.escaped = entry.escapes;
            if entry.escapes {
                self.close_all(open.outer.iter());
            }
        }
        let chain = order.clip_chain(entry.clip, boxes);
        let shared = chain.iter().zip(&open.chain).take_while(|(a, b)| a.0 == b.0).count();
        self.close_all(open.chain[shared..].iter().filter_map(|(_, clip)| clip.as_ref()));
        open.chain.truncate(shared);
        for &(link, b) in &chain[shared..] {
            let clip = self.overflow_clip(b).map(|(rect, radius)| (rect, radius, b.element_scroll.get()));
            if let Some(clip) = clip {
                self.open_all(&[clip]);
            }
            open.chain.push((link, clip));
        }
        // What an absolute box inside the entry escapes when the entry does not hold it.
        self.escapable_clips = if entry.held_on_path || entry.escapes { Vec::new() } else { open.outer.clone() };
        let own = chain.iter().position(|(link, _)| *link == entry.own_clip).map_or(0, |at| at + 1);
        self.escapable_clips.extend(open.chain[own..].iter().filter_map(|(_, clip)| *clip));
    }

    /// Closes what `turn_to` left open.
    pub(super) fn close_clips(&mut self, open: &mut OpenClips) {
        if open.chain.is_empty() {
            return;
        }
        self.close_all(open.chain.iter().filter_map(|(_, clip)| clip.as_ref()));
        open.chain.clear();
        let outer = std::mem::take(&mut open.outer);
        if std::mem::take(&mut open.escaped) {
            self.open_all(&outer);
        }
        self.escapable_clips = outer;
    }

    /// The outlines so far are painted before a positioned box, outside the clips of the one before.
    pub(super) fn close_clips_for_outlines(&mut self, open: &mut OpenClips, own: bool) {
        if own || !self.pending_outlines.is_empty() {
            self.close_clips(open);
        }
    }

    fn open_all(&mut self, clips: &[Clip]) {
        for &(rect, radius, scroll) in clips {
            self.push_clip(rect, radius);
            self.open_scroll_of(scroll);
        }
    }

    fn close_all<'c>(&mut self, clips: impl DoubleEndedIterator<Item = &'c Clip>) {
        for &(_, _, scroll) in clips.rev() {
            self.close_element_scroll(scroll);
            self.commands.push(DisplayCommand::PopClip);
        }
    }
}
