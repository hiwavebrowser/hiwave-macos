//! KEPT-LISTS: children that came into an element or left it, spliced into the kept box tree (`LayoutCtx::spliced_build`)
//! one by one, without building the element's other children again.
//!
//! Only where the element's box holds nothing but block-level boxes of its children, before and after: no line, anonymous
//! box, list number or table part can depend on the one that came or went. Anything else builds the element as before.

use super::*;
use crate::container_query::BuildFacts;
use crate::layout_build::unstyled_since;
use rustkit_css::{Display, DisplayModifier};
use rustkit_dom::NodeId;
use std::collections::HashSet;

/// The elements a dirty set reached (`DirtySet::written`), and for those reached only as the parent of children that
/// came or went, which children.
#[derive(Default, Debug)]
pub(crate) struct Written {
    pub(crate) nodes: Vec<usize>,
    pub(crate) lists: HashMap<usize, Vec<usize>>,
}

/// The parents whose boxes stay, and which of their children came, went or moved.
#[derive(Default)]
pub(crate) struct OpenLists {
    parents: HashMap<usize, HashSet<usize>>,
    /// Those of them that are such a parent's children now.
    children: HashSet<usize>,
}

pub(crate) fn block_level(b: &LayoutBox) -> bool {
    !b.style.display.is_inline_level() && b.style.display != Display::Contents
}

pub(crate) fn list_item(b: &LayoutBox) -> bool {
    b.style.display_modifier == DisplayModifier::ListItem
}

/// A parent whose boxes are its element children at block level, in a block box, none of
/// them a list item: a list item that comes or goes renumbers the ones after it, which no
/// write reached (#1247 R1 item 1).
///
/// CSS counters number later boxes the same way, and anywhere in the document: the caller
/// numbers the whole spliced tree again (`lists::number_tree`).
pub(crate) fn plain_parent(b: &LayoutBox) -> bool {
    matches!(b.box_type, BoxType::Block)
        && block_level(b)
        && b.children.iter().all(|c| c.node_id.is_some() && block_level(c) && !list_item(c))
}

/// Whether neither its neighbours nor its parent put a box around this one, as they may around a part of a table.
fn lays_out_alone(b: &LayoutBox) -> bool {
    matches!(b.style.display, Display::Block | Display::Flex | Display::Grid | Display::Table)
}

impl Written {
    /// What to build for these writes in a document whose kept tree is `tree`, and the lists that stay open. `closed`:
    /// parents found not to take their new children so. `facts`: of the last build.
    pub(crate) fn open(
        &self,
        tree: &LayoutBox,
        document: &Document,
        closed: &HashSet<usize>,
        facts: &BuildFacts,
    ) -> (Vec<usize>, OpenLists) {
        let wanted: HashSet<usize> = self.lists.keys().copied().filter(|parent| !closed.contains(parent)).collect();
        if wanted.is_empty() {
            return (self.nodes.clone(), OpenLists::default());
        }
        let paths = box_paths(tree, &wanted);
        let mut open = OpenLists::default();
        for (parent, path) in paths {
            let changed: HashSet<usize> = self.lists[&parent].iter().copied().collect();
            let kept = path.iter().fold(tree, |b, at| &b.children[*at]);
            // A box left without children may go itself.
            let stays = |b: &LayoutBox| b.node_id.is_some_and(|node| !changed.contains(&node));
            let takes = document.get_node(NodeId::new(parent)).is_some_and(|node| {
                node.shadow_root().is_none() && !node.is_slot() && !builds_its_children_together(node.tag_name().unwrap_or(""))
            });
            if takes
                // A float that leaves is seen where its parent is built.
                && !changed.iter().any(|child| facts.a_float_leaves_with(*child))
                && matches!(kept.style.display, Display::Block | Display::Flex | Display::Grid)
                && plain_parent(kept)
                && kept.children.iter().any(stays)
                && drawing_ancestor(document, parent).is_none()
            {
                open.parents.insert(parent, changed);
            }
        }
        let mut nodes: Vec<usize> = self.nodes.iter().copied().filter(|node| !open.parents.contains_key(node)).collect();
        for (parent, changed) in &open.parents {
            open.children.extend(changed.iter().copied().filter(|child| is_child(document, *child, *parent)));
        }
        nodes.extend(&open.children);
        nodes.sort_unstable();
        nodes.dedup();
        (nodes, open)
    }
}

/// Elements whose build reads or places their children as a group.
fn builds_its_children_together(tag: &str) -> bool {
    ["details", "fieldset", "select", "optgroup", "object", "video", "audio", "picture", "button", "ruby"]
        .iter()
        .any(|t| tag.eq_ignore_ascii_case(t))
}

fn is_child(document: &Document, child: usize, parent: usize) -> bool {
    document
        .get_node(NodeId::new(child))
        .and_then(|child| flat_parent(&child))
        .is_some_and(|p| p.id.raw() == parent)
}

impl OpenLists {
    pub(crate) fn is_empty(&self) -> bool {
        self.parents.is_empty()
    }

    /// Whether `node` is put in by [`OpenLists::place`].
    pub(crate) fn places(&self, node: usize) -> bool {
        self.children.contains(&node)
    }

    /// Takes the children that went or moved out of their parents' boxes, and puts those that are there now, as `found`
    /// has them, where the document has them. Every other box must be a child's, in the document's order: a box that an
    /// inline between it and the parent was split around is none, and that inline may be gone. `built`: what was built,
    /// these children and others.
    pub(crate) fn place(
        &self,
        tree: &mut LayoutBox,
        document: &Document,
        built: &HashSet<usize>,
        found: &mut HashMap<usize, LayoutBox>,
        next_id: &mut usize,
    ) -> Result<(), &'static str> {
        for (parent, changed) in &self.parents {
            let Some(node) = document.get_node(NodeId::new(*parent)) else {
                return Err("no node");
            };
            // Built with an element above it.
            if at_or_under(&node, built) {
                continue;
            }
            let Some(kept) = box_of_node_mut(tree, *parent) else {
                return Err("no parent box");
            };
            kept.children.retain(|c| c.node_id.is_none_or(|child| !changed.contains(&child)));
            let (mut passed, mut came) = (0, Vec::new());
            for child in node.flat_children() {
                let raw = child.id.raw();
                if kept.children.get(passed).is_some_and(|c| c.node_id == Some(raw)) {
                    passed += 1;
                    continue;
                }
                let Some(mut fresh) = changed.contains(&raw).then(|| found.remove(&raw)).flatten() else {
                    continue;
                };
                if fresh.node_id.is_some() {
                    number_spliced_boxes(&mut fresh, None, next_id);
                    came.push((passed, fresh));
                }
            }
            if passed != kept.children.len() {
                return Err("a box among a list's children that is none of theirs");
            }
            if came.first().is_none_or(|(at, _)| *at == passed) {
                kept.children.extend(came.into_iter().map(|(_, fresh)| fresh));
                continue;
            }
            // One goes in where it is; for more, each box is moved once.
            if came.len() == 1 {
                came.into_iter().for_each(|(at, fresh)| kept.children.insert(at, fresh));
                continue;
            }
            let (mut old, mut taken) = (std::mem::take(&mut kept.children).into_iter(), 0);
            for (at, fresh) in came {
                kept.children.extend(old.by_ref().take(at - taken));
                kept.children.push(fresh);
                taken = at;
            }
            kept.children.extend(old);
        }
        Ok(())
    }

    /// The parents that cannot take a child as it was built.
    pub(crate) fn refused(&self, found: &HashMap<usize, LayoutBox>) -> Vec<usize> {
        let fits = |child: &usize| {
            found.get(child).filter(|b| b.node_id.is_some()).is_none_or(|b| block_level(b) && lays_out_alone(b) && !list_item(b))
        };
        self.parents.iter().filter(|(_, changed)| !changed.iter().all(fits)).map(|(parent, _)| *parent).collect()
    }
}

/// Whether `node` is one of `built` or under one.
fn at_or_under(node: &Rc<Node>, built: &HashSet<usize>) -> bool {
    let mut at = Some(node.clone());
    while let Some(node) = at {
        if built.contains(&node.id.raw()) {
            return true;
        }
        at = flat_parent(&node);
    }
    false
}

/// Whether the parent of `node` is an inline, or has no box: where its blocks stand depends on all of them.
pub(crate) fn in_an_inline(tree: &LayoutBox, document: &Document, node: usize) -> bool {
    let parent = document.get_node(NodeId::new(node)).and_then(|node| flat_parent(&node));
    let parent = parent.and_then(|parent| box_of_node(tree, parent.id.raw()));
    parent.is_none_or(|b| b.style.display == Display::Inline)
}

/// Whether a block box stands beside one of `inlines` that no longer belongs there. An inline that holds a block or a
/// line break is split around it, and that box stands among its container's (CSS 2.1 §9.2.1.1). Once it has left the
/// inline, a build of the inline says nothing of it, nor does the document say where it was. `inlines`: what was built
/// and had an inline box, or none (a split leaves out an empty piece).
pub(crate) fn a_split_left_a_box(tree: &LayoutBox, document: &Document, inlines: &[usize]) -> bool {
    type Boxes<'a> = rustkit_layout::hashers::FxHashMap<usize, &'a LayoutBox>;
    fn index<'a>(b: &'a LayoutBox, boxes: &mut Boxes<'a>) {
        if let Some(raw) = b.node_id {
            boxes.entry(raw).or_insert(b);
        }
        b.children.iter().for_each(|c| index(c, boxes));
    }
    /// The nearest element above `node` with a box that is no inline's.
    fn container(node: &Rc<Node>, boxes: &Boxes) -> Option<usize> {
        let mut at = flat_parent(node);
        while let Some(node) = at {
            let raw = node.id.raw();
            if boxes.get(&raw).is_some_and(|b| !matches!(b.box_type, BoxType::Inline)) {
                return Some(raw);
            }
            at = flat_parent(&node);
        }
        None
    }
    fn strays(b: &LayoutBox, of: usize, document: &Document, boxes: &Boxes) -> bool {
        b.children.iter().any(|c| match c.node_id {
            None => strays(c, of, document, boxes),
            Some(raw) => raw != of && document.get_node(NodeId::new(raw)).and_then(|node| container(&node, boxes)) != Some(of),
        })
    }
    if inlines.is_empty() {
        return false;
    }
    let mut boxes = Boxes::default();
    index(tree, &mut boxes);
    let containers: HashSet<usize> = inlines
        .iter()
        .filter_map(|raw| container(&document.get_node(NodeId::new(*raw))?, &boxes))
        .collect();
    containers.iter().any(|of| strays(boxes[of], *of, document, &boxes))
}

/// The writes that can change identity selectors with no box built again (RETAINED-STYLES-SPLICE cluster B).
#[derive(Default, Debug, Clone)]
pub(crate) struct IdentityWrites {
    /// Elements whose class or id was written (their own segment, or `#id`), and parents whose children were replaced.
    own: HashSet<usize>,
    /// Parents, and each child that came or went. `true`: it left from some place.
    lists: HashMap<usize, HashMap<usize, bool>>,
}

impl IdentityWrites {
    pub(crate) fn of(log: &rustkit_bindings::MutationLog) -> Self {
        use rustkit_bindings::MutationKind;
        let mut writes = Self::default();
        for record in &log.records {
            match (record.kind, record.child, record.attr.as_deref()) {
                (MutationKind::ChildList, Some(child), _) => {
                    *writes.lists.entry(record.node).or_default().entry(child).or_default() |= record.gap.is_some();
                    continue;
                }
                (MutationKind::Attribute, _, Some(name)) if name.eq_ignore_ascii_case("class") || name.eq_ignore_ascii_case("id") => {}
                (MutationKind::ChildList, None, _) => {}
                _ => continue,
            }
            writes.own.insert(record.node);
        }
        writes
    }

    /// Adds later writes. They add up until a build keeps a new box tree: one that reaches no box is not built for.
    pub(crate) fn add(&mut self, later: Self) {
        self.own.extend(later.own);
        for (parent, changed) in later.lists {
            let children = self.lists.entry(parent).or_default();
            changed.into_iter().for_each(|(child, left)| *children.entry(child).or_default() |= left);
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The elements to name again, with what is under them (`refresh_identities`). Not what stands in `built` or under
    /// it: its boxes are new, with the names of now.
    pub(crate) fn roots(&self, document: &Document, built: &HashSet<usize>) -> Vec<usize> {
        let old = |raw: &usize| document.get_node(NodeId::new(*raw)).is_some_and(|node| !at_or_under(&node, built));
        let mut roots: Vec<usize> = self.own.iter().copied().filter(old).collect();
        for (parent, changed) in &self.lists {
            if !self.own.contains(parent) && old(parent) {
                roots.extend(renamed_children(document, *parent, changed));
            }
        }
        roots
    }
}

/// Whether `child` came behind all other children of `parent`, and two or more of its tag: no other one's segment counts
/// otherwise. Asked without a look at every child: pages append to long lists, one element at a time.
fn came_last(document: &Document, parent: &Rc<Node>, child: usize) -> bool {
    let Some(node) = document.get_node(NodeId::new(child)) else {
        return false;
    };
    if parent.shadow_root().is_some() || node.next_sibling().is_some() || !node.parent().is_some_and(|p| Rc::ptr_eq(&p, parent)) {
        return false;
    }
    let same = |n: &Rc<Node>| n.tag_name().zip(node.tag_name()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    std::iter::successors(node.previous_sibling(), |n| n.previous_sibling()).take(16).filter(same).count() >= 2
}

/// The children of `parent` whose selector segment counts otherwise after `changed` came or went: a segment counts the
/// siblings of its own tag, and only when there is more than one.
fn renamed_children(document: &Document, parent: usize, changed: &HashMap<usize, bool>) -> Vec<usize> {
    let Some(parent) = document.get_node(NodeId::new(parent)) else {
        return Vec::new();
    };
    if changed.len() == 1 && changed.iter().all(|(child, left)| !*left && came_last(document, &parent, *child)) {
        return Vec::new();
    }
    let children: Vec<_> = parent.flat_children().into_iter().filter(|c| c.is_element()).collect();
    let mut came: HashSet<usize> = HashSet::new();
    let mut tags: HashMap<String, bool> = HashMap::new();
    for (child, left) in changed {
        let Some(node) = document.get_node(NodeId::new(*child)) else {
            return children.iter().map(|c| c.id.raw()).collect();
        };
        let Some(tag) = node.tag_name() else { continue };
        *tags.entry(tag.to_ascii_lowercase()).or_default() |= *left;
        came.insert(*child);
    }
    let mut renamed = Vec::new();
    for (tag, left) in tags {
        let same: Vec<usize> = children
            .iter()
            .filter(|c| c.tag_name().is_some_and(|t| t.eq_ignore_ascii_case(&tag)))
            .map(|c| c.id.raw())
            .collect();
        let before = same.iter().filter(|c| !came.contains(c)).count();
        let first = if left || before < 2 { Some(0) } else { same.iter().position(|c| came.contains(c)) };
        renamed.extend(same.into_iter().skip(first.unwrap_or(usize::MAX)).filter(|c| !came.contains(c)));
    }
    renamed
}

impl layout_ctx::LayoutCtx {
    /// Builds the elements `nodes`, what animates and what no longer fits its kept box in `tree`, and nothing else of the
    /// page. The topmost of them, the boxes of those that have one, and the largest element number in `tree`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_written(
        &self,
        lay: &layout_ctx::ViewLayout,
        document: &Document,
        external_stylesheets: &[Stylesheet],
        javascript_enabled: bool,
        tree: &LayoutBox,
        nodes: &[usize],
        lists: bool,
    ) -> Result<(Vec<usize>, HashMap<usize, LayoutBox>, usize), &'static str> {
        // RETAINED-STYLES-SPLICE cluster A: a written element an ancestor's one box draws is built
        // as that ancestor.
        let mut drawn_by: Vec<usize> = Vec::with_capacity(nodes.len());
        // What animates, now or when the kept tree was built, moved with no write and maybe in frames no build saw: it
        // is built again as a written element is.
        let mut animated = lay.animated_now();
        if kept_records::counts(kept_records::MOVED) {
            animated.extend(lay.script_unlaid_animated.borrow().iter());
        }
        animated.retain(|raw| Engine::node_connected(document, *raw));
        let mut known = std::collections::HashSet::new();
        for raw in nodes.iter().chain(&animated) {
            let raw = drawing_ancestor(document, *raw).unwrap_or(*raw);
            if known.insert(raw) {
                drawn_by.push(raw);
            }
        }
        // As for writes (`SCRIPT_RESTYLE_MAX_WRITTEN`): so many roots cost more than the page.
        if !animated.is_empty() && drawn_by.len() > SCRIPT_RESTYLE_MAX_WRITTEN {
            return Err("too many animated elements");
        }
        // Cluster D: a kept inline svg whose paint moved with no write reaching it (a `:focus` or
        // `:hover` paint rule, the paint map of another build's element state) is built again: its
        // kept box holds the key, and so the raster, of its old styled markup.
        let (stale, max) = self.stale_inline_svgs(tree, document);
        for raw in stale {
            if !drawn_by.contains(&raw) {
                drawn_by.push(raw);
            }
        }
        // FORCED-EMPTY-SET: no root, nothing to build: the kept tree as it is. A restyle build with
        // an empty path builds every child of body (`restyle_child`), the whole page. The kept
        // tree was not visited: the animations' end of build (and boxes-verify's sweep check, which
        // reads the partial flag) keeps every element's state. Forced reads only: they hand an
        // empty root list on purpose (`forced_layout_for`); no other caller does. Writes that only took
        // children out of lists that stay (`lists`, KEPT-LISTS) build nothing either.
        if drawn_by.is_empty() && (lists || lay.keep_forced_tree_now.get()) {
            relayout_cause::set_last_build_reused_tree(true);
            relayout_cause::set_last_build_partial(true);
            let lost = unstyled_since(&lay.animations.borrow(), document, &[]);
            lay.animations.borrow_mut().end_part(&lost);
            return Ok((Vec::new(), HashMap::new(), max));
        }
        let plan = restyle_plan(document, &drawn_by)?;
        for root in &plan.roots {
            let is_element = document
                .get_node(rustkit_dom::NodeId::new(*root))
                .is_some_and(|n| matches!(n.node_type, NodeType::Element { .. }));
            if !is_element {
                return Err("a written node is not an element");
            }
        }
        kept_records::forget_under(lay, document, &plan.roots);
        RESTYLE_BUILD.with(|build| {
            *build.borrow_mut() = Some(RestyleBuild {
                path: plan.path,
                roots: plan.roots.iter().copied().collect(),
                found: HashMap::new(),
                dropped: Default::default(),
                refused: None,
                walked: 0,
                reached: Default::default(),
            })
        });
        self.build_layout_from_document(document, external_stylesheets, javascript_enabled);
        let Some(build) = RESTYLE_BUILD.with(|build| build.borrow_mut().take()) else {
            return Err("no restyle build");
        };
        if let Some(why) = build.refused.or(container_query::floats_moved().then_some(kept_records::FLOATS_MOVED).filter(|why| kept_records::counts(why))) {
            return Err(why);
        }
        let lost = unstyled_since(&lay.animations.borrow(), document, &plan.roots);
        lay.animations.borrow_mut().end_part(&lost);
        // Backstop for any other way the plan's path and the build's walk differ: a root with a
        // kept box that the build never reached has no fresh box, and is not one whose box went.
        if plan.roots.iter().any(|root| !build.reached.contains(root) && box_of_node(tree, *root).is_some()) {
            return Err("a root the build did not reach");
        }
        let mut found = build.found;
        // A root whose box its parent's build drops has no box in a full build: it splices as one
        // whose box went (BOXES-DIFF, board report.html's emptied `#error-container`).
        for root in &build.dropped {
            found.remove(root);
        }
        Ok((plan.roots, found, max))
    }
}
