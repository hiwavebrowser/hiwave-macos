//! Boxes a clipping box does not contain (a drop-down in a bar with `overflow: hidden`): their place in the
//! paint order is in the stacking context above, not in the clipping box.

use super::*;

impl LayoutBox {
    /// Whether this box, when it is no stacking context, clips only what it contains: an overflow clip, not
    /// a `clip` rectangle or a `clip-path`, which cut everything under them.
    pub(crate) fn releases(&self) -> bool {
        self.clips_for_stacking() && self.style.clip.is_none() && self.style.clip_path.is_empty()
    }

    /// Takes out of this clipping box's order the boxes it does not contain, for the context above
    /// (`lift_released`). One stays when a positioned box this box does contain paints over it, which it can
    /// only do inside the clip.
    pub(super) fn release(&self, order: &mut StackOrder) {
        if !order.neg.iter().chain(&order.pos).any(OrderEntry::outside) {
            return;
        }
        // In paint order, so the last contained box is over all before it.
        let last_contained = order.pos.iter().rposition(|e| e.positioned_like && !e.outside());
        let stays: Vec<bool> = {
            let boxes = order.boxes(self);
            let clip = self.dimensions.padding_box();
            let covered = |e: &OrderEntry| meets(&boxes[e.node as usize].dimensions.border_box(), &clip);
            order.pos.iter().enumerate().map(|(i, e)| !e.outside() || last_contained.is_some_and(|last| i < last) && covered(e)).collect()
        };
        let mut released: Vec<OrderEntry> = order.neg.iter().copied().filter(OrderEntry::outside).collect();
        order.neg.retain(|e| !e.outside());
        let mut stays = stays.into_iter();
        order.pos.retain(|e| {
            let stay = stays.next().unwrap_or(true);
            if !stay {
                released.push(*e);
            }
            stay
        });
        released.sort_by_key(|e| e.key);
        order.released = released;
    }

    /// Adds what this clipping box, the last of `path`, released to the order of the context above. As
    /// `lift_into` otherwise; `held` is what the boxes down to and with this one hold.
    pub(super) fn lift_released(&self, i: u32, sub: &mut u32, path: &mut [(u32, u32)], held: HeldBy, order: &mut StackOrder) {
        // One run of text holds no box to release.
        if matches!(self.children.as_slice(), [] | [LayoutBox { box_type: BoxType::Text(_), .. }]) {
            return;
        }
        let own = self.paint_stack_order(order.generation, true, true);
        if own.released.is_empty() {
            return;
        }
        name_path(path, order);
        let top = path[path.len() - 1].0;
        // The nodes of the released boxes and of those between, in the same order.
        let mut wanted = vec![false; own.nodes.len()];
        for e in &own.released {
            let mut n = e.node;
            while n != NO_NODE && !std::mem::replace(&mut wanted[n as usize], true) {
                n = own.nodes[n as usize].0;
            }
        }
        // How many wanted nodes come before each.
        let before: Vec<u32> = std::iter::once(0)
            .chain(wanted.iter().scan(0, |n, &w| {
                *n += w as u32;
                Some(*n)
            }))
            .collect();
        let first = order.nodes.len() as u32;
        let place = |n: u32| first + before[n as usize];
        for (n, &(parent, index)) in own.nodes.iter().enumerate().filter(|(n, _)| wanted[*n]) {
            order.node(if parent == NO_NODE { top } else { place(parent) }, index);
            let last = order.ends.len() - 1;
            order.ends[last] = first + before[own.ends[n] as usize];
        }
        for e in &own.released {
            *sub += 1;
            let any = held.any || e.any;
            let entry = OrderEntry {
                node: place(e.node),
                key: (i, *sub),
                lifted: true,
                any,
                held_on_path: any && (e.fixed || held.absolute),
                escapes: !e.fixed && !held.absolute,
                via_len: path.len() as u32 + e.via_len,
                ..*e
            };
            if e.z < 0 {
                order.neg.push(entry);
            } else {
                order.pos.push(entry);
            }
        }
    }
}

/// Gives the boxes of `path` their nodes, the first time one under them is taken.
pub(super) fn name_path(path: &mut [(u32, u32)], order: &mut StackOrder) {
    for k in 1..path.len() {
        if path[k].0 == NO_NODE {
            path[k].0 = order.node(path[k - 1].0, path[k].1);
        }
    }
}

fn meets(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}
