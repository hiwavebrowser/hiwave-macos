//! Flat snapshot/restore payloads (`BoxOutputs`) and single-pass snapshot+fingerprint helpers
//! for [`crate::layout_memo`].

use super::*;
use std::sync::Arc;

const FLAG_PERCENT_HEIGHT_IS_AUTO: u8 = 1 << 0;
const FLAG_AWAITS_CONTAINING_BLOCK: u8 = 1 << 1;
const FLAG_STARTS_WRAPPED_LINE: u8 = 1 << 2;
const FLAG_HAS_EMPTY_FLOATS: u8 = 1 << 3;

/// The fields layout writes on a descendant, positions relative to the memoised box's content
/// origin. Kept flat (no per-box secondary `Box`) while sharing `text_lines` and `used_grid_tracks`
/// via `Arc` and encoding empty `FloatContext`s in `flags` (zero heap allocation).
#[derive(Clone)]
pub(crate) struct BoxOutputs {
    pub(crate) dimensions: Dimensions,
    pub(crate) text_lines: Option<Arc<Vec<TextLine>>>,
    pub(crate) used_grid_tracks: Option<Arc<crate::grid::UsedTracks>>,
    pub(crate) text_flow_first_offset: Option<f32>,
    pub(crate) table_caption_shift: Option<(f32, f32)>,
    pub(crate) context_floats: Option<Box<FloatContext>>,
    pub(crate) marker_shift: f32,
    pub(crate) children_laid_at: Option<(f32, f32)>,
    pub(crate) abspos_cb_hint: Option<Rect>,
    pub(crate) static_share_x: f32,
    pub(crate) text_line_pitch: Option<f32>,
    pub(crate) inline_flow_end: Option<(usize, f32, f32)>,
    pub(crate) controls_height: Option<f32>,
    pub(crate) content_height: f32,
    pub(crate) flags: u8,
}

impl BoxOutputs {
    #[inline]
    pub(crate) fn awaits_containing_block(&self) -> bool {
        self.flags & FLAG_AWAITS_CONTAINING_BLOCK != 0
    }
    #[inline]
    pub(crate) fn percent_height_is_auto(&self) -> bool {
        self.flags & FLAG_PERCENT_HEIGHT_IS_AUTO != 0
    }
    #[inline]
    pub(crate) fn starts_wrapped_line(&self) -> bool {
        self.flags & FLAG_STARTS_WRAPPED_LINE != 0
    }
    #[inline]
    pub(crate) fn has_empty_floats(&self) -> bool {
        self.flags & FLAG_HAS_EMPTY_FLOATS != 0
    }

    #[inline]
    pub(crate) fn from_child(parent: &LayoutBox, c: &LayoutBox, ox: f32, oy: f32) -> Self {
        let mut dimensions = c.dimensions.clone();
        dimensions.content.x -= ox;
        dimensions.content.y -= oy;
        let (has_empty_floats, context_floats) = match c.context_floats.as_ref() {
            None => (false, None),
            Some(f) if f.is_empty() => (true, None),
            Some(f) => (false, Some(Box::new(f.translated(-ox, -oy)))),
        };
        let mut flags = 0u8;
        if c.percent_height_is_auto { flags |= FLAG_PERCENT_HEIGHT_IS_AUTO; }
        if c.awaits_containing_block { flags |= FLAG_AWAITS_CONTAINING_BLOCK; }
        if c.starts_wrapped_line { flags |= FLAG_STARTS_WRAPPED_LINE; }
        if has_empty_floats { flags |= FLAG_HAS_EMPTY_FLOATS; }
        BoxOutputs {
            dimensions,
            text_lines: c.text_lines.clone(),
            used_grid_tracks: c.used_grid_tracks.clone(),
            text_flow_first_offset: c.text_flow_first_offset,
            table_caption_shift: c.table_caption_shift,
            context_floats,
            marker_shift: c.list_marker.as_deref().map_or(0.0, |m| m.float_shift),
            children_laid_at: c.children_laid_at,
            abspos_cb_hint: c.abspos_cb_hint.map(|r| Rect { x: r.x - ox, y: r.y - oy, ..r }),
            static_share_x: c.static_share_x,
            text_line_pitch: c.text_line_pitch,
            content_height: c.content_height,
            inline_flow_end: c.inline_flow_end.map(|(n, x, lh)| (n, x - ox, lh)),
            controls_height: match (&parent.box_type, &c.style.height) {
                (BoxType::Image { .. }, Length::Px(h)) => Some(*h),
                _ => None,
            },
            flags,
        }
    }

    /// The same layout result, up to float rounding from translating positions.
    pub(crate) fn close_to(&self, other: &BoxOutputs) -> bool {
        let (a, b) = (&self.dimensions, &other.dimensions);
        if self.static_share_x != other.static_share_x {
            return false;
        }
        if self.awaits_containing_block() && other.awaits_containing_block() {
            return close_rect(&a.content, &b.content);
        }
        close_rect(&a.content, &b.content)
            && close_edges(&a.padding, &b.padding)
            && close_edges(&a.border, &b.border)
            && close_edges(&a.margin, &b.margin)
            && close_edges(&a.scrollbar, &b.scrollbar)
            && match (&self.text_lines, &other.text_lines) {
                (None, None) => true,
                (Some(x), Some(y)) => {
                    Arc::ptr_eq(x, y)
                        || (x.len() == y.len()
                            && x.iter().zip(y.iter()).all(|(p, q)| {
                                p.text == q.text
                                    && close(p.width, q.width)
                                    && close(p.x_offset, q.x_offset)
                                    && close(p.justify_space, q.justify_space)
                            }))
                }
                _ => false,
            }
            && match (self.text_flow_first_offset, other.text_flow_first_offset) {
                (None, None) => true,
                (Some(x), Some(y)) => close(x, y),
                _ => false,
            }
            && match (self.table_caption_shift, other.table_caption_shift) {
                (None, None) => true,
                (Some((a1, a2)), Some((b1, b2))) => close(a1, b1) && close(a2, b2),
                _ => false,
            }
            && self.percent_height_is_auto() == other.percent_height_is_auto()
            && self.awaits_containing_block() == other.awaits_containing_block()
            && self.starts_wrapped_line() == other.starts_wrapped_line()
            && close_saved_floats(
                self.has_empty_floats(),
                self.context_floats.as_deref(),
                other.has_empty_floats(),
                other.context_floats.as_deref(),
            )
            && close(self.marker_shift, other.marker_shift)
            && match (self.children_laid_at, other.children_laid_at) {
                (None, None) => true,
                (Some((w1, b1)), Some((w2, b2))) => close(w1, w2) && close(b1, b2),
                _ => false,
            }
            && match (&self.abspos_cb_hint, &other.abspos_cb_hint) {
                (None, None) => true,
                (Some(x), Some(y)) => close_rect(x, y),
                _ => false,
            }
            && self.used_grid_tracks == other.used_grid_tracks
            && close(self.content_height, other.content_height)
            && match (self.text_line_pitch, other.text_line_pitch) {
                (None, None) => true,
                (Some(a), Some(b)) => close(a, b),
                _ => false,
            }
            && match (self.inline_flow_end, other.inline_flow_end) {
                (None, None) => true,
                (Some((n1, x1, h1)), Some((n2, x2, h2))) => n1 == n2 && close(x1, x2) && close(h1, h2),
                _ => false,
            }
            && match (self.controls_height, other.controls_height) {
                (None, None) => true,
                (Some(a), Some(b)) => close(a, b),
                _ => false,
            }
    }
}

const EPS: f32 = 0.01;

pub(crate) fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= EPS || (a.is_nan() && b.is_nan())
}

fn close_edges(a: &EdgeSizes, b: &EdgeSizes) -> bool {
    close(a.top, b.top) && close(a.right, b.right) && close(a.bottom, b.bottom) && close(a.left, b.left)
}

fn close_rect(a: &Rect, b: &Rect) -> bool {
    close(a.x, b.x) && close(a.y, b.y) && close(a.width, b.width) && close(a.height, b.height)
}

fn close_saved_floats(
    a_empty: bool,
    a: Option<&FloatContext>,
    b_empty: bool,
    b: Option<&FloatContext>,
) -> bool {
    fn side(a: &[FloatExclusion], b: &[FloatExclusion]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| {
                close_rect(&x.rect, &y.rect) && format!("{:?}", x.float_type) == format!("{:?}", y.float_type)
            })
    }
    match (a_empty, a, b_empty, b) {
        (false, None, false, None) | (true, None, true, None) => true,
        (false, Some(a), false, Some(b)) => {
            side(&a.left_floats, &b.left_floats) && side(&a.right_floats, &b.right_floats)
        }
        _ => false,
    }
}

#[inline]
fn refuses_snapshot(c: &LayoutBox) -> bool {
    !c.awaits_containing_block
        && (c.sticky_state.is_some()
            || matches!(c.position, Position::Fixed | Position::Sticky)
            || matches!(c.style.position, rustkit_css::Position::Fixed | rustkit_css::Position::Sticky))
}

/// The recorded outputs of every descendant of `b` (pre-order), or `None` when one of them
/// depends on state outside the subtree.
pub(crate) fn snapshot(b: &LayoutBox) -> Option<Vec<BoxOutputs>> {
    snapshot_with_cap(b, b.children.len())
}

pub(crate) fn snapshot_with_cap(b: &LayoutBox, cap: usize) -> Option<Vec<BoxOutputs>> {
    fn walk(b: &LayoutBox, ox: f32, oy: f32, out: &mut Vec<BoxOutputs>) -> bool {
        for c in &b.children {
            if refuses_snapshot(c) {
                return false;
            }
            out.push(BoxOutputs::from_child(b, c, ox, oy));
            if !c.awaits_containing_block && !c.children.is_empty() && !walk(c, ox, oy, out) {
                return false;
            }
        }
        true
    }
    let (ox, oy) = (b.dimensions.content.x, b.dimensions.content.y);
    let mut out = Vec::with_capacity(cap.max(b.children.len()));
    walk(b, ox, oy, &mut out).then_some(out)
}

/// Computes both `snapshot_with_cap(b, cap)` and `input_fingerprint(b)` in a single tree walk.
pub(crate) fn snapshot_and_fingerprint(b: &LayoutBox, cap: usize) -> Option<(Vec<BoxOutputs>, u64)> {
    use std::hash::{Hash, Hasher};
    #[allow(clippy::too_many_arguments)]
    fn walk(
        b: &LayoutBox,
        ox: f32,
        oy: f32,
        out: &mut Vec<BoxOutputs>,
        h: &mut impl Hasher,
        roots: &mut impl Hasher,
        floats: &mut bool,
        left_out: bool,
        in_snap: bool,
        in_fp: bool,
    ) -> bool {
        if in_fp {
            b.children.len().hash(h);
        }
        for c in &b.children {
            let skip_fp = !in_fp
                || (left_out && c.position == Position::Absolute)
                || (c.position == Position::Fixed && c.is_left_to_a_walk());
            let child_fp = !skip_fp;
            if child_fp {
                c.percent_height_is_auto.hash(h);
                c.context_floats.is_some().hash(h);
                c.formatting_root.hash(roots);
                *floats |= c.float != Float::None;
                if c.children.is_empty() {
                    0usize.hash(h);
                }
            }
            let child_snap = in_snap && !c.awaits_containing_block;
            if in_snap {
                if refuses_snapshot(c) {
                    return false;
                }
                out.push(BoxOutputs::from_child(b, c, ox, oy));
            }
            let recurse_fp = child_fp && !c.children.is_empty();
            let recurse_snap = child_snap && !c.children.is_empty();
            if recurse_fp || recurse_snap {
                let child_left_out =
                    left_out && (crate::positioned::RootWalks::come() || !c.is_abspos_containing_block());
                if !walk(c, ox, oy, out, h, roots, floats, child_left_out, recurse_snap, recurse_fp) {
                    return false;
                }
            }
        }
        true
    }
    let (ox, oy) = (b.dimensions.content.x, b.dimensions.content.y);
    let mut out = Vec::with_capacity(cap.max(b.children.len()));
    let mut h = crate::hashers::fingerprint_hasher();
    let (mut roots, mut floats) = (crate::hashers::fingerprint_hasher(), false);
    let walk_comes = crate::positioned::ContainingBlockWalk::comes() || b.is_abspos_containing_block();
    walk_comes.hash(&mut h);
    if !walk(b, ox, oy, &mut out, &mut h, &mut roots, &mut floats, walk_comes, true, true) {
        return None;
    }
    floats.hash(&mut h);
    if floats {
        b.formatting_root.hash(&mut h);
        roots.finish().hash(&mut h);
    }
    Some((out, h.finish()))
}

/// Write `outputs` onto the descendants of `b`, translated to `b`'s content origin. `false`, with
/// nothing written, when the tree below `b` has a different shape from the one recorded.
pub(crate) fn restore(b: &mut LayoutBox, outputs: &[BoxOutputs]) -> bool {
    fn fits(b: &LayoutBox, it: &mut std::slice::Iter<'_, BoxOutputs>) -> bool {
        b.children.iter().all(|c| it.next().is_some_and(|o| o.awaits_containing_block() || fits(c, it)))
    }
    let mut left = outputs.iter();
    if !fits(b, &mut left) || left.next().is_some() {
        return false;
    }
    fn walk(b: &mut LayoutBox, ox: f32, oy: f32, it: &mut std::slice::Iter<'_, BoxOutputs>) {
        for c in &mut b.children {
            let Some(o) = it.next() else { return };
            c.dimensions = o.dimensions.clone();
            c.dimensions.content.x += ox;
            c.dimensions.content.y += oy;
            let awaits = o.awaits_containing_block();
            c.awaits_containing_block = awaits;
            c.static_share_x = o.static_share_x;
            if awaits {
                continue;
            }
            c.text_lines.clone_from(&o.text_lines);
            c.used_grid_tracks.clone_from(&o.used_grid_tracks);
            c.text_flow_first_offset = o.text_flow_first_offset;
            c.table_caption_shift = o.table_caption_shift;
            c.percent_height_is_auto = o.percent_height_is_auto();
            c.context_floats = if let Some(f) = &o.context_floats {
                Some(f.translated(ox, oy))
            } else if o.has_empty_floats() {
                Some(FloatContext::new())
            } else {
                None
            };
            if let Some(marker) = c.list_marker.as_deref_mut() {
                marker.float_shift = o.marker_shift;
            }
            c.children_laid_at = o.children_laid_at;
            c.abspos_cb_hint = o.abspos_cb_hint.map(|r| Rect { x: r.x + ox, y: r.y + oy, ..r });
            c.text_line_pitch = o.text_line_pitch;
            c.content_height = o.content_height;
            c.inline_flow_end = o.inline_flow_end.map(|(n, x, lh)| (n, x + ox, lh));
            if let Some(h) = o.controls_height {
                c.style.height = Length::Px(h);
            }
            c.starts_wrapped_line = o.starts_wrapped_line();
            if !c.children.is_empty() {
                walk(c, ox, oy, it);
            }
        }
    }
    let (ox, oy) = (b.dimensions.content.x, b.dimensions.content.y);
    walk(b, ox, oy, &mut outputs.iter());
    true
}
