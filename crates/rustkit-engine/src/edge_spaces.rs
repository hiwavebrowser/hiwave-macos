//! Collapsible spaces at the edges of lines and between inline boxes (css-text-3 §4.1.1, §4.1.2).
//!
//! A space at the edge of an inline box is on the line of the block around it: `<b>by </b>name`
//! reads "by name". An inline box therefore keeps its edge spaces when it is built, and the box
//! around it settles them: one of two spaces in a row stays, and none at a line's start or end.

use super::*;

/// What a space meets on one of its sides.
#[derive(Clone, Copy, PartialEq)]
enum Beside {
    /// A line's edge or a collapsible space: a collapsible space here goes.
    Open,
    Content,
}

fn collapsible(b: &LayoutBox) -> bool {
    !matches!(
        b.style.white_space,
        rustkit_css::WhiteSpace::Pre | rustkit_css::WhiteSpace::PreWrap | rustkit_css::WhiteSpace::BreakSpaces
            | rustkit_css::WhiteSpace::BreakSpacesNowrap
    )
}

/// Out-of-flow boxes and floats are not on the line: spaces collapse across them.
fn off_the_line(b: &LayoutBox) -> bool {
    // A generated text carries its pseudo-element's whole style.
    !matches!(b.box_type, BoxType::Text(_))
        && (matches!(b.style.position, rustkit_css::Position::Absolute | rustkit_css::Position::Fixed)
            || b.style.float != rustkit_css::Float::None)
}

/// An inline box whose content is on the lines of the box around it.
fn shares_lines(b: &LayoutBox) -> bool {
    matches!(b.box_type, BoxType::Inline) && b.style.display == rustkit_css::Display::Inline && !off_the_line(b)
}

fn space_or_content(space: bool) -> Beside {
    if space {
        Beside::Open
    } else {
        Beside::Content
    }
}

/// What `boxes` put on the line first; `None`: nothing.
fn first_on_the_line(boxes: &[LayoutBox]) -> Option<Beside> {
    boxes.iter().filter(|b| !off_the_line(b)).find_map(|b| match &b.box_type {
        BoxType::Text(t) if t.is_empty() => None,
        BoxType::Text(t) => Some(space_or_content(collapsible(b) && t.starts_with(' '))),
        _ if shares_lines(b) => first_on_the_line(&b.children),
        _ => Some(space_or_content(!Engine::is_inline_level_box(b))),
    })
}

/// What `boxes` put on the line last; `None`: nothing.
fn last_on_the_line(boxes: &[LayoutBox]) -> Option<Beside> {
    boxes.iter().rev().filter(|b| !off_the_line(b)).find_map(|b| match &b.box_type {
        BoxType::Text(t) if t.is_empty() => None,
        BoxType::Text(t) => Some(space_or_content(collapsible(b) && t.ends_with(' '))),
        _ if shares_lines(b) => last_on_the_line(&b.children),
        _ => Some(space_or_content(!Engine::is_inline_level_box(b))),
    })
}

/// Take the collapsible space at one edge of `b`, over each text it empties, until something
/// stands there. Answers whether something does, and whether a space went.
fn trim(b: &mut LayoutBox, start: bool) -> (bool, bool) {
    if off_the_line(b) {
        return (false, false);
    }
    if shares_lines(b) {
        let n = b.children.len();
        let (mut found, mut went) = (false, false);
        for i in 0..n {
            let at = if start { i } else { n - 1 - i };
            let (f, w) = trim(&mut b.children[at], start);
            went |= w;
            if f {
                found = true;
                break;
            }
        }
        if went && start {
            b.edge_spaces_taken.0 = true;
        } else if went {
            b.edge_spaces_taken.1 = true;
        }
        return (found, went);
    }
    let takes = collapsible(b);
    let BoxType::Text(t) = &mut b.box_type else {
        return (true, false);
    };
    // The collapsed space only: `trim_start()` also eats a following nbsp, which is content.
    let left = if start { t.trim_start_matches(' ') } else { t.trim_end_matches(' ') };
    if !takes || left.len() == t.len() {
        return (!t.is_empty(), false);
    }
    let (had, kept) = (t.chars().count(), left.chars().count());
    *t = left.to_string();
    b.keep_text_sources(if start { had - kept } else { 0 }, kept);
    (kept > 0, true)
}

/// Settle the spaces of one run of boxes between two edges. Answers whether any went.
fn settle_run(boxes: &mut [LayoutBox], edge: Beside) -> bool {
    let mut went = false;
    let mut before = edge;
    for b in boxes.iter_mut() {
        if before == Beside::Open {
            went |= trim(b, true).1;
        }
        before = last_on_the_line(std::slice::from_ref(b)).unwrap_or(before);
    }
    let mut after = edge;
    for b in boxes.iter_mut().rev() {
        if after == Beside::Open {
            went |= trim(b, false).1;
        }
        // A space here is not the line's edge: the pass above left none before it.
        after = first_on_the_line(std::slice::from_ref(b)).unwrap_or(after);
    }
    went
}

/// Whether `b` goes: a text nothing is left of, or an inline box that held only those.
fn is_emptied(b: &mut LayoutBox, dropped: &mut Vec<LayoutBox>) -> bool {
    if !shares_lines(b) {
        return matches!(&b.box_type, BoxType::Text(t) if t.is_empty());
    }
    let had = (b.children.len(), dropped.len());
    drop_emptied(&mut b.children, dropped);
    (b.children.len(), dropped.len()) != had && !Engine::has_content_children(b)
        && !Engine::has_visible_styling(&b.style)
        && !holds_a_space(b)
        && !b.only_anchors()
}

/// Take out the texts nothing is left of, and the inline boxes that held only those, which join
/// `dropped`. What such an inline positioned out of the flow stays, as for any dropped inline; so
/// does a positioned inline that is left with only such boxes: it is their containing block.
fn drop_emptied(boxes: &mut Vec<LayoutBox>, dropped: &mut Vec<LayoutBox>) {
    let Some(first) = boxes.iter_mut().position(|b| is_emptied(b, dropped)) else {
        return;
    };
    // One pass over the rest: a list has a space to take out between any two of its items.
    for (i, mut b) in boxes.split_off(first).into_iter().enumerate() {
        if i > 0 && !is_emptied(&mut b, dropped) {
            boxes.push(b);
        } else if !matches!(b.box_type, BoxType::Text(_)) {
            boxes.extend(std::mem::take(&mut b.children).into_iter().filter(|child| {
                matches!(child.position, rustkit_layout::Position::Absolute | rustkit_layout::Position::Fixed)
                    || child.only_anchors()
            }));
            dropped.push(b);
        }
    }
}

/// Settle the spaces among `parent`'s children, just built. An inline box (and a `display:
/// contents` one, which hands its children on) leaves its own first and last space to the box
/// around it. Answers the inline boxes that are dropped: they held only a space that went.
pub(crate) fn settle(parent: &mut LayoutBox) -> Vec<LayoutBox> {
    let mut dropped = Vec::new();
    let display = parent.style.display;
    if parent.style.is_webkit_flexbox() {
        // Its inline children share lines, but white space alone makes no box there and takes no
        // space from its neighbours: `<i>a</i> <i> b</i>` reads "a b" (Chrome 148).
        parent.children.retain(|c| {
            !(collapsible(c) && matches!(&c.box_type, BoxType::Text(t) if t.chars().all(|c| c == ' ')))
        });
    }
    let went = if parent.style.blockifies_children() {
        // Each child is an item of its own (a text is one in an anonymous box), and stays one.
        for child in &mut parent.children {
            if settle_run(std::slice::from_mut(child), Beside::Open) {
                drop_emptied(&mut child.children, &mut dropped);
            }
        }
        false
    } else {
        let hands_on = shares_lines(parent) || display == rustkit_css::Display::Contents;
        settle_run(&mut parent.children, if hands_on { Beside::Content } else { Beside::Open })
    };
    if went {
        drop_emptied(&mut parent.children, &mut dropped);
    } else {
        parent.children.retain(|c| !matches!(&c.box_type, BoxType::Text(t) if t.is_empty()));
    }
    dropped
}

/// Whether an inline box with nothing else in it holds a space the box around it may need.
pub(crate) fn holds_a_space(b: &LayoutBox) -> bool {
    shares_lines(b) && first_on_the_line(&b.children).is_some()
}

/// A word that goes on behind an empty inline stays in one run of text, so that no line breaks inside it, and so does
/// text that does not wrap: the empty inline goes in front of the run. (Chrome has it where the text is parted; its
/// place on the line differs by that.)
pub(crate) fn keep_words_whole(boxes: &mut [LayoutBox]) {
    let mut word = None;
    for i in 0..boxes.len() {
        let b = &boxes[i];
        let BoxType::Text(text) = &b.box_type else {
            if !b.is_empty_inline() {
                word = None;
            }
            continue;
        };
        let parted = |&w: &usize| {
            w + 1 < i && boxes[w].link_href == b.link_href && boxes[w].style == b.style
        };
        // What parts two runs: a space where text wraps, but no no-break space; else only a line break.
        let parts = |c: char| {
            c == '\n' || b.style.white_space.wraps() && c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}')
        };
        let (ends_in_word, parted) = (
            !text.is_empty() && !text.ends_with(parts),
            word.filter(|_| !text.starts_with(parts)).filter(parted),
        );
        if let Some(w) = parted {
            boxes[w..i].rotate_left(1);
        }
        word = ends_in_word.then_some(i);
    }
}

/// An inline box's edges before the box around it took any space from them: whether it put
/// anything on the line, whether that was only a space, and whether it had one at each edge.
fn raw_edges(b: &LayoutBox) -> (bool, bool, bool, bool) {
    let (start_went, end_went) = b.edge_spaces_taken;
    let first = first_on_the_line(&b.children);
    let start = start_went || first == Some(Beside::Open);
    let end = end_went || last_on_the_line(&b.children) == Some(Beside::Open);
    let content = Engine::has_content_children(b);
    (first.is_some() || start_went || end_went, !content && (start || end), start, end)
}

/// Give `fresh`, an element built alone, the edges `kept`, its box in a tree, was given by the
/// boxes around it. Answers the inline boxes that are dropped, as `settle` does. `None`: its own
/// edges are not what they were, so the spaces of its neighbours may change too and only a full
/// build can tell.
pub(crate) fn settle_as(fresh: &mut LayoutBox, kept: &LayoutBox) -> Option<Vec<LayoutBox>> {
    let mut dropped = Vec::new();
    match (shares_lines(fresh), shares_lines(kept)) {
        (false, false) => return Some(dropped),
        (true, true) => {}
        _ => return None,
    }
    // Its neighbours on the line, and where it stands among them, hang on this.
    if (fresh.is_off_the_line(), fresh.is_empty_inline()) != (kept.is_off_the_line(), kept.is_empty_inline()) {
        return None;
    }
    let (f, k) = (raw_edges(fresh), raw_edges(kept));
    if (f.0, f.1) != (k.0, k.1) || (!f.1 && (f.2, f.3) != (k.2, k.3)) {
        return None;
    }
    let mut went = false;
    if kept.edge_spaces_taken.0 {
        went |= trim(fresh, true).1;
    }
    if kept.edge_spaces_taken.1 {
        went |= trim(fresh, false).1;
    }
    if went {
        drop_emptied(&mut fresh.children, &mut dropped);
    }
    Some(dropped)
}

impl layout_ctx::LayoutCtx {
    /// `settle_as` in a splice, noting the style of what is dropped. `false`: a full build is due.
    pub(crate) fn settle_spliced(&self, fresh: &mut LayoutBox, kept: &LayoutBox) -> bool {
        let Some(dropped) = settle_as(fresh, kept) else {
            return false;
        };
        for gone in &dropped {
            self.note_boxless_style(gone, Some(&fresh.style));
        }
        true
    }
}

/// `settle_as` for each of `roots` in builds of a pointer restyle, whose boxes are in `laid`.
/// Answers each root of the last build with the inline boxes it dropped.
pub(crate) fn settle_builds_as(
    builds: &mut [HashMap<usize, LayoutBox>], roots: &[usize], laid: &LayoutBox,
) -> Vec<(usize, Vec<LayoutBox>)> {
    let mut dropped = Vec::new();
    let has_edge_space = |b: &LayoutBox| {
        shares_lines(b)
            && [first_on_the_line(&b.children), last_on_the_line(&b.children)].contains(&Some(Beside::Open))
    };
    for root in roots {
        // Most roots have none, and finding a laid-out box walks the page.
        if !builds.iter().any(|build| build.get(root).is_some_and(has_edge_space)) {
            continue;
        }
        if let Some(kept) = box_of_node(laid, *root) {
            let mut gone = Vec::new();
            for fresh in builds.iter_mut().filter_map(|build| build.get_mut(root)) {
                gone = settle_as(fresh, kept).unwrap_or_default();
            }
            if !gone.is_empty() {
                dropped.push((*root, gone));
            }
        }
    }
    dropped
}

/// Whether a box moved onto or off the line of its parent.
pub(crate) fn left_or_joined_a_line(kept: &LayoutBox, fresh: &LayoutBox) -> bool {
    off_the_line(kept) != off_the_line(fresh)
}

/// Whether the parent of `root`'s box has lines, whose spaces are settled anew when `root` leaves
/// or joins one.
pub(crate) fn beside_a_line(tree: &LayoutBox, document: &Document, root: usize) -> bool {
    let parent = document.get_node(rustkit_dom::NodeId::new(root)).and_then(|n| flat_parent(&n));
    let parent = parent.and_then(|p| box_of_node(tree, p.id.raw()));
    parent.is_none_or(|p| p.children.iter().any(Engine::is_inline_level_box))
}
