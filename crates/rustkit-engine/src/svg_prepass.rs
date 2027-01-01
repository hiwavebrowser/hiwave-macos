//! What the inline svg pre-pass keeps between builds (LAT4b).
//!
//! Before every build, each inline `<svg>` is serialized (with the
//! `<symbol>`s its `<use>`s name from elsewhere in the page) and hashed into
//! the key its parsed document is cached under, and the author paint
//! declarations of every svg element are matched from every rule of every
//! sheet. The symbols were found by walking the whole document once per
//! icon, and the box build serialized every icon a second time, so a
//! sprite-icon page paid icons x nodes on every relayout, a hover
//! restyle's included.
//!
//! Kept here, per layout context (the svg custom-property fold cache is per thread, keyed by node,
//! swept of dead nodes once per doubling and emptied by `clear_custom` when a document is replaced):
//! - an id index per tree root, built once per DOM mutation generation
//!   (`rustkit_dom::mutation_generation`), so a `<use>` resolves with one
//!   lookup;
//! - per inline `<svg>` element, its cache key and the nodes its markup was
//!   made from (the svg's subtree and every referenced subtree, with each
//!   node's author paint style). With the DOM and the paint map unchanged
//!   the key is taken as it is; after a DOM change the nodes are collected
//!   again (the svg's own subtrees, not the document) and compared, and the
//!   markup is serialized again only when they differ. A node's data is not
//!   interior-mutable (an attribute or text change replaces the node), so
//!   equal node pointers in equal order mean equal markup;
//! - the author paint map per document, keyed by the DOM generation, the
//!   view's `<link>` sheet list and the viewport (`<style>` text and adopted
//!   sheets are DOM, so they move the generation);
//! - the last whole pass: with the document, the generation and the paint
//!   map unchanged, the pre-pass does nothing at all.
//!
//! Weak pointers are kept, never strong ones: a `Weak` keeps its
//! allocation, so a pointer compared here cannot have been reused by
//! another node, and it keeps nothing of the node's contents alive.

use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use rustkit_css::Stylesheet;
use rustkit_dom::Node;

use crate::{SvgPaintRules, SvgPaintStyle};
use rustkit_css::CustomProperties;
use rustkit_dom::AttrMap;
use std::cell::RefCell;
use std::sync::Arc;

/// SVG-CUSTOM-PROPS-MEMO: what an svg `var()` read folded for one element, kept across passes.
/// The DOM generation moves with every script write anywhere, so a memo keyed on it was dropped
/// each turn; this one is checked per element instead: the node is the same, its attributes are
/// the same, it was folded under the same custom-property rules, and its parent's fold is the
/// one it was folded from. `stamp` names one fold (a refolded ancestor gets a new one, though
/// the folded value may be the same `Arc`), so a change anywhere above reaches every element
/// under it. Only for rules that read nothing but an element and its ancestors
/// (`SvgPaintRules::vars_local`).
/// A rule that reads more than siblings (by order) that matched an element, and the specificity of the
/// selector-list member that matched it: which member does can change the winner.
pub(crate) type Reading = (usize, (usize, usize, usize));

struct CustomEntry {
    node: Weak<Node>,
    attrs: AttrMap,
    rules: u64,
    /// The rules that read more than siblings (`SvgPaintRules::opaque_vars`, by order) that matched it.
    reading: Vec<Reading>,
    /// The attributes of its siblings and of its own children (`neighbourhood`).
    sig: u64,
    parent: u64,
    stamp: u64,
    result: Arc<CustomProperties>,
}

#[derive(Default)]
struct CustomMemo {
    entries: HashMap<usize, CustomEntry>,
    next: u64,
    /// The size at which dead nodes' entries are next swept: twice what survived the last sweep.
    sweep_at: usize,
}

/// The fewest entries before the first sweep for dead nodes.
const SWEEP_FLOOR: usize = 8192;

#[cfg(test)]
thread_local! {
    static PRUNES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many nodes the fold cache holds (tests).
#[cfg(test)]
pub(crate) fn custom_entries() -> usize {
    CUSTOM.with(|m| m.borrow().entries.len())
}

/// How many full scans of the fold cache this thread has made (tests).
#[cfg(test)]
pub(crate) fn custom_prunes() -> usize {
    PRUNES.with(std::cell::Cell::get)
}

thread_local! {
    static CUSTOM: RefCell<CustomMemo> = RefCell::new(CustomMemo::default());
    static RULES_IDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// The element state the last paint pass matched against, and a number that moves when it does.
    static STATE: RefCell<(Option<crate::SvgElementState>, u64)> = const { RefCell::new((None, 0)) };
}

/// The paint pass is about to match against `state`.
pub(crate) fn note_state(state: &crate::SvgElementState) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.0.as_ref() != Some(state) {
            *s = (Some(state.clone()), s.1 + 1);
        }
    });
}

/// A number that moves whenever the element state a paint pass matched against does.
pub(crate) fn state_epoch() -> u64 {
    STATE.with(|s| s.borrow().1)
}

thread_local! {
    /// Per DOM generation: a hash of each element's children (by node), as `neighbourhood` asks.
    static CHILD_SIGS: RefCell<(u64, HashMap<usize, u64>)> = RefCell::new((0, HashMap::new()));
}

fn children_sig(node: &Rc<Node>) -> u64 {
    use std::hash::{Hash, Hasher};
    let gen = rustkit_dom::mutation_generation();
    let at = Rc::as_ptr(node) as usize;
    if let Some(known) = CHILD_SIGS.with(|c| {
        let c = c.borrow();
        (c.0 == gen).then(|| c.1.get(&at).copied()).flatten()
    }) {
        return known;
    }
    let mut h = rustkit_layout::hashers::fingerprint_hasher();
    for child in node.borrow_children().iter() {
        (Rc::as_ptr(child) as usize).hash(&mut h);
        if let rustkit_dom::NodeType::Element { tag_name, attributes, .. } = &child.node_type {
            tag_name.hash(&mut h);
            for (name, value) in attributes.iter() {
                name.hash(&mut h);
                value.hash(&mut h);
            }
        }
    }
    let sig = h.finish();
    CHILD_SIGS.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != gen {
            *c = (gen, HashMap::new());
        }
        c.1.insert(at, sig);
    });
    sig
}

/// What a rule that reads siblings, or the children of an element, can see of `node`: its
/// siblings and its own children, with their attributes.
pub(crate) fn neighbourhood(node: &Rc<Node>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustkit_layout::hashers::fingerprint_hasher();
    node.parent().map(|p| children_sig(&p)).hash(&mut h);
    children_sig(node).hash(&mut h);
    h.finish()
}

/// A new document: the fold cache's entries (and the sibling signatures) belong to the old one.
pub(crate) fn clear_custom() {
    CUSTOM.with(|m| *m.borrow_mut() = CustomMemo::default());
    CHILD_SIGS.with(|c| *c.borrow_mut() = (0, HashMap::new()));
    STATE.with(|s| *s.borrow_mut() = (None, 0));
}

/// A number no other set of paint rules on this thread has.
pub(crate) fn next_rules_id() -> u64 {
    RULES_IDS.with(|c| {
        c.set(c.get() + 1);
        c.get()
    })
}

/// The stamp of `node`'s kept fold, if it has one.
pub(crate) fn custom_stamp(node: &Rc<Node>) -> Option<u64> {
    CUSTOM.with(|m| {
        let m = m.borrow();
        let e = m.entries.get(&(Rc::as_ptr(node) as usize))?;
        std::ptr::eq(e.node.as_ptr(), Rc::as_ptr(node)).then_some(e.stamp)
    })
}

/// The kept fold of `node` if it is still the one `attrs`, `rules` and `parent` would give.
pub(crate) fn custom_kept(
    node: &Rc<Node>,
    attrs: &AttrMap,
    rules: u64,
    reading: &[Reading],
    sig: u64,
    parent: u64,
) -> Option<(u64, Arc<CustomProperties>)> {
    CUSTOM.with(|m| {
        let m = m.borrow();
        let e = m.entries.get(&(Rc::as_ptr(node) as usize))?;
        let same = std::ptr::eq(e.node.as_ptr(), Rc::as_ptr(node))
            && e.rules == rules
            && e.parent == parent
            && e.reading == reading
            && e.sig == sig
            && e.attrs == *attrs;
        same.then(|| (e.stamp, e.result.clone()))
    })
}

/// Keep `result` as `node`'s fold; the new stamp.
pub(crate) fn custom_keep(
    node: &Rc<Node>,
    attrs: &AttrMap,
    rules: u64,
    reading: Vec<Reading>,
    sig: u64,
    parent: u64,
    result: Arc<CustomProperties>,
) -> u64 {
    CUSTOM.with(|m| {
        let mut m = m.borrow_mut();
        m.next += 1;
        let stamp = m.next;
        if m.entries.len() >= m.sweep_at.max(SWEEP_FLOOR) {
            m.entries.retain(|_, e| e.node.strong_count() > 0);
            m.sweep_at = m.entries.len() * 2;
            #[cfg(test)]
            PRUNES.with(|p| p.set(p.get() + 1));
        }
        m.entries.insert(
            Rc::as_ptr(node) as usize,
            CustomEntry { node: Rc::downgrade(node), attrs: attrs.clone(), rules, reading, sig, parent, stamp, result },
        );
        stamp
    })
}

pub(crate) type PaintMap = HashMap<usize, SvgPaintStyle>;

/// What a `<svg>`'s markup is made of: the svg, then (when any `<use>`
/// names an id it does not define itself) a trailing `<defs>` holding
/// every element so named, followed through nested `<use>`s.
pub(crate) struct SvgParts {
    /// The svg first, then each referenced element in markup order.
    pub(crate) roots: Vec<Rc<Node>>,
    /// Whether the markup ends with a `<defs>` (also an empty one, when
    /// nothing named resolves).
    pub(crate) defs: bool,
    /// Every node of every root's subtree, in the order they were walked.
    pub(crate) nodes: Vec<Rc<Node>>,
}

/// Only the elements rustkit-svg can instantiate are `<use>` targets: an id
/// naming an HTML container would serialize its whole subtree into the
/// markup (and the key) to paint nothing.
pub(crate) const REFERABLE: &[&str] = &[
    "symbol", "g", "svg", "use", "rect", "circle", "ellipse", "line", "path", "polyline", "polygon", "text",
];

fn walk(node: &Rc<Node>, f: &mut impl FnMut(&Rc<Node>)) {
    f(node);
    for child in node.borrow_children().iter() {
        walk(child, f);
    }
}

/// The root of the tree `node` is in: the document, a shadow root, or a
/// detached subtree's top.
pub(crate) fn tree_root(node: &Rc<Node>) -> Rc<Node> {
    let mut root = node.clone();
    while let Some(parent) = root.parent() {
        root = parent;
    }
    root
}

/// The first referable element (tree order) carrying each id under `root`.
pub(crate) fn id_index(root: &Rc<Node>) -> HashMap<String, Weak<Node>> {
    let mut by_id: HashMap<String, Weak<Node>> = HashMap::new();
    walk(root, &mut |n| {
        if let Some(id) = n.get_attribute("id") {
            if n.tag_name().is_some_and(|t| REFERABLE.iter().any(|r| t.eq_ignore_ascii_case(r))) {
                by_id.entry(id.to_string()).or_insert_with(|| Rc::downgrade(n));
            }
        }
    });
    by_id
}

/// `svg`'s parts, with `resolve` naming the element an id refers to.
pub(crate) fn svg_parts(svg: &Rc<Node>, resolve: &mut dyn FnMut(&str) -> Option<Rc<Node>>) -> SvgParts {
    fn references(
        node: &Rc<Node>,
        defined: &mut HashSet<String>,
        wanted: &mut Vec<String>,
        nodes: &mut Vec<Rc<Node>>,
    ) {
        walk(node, &mut |n| {
            nodes.push(n.clone());
            if let Some(id) = n.get_attribute("id") {
                defined.insert(id.to_string());
            }
            if n.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("use")) {
                let href = n.get_attribute("href").or_else(|| n.get_attribute("xlink:href"));
                if let Some(id) = href.and_then(|h| h.trim().strip_prefix('#')) {
                    wanted.push(id.to_string());
                }
            }
        });
    }
    let mut nodes = Vec::new();
    let mut defined = HashSet::new();
    let mut wanted = Vec::new();
    references(svg, &mut defined, &mut wanted, &mut nodes);
    wanted.retain(|id| !defined.contains(id));
    let mut roots = vec![svg.clone()];
    if wanted.is_empty() {
        return SvgParts { roots, defs: false, nodes };
    }
    // A referenced symbol may itself `<use>` another one: follow those
    // too, each id once.
    while let Some(id) = wanted.pop() {
        if !defined.insert(id.clone()) {
            continue;
        }
        if let Some(target) = resolve(&id) {
            let mut nested = Vec::new();
            references(&target, &mut defined, &mut nested, &mut nodes);
            roots.push(target);
            wanted.extend(nested.into_iter().filter(|n| !defined.contains(n)));
        }
    }
    SvgParts { roots, defs: true, nodes }
}

/// One inline `<svg>`'s cache key and what it was made from.
struct Entry {
    gen: u64,
    paint: Weak<PaintMap>,
    nodes: Vec<(Weak<Node>, Option<SvgPaintStyle>)>,
    key: String,
}

impl Entry {
    fn made_from(&self, nodes: &[Rc<Node>], paint: &PaintMap) -> bool {
        self.nodes.len() == nodes.len()
            && self.nodes.iter().zip(nodes).all(|((was, style), now)| {
                std::ptr::eq(was.as_ptr(), Rc::as_ptr(now)) && style.as_ref() == paint.get(&now.id.raw())
            })
    }
}

/// The DOM's write counts at one time.
#[derive(Clone, Copy)]
pub(crate) struct Moment {
    all: u64,
    svg: u64,
    unnamed: u64,
}

impl Moment {
    pub(crate) fn now() -> Self {
        Moment {
            all: rustkit_dom::mutation_generation(),
            svg: rustkit_dom::svg_generation(),
            unnamed: rustkit_dom::unnamed_generation(),
        }
    }
}

/// The writes that can change a paint map.
#[derive(Clone)]
pub(crate) enum Follows {
    /// Those in an svg or at an element around one: the rules read nothing else.
    Svgs,
    /// Those, every change of the tree, and these names (`selector_reads`) anywhere: some rules read siblings
    /// or other parts of the page, and this is what they name there.
    Names(Rc<HashSet<String>>),
    Everything,
}

impl Follows {
    /// What a map made with rules of these `selectors` follows.
    pub(crate) fn of<'a>(mut selectors: impl Iterator<Item = &'a str>) -> Self {
        let mut names = HashSet::new();
        match selectors.find(|selector| !selector_reads(selector, &mut names)) {
            Some(selector) => {
                tracing::debug!(selector, "The svg paint map follows every write");
                Follows::Everything
            }
            None => {
                let names = Rc::new(names);
                match rustkit_dom::follow_names(&names) {
                    true => Follows::Names(names),
                    false => Follows::Everything,
                }
            }
        }
    }
}

/// The attributes and classes `selector` reads (as `rustkit_dom::written_since` names them), added to `names`.
/// `false`: it has a pseudo-class whose answer hangs on something else. The tree itself is not named, nor the
/// states of `SvgElementState`.
pub(crate) fn selector_reads(selector: &str, names: &mut HashSet<String>) -> bool {
    fn ident<'a>(text: &'a str, at: &mut usize) -> &'a str {
        let from = *at;
        let len = text[from..].find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()));
        *at = len.map_or(text.len(), |len| from + len);
        &text[from..*at]
    }
    // An escaped name is not read here: any class, any id.
    if selector.contains('\\') {
        names.insert("class".into());
    }
    let mut at = 0;
    while let Some(c) = selector[at..].chars().next() {
        at += c.len_utf8();
        match c {
            '.' => {
                let class = ident(selector, &mut at);
                names.insert(format!(".{}", class.to_ascii_lowercase()));
            }
            '#' => {
                names.insert("id".into());
            }
            '[' => {
                at += selector[at..].len() - selector[at..].trim_start().len();
                let name = ident(selector, &mut at);
                if name.is_empty() || selector[at..].starts_with(['|', '\\']) {
                    return false;
                }
                names.insert(name.to_ascii_lowercase());
                // The value, in which nothing is a selector.
                let mut quote = None;
                loop {
                    let Some(c) = selector[at..].chars().next() else { return false };
                    at += c.len_utf8();
                    match (c, quote) {
                        ('\\', _) => at += selector[at..].chars().next().map_or(0, char::len_utf8),
                        ('"' | '\'', None) => quote = Some(c),
                        (c, Some(q)) if c == q => quote = None,
                        (']', None) => break,
                        _ => {}
                    }
                }
            }
            ':' => {
                if selector[at..].starts_with(':') {
                    // A pseudo-element.
                    at += 1;
                    ident(selector, &mut at);
                    continue;
                }
                let pseudo = ident(selector, &mut at).to_ascii_lowercase();
                let reads: &[&str] = match pseudo.as_str() {
                    "not" | "is" | "where" | "has" | "root" | "empty" | "defined" | "before" | "after" | "hover" | "active"
                    | "focus" | "focus-within" | "focus-visible" | "first-child" | "last-child" | "only-child"
                    | "first-of-type" | "last-of-type" | "only-of-type" | "nth-child" | "nth-last-child"
                    | "nth-of-type" | "nth-last-of-type" => &[],
                    "disabled" | "enabled" => &["disabled"],
                    "checked" => &["checked", "selected", "type"],
                    "link" | "any-link" | "visited" => &["href"],
                    "required" | "optional" => &["required"],
                    _ => return false,
                };
                names.extend(reads.iter().map(|name| name.to_string()));
            }
            _ => {}
        }
    }
    true
}

/// The author paint map's inputs besides the document's own tree.
pub(crate) struct PaintKey {
    /// When the map was worked out, and which writes since then it has to follow.
    pub(crate) at: Moment,
    pub(crate) follows: Follows,
    pub(crate) external: Weak<Vec<Stylesheet>>,
    /// Width, height and page zoom, as bits.
    pub(crate) viewport: Option<(u32, u32, u32)>,
    pub(crate) javascript_enabled: bool,
    /// CH2.E19: the element state the paint rules read (hover, active,
    /// focus, checkedness), when they read any (`SvgPaintRules::reads_state`).
    pub(crate) state: Option<crate::SvgElementState>,
}

impl PaintKey {
    /// Whether the map this key is for is the one `other`, made now, asks for.
    fn same(&self, other: &PaintKey) -> bool {
        self.same_but_state(other) && self.state == other.state
    }

    fn same_but_state(&self, other: &PaintKey) -> bool {
        let (was, now) = (self.at, other.at);
        let unwritten = match &self.follows {
            Follows::Svgs => was.svg == now.svg,
            Follows::Names(names) => {
                was.svg == now.svg
                    && was.unnamed == now.unnamed
                    && (was.all == now.all || !names.iter().any(|name| rustkit_dom::written_since(name, was.all)))
            }
            Follows::Everything => was.all == now.all,
        };
        unwritten
            && std::ptr::eq(self.external.as_ptr(), other.external.as_ptr())
            && self.viewport == other.viewport
            && self.javascript_enabled == other.javascript_enabled
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: `Some((checked, wrong))` has every kept paint map compared with one worked out from nothing.
    pub(crate) static KEPT_CHECKED: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn check_kept(lctx: &crate::layout_ctx::LayoutCtx, kept: &PaintMap, fresh: impl FnOnce() -> PaintMap) {
    let Some((checked, wrong)) = KEPT_CHECKED.with(std::cell::Cell::get) else { return };
    let maps = crate::SVG_PAINT_MAPS.with(std::cell::Cell::get);
    let prepass = lctx.svg_prepass.replace(Default::default());
    clear_custom();
    let fresh = fresh();
    lctx.svg_prepass.replace(prepass);
    crate::SVG_PAINT_MAPS.with(|n| n.set(maps));
    // An entry that says nothing is as good as none.
    let empty = SvgPaintStyle::default();
    let differ = kept.keys().chain(fresh.keys()).find(|k| kept.get(k).unwrap_or(&empty) != fresh.get(k).unwrap_or(&empty));
    if let Some(node) = differ {
        eprintln!("SVG-MAP-DIFF node {node}: kept {:?}, now {:?}", kept.get(node), fresh.get(node));
    }
    KEPT_CHECKED.with(|c| c.set(Some((checked + 1, wrong + usize::from(differ.is_some())))));
}

/// SVG-PAINT-TWO-STATES: how many paint maps a document keeps. A pointer restyle reads the state
/// it goes to, the one it comes from and the one it goes to again (`repaint_restyled`).
const PAINT_KEPT: usize = 2;

#[derive(Default)]
pub(crate) struct SvgPrepass {
    /// The generation `indexes` were built at; any DOM change clears them.
    index_gen: u64,
    /// Per tree root (by pointer): the root and its id index.
    indexes: HashMap<usize, (Weak<Node>, HashMap<String, Weak<Node>>)>,
    /// Per inline `<svg>` element (by pointer).
    entries: HashMap<usize, (Weak<Node>, Entry)>,
    /// Per document root (by pointer): its last paint maps, `PAINT_KEPT` at most and the last used
    /// at the end, each with what it was for.
    paint: HashMap<usize, (Weak<Node>, Vec<(PaintKey, Rc<PaintMap>)>)>,
    /// The last whole pre-pass: document root, generation, paint map.
    last_pass: Option<(Weak<Node>, u64, Weak<PaintMap>)>,
    /// Keys whose markup failed to parse: not parsed again.
    pub(crate) failed: HashSet<String>,
    /// The paint rules of the sheets last read (`svg_paint_rules`).
    pub(crate) paint_rules: Option<Rc<SvgPaintRules>>,
    /// SVG-PREPASS-CACHE: the paint rules of the last few sets of sheets read, most recent last,
    /// so two documents laid out in turn (a page and its frame) each find their own set again
    /// (the same `Rc`, which `element_paint` checks) instead of replacing each other's.
    pub(crate) paint_rules_kept: Vec<Rc<SvgPaintRules>>,
    /// SVG-ATTR-VAR: the last paint map holds a presentation attribute
    /// whose `var()` was substituted (`SvgPaintRules::map_reads_state`).
    pub(crate) var_attrs: bool,
    /// Per svg element (by pointer), when the paint rules read only the
    /// element and its ancestors: the element and its ancestors, the
    /// rules, and the element's paint style under them; and (CH2.E19) the
    /// element-state marks of the chain it was computed under.
    element_paint: HashMap<usize, (Vec<Weak<Node>>, Weak<SvgPaintRules>, Vec<u8>, Option<SvgPaintStyle>)>,
}

impl SvgPrepass {
    /// Forget what was built for a DOM generation other than `gen`.
    fn at_generation(&mut self, gen: u64) {
        if self.index_gen != gen {
            self.index_gen = gen;
            self.indexes.clear();
            self.entries.retain(|_, (svg, _)| svg.strong_count() > 0);
            self.paint.retain(|_, (root, ..)| root.strong_count() > 0);
            self.element_paint
                .retain(|_, (chain, ..)| chain.last().is_some_and(|w| w.strong_count() > 0));
        }
    }

    /// `element`'s paint style under `rules` (which read only the element
    /// and its ancestors): computed by `compute` unless the element and
    /// every ancestor in `chain` (root-first, ending with `element`) and
    /// their `chain_marks` are unchanged since last computed.
    pub(crate) fn element_paint_with_chain(
        &mut self,
        element: &Rc<Node>,
        chain: &[Rc<Node>],
        chain_marks: &[u8],
        rules: &Rc<SvgPaintRules>,
        compute: &mut dyn FnMut(&Rc<Node>) -> Option<SvgPaintStyle>,
    ) -> Option<SvgPaintStyle> {
        self.at_generation(rustkit_dom::svg_generation());
        let at = Rc::as_ptr(element) as usize;
        if let Some((was, kept_rules, was_marks, style)) = self.element_paint.get(&at) {
            let same = std::ptr::eq(kept_rules.as_ptr(), Rc::as_ptr(rules))
                && was.len() == chain.len()
                && was.iter().zip(chain).all(|(w, n)| std::ptr::eq(w.as_ptr(), Rc::as_ptr(n)))
                && was_marks.as_slice() == chain_marks;
            if same {
                return style.clone();
            }
        }
        let style = compute(element);
        self.element_paint.insert(
            at,
            (
                chain.iter().map(Rc::downgrade).collect(),
                Rc::downgrade(rules),
                chain_marks.to_vec(),
                style.clone(),
            ),
        );
        style
    }

    fn resolve(&mut self, root: &Rc<Node>, id: &str) -> Option<Rc<Node>> {
        let at = Rc::as_ptr(root) as usize;
        let (_, index) = self
            .indexes
            .entry(at)
            .or_insert_with(|| (Rc::downgrade(root), id_index(root)));
        index.get(id).and_then(Weak::upgrade)
    }

    /// `svg`'s parts, resolved through the id index.
    pub(crate) fn parts(&mut self, svg: &Rc<Node>) -> SvgParts {
        self.at_generation(rustkit_dom::svg_generation());
        let root = tree_root(svg);
        svg_parts(svg, &mut |id| self.resolve(&root, id))
    }

    /// The cache key of `svg`'s markup under `paint`, serialized by
    /// `serialize` only when it is not known.
    pub(crate) fn key_for(
        &mut self,
        svg: &Rc<Node>,
        paint: &Rc<PaintMap>,
        serialize: impl FnOnce(&SvgParts, &PaintMap) -> String,
    ) -> String {
        let gen = rustkit_dom::svg_generation();
        self.at_generation(gen);
        let at = Rc::as_ptr(svg) as usize;
        if let Some((_, entry)) = self.entries.get(&at) {
            if entry.gen == gen && std::ptr::eq(entry.paint.as_ptr(), Rc::as_ptr(paint)) {
                return entry.key.clone();
            }
        }
        let root = tree_root(svg);
        let parts = svg_parts(svg, &mut |id| self.resolve(&root, id));
        if let Some((_, entry)) = self.entries.get_mut(&at) {
            if entry.made_from(&parts.nodes, paint) {
                entry.gen = gen;
                entry.paint = Rc::downgrade(paint);
                return entry.key.clone();
            }
        }
        let key = serialize(&parts, paint);
        let nodes = parts
            .nodes
            .iter()
            .map(|n| (Rc::downgrade(n), paint.get(&n.id.raw()).cloned()))
            .collect();
        self.entries.insert(
            at,
            (
                Rc::downgrade(svg),
                Entry {
                    gen,
                    paint: Rc::downgrade(paint),
                    nodes,
                    key: key.clone(),
                },
            ),
        );
        key
    }

    /// The paint map kept for `document_root` under `key`, if any.
    pub(crate) fn paint_for(
        &mut self,
        document_root: &Rc<Node>,
        key: &PaintKey,
    ) -> Option<Rc<PaintMap>> {
        self.at_generation(key.at.svg);
        let (_, kept) = self.paint.get_mut(&(Rc::as_ptr(document_root) as usize))?;
        let at = kept.iter().position(|(was, _)| was.same(key))?;
        let used = kept.remove(at);
        let map = used.1.clone();
        kept.push(used);
        Some(map)
    }

    /// HOVER-FULL-REBUILD: the map last used for `document_root` under a
    /// key that is `key` but for the element state, with that state.
    pub(crate) fn paint_under_other_state(
        &self,
        document_root: &Rc<Node>,
        key: &PaintKey,
    ) -> Option<(crate::SvgElementState, Rc<PaintMap>)> {
        key.state.as_ref()?;
        let (_, kept) = self.paint.get(&(Rc::as_ptr(document_root) as usize))?;
        let (was, map) = kept.iter().rev().find(|(was, _)| was.same_but_state(key))?;
        Some((was.state.clone()?, map.clone()))
    }

    /// Keep `map` under `key`. Maps of another DOM generation, sheets or
    /// viewport go: no key can ask for them again, or only a resize back.
    pub(crate) fn keep_paint(&mut self, document_root: &Rc<Node>, key: PaintKey, map: Rc<PaintMap>) {
        let (_, kept) = self
            .paint
            .entry(Rc::as_ptr(document_root) as usize)
            .or_insert_with(|| (Rc::downgrade(document_root), Vec::with_capacity(PAINT_KEPT)));
        kept.retain(|(was, _)| was.same_but_state(&key) && !was.same(&key));
        if kept.len() >= PAINT_KEPT {
            kept.remove(0);
        }
        kept.push((key, map));
    }

    /// Whether the whole pre-pass already ran for this document, SVG
    /// generation and paint map.
    pub(crate) fn pass_done(&self, document_root: &Rc<Node>, paint: &Rc<PaintMap>) -> bool {
        self.last_pass.as_ref().is_some_and(|(root, gen, map)| {
            std::ptr::eq(root.as_ptr(), Rc::as_ptr(document_root))
                && *gen == rustkit_dom::svg_generation()
                && std::ptr::eq(map.as_ptr(), Rc::as_ptr(paint))
        })
    }

    /// Parsed svgs were given up: the next pre-pass runs in full.
    pub(crate) fn forget_pass(&mut self) {
        self.last_pass = None;
    }

    pub(crate) fn note_pass(&mut self, document_root: &Rc<Node>, paint: &Rc<PaintMap>) {
        self.last_pass = Some((
            Rc::downgrade(document_root),
            rustkit_dom::svg_generation(),
            Rc::downgrade(paint),
        ));
    }
}

/// Subject-key bucket index for `SvgPaintRules::{paint, vars, opaque_vars}` so per-node matching
/// checks only rules whose subject key matches the element's id/class/tag/attr instead of linearly
/// scanning hundreds of rules on every relayout.
#[derive(Default)]
pub(crate) struct SvgRuleIndex {
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    by_attr: HashMap<String, Vec<usize>>,
    universal: Vec<usize>,
}

impl SvgRuleIndex {
    pub(crate) fn build<'a>(iter: impl Iterator<Item = &'a [crate::SubjectKey]>) -> Self {
        let mut idx = Self::default();
        for (rule_i, keys) in iter.enumerate() {
            for k in keys {
                if let Some(id) = &k.id {
                    idx.by_id.entry(id.clone()).or_default().push(rule_i);
                } else if let Some(class) = &k.class {
                    idx.by_class.entry(class.clone()).or_default().push(rule_i);
                } else if let Some(tag) = &k.tag {
                    idx.by_tag.entry(tag.to_ascii_lowercase()).or_default().push(rule_i);
                } else if let Some(attr) = &k.attr {
                    idx.by_attr.entry(attr.clone()).or_default().push(rule_i);
                } else {
                    idx.universal.push(rule_i);
                }
            }
        }
        idx
    }

    pub(crate) fn candidates(&self, keyed: &crate::KeyedElement, out: &mut Vec<usize>) {
        out.clear();
        if let Some(id) = keyed.id {
            if let Some(list) = self.by_id.get(id) {
                out.extend_from_slice(list);
            }
        }
        if let Some(classes) = keyed.class {
            if !self.by_class.is_empty() {
                for c in classes.split_ascii_whitespace() {
                    if let Some(list) = self.by_class.get(c) {
                        out.extend_from_slice(list);
                    }
                }
            }
        }
        if !self.by_tag.is_empty() {
            if let Some(list) = self.by_tag.get(keyed.tag_name) {
                out.extend_from_slice(list);
            } else if keyed.tag_name.bytes().any(|b| b.is_ascii_uppercase()) {
                if let Some(list) = self.by_tag.get(&keyed.tag_name.to_ascii_lowercase()) {
                    out.extend_from_slice(list);
                }
            }
        }
        if !self.by_attr.is_empty() {
            for attr in keyed.attributes.keys() {
                if let Some(list) = self.by_attr.get(attr.as_str()) {
                    out.extend_from_slice(list);
                }
            }
        }
        out.extend_from_slice(&self.universal);
        if out.len() > 1 {
            out.sort_unstable();
            out.dedup();
        }
    }
}

/// CSS-wide keyword classification precomputed for static SVG paint declarations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PaintWide {
    None,
    Inherit,
    Drop,
}

/// Pre-filtered, pre-cleaned paint or transition declaration belonging to an [`SvgPaintRules`] rule,
/// so per-element evaluation skips non-paint declarations, `next_var`, `light-dark`, quote replacement,
/// and ASCII-lowercasing on static values.
pub(crate) struct PreppedPaintDecl {
    pub(crate) important: bool,
    pub(crate) transition: bool,
    pub(crate) property: String,
    pub(crate) value: String,
    pub(crate) has_var: bool,
    pub(crate) wide: PaintWide,
}

#[inline]
pub(crate) fn classify_paint_wide(property: &str, value_trimmed: &str) -> PaintWide {
    let bytes = value_trimmed.as_bytes();
    if bytes.len() < 5 || bytes.len() > 12 {
        return PaintWide::None;
    }
    if value_trimmed.eq_ignore_ascii_case("inherit") {
        PaintWide::Inherit
    } else if value_trimmed.eq_ignore_ascii_case("unset") {
        if crate::SVG_PAINT_NOT_INHERITED.contains(&property) {
            PaintWide::Drop
        } else {
            PaintWide::Inherit
        }
    } else if value_trimmed.eq_ignore_ascii_case("initial")
        || value_trimmed.eq_ignore_ascii_case("revert")
        || value_trimmed.eq_ignore_ascii_case("revert-layer")
    {
        PaintWide::Drop
    } else {
        PaintWide::None
    }
}

pub(crate) fn prep_paint_decls(rule: &rustkit_css::Rule) -> Rc<Vec<PreppedPaintDecl>> {
    let mut out = Vec::new();
    for decl in &rule.declarations {
        let rustkit_css::PropertyValue::Specified(value) = &decl.value else { continue };
        let property = decl.property.as_str();
        let transition = crate::SVG_TRANSITION_PROPERTIES.contains(&property);
        if !transition && !crate::SVG_PAINT_PROPERTIES.contains(&property) {
            continue;
        }
        if crate::next_var(value).is_some() {
            out.push(PreppedPaintDecl {
                important: decl.important,
                transition,
                property: decl.property.clone(),
                value: value.clone(),
                has_var: true,
                wide: PaintWide::None,
            });
            continue;
        }
        let resolved = crate::resolve_light_dark(value.clone());
        if transition {
            out.push(PreppedPaintDecl {
                important: decl.important,
                transition: true,
                property: decl.property.clone(),
                value: resolved,
                has_var: false,
                wide: PaintWide::None,
            });
            continue;
        }
        let trimmed = resolved.trim();
        if trimmed.is_empty() || resolved.contains(';') || (resolved.contains('"') && resolved.contains('\'')) {
            continue;
        }
        let cleaned = if trimmed.contains('"') { trimmed.replace('"', "'") } else { trimmed.to_string() };
        let wide = classify_paint_wide(property, &cleaned);
        out.push(PreppedPaintDecl {
            important: decl.important,
            transition: false,
            property: decl.property.clone(),
            value: cleaned,
            has_var: false,
            wide,
        });
    }
    Rc::new(out)
}

/// Finalizes matched SVG paint & transition declarations into an [`SvgPaintStyle`] without
/// allocating a temporary `HashMap`.
pub(crate) fn finalize_svg_paint_style<'a>(
    won: &mut Vec<(bool, (usize, usize, usize), usize, &'a str, std::borrow::Cow<'a, str>, PaintWide)>,
    transitions: &mut Vec<(bool, (usize, usize, usize), usize, &'a str, std::borrow::Cow<'a, str>)>,
    any_wide: bool,
) -> Option<SvgPaintStyle> {
    if won.is_empty() && transitions.is_empty() {
        return None;
    }
    if won.len() > 1 {
        won.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
    }
    if transitions.len() > 1 {
        transitions.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
    }
    let mut style = SvgPaintStyle {
        transitions: transitions
            .drain(..)
            .map(|(_, _, _, property, value)| (property.to_string(), value.into_owned()))
            .collect(),
        ..SvgPaintStyle::default()
    };
    if any_wide {
        for i in (0..won.len()).rev() {
            let prop = won[i].3;
            if won[i + 1..].iter().any(|e| e.3 == prop) {
                continue;
            }
            if won[i].5 == PaintWide::Inherit {
                style.inherit.push(prop.to_string());
            }
        }
        if style.inherit.len() > 1 {
            style.inherit.sort();
        }
        for (i, (important, _, _, property, value, _)) in won.iter().enumerate() {
            let winning_wide = won[i..]
                .iter()
                .rev()
                .find(|e| e.3 == *property)
                .map_or(PaintWide::None, |e| e.5);
            if winning_wide != PaintWide::None {
                continue;
            }
            let out = if *important { &mut style.important } else { &mut style.normal };
            out.push_str(property);
            out.push(':');
            out.push_str(value);
            out.push(';');
        }
        if style.normal.is_empty()
            && style.important.is_empty()
            && style.inherit.is_empty()
            && style.transitions.is_empty()
        {
            return None;
        }
    } else {
        for (important, _, _, property, value, _) in won.drain(..) {
            let out = if important { &mut style.important } else { &mut style.normal };
            out.push_str(property);
            out.push(':');
            out.push_str(&value);
            out.push(';');
        }
    }
    Some(style)
}

/// One member of a paint rule's selector list, pre-validated and pre-prepared with its specificity
/// (SVG-PAINT-SELECTOR-CACHE), so per-element matching never re-validates or re-parses selector text.
pub(crate) struct SelectorMember {
    pub(crate) valid: bool,
    pub(crate) keys: Rc<Vec<crate::SubjectKey>>,
    pub(crate) prepared: Rc<crate::PreparedSelector>,
    pub(crate) form_state: bool,
    pub(crate) carry: bool,
    pub(crate) reads_siblings: bool,
    pub(crate) specificity: (usize, usize, usize),
}

impl SelectorMember {
    #[inline]
    pub(crate) fn matches(&self, node: &Rc<Node>, checked: &HashMap<usize, bool>) -> bool {
        self.valid
            && crate::SelectorMatcher.node_matches_prepared(
                node,
                &self.prepared,
                self.form_state,
                self.carry,
                self.reads_siblings,
                checked,
            ) == Some(true)
    }

    #[inline]
    pub(crate) fn matches_keyed(
        &self,
        node: &Rc<Node>,
        keyed: &crate::KeyedElement,
        checked: &HashMap<usize, bool>,
    ) -> bool {
        self.valid
            && crate::Engine::keys_may_match_keyed(&self.keys, keyed)
            && crate::SelectorMatcher.node_matches_prepared(
                node,
                &self.prepared,
                self.form_state,
                self.carry,
                self.reads_siblings,
                checked,
            ) == Some(true)
    }
}

/// `selector`'s top-level members, each pre-prepared with its specificity: what an svg paint style's
/// computation used to work out from the text for every element and every candidate rule.
/// Read once per kept rule set (`svg_paint_rules`).
pub(crate) fn selector_members(lctx: &crate::layout_ctx::LayoutCtx, selector: &str) -> Rc<Vec<SelectorMember>> {
    #[cfg(test)]
    crate::SVG_PAINT_SELECTOR_PARSES.with(|c| c.set(c.get() + 1));
    Rc::new(
        crate::SelectorMatcher::split_top_level_commas(selector)
            .into_iter()
            .map(|member| {
                #[cfg(test)]
                crate::SVG_PAINT_SELECTOR_PARSES.with(|c| c.set(c.get() + 1));
                let trimmed = member.trim();
                let valid = !trimmed.is_empty() && crate::SelectorMatcher::selector_list_is_valid(trimmed);
                let keys = if valid { lctx.subject_keys(trimmed) } else { Rc::new(Vec::new()) };
                let prepared = if valid {
                    crate::SelectorMatcher.prepared_selector(trimmed)
                } else {
                    Rc::new(crate::PreparedSelector::Never)
                };
                let form_state = crate::mentions_form_state(trimmed);
                let carry = trimmed.contains(['[', ':']);
                let reads_siblings = trimmed.contains(['+', '~', '\\'])
                    || trimmed.contains("child")
                    || trimmed.contains("of-type")
                    || trimmed.contains(":has");
                SelectorMember {
                    valid,
                    keys,
                    prepared,
                    form_state,
                    carry,
                    reads_siblings,
                    specificity: crate::SelectorMatcher.selector_specificity(member),
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    //! LAT4b pure helpers: id index referability and `<use>` part collection.
    //! The headless cost/correctness suite is `inline_svg_prepass_tests`.

    use super::{id_index, selector_reads, svg_parts, tree_root, REFERABLE};
    use rustkit_dom::Document;
    use std::collections::HashSet;
    use std::rc::Rc;

    fn doc(html: &str) -> rustkit_dom::Document {
        Document::parse_html(html).unwrap()
    }

    #[test]
    fn a_selector_names_the_attributes_and_classes_it_reads() {
        let reads = |selector: &str| {
            let mut names = HashSet::new();
            let told = selector_reads(selector, &mut names);
            let mut names: Vec<String> = names.into_iter().collect();
            names.sort();
            told.then(|| names.join(" "))
        };
        assert_eq!(reads(".A:first-child > svg path").as_deref(), Some(".a"));
        assert_eq!(reads("#x + [Data-y='.z]:lang(q)' i]~p::before").as_deref(), Some("data-y id"));
        assert_eq!(reads("a:link:not(.b, :disabled):nth-child(2n+1 of .c)").as_deref(), Some(".b .c disabled href"));
        assert_eq!(reads(".a:hover:has(> .b:checked) *").as_deref(), Some(".a .b checked selected type"));
        for selector in ["[data\\-x] + p", "[\\64 ata] + p", ":lang(en) + p", "p:valid", ".a\\:b + p", "[*|x] + p", "[lang|=en] + p", ":target ~ svg", "[x='"] {
            assert_eq!(reads(selector), None, "{selector}");
        }
    }

    #[test]
    fn the_id_index_keeps_only_referable_elements_and_the_first_of_each_id() {
        let document = doc(
            r##"<html><body>
              <div id="skip">no</div>
              <svg xmlns="http://www.w3.org/2000/svg">
                <symbol id="a"><path d="M0 0"/></symbol>
                <g id="a"><circle/></g>
                <path id="ok" d="M1 1"/>
              </svg>
            </body></html>"##,
        );
        let root = tree_root(&document.root());
        let index = id_index(&root);
        assert!(index.get("skip").is_none(), "HTML containers are not <use> targets");
        let a = index.get("a").and_then(|w| w.upgrade()).expect("symbol a");
        assert_eq!(a.tag_name().map(|t| t.to_ascii_lowercase()).as_deref(), Some("symbol"));
        let ok = index.get("ok").and_then(|w| w.upgrade()).expect("path ok");
        assert!(REFERABLE.iter().any(|r| ok.tag_name().unwrap().eq_ignore_ascii_case(r)));
    }

    #[test]
    fn svg_parts_follows_nested_use_and_xlink_href_into_defs() {
        let document = doc(
            r##"<html><body>
              <svg id="icon" xmlns="http://www.w3.org/2000/svg"><use href="#outer"/></svg>
              <svg xmlns="http://www.w3.org/2000/svg" style="display:none">
                <symbol id="outer"><use xlink:href="#inner"/></symbol>
                <symbol id="inner"><path id="leaf" d="M0 0h1v1H0z"/></symbol>
              </svg>
            </body></html>"##,
        );
        let icon = document.get_element_by_id("icon").expect("icon");
        let index = id_index(&tree_root(&icon));
        let parts = svg_parts(&icon, &mut |id| index.get(id).and_then(|w| w.upgrade()));
        assert!(parts.defs, "external references wrap in a trailing <defs>");
        assert_eq!(parts.roots.len(), 3, "svg + outer + inner");
        let tags: Vec<String> = parts
            .roots
            .iter()
            .map(|n| n.tag_name().unwrap().to_ascii_lowercase())
            .collect();
        assert_eq!(tags, vec!["svg", "symbol", "symbol"]);
        assert!(
            parts.nodes.iter().any(|n| n.get_attribute("id").as_deref() == Some("leaf")),
            "nested target body is part of the markup walk"
        );
    }

    #[test]
    fn a_self_contained_svg_needs_no_defs() {
        let document = doc(
            r##"<html><body>
              <svg id="icon" xmlns="http://www.w3.org/2000/svg">
                <symbol id="local"><path d="M0 0"/></symbol>
                <use href="#local"/>
              </svg>
            </body></html>"##,
        );
        let icon = document.get_element_by_id("icon").expect("icon");
        let index = id_index(&tree_root(&icon));
        let parts = svg_parts(&icon, &mut |id| index.get(id).and_then(|w| w.upgrade()));
        assert!(!parts.defs);
        assert_eq!(parts.roots.len(), 1);
        assert!(Rc::ptr_eq(&parts.roots[0], &icon));
    }
}
