//! Per-node SVG/style impact tracking and scoped generations (`svg_generation`, `style_generation`).
//!
//! Non-SVG mutations (e.g. toggling or inserting `<li>` rows in a list that holds no `<svg>` and
//! no `<style>`/`<link>`) leave `svg_generation()` and `style_generation()` unchanged so the
//! engine's inline SVG pre-pass and `<style>`/`<link>` tag lookups stay O(1) cache hits.

use super::{Node, NodeType};
use std::cell::Cell;
use std::rc::Rc;

/// Node is `<svg>`/`<symbol>`/`<defs>` (or in the SVG namespace) or a descendant of one.
pub(crate) const IN_SVG: u8 = 1 << 0;
/// Node is or contains an SVG node (propagated upward across parents and shadow hosts).
pub(crate) const HAS_SVG: u8 = 1 << 1;
/// Node itself is `<style>` or `<link>`.
pub(crate) const IS_STYLE: u8 = 1 << 2;
/// Node is or contains a `<style>` or `<link>` (propagated upward across parents and shadow hosts).
pub(crate) const HAS_STYLE: u8 = 1 << 3;

impl Node {
    /// True if this node or any descendant is an SVG element (conservative upward-propagated bit).
    #[inline]
    pub fn holds_svg(&self) -> bool {
        self.svg_bits.get() & HAS_SVG != 0
    }
}

thread_local! {
    static SVG_GENERATION: Cell<u64> = const { Cell::new(0) };
    static STYLE_GENERATION: Cell<u64> = const { Cell::new(0) };
}

/// Bumps whenever an `<svg>` (or descendant/ancestor of one), a `<style>`/`<link>`, or
/// document-wide stylesheet/shadow state changes.
#[inline]
pub fn svg_generation() -> u64 {
    SVG_GENERATION.with(Cell::get)
}

/// Bumps whenever a `<style>` or `<link>` (or its subtree/text) or document-wide stylesheet
/// state changes.
#[inline]
pub fn style_generation() -> u64 {
    STYLE_GENERATION.with(Cell::get)
}

#[inline]
pub(crate) fn note_svg() {
    SVG_GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
}

#[inline]
pub(crate) fn note_all() {
    note_svg();
    STYLE_GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
}

/// Initial impact bits for a freshly created `NodeType`.
#[inline]
pub(crate) fn initial_bits(node_type: &NodeType) -> u8 {
    let NodeType::Element { tag_name, namespace, .. } = node_type else {
        return 0;
    };
    let mut bits = 0u8;
    if namespace == "http://www.w3.org/2000/svg"
        || tag_name.eq_ignore_ascii_case("svg")
        || tag_name.eq_ignore_ascii_case("symbol")
        || tag_name.eq_ignore_ascii_case("defs")
    {
        bits |= IN_SVG | HAS_SVG;
    }
    if tag_name.eq_ignore_ascii_case("style") || tag_name.eq_ignore_ascii_case("link") {
        bits |= IS_STYLE | HAS_STYLE;
    }
    bits
}

fn mark_in_svg_subtree(node: &Rc<Node>) {
    let bits = node.svg_bits.get();
    if bits & IN_SVG != 0 {
        return;
    }
    node.svg_bits.set(bits | IN_SVG);
    for child in node.borrow_children().iter() {
        mark_in_svg_subtree(child);
    }
}

fn propagate_up(start: &Rc<Node>, flag: u8) {
    let mut cur = Some(start.clone());
    while let Some(node) = cur {
        let bits = node.svg_bits.get();
        if bits & flag == flag {
            break;
        }
        node.svg_bits.set(bits | flag);
        cur = node.parent().or_else(|| node.shadow_host());
    }
}

/// Update bits and bump generations when `child` is inserted under `parent`.
#[inline]
pub(crate) fn on_insert(parent: &Rc<Node>, child: &Rc<Node>) {
    let pb = parent.svg_bits.get();
    let cb = child.svg_bits.get();
    if (pb | cb) == 0 {
        return;
    }
    if pb & IN_SVG != 0 && cb & IN_SVG == 0 {
        mark_in_svg_subtree(child);
    }
    let up = cb & (HAS_SVG | HAS_STYLE);
    if up != 0 {
        propagate_up(parent, up);
    }
    if (pb & IS_STYLE != 0) || (cb & (IS_STYLE | HAS_STYLE) != 0) {
        note_all();
    } else if (pb & (IN_SVG | HAS_SVG) != 0) || (cb & (IN_SVG | HAS_SVG) != 0) {
        note_svg();
    }
}

/// Bump generations when `child` is removed from `parent`.
#[inline]
pub(crate) fn on_remove(parent: &Node, child: &Node) {
    let pb = parent.svg_bits.get();
    let cb = child.svg_bits.get();
    if (pb | cb) == 0 {
        return;
    }
    if (pb & IS_STYLE != 0) || (cb & (IS_STYLE | HAS_STYLE) != 0) {
        note_all();
    } else if (pb & (IN_SVG | HAS_SVG) != 0) || (cb & (IN_SVG | HAS_SVG) != 0) {
        note_svg();
    }
}

/// Carry bits across `replace_child_data` and bump generations when SVG or style nodes are touched.
#[inline]
pub(crate) fn on_replace(old: &Node, new: &Rc<Node>) {
    let ob = old.svg_bits.get();
    let nb = new.svg_bits.get();
    let merged = nb | (ob & (IN_SVG | HAS_SVG | HAS_STYLE));
    new.svg_bits.set(merged);
    let parent_is_style = old.parent().is_some_and(|p| p.svg_bits.get() & IS_STYLE != 0);
    if (ob | nb) == 0 && !parent_is_style {
        return;
    }
    let gained = (merged & !ob) & (HAS_SVG | HAS_STYLE);
    if gained != 0 {
        if let Some(parent) = old.parent().or_else(|| old.shadow_host()) {
            propagate_up(&parent, gained);
        }
    }
    if parent_is_style || ((ob | nb) & IS_STYLE != 0) {
        note_all();
    } else if (ob | merged) & (IN_SVG | HAS_SVG) != 0 {
        note_svg();
    }
}
