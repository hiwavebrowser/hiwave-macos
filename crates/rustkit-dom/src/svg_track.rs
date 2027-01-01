//! Per-node SVG/style impact tracking and scoped generations (`svg_generation`, `style_generation`).
//!
//! Non-SVG mutations (e.g. toggling or inserting `<li>` rows in a list that holds no `<svg>` and
//! no `<style>`/`<link>`) leave `svg_generation()` and `style_generation()` unchanged so the
//! engine's inline SVG pre-pass and `<style>`/`<link>` tag lookups stay O(1) cache hits.

use super::{Node, NodeType};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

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
    /// The writes `note_named` counted.
    static NAMED_WRITES: Cell<u64> = const { Cell::new(0) };
    static FOLLOWED: RefCell<Option<Followed>> = const { RefCell::new(None) };
}

/// The names somebody asks about ([`follow_names`]), each with the mutation generation of the last write that changed it.
#[derive(Default)]
struct Followed {
    attributes: HashMap<String, u64>,
    classes: HashMap<String, u64>,
    sets: Vec<Weak<HashSet<String>>>,
}

/// How many names are followed at a time.
const NAMES: usize = 4096;

/// From how many sets of names on the ones that are gone are looked for.
const SETS: usize = 64;

/// The length in bytes of a `class` from which on its tokens are looked up in a set.
const LONG_LIST: usize = 512;

impl Followed {
    /// The place of `name` (`written_since` says how it is spelt), and the name there.
    fn place<'a>(&mut self, name: &'a str) -> (&mut HashMap<String, u64>, &'a str) {
        match name.strip_prefix('.') {
            Some(class) => (&mut self.classes, class),
            None => (&mut self.attributes, name),
        }
    }

    /// How many names there are with `names`.
    fn len_with(&mut self, names: &HashSet<String>) -> usize {
        let new = names.iter().filter(|name| {
            let (place, name) = self.place(name);
            !place.contains_key(name)
        });
        let new = new.count();
        self.attributes.len() + self.classes.len() + new
    }

    fn add(&mut self, names: &HashSet<String>) {
        for name in names {
            let (place, name) = self.place(name);
            place.entry(name.to_string()).or_insert(0);
        }
    }

    /// Let go of what no set names any more.
    fn sweep(&mut self) {
        self.sets.retain(|set| set.strong_count() > 0);
        let sets: Vec<_> = self.sets.iter().filter_map(Weak::upgrade).collect();
        self.attributes.retain(|name, _| sets.iter().any(|set| set.contains(name)));
        self.classes.retain(|name, _| sets.iter().any(|set| set.contains(&format!(".{name}"))));
    }

    /// `name`, as written, was changed by the write of `generation`.
    fn wrote(place: &mut HashMap<String, u64>, name: &str, generation: u64) {
        let known = match name.bytes().any(|b| b.is_ascii_uppercase()) {
            true => place.get_mut(&name.to_ascii_lowercase()),
            false => place.get_mut(name),
        };
        if let Some(at) = known {
            *at = generation;
        }
    }
}

/// From now on [`written_since`] can be asked about these names, for as long as `names` lives. `false`: there are too
/// many of them.
pub fn follow_names(names: &Rc<HashSet<String>>) -> bool {
    FOLLOWED.with(|followed| {
        let mut followed = followed.borrow_mut();
        let followed = followed.get_or_insert_with(Followed::default);
        if followed.sets.len() >= SETS || followed.len_with(names) > NAMES {
            followed.sweep();
        }
        if followed.len_with(names) > NAMES {
            return false;
        }
        followed.add(names);
        followed.sets.push(Rc::downgrade(names));
        true
    })
}

/// Bumps at every write but those [`written_since`] can be asked about: a change to an element's
/// attributes, or of one text to another, with no svg and no `<style>`/`<link>` in the element or around it.
pub fn unnamed_generation() -> u64 {
    super::mutation_generation().wrapping_sub(NAMED_WRITES.with(Cell::get))
}

/// Whether such a write has changed `name` since the mutation generation was `since`: an attribute's name in
/// lower case, or `.token` for a class that came or went. `true` for a name nobody follows.
pub fn written_since(name: &str, since: u64) -> bool {
    FOLLOWED.with(|followed| {
        let mut followed = followed.borrow_mut();
        let Some(followed) = followed.as_mut() else { return true };
        let (place, name) = followed.place(name);
        place.get(name).is_none_or(|at| *at > since)
    })
}

/// Count the write that turned `old` into `new`, for which the mutation generation has moved, if it can be
/// told by names. While nobody follows any, every write is unnamed, and costs nothing here.
fn note_named(old: &NodeType, new: &NodeType) {
    FOLLOWED.with(|followed| {
        let mut followed = followed.borrow_mut();
        let Some(followed) = followed.as_mut() else { return };
        let at = super::mutation_generation();
        match (old, new) {
            (
                NodeType::Element { tag_name, namespace, attributes: was, .. },
                NodeType::Element { tag_name: tag, namespace: ns, attributes: now, .. },
            ) if tag_name == tag && namespace == ns => {
                let mut changed = |name: &str| {
                    Followed::wrote(&mut followed.attributes, name, at);
                    if name.eq_ignore_ascii_case("class") && !followed.classes.is_empty() {
                        let classes = |map: &crate::AttrMap| map.get(name).cloned().unwrap_or_default();
                        let (was, now) = (classes(was), classes(now));
                        // Compared as written: outside quirks mode a class is another in another case.
                        let lost = |these: &str, those: &str, followed: &mut HashMap<String, u64>| {
                            // A long list is asked as a set: token by token it would take the square of its length.
                            let many: Option<HashSet<&str>> = (those.len() > LONG_LIST).then(|| those.split_ascii_whitespace().collect());
                            for token in these.split_ascii_whitespace() {
                                let stays = match &many {
                                    Some(those) => those.contains(token),
                                    None => those.split_ascii_whitespace().any(|t| t == token),
                                };
                                if !stays {
                                    Followed::wrote(followed, token, at);
                                }
                            }
                        };
                        lost(&was, &now, &mut followed.classes);
                        lost(&now, &was, &mut followed.classes);
                    }
                };
                // A write leaves the others where they are, before and after it: only what lies between is looked up.
                let (mut a, mut b) = (was.iter().peekable(), now.iter().peekable());
                while a.peek().is_some() && a.peek() == b.peek() {
                    (a.next(), b.next());
                }
                let (mut a, mut b): (Vec<_>, Vec<_>) = (a.collect(), b.collect());
                while a.last().is_some() && a.last() == b.last() {
                    (a.pop(), b.pop());
                }
                for (name, value) in a {
                    if now.get(name) != Some(value) {
                        changed(name);
                    }
                }
                for (name, _) in b {
                    if !was.contains_key(name) {
                        changed(name);
                    }
                }
            }
            // An empty text is none to `:empty`.
            (NodeType::Text(was), NodeType::Text(now)) if was.is_empty() == now.is_empty() => {}
            _ => return,
        }
        NAMED_WRITES.with(|n| n.set(n.get().wrapping_add(1)));
    });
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
        note_named(&old.node_type, &new.node_type);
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
