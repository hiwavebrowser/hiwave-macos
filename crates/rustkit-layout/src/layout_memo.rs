//! LAT21: a memo of a box's child layout, so a subtree is not laid out again for a constraint it
//! has already been laid out for in the same pass.
//!
//! walmart.com's layout re-ran block layout ~160 times per box. The cause is structural: a flex
//! container is laid out by the block pre-pass (at the block's width) and again by the flex pass
//! (at the flex-resolved width), and every nested flex container does the same, so the work doubles
//! per nesting level. The widths alternate (W1, W2, W1, W2, ...), so the SECOND call at a width has
//! seen the same inputs as the call two before it. This module remembers the last two distinct
//! results per box and, on a hit, writes the recorded OUTPUT fields back instead of laying the
//! subtree out again.
//!
//! [`set_memo_mode`] overrides the default on this thread. The default is on (since batch 127; the batch-126 memo-on arm moved
//! no campaign, board, A/B or WPT capture, and the verify corpus is clean):
//! - `off`: nothing changes.
//! - `verify`: never restores. When a restore would have applied, the subtree is laid out anyway and
//!   compared with what the restore would have produced; any difference panics.
//! - `on`: restores.
//!
//! [`set_memo_min_subtree`] sets the smallest subtree (in descendant boxes) that is memoised
//! (default 1, since FLEX-MEMO: NewsSite's repeated flex containers are small rows; at 33 they
//! bypassed the memo, and at 1 NewsSite-Nuxt/Next took about half the time with TipTap and Lit
//! unchanged; the corpus has always run with 1 so every child layout is checked).
//!
//! What a hit assumes, and what refuses it: the key is the box's width, edges, definite height,
//! margin context and the layout INPUT state below it (child counts, percent-height marks, which
//! boxes share a float context). Its position is not in the key: outputs are stored relative to
//! the box's content origin and translated back. A subtree with a fixed or sticky descendant is
//! never memoised: those are placed against the viewport or a scroll container, not this box.
//!
//! Exactness (MEMO-BIT-EXACT): a restore is a fresh layout to within f32 rounding, not to the bit.
//! The layout builds each position left to right from the absolute origin,
//! `(((origin + cursor) + margin) + border) + padding`, rounding at the absolute scale after each
//! term; a restore adds the stored offset to the new origin in one step. A subtree restored where it
//! was recorded comes back to within an ulp or so, and one restored elsewhere (grid and flex lay
//! an item out at one place and then another) can differ by a few ulps: websuite card-grid, 161
//! numbers, at most 4 ulps (6e-5 px), frame byte-identical. `layout_memo_exact_tests` pins that
//! at 8 ulps per number; the batch's dump comparison uses the same bound. Exact restores would need
//! every position computed as `origin + (local terms)` (parked row LAYOUT-REASSOCIATE).

use super::*;
use crate::layout_memo_outputs::{close, restore, snapshot, snapshot_and_fingerprint, BoxOutputs};
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemoMode {
    Off,
    Verify,
    On,
}

thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
    static LIVE_BOX_MEMOS: Cell<usize> = const { Cell::new(0) };
    static MODE_OVERRIDE: Cell<Option<MemoMode>> = const { Cell::new(None) };
    static MIN_OVERRIDE: Cell<Option<usize>> = const { Cell::new(None) };
    static EPOCH: Cell<u64> = const { Cell::new(1) };
    static COUNTERS: RefCell<MemoCounters> = RefCell::new(MemoCounters::default());
    static VERIFY_HITS: Cell<u64> = const { Cell::new(0) };
}

/// What the memo did on this thread since the last [`take_memo_counters`].
#[derive(Default, Debug, Clone, PartialEq)]
pub struct MemoCounters {
    /// Child layouts restored from a recorded result (`on`).
    pub hits: u64,
    /// Child layouts that could have been served from the memo and were checked (`verify`).
    pub verified: u64,
    /// Memoisable child layouts with no recorded result.
    pub misses: u64,
    /// Results recorded.
    pub stored: u64,
    /// Results not recorded because a descendant depends on state outside the subtree.
    pub refused: u64,
    /// Descendant boxes written by restores.
    pub restored_boxes: u64,
}

pub fn take_memo_counters() -> MemoCounters {
    COUNTERS.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

#[inline]
fn count_hit(restored: usize) {
    let restored = restored as u64;
    COUNTERS.with(|c| {
        let mut c = c.borrow_mut();
        c.hits += 1;
        c.restored_boxes += restored;
    });
    if MODE_OVERRIDE.with(|m| m.get()).is_none() {
        use std::sync::atomic::Ordering::Relaxed;
        TOTALS[0].fetch_add(1, Relaxed);
        if restored != 0 {
            TOTALS[5].fetch_add(restored, Relaxed);
        }
    }
}

#[inline]
fn count_one(idx: usize) {
    COUNTERS.with(|c| {
        let mut c = c.borrow_mut();
        match idx {
            1 => c.verified += 1,
            2 => c.misses += 1,
            3 => c.stored += 1,
            4 => c.refused += 1,
            _ => {}
        }
    });
    if MODE_OVERRIDE.with(|m| m.get()).is_none() {
        use std::sync::atomic::Ordering::Relaxed;
        TOTALS[idx].fetch_add(1, Relaxed);
    }
}

static TOTALS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// What the memo did in this process over every layout using the default mode
/// (not a per-thread override): the corpus run's evidence that it was exercised.
pub fn memo_totals() -> MemoCounters {
    use std::sync::atomic::Ordering::Relaxed;
    MemoCounters {
        hits: TOTALS[0].load(Relaxed),
        verified: TOTALS[1].load(Relaxed),
        misses: TOTALS[2].load(Relaxed),
        stored: TOTALS[3].load(Relaxed),
        refused: TOTALS[4].load(Relaxed),
        restored_boxes: TOTALS[5].load(Relaxed),
    }
}

pub fn memo_mode() -> MemoMode {
    MODE_OVERRIDE.with(|m| m.get()).unwrap_or(MemoMode::On)
}

/// The smallest subtree, in descendant boxes, that is memoised.
pub fn memo_min_subtree() -> usize {
    MIN_OVERRIDE.with(|m| m.get()).unwrap_or(1)
}

/// Set this thread's memo mode (`None` restores the default `MemoMode::On`).
pub fn set_memo_mode(mode: Option<MemoMode>) {
    MODE_OVERRIDE.with(|m| m.set(mode));
}

/// Set this thread's smallest memoised subtree (`None` restores the default `1`).
pub fn set_memo_min_subtree(min: Option<usize>) {
    MIN_OVERRIDE.with(|m| m.set(min));
}

/// Start a new root layout: results recorded before it are not trusted after it.
pub(crate) fn bump_epoch() {
    EPOCH.with(|e| e.set(e.get() + 1));
}

#[derive(Clone, PartialEq)]
pub(crate) struct MemoKey {
    width: u32,
    definite_height: Option<u32>,
    edges: u64,
    margin: MarginCollapseContext,
    inputs: u64,
    /// FLEX-REMEASURE: the box shares its parent's float context, which is empty (a box whose shared
    /// context holds floats is not memoised): a restore writes the empty context back.
    shares_floats: bool,
}

struct MemoEntry {
    key: MemoKey,
    outputs: Vec<BoxOutputs>,
    end_height: f32,
    end_margin: MarginCollapseContext,
    /// FLEX-MEMO: the flex container's own content width after the run (block entries: unused).
    end_width: f32,
}

impl MemoEntry {
    fn new(key: MemoKey, outputs: Vec<BoxOutputs>, end_height: f32, end_margin: MarginCollapseContext) -> Self {
        LIVE.with(|n| n.set(n.get() + 1));
        MemoEntry { key, outputs, end_height, end_margin, end_width: f32::NAN }
    }
}

impl Drop for MemoEntry {
    fn drop(&mut self) {
        let _ = LIVE.try_with(|n| n.set(n.get() - 1));
    }
}

/// How many recorded results (whole-subtree snapshots) are alive on this thread. Zero once a root
/// layout has finished: the memo is per root layout, so nothing may keep a snapshot after it.
pub fn live_memo_entries() -> i64 {
    LIVE.with(|n| n.get())
}

/// Drop every recorded result below `b` (a root layout has ended).
pub(crate) fn clear_memos(b: &mut LayoutBox) {
    if LIVE_BOX_MEMOS.with(|n| n.get()) == 0 {
        return;
    }
    b.layout_memo = None;
    if LIVE_BOX_MEMOS.with(|n| n.get()) == 0 {
        return;
    }
    for c in &mut b.children {
        clear_memos(c);
        if LIVE_BOX_MEMOS.with(|n| n.get()) == 0 {
            return;
        }
    }
}

/// A box's recorded child layouts for one root layout. A cloned box starts with none.
pub(crate) struct BoxMemo {
    epoch: u64,
    entries: Vec<MemoEntry>,
    /// Cached `abspos_escapes(self)` for this epoch in `flex_layout_memoised`.
    abspos_escaped: Option<bool>,
}

impl BoxMemo {
    #[inline]
    fn new_boxed(epoch: u64) -> Box<Self> {
        LIVE_BOX_MEMOS.with(|n| n.set(n.get() + 1));
        Box::new(Self { epoch, entries: Vec::new(), abspos_escaped: None })
    }
}

impl Drop for BoxMemo {
    fn drop(&mut self) {
        let _ = LIVE_BOX_MEMOS.try_with(|n| n.set(n.get().saturating_sub(1)));
    }
}

impl Clone for BoxMemo {
    fn clone(&self) -> Self {
        LIVE_BOX_MEMOS.with(|n| n.set(n.get() + 1));
        BoxMemo { epoch: 0, entries: Vec::new(), abspos_escaped: None }
    }
}

impl std::fmt::Debug for BoxMemo {
    // A record of layout, not part of what layout produced: verify mode compares Debug output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("memo")
    }
}

/// True when `b` has at least `n` descendants. Stops counting at `n`.
#[inline]
fn descendants_at_least(b: &LayoutBox, n: usize) -> bool {
    if n == 0 {
        return true;
    }
    if n == 1 {
        return !b.children.is_empty();
    }
    fn walk(b: &LayoutBox, left: &mut usize) -> bool {
        for c in &b.children {
            if *left == 0 {
                return true;
            }
            *left -= 1;
            if walk(c, left) {
                return true;
            }
        }
        *left == 0
    }
    let mut left = n;
    walk(b, &mut left)
}

fn hash_edges(e: &EdgeSizes, h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    for v in [e.top, e.right, e.bottom, e.left] {
        v.to_bits().hash(h);
    }
}

/// Hash of the layout INPUT state of `b` and below: how many children each box has, its percent-height
/// mark, whether it shares a float context, and whether it is a formatting root (flex and grid set
/// it on an item before laying it out, so the block pre-pass and the item pass differ in it and
/// enclose their floats differently). Outputs (positions, sizes, lines) are left out on
/// purpose: they differ between the calls the memo is meant to match.
fn input_fingerprint(b: &LayoutBox) -> u64 {
    use std::hash::{Hash, Hasher};
    // FLEX-REMEASURE: `formatting_root` changes a box's child layout only when floats are left in
    // its children's float context at the end (`layout_block_children_with_collapse_run` then
    // grows the box to contain them), so it is part of the key only for a subtree that holds a
    // float. A flex item is not a formatting root in the block pre-pass and is one in the flex
    // pass: keyed on it unconditionally, the two passes never shared a result.
    // A box left to the root, or to a containing block that is `b` or outside it, is not laid out
    // here: no input, and laid out by the time the key is asked for again.
    fn walk(b: &LayoutBox, h: &mut impl Hasher, roots: &mut impl Hasher, floats: &mut bool, left_out: bool) {
        b.children.len().hash(h);
        for c in &b.children {
            if (left_out && c.position == Position::Absolute) || (c.position == Position::Fixed && c.is_left_to_a_walk()) {
                continue;
            }
            c.percent_height_is_auto.hash(h);
            c.context_floats.is_some().hash(h);
            c.formatting_root.hash(roots);
            *floats |= c.float != Float::None;
            if c.children.is_empty() {
                0usize.hash(h);
            } else {
                walk(c, h, roots, floats, left_out && (crate::positioned::RootWalks::come() || !c.is_abspos_containing_block()));
            }
        }
    }
    let mut h = crate::hashers::fingerprint_hasher();
    // Stream the ordered root flags separately. Only mix them into the key if
    // a float was seen, including flags preceding the first float.
    let (mut roots, mut floats) = (crate::hashers::fingerprint_hasher(), false);
    let walk_comes = crate::positioned::ContainingBlockWalk::comes() || b.is_abspos_containing_block();
    walk_comes.hash(&mut h);
    walk(b, &mut h, &mut roots, &mut floats, walk_comes);
    floats.hash(&mut h);
    if floats {
        b.formatting_root.hash(&mut h);
        roots.finish().hash(&mut h);
    }
    h.finish()
}

fn key_for_with_inputs(b: &LayoutBox, definite_height: Option<f32>, margin: &MarginCollapseContext, inputs: u64) -> MemoKey {
    use std::hash::{Hash, Hasher};
    let mut h = crate::hashers::fingerprint_hasher();
    let d = &b.dimensions;
    hash_edges(&d.padding, &mut h);
    hash_edges(&d.border, &mut h);
    hash_edges(&d.margin, &mut h);
    hash_edges(&d.scrollbar, &mut h);
    d.content.width.to_bits().hash(&mut h);
    MemoKey {
        width: d.content.width.to_bits(),
        definite_height: definite_height.map(f32::to_bits),
        edges: h.finish(),
        margin: margin.clone(),
        inputs,
        shares_floats: b.context_floats.is_some(),
    }
}

fn key_for(b: &LayoutBox, definite_height: Option<f32>, margin: &MarginCollapseContext) -> MemoKey {
    key_for_with_inputs(b, definite_height, margin, input_fingerprint(b))
}

/// Every field of a box, classed for the memo. The destructure names every field, so a new one does
/// not compile until it is classed here: a field layout WRITES on a descendant must be in
/// `BoxOutputs` (snapshot, restore and `close_to`), or a memo hit leaves it stale. (Verify mode found
/// `text_line_pitch` missing on a live page, after #1090 added it; this is the check that would
/// have caught it at compile time.)
#[allow(dead_code)]
fn classify_every_field(b: &LayoutBox) {
    let LayoutBox {
        // Inputs: style, tag, text and tree shape. The key covers what layout reads of them, and a
        // different shape fails the restore. One style is written by layout: the height of a media element's
        // controls (`controls_height`).
        box_type: _,
        style: _,
        children: _,
        position: _,
        float: _,
        clear: _,
        z_index: _,
        text_sources: _,
        node_id: _,
        element_id: _,
        identity: _,
        link_href: _,
        focused_caret: _,
        focused_selection: _,
        root_element_height: _,
        table_span: _,
        offsets: _,
        viewport: _,
        // Built before layout, from the tree, not by layout.
        stacking_context: _,
        containing_block_index: _,
        pseudo_animation_key: _,
        edge_spaces_taken: _,
        list_marker: _,
        inside_marker: _,
        // Written by layout and held in `BoxOutputs`.
        dimensions: _,
        text_lines: _,
        text_flow_first_offset: _,
        table_caption_shift: _,
        percent_height_is_auto: _,
        context_floats: _,
        children_laid_at: _,
        abspos_cb_hint: _,
        awaits_containing_block: _,
        static_share_x: _,
        text_line_pitch: _,
        inline_flow_end: _,
        starts_wrapped_line: _,
        // INLINE-MID-LINE: set by the block's inline loop on an inline just before laying it out and
        // taken by that layout, so it is `None` between layouts. Its pen and line are relative to the
        // block, which is what the key's width and margin context already describe.
        inline_flow: _,
        // An input, set by flex and grid on an item before laying it out (the block pre-pass lays
        // the same item out without it), so `input_fingerprint` hashes it for the box and below.
        formatting_root: _,
        // The memo itself.
        layout_memo: _,
        // Stamped after layout (scroll, sticky, scrollbar passes), never by the layout call.
        sticky_state: _,
        element_scroll: _,
        sticky_rule: _,
        sticky_shift: _,
        sticky_paths: _,
        scrollbar_thumb_hovered: _,
        scrollbar_overflows: _,
        // A note the hit test keeps beside the layout: made from the root on the first hit test
        // (`mark_hit_overflow` walks the whole tree) and forgotten by the engine on each new layout.
        hit_overflow: _,
        // The paint order the hit test keeps, emptied by that same walk.
        stack_order: _,
        stack_gen: _,
        // A note width measuring keeps on a table: its measured widths, used only within the
        // measuring pass that wrote them (`table::MeasuredWidths`), never by a later layout.
        table_widths: _,
        used_grid_tracks: _,
    } = b;
}

/// `b` for the whole-box comparison, without what is left from an earlier pass in a box that waits
/// for its containing block.
fn settled(b: &LayoutBox) -> String {
    fn strip(b: &mut LayoutBox) {
        for c in &mut b.children {
            if c.awaits_containing_block {
                *c = LayoutBox { dimensions: c.dimensions.clone(), ..LayoutBox::new(BoxType::Block, ComputedStyle::default()) };
            } else {
                strip(c);
            }
        }
    }
    let mut b = b.clone();
    strip(&mut b);
    format!("{b:?}")
}

/// Round every decimal number in `s` to two places, so two Debug dumps that differ only by float
/// rounding from a translation compare equal.
fn rounded(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let starts_number = c.is_ascii_digit() || (c == b'-' && bytes.get(i + 1).is_some_and(|d| d.is_ascii_digit()));
        if starts_number && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.' || bytes[j] == b'e' || bytes[j] == b'-') {
                j += 1;
            }
            match s[i..j].parse::<f64>() {
                Ok(v) => out.push_str(&format!("{:.2}", if v == 0.0 { 0.0 } else { v })),
                Err(_) => out.push_str(&s[i..j]),
            }
            i = j;
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

/// Subtrees up to this many boxes also get the whole-box Debug comparison in verify mode, which
/// catches a layout-written field the snapshot does not hold. Larger ones are compared field by
/// field only: formatting a thousand-box subtree on every hit made verify unusable on real pages.
const DEBUG_COMPARE_MAX: usize = 64;

/// Subtrees up to this size get the restore round-trip check on every verified hit; larger ones on
/// every 32nd (cloning a thousand-box subtree per hit is what made verify unusable).
const ROUNDTRIP_MAX: usize = 300;

impl LayoutBox {
    /// Lay out this box's children, or write back the result recorded for an earlier call with the
    /// same inputs (LAT21; see the module docs).
    pub(crate) fn layout_block_children_with_collapse(
        &mut self,
        margin_context: &mut MarginCollapseContext,
        float_context: &mut FloatContext,
        definite_height: Option<f32>,
    ) {
        let mode = memo_mode();
        if mode == MemoMode::Off
            || self.style.display.is_table()
            || !float_context.is_empty()
            // FLEX-REMEASURE: a shared float context that holds floats places the subtree beside
            // them; an empty one is memoised (`shares_floats` in the key; a result that adds floats
            // to it is not recorded).
            || self.context_floats.as_ref().is_some_and(|f| !f.is_empty())
            || !descendants_at_least(self, memo_min_subtree())
        {
            return self.layout_block_children_with_collapse_run(margin_context, float_context, definite_height, true);
        }
        let epoch = EPOCH.with(|e| e.get());
        let mut memo = self.layout_memo.take().filter(|m| m.epoch == epoch);
        // The first run can change the tree. Only fingerprint it before layout
        // when there is actually a saved result to look up.
        let mut hit = match memo.as_ref() {
            Some(m) if !m.entries.is_empty() => {
                let key = key_for(self, definite_height, margin_context);
                m.entries.iter().position(|e| e.key == key)
            }
            _ => None,
        };

        let mut predicted: Option<String> = None;
        let mut verifying = false;
        if let Some(i) = hit {
            let m = memo.as_mut().expect("hit implies memo");
            match mode {
                MemoMode::On => {
                    if i > 0 {
                        m.entries.swap(0, i);
                    }
                    let entry = &m.entries[0];
                    // A recorded result for a tree of another shape cannot be written back: it is
                    // dropped, and this call is a miss that records a fresh one.
                    if restore(self, &entry.outputs) {
                        count_hit(entry.outputs.len());
                        self.dimensions.content.height = entry.end_height;
                        *margin_context = entry.end_margin.clone();
                        if entry.key.shares_floats {
                            // The recorded run left the shared context empty (see the store below).
                            self.context_floats = Some(FloatContext::new());
                        }
                        self.layout_memo = memo;
                        return;
                    }
                    m.entries.remove(0);
                    count_one(2);
                    hit = None;
                }
                MemoMode::Verify => {
                    if i > 0 {
                        m.entries.swap(0, i);
                    }
                    let entry = &m.entries[0];
                    // What the restore would leave, on a copy: the real layout below then starts
                    // from the state it would have had without the memo.
                    let n = entry.outputs.len();
                    let sampled = VERIFY_HITS.with(|c| {
                        c.set(c.get() + 1);
                        c.get() % 32 == 0
                    });
                    if n <= ROUNDTRIP_MAX || sampled {
                        let mut probe = self.clone();
                        if restore(&mut probe, &entry.outputs) {
                            probe.dimensions.content.height = entry.end_height;
                            // The restore must write back every field the snapshot holds.
                            let back = snapshot(&probe);
                            assert!(
                                back.as_ref().is_some_and(|b| {
                                    b.len() == entry.outputs.len() && b.iter().zip(&entry.outputs).all(|(a, r)| a.close_to(r))
                                }),
                                "LAT21 layout memo verify: restoring the recorded result does not reproduce it ({n} descendants)"
                            );
                            if n <= DEBUG_COMPARE_MAX {
                                predicted = Some(settled(&probe));
                            }
                        }
                    }
                    verifying = true;
                }
                MemoMode::Off => {}
            }
        } else {
            count_one(2);
        }

        // FLEX-REMEASURE: the key is taken again after the run, from the tree the run leaves: a first
        // layout prepares the tree (anonymous boxes and the like), so the next call, which sees the
        // prepared tree, could never match a result recorded under the key taken before it.
        let margin_in = margin_context.clone();
        let shares_in = self.context_floats.is_some();
        self.layout_block_children_with_collapse_run(margin_context, float_context, definite_height, true);

        if verifying {
            count_one(1);
            let recorded = &memo.as_ref().expect("verifying implies memo").entries[0];
            let ok = match snapshot(self) {
                Some(actual) => {
                    actual.len() == recorded.outputs.len()
                        && actual.iter().zip(&recorded.outputs).all(|(a, r)| a.close_to(r))
                        && close(self.dimensions.content.height, recorded.end_height)
                        && format!("{:?}", margin_context) == format!("{:?}", recorded.end_margin)
                }
                None => false,
            };
            assert!(
                ok,
                "LAT21 layout memo verify: restoring the recorded result would differ from laying this box's children out ({} descendants)",
                recorded.outputs.len()
            );
            if let Some(predicted) = predicted {
                let actual = settled(self);
                assert!(
                    rounded(&predicted) == rounded(&actual),
                    "LAT21 layout memo verify: a field the snapshot does not hold differs\nrecorded: {:.1500}\n actual:   {:.1500}",
                    rounded(&predicted),
                    rounded(&actual)
                );
            }
        }
        // FLEX-REMEASURE: a run that added floats to a shared context cannot be replayed by a
        // restore (the floats are not in the snapshot), so it is not recorded.
        let added_floats = self.context_floats.as_ref().is_some_and(|f| !f.is_empty());
        if hit.is_none() && added_floats {
            count_one(4);
        } else if hit.is_none() {
            let cap = memo
                .as_ref()
                .and_then(|m| m.entries.first())
                .map_or(self.children.len(), |e| e.outputs.len());
            match snapshot_and_fingerprint(self, cap) {
                Some((outputs, inputs)) => {
                    count_one(3);
                    let key = MemoKey {
                        shares_floats: shares_in,
                        ..key_for_with_inputs(self, definite_height, &margin_in, inputs)
                    };
                    let m = memo.get_or_insert_with(|| BoxMemo::new_boxed(epoch));
                    m.entries.insert(
                        0,
                        MemoEntry::new(key, outputs, self.dimensions.content.height, margin_context.clone()),
                    );
                    m.entries.truncate(2);
                }
                None => count_one(4),
            }
        }
        self.layout_memo = memo;
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use crate::BoxType;

    #[test]
    fn leaf_snapshot_and_float_sensitive_roots() {
        let style = rustkit_css::ComputedStyle::default();
        let mut parent = LayoutBox::new(BoxType::Block, style.clone());
        parent.children.push(LayoutBox::new(BoxType::Block, style.clone()));
        let leaf = snapshot(&parent).unwrap();
        assert_eq!(leaf.len(), 1);
        assert_eq!(leaf.capacity(), 1);

        parent.children.push(LayoutBox::new(BoxType::Block, style));
        let before = input_fingerprint(&parent);
        parent.children[0].formatting_root = !parent.children[0].formatting_root;
        assert_eq!(before, input_fingerprint(&parent));
        parent.children[1].float = Float::Left;
        let floated = input_fingerprint(&parent);
        parent.children[0].formatting_root = !parent.children[0].formatting_root;
        assert_ne!(floated, input_fingerprint(&parent));
    }

    /// A memo hit writes the recorded (width, base) back, both components: LAY1's re-anchor skip
    /// compares the width, so a restore that dropped it would leave a stale one.
    #[test]
    fn a_restore_writes_back_the_width_and_the_base_of_children_laid_at() {
        let style = rustkit_css::ComputedStyle::default();
        let mut parent = LayoutBox::new(BoxType::Block, style.clone());
        let mut child = LayoutBox::new(BoxType::Block, style.clone());
        child.children_laid_at = Some((321.0, 45.0));
        parent.children.push(child);
        let outputs = snapshot(&parent).expect("snapshot");
        parent.children[0].children_laid_at = Some((7.0, 99.0));
        assert!(restore(&mut parent, &outputs));
        assert_eq!(parent.children[0].children_laid_at, Some((321.0, 45.0)));
        parent.children[0].children_laid_at = None;
        assert!(restore(&mut parent, &outputs));
        assert_eq!(parent.children[0].children_laid_at, Some((321.0, 45.0)));
    }

    /// `set_wrapped_pitch` (#1090) writes `text_line_pitch` on a wrapped text run and reads it back
    /// on the next visit to take the pitch out of the run's height again, so a restore that left it
    /// stale would make the next visit compute the wrong line height. Verify mode found the gap on
    /// a live page ("a field the snapshot does not hold differs").
    #[test]
    fn a_restore_writes_back_the_text_line_pitch() {
        let style = rustkit_css::ComputedStyle::default();
        let mut parent = LayoutBox::new(BoxType::Block, style.clone());
        let mut run = LayoutBox::new(BoxType::Text("a b".to_string()), style);
        run.text_line_pitch = Some(40.0);
        parent.children.push(run);
        let outputs = snapshot(&parent).expect("snapshot");
        for stale in [None, Some(7.0)] {
            parent.children[0].text_line_pitch = stale;
            assert!(restore(&mut parent, &outputs));
            assert_eq!(parent.children[0].text_line_pitch, Some(40.0), "stale {stale:?}");
        }
        // The verify comparison sees a pitch that differs.
        let mut other = outputs.clone();
        other[0].text_line_pitch = None;
        assert!(!outputs[0].close_to(&other[0]));
    }

    #[test]
    fn snapshot_and_fingerprint_matches_input_fingerprint() {
        let style = rustkit_css::ComputedStyle::default();
        let mut root = LayoutBox::new(BoxType::Block, style.clone());
        let mut c1 = LayoutBox::new(BoxType::Block, style.clone());
        c1.context_floats = Some(FloatContext::new());
        let mut gc = LayoutBox::new(BoxType::Block, style.clone());
        gc.float = Float::Left;
        c1.children.push(gc);
        let mut c2 = LayoutBox::new(BoxType::Block, style.clone());
        c2.position = Position::Absolute;
        c2.awaits_containing_block = true;
        c2.children.push(LayoutBox::new(BoxType::Block, style));
        root.children.push(c1);
        root.children.push(c2);
        let (outputs, fp) = snapshot_and_fingerprint(&root, 0).expect("snapshot");
        assert_eq!(fp, input_fingerprint(&root));
        assert_eq!(outputs.len(), 3);
        assert!(outputs[0].has_empty_floats());
        assert!(outputs[0].context_floats.is_none());
    }

    #[test]
    fn restoring_a_grid_replaces_stale_used_tracks() {
        let mut parent = LayoutBox::new(BoxType::Block, rustkit_css::ComputedStyle::default());
        let mut grid = LayoutBox::new(BoxType::Block, rustkit_css::ComputedStyle::default());
        let tracks = std::sync::Arc::new(crate::grid::UsedTracks { columns: vec![90., 10.], rows: vec![20.] });
        grid.used_grid_tracks = Some(tracks.clone());
        parent.children.push(grid);
        let outputs = snapshot(&parent).expect("snapshot");
        parent.children[0].used_grid_tracks = None;
        assert!(restore(&mut parent, &outputs));
        assert_eq!(parent.children[0].used_grid_tracks.as_ref(), Some(&tracks));
    }

    /// The controls of a media element take its height in their style, once per layout of the element.
    #[test]
    fn a_restore_writes_back_the_height_of_a_media_elements_controls() {
        let style = rustkit_css::ComputedStyle::default();
        let mut parent = LayoutBox::new(BoxType::Block, style.clone());
        let mut video = LayoutBox::new(
            BoxType::Image { url: String::new(), natural_width: 300.0, natural_height: 150.0 },
            style.clone(),
        );
        let mut controls = LayoutBox::new(BoxType::Block, style);
        controls.style.height = Length::Px(320.0);
        video.children.push(controls);
        parent.children.push(video);
        let outputs = snapshot(&parent).expect("snapshot");
        parent.children[0].children[0].style.height = Length::Px(150.0);
        assert!(!outputs[1].close_to(&snapshot(&parent).expect("snapshot")[1]));
        assert!(restore(&mut parent, &outputs));
        assert_eq!(parent.children[0].children[0].style.height, Length::Px(320.0));
    }

    /// `formatting_root` is an INPUT to a box's own layout (it encloses its floats), and the same
    /// item is laid out twice: by the block pre-pass (not a root, height 0 around a float-only
    /// child) and by its grid or flex parent (a root, height 30). A key that left it out restored
    /// the first answer for the second. Found by `float_in_items_unit_tests` under the memo.
    #[test]
    fn a_grid_item_that_becomes_a_formatting_root_is_not_restored_from_its_block_pass() {
        use rustkit_css::{Display, Float, GridTemplate, Length, TrackDefinition, TrackSize};
        let float = {
            let mut st = rustkit_css::ComputedStyle::new();
            st.width = Length::Px(10.0);
            st.height = Length::Px(30.0);
            st.float = Float::Left;
            LayoutBox::with_float(BoxType::Block, st, Float::Left)
        };
        let mut grid_style = rustkit_css::ComputedStyle::new();
        grid_style.display = Display::Grid;
        grid_style.grid_template_columns = GridTemplate {
            tracks: vec![TrackDefinition::simple(TrackSize::Px(400.0))],
            ..Default::default()
        };
        let mut item = LayoutBox::new(BoxType::Block, rustkit_css::ComputedStyle::new());
        item.children.push(float);
        let mut grid = LayoutBox::new(BoxType::Block, grid_style);
        grid.children.push(item);
        let mut body = LayoutBox::new(BoxType::Block, rustkit_css::ComputedStyle::new());
        body.children.push(grid);

        set_memo_mode(Some(MemoMode::On));
        set_memo_min_subtree(Some(1));
        body.set_viewport(1280.0, 800.0);
        let cb = Dimensions { content: Rect::new(0.0, 0.0, 400.0, 0.0), ..Default::default() };
        body.layout_with_collapse(&cb, &mut MarginCollapseContext::new(), &mut FloatContext::new());
        set_memo_mode(None);
        set_memo_min_subtree(None);
        let h = body.children[0].children[0].dimensions.border_box().height;
        assert!((h - 30.0).abs() < 0.5, "grid float-only item height {h} with the memo on; Chromium 30");
    }

    /// FLEX-MEMO (#1456): a box is absolute if either position field says so, and a containing
    /// block only if both do (`snapshot` / flex item collection read `style.position`). Headless
    /// `flex_remeasure_tests` only exercises the both-agree escape path.
    #[test]
    fn abspos_escapes_reads_both_position_fields() {
        let style = rustkit_css::ComputedStyle::default();
        // Layout Absolute, style Static: still escapes.
        let mut only_layout = LayoutBox::new(BoxType::Block, style.clone());
        let mut abs = LayoutBox::new(BoxType::Block, style.clone());
        abs.position = Position::Absolute;
        only_layout.children.push(abs);
        assert!(
            abspos_escapes(&only_layout),
            "layout Absolute alone must refuse the memo"
        );
        // Style Absolute, layout Static: still escapes.
        let mut only_style = LayoutBox::new(BoxType::Block, style.clone());
        let mut abs = LayoutBox::new(BoxType::Block, style.clone());
        abs.style.position = rustkit_css::Position::Absolute;
        only_style.children.push(abs);
        assert!(
            abspos_escapes(&only_style),
            "style Absolute alone must refuse the memo"
        );
        // Layout Relative alone is not a containing block: the abspos still escapes.
        let mut half_cb = LayoutBox::new(BoxType::Block, style.clone());
        half_cb.position = Position::Relative;
        let mut abs = LayoutBox::new(BoxType::Block, style.clone());
        abs.position = Position::Absolute;
        abs.style.position = rustkit_css::Position::Absolute;
        half_cb.children.push(abs);
        assert!(
            abspos_escapes(&half_cb),
            "layout-only Relative must not contain an abspos for the memo"
        );
        // Both fields Relative: contained, no escape.
        let mut full_cb = LayoutBox::new(BoxType::Block, style.clone());
        full_cb.position = Position::Relative;
        full_cb.style.position = rustkit_css::Position::Relative;
        let mut abs = LayoutBox::new(BoxType::Block, style);
        abs.position = Position::Absolute;
        abs.style.position = rustkit_css::Position::Absolute;
        full_cb.children.push(abs);
        assert!(
            !abspos_escapes(&full_cb),
            "both-fields Relative must contain the abspos"
        );
    }

    /// FLEX-MEMO (#1456): the flex key hashes the container's own `percent_height_is_auto`
    /// (descendants alone are in `input_fingerprint`). A missing flag restores the wrong cross-size.
    #[test]
    fn flex_key_includes_the_containers_own_percent_height_flag() {
        let style = rustkit_css::ComputedStyle::default();
        let mut b = LayoutBox::new(BoxType::Block, style);
        let cb = Dimensions {
            content: Rect::new(0.0, 0.0, 100.0, 50.0),
            ..Default::default()
        };
        b.percent_height_is_auto = false;
        let with_definite = flex_key(&b, &cb, None, Some(50.0), Some(50.0), None);
        b.percent_height_is_auto = true;
        let with_auto = flex_key(&b, &cb, None, Some(50.0), Some(50.0), None);
        assert!(
            with_definite != with_auto,
            "container percent_height_is_auto must change the flex memo key"
        );
    }

    /// FLEX-REMEASURE (#1452): `formatting_root` is keyed only when the subtree holds a float, so
    /// a block pre-pass and a flex pass without floats can share a result.
    #[test]
    fn formatting_root_is_not_keyed_without_floats() {
        use rustkit_css::{Float, Length};
        let style = rustkit_css::ComputedStyle::new();
        let mut plain = LayoutBox::new(BoxType::Block, style.clone());
        plain.children.push(LayoutBox::new(BoxType::Block, style.clone()));
        plain.formatting_root = false;
        plain.children[0].formatting_root = false;
        let without = input_fingerprint(&plain);
        plain.formatting_root = true;
        plain.children[0].formatting_root = true;
        assert_eq!(
            without,
            input_fingerprint(&plain),
            "without floats, formatting_root must not change the key"
        );

        let float = {
            let mut st = rustkit_css::ComputedStyle::new();
            st.width = Length::Px(10.0);
            st.height = Length::Px(30.0);
            st.float = Float::Left;
            LayoutBox::with_float(BoxType::Block, st, Float::Left)
        };
        let mut with_float = LayoutBox::new(BoxType::Block, style);
        with_float.children.push(float);
        with_float.formatting_root = false;
        let as_non_root = input_fingerprint(&with_float);
        with_float.formatting_root = true;
        assert_ne!(
            as_non_root,
            input_fingerprint(&with_float),
            "with a float, the box's formatting_root must be keyed"
        );
    }

    /// FLEX-REMEASURE (#1452): an empty shared float context is memoised (`shares_floats` in the
    /// key); a non-empty shared context is refused separately by the run path.
    #[test]
    fn key_for_records_an_empty_shared_float_context() {
        let style = rustkit_css::ComputedStyle::default();
        let mut b = LayoutBox::new(BoxType::Block, style);
        let margin = MarginCollapseContext::new();
        let alone = key_for(&b, None, &margin);
        assert!(!alone.shares_floats);
        b.context_floats = Some(FloatContext::new());
        let shared_empty = key_for(&b, None, &margin);
        assert!(shared_empty.shares_floats);
        assert!(
            alone != shared_empty,
            "an empty shared float context must change the memo key"
        );
    }
}

/// FLEX-MEMO: whether an absolutely positioned descendant of `b` has its containing block outside
/// `b`'s subtree (no positioned box between them, `b` itself included): it is placed against a box
/// the memo does not see, so a recorded position cannot be restored (the RustKit chrome's tab
/// strip: a 1px separator, recorded at (167, 1) in the container and laid out at (-27, 38)).
/// Both position fields are read, as `snapshot` reads them (flex item collection reads
/// `style.position`): a box counts as absolute if either says so, and as a containing block only if
/// both do. A fixed descendant is refused by `snapshot` already, and is counted here too.
fn abspos_escapes(b: &LayoutBox) -> bool {
    fn absolute(c: &LayoutBox) -> bool {
        matches!(c.position, Position::Absolute | Position::Fixed)
            || matches!(c.style.position, rustkit_css::Position::Absolute | rustkit_css::Position::Fixed)
    }
    // One left to its containing block has its static position only, which is in this subtree.
    let placed_here = |c: &LayoutBox| absolute(c) && !c.is_left_to_a_walk();
    fn positioned(c: &LayoutBox) -> bool {
        c.position != Position::Static && c.style.position != rustkit_css::Position::Static
    }
    fn walk(b: &LayoutBox, contained: bool, placed_here: &impl Fn(&LayoutBox) -> bool) -> bool {
        b.children.iter().any(|c| (placed_here(c) && !contained) || walk(c, contained || positioned(c), placed_here))
    }
    walk(b, positioned(b), &placed_here)
}

/// FLEX-MEMO: the key of a flex container's layout. Its inputs are the arguments
/// (`layout_flex_container_at`'s containing box, positioning box, used and resolved inner heights),
/// the box's own edges and the input state below it (`input_fingerprint`); a tag keeps the entries
/// apart from the block-children entries in the same box memo.
fn flex_key_with_inputs(
    b: &LayoutBox,
    container_box: &Dimensions,
    positioning_cb: Option<&Dimensions>,
    used_inner_height: Option<f32>,
    resolved: Option<f32>,
    percent_min: Option<f32>,
    inputs: u64,
) -> MemoKey {
    use std::hash::{Hash, Hasher};
    let mut h = crate::hashers::fingerprint_hasher();
    "flex".hash(&mut h);
    let d = container_box;
    hash_edges(&d.padding, &mut h);
    hash_edges(&d.border, &mut h);
    hash_edges(&d.margin, &mut h);
    hash_edges(&d.scrollbar, &mut h);
    d.content.width.to_bits().hash(&mut h);
    d.content.height.to_bits().hash(&mut h);
    // All the run reads of the positioning box: the height the insets give the container in it.
    positioning_cb.and_then(|cb| crate::flex::inset_definite_used_main(b, cb)).map(f32::to_bits).hash(&mut h);
    resolved.map(f32::to_bits).hash(&mut h);
    percent_min.map(f32::to_bits).hash(&mut h);
    // The flex algorithm places the items from the containing box's origin, and the outputs are
    // stored relative to the container's own content origin: where the two differ, the offset is an
    // input.
    let origin = (b.dimensions.content.x, b.dimensions.content.y);
    (d.content.x - origin.0).to_bits().hash(&mut h);
    (d.content.y - origin.1).to_bits().hash(&mut h);
    hash_edges(&b.dimensions.padding, &mut h);
    hash_edges(&b.dimensions.border, &mut h);
    hash_edges(&b.dimensions.margin, &mut h);
    // The run reads the container's own flag (`percent_height_computes_to_auto`: the definite-cross
    // test and step 12); `input_fingerprint` hashes only its descendants.
    b.percent_height_is_auto.hash(&mut h);
    MemoKey {
        width: container_box.content.width.to_bits(),
        definite_height: used_inner_height.map(f32::to_bits),
        edges: h.finish(),
        margin: MarginCollapseContext::new(),
        inputs,
        shares_floats: false,
    }
}

fn flex_key(
    b: &LayoutBox,
    container_box: &Dimensions,
    positioning_cb: Option<&Dimensions>,
    used_inner_height: Option<f32>,
    resolved: Option<f32>,
    percent_min: Option<f32>,
) -> MemoKey {
    flex_key_with_inputs(b, container_box, positioning_cb, used_inner_height, resolved, percent_min, input_fingerprint(b))
}

impl LayoutBox {
    /// FLEX-MEMO: a flex container's layout (`layout_flex_container_at`'s `run`), memoised as LAT21
    /// memoises block children. A container nested directly in flex containers is laid out again
    /// at each level's measuring passes with the same inputs (NewsSite: ~3,800 flex-container
    /// layouts per forced layout for at most ~330 containers), and those calls never reached the
    /// block-children memo. Same modes, same refusals (fixed or sticky
    /// descendants, a shared float context, tables), the container's own width and height restored
    /// with its descendants' outputs.
    pub(crate) fn flex_layout_memoised(
        &mut self,
        container_box: &Dimensions,
        positioning_cb: Option<&Dimensions>,
        used_inner_height: Option<f32>,
        resolved: Option<f32>,
        percent_min: Option<f32>,
        run: impl FnOnce(&mut LayoutBox),
    ) {
        let mode = memo_mode();
        if mode == MemoMode::Off
            || self.style.display.is_table()
            || self.context_floats.is_some()
            || !descendants_at_least(self, memo_min_subtree())
        {
            return run(self);
        }
        let epoch = EPOCH.with(|e| e.get());
        let mut memo = self
            .layout_memo
            .take()
            .filter(|m| m.epoch == epoch)
            .unwrap_or_else(|| BoxMemo::new_boxed(epoch));
        let escaped = *memo.abspos_escaped.get_or_insert_with(|| abspos_escapes(self));
        if escaped {
            self.layout_memo = Some(memo);
            return run(self);
        }
        let found = if memo.entries.is_empty() {
            None
        } else {
            let key = flex_key(self, container_box, positioning_cb, used_inner_height, resolved, percent_min);
            memo.entries.iter().position(|e| e.key == key)
        };
        let mut verify: Option<(Vec<BoxOutputs>, f32, f32)> = None;
        let mut predicted: Option<String> = None;
        match (found, mode) {
            (Some(i), MemoMode::On) => {
                if i > 0 {
                    memo.entries.swap(0, i);
                }
                let entry = &memo.entries[0];
                if restore(self, &entry.outputs) {
                    count_hit(entry.outputs.len());
                    self.dimensions.content.height = entry.end_height;
                    self.dimensions.content.width = entry.end_width;
                    self.layout_memo = Some(memo);
                    return;
                }
                memo.entries.remove(0);
                count_one(2);
            }
            (Some(i), MemoMode::Verify) => {
                let e = &memo.entries[i];
                // What the restore would leave, on a copy (as the block-children verify does): the
                // restore must write back every field the snapshot holds, and on small subtrees the
                // whole box is compared below, which catches a field the run writes and the
                // restore skips.
                let n = e.outputs.len();
                let mut probe = self.clone();
                if restore(&mut probe, &e.outputs) {
                    probe.dimensions.content.height = e.end_height;
                    probe.dimensions.content.width = e.end_width;
                    let back = snapshot(&probe);
                    assert!(
                        back.as_ref().is_some_and(|b| {
                            b.len() == n && b.iter().zip(&e.outputs).all(|(a, r)| a.close_to(r))
                        }),
                        "FLEX-MEMO layout memo verify: restoring the recorded flex layout does not reproduce it ({n} descendants)"
                    );
                    if n <= DEBUG_COMPARE_MAX {
                        predicted = Some(settled(&probe));
                    }
                }
                verify = Some((e.outputs.clone(), e.end_height, e.end_width));
            }
            _ => count_one(2),
        }
        run(self);
        // Entries a nested block-children layout of this box recorded during the run.
        if let Some(mut inner) = self.layout_memo.take().filter(|m| m.epoch == epoch) {
            for e in std::mem::take(&mut inner.entries) {
                if !memo.entries.iter().any(|m| m.key == e.key) {
                    memo.entries.push(e);
                }
            }
        }
        if let Some((outputs, h, w)) = verify {
            count_one(1);
            let ok = snapshot(self)
                .is_some_and(|a| a.len() == outputs.len() && a.iter().zip(&outputs).all(|(x, y)| x.close_to(y)))
                && close(self.dimensions.content.height, h)
                && close(self.dimensions.content.width, w);
            assert!(
                ok,
                "FLEX-MEMO layout memo verify: restoring the recorded flex layout would differ from laying it out ({} descendants)",
                outputs.len()
            );
            if let Some(predicted) = predicted {
                let actual = settled(self);
                assert!(
                    rounded(&predicted) == rounded(&actual),
                    "FLEX-MEMO layout memo verify: a field the snapshot does not hold differs\nrecorded: {:.1500}\n actual:   {:.1500}",
                    rounded(&predicted),
                    rounded(&actual)
                );
            }
        } else {
            let cap = memo.entries.first().map_or(self.children.len(), |e| e.outputs.len());
            match snapshot_and_fingerprint(self, cap) {
                Some((outputs, inputs)) => {
                    count_one(3);
                    let key = flex_key_with_inputs(
                        self,
                        container_box,
                        positioning_cb,
                        used_inner_height,
                        resolved,
                        percent_min,
                        inputs,
                    );
                    let mut entry =
                        MemoEntry::new(key, outputs, self.dimensions.content.height, MarginCollapseContext::new());
                    entry.end_width = self.dimensions.content.width;
                    memo.entries.retain(|e| e.key != entry.key);
                    memo.entries.insert(0, entry);
                }
                None => count_one(4),
            }
        }
        memo.entries.truncate(4);
        self.layout_memo = Some(memo);
    }
}
