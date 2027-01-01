//! KEPT-LISTS: children that came into an element or left it, spliced into the kept box tree (`LayoutCtx::spliced_build`)
//! one by one, without building the element's other children again.
//!
//! Only where the element's box holds nothing but block-level boxes of its children, before and after: no line, anonymous
//! box, list number or table part can depend on the one that came or went. Anything else builds the element as before.

use crate::container_query::BuildFacts;
use crate::{box_paths, drawing_ancestor, flat_parent};
use rustkit_css::{Display, DisplayModifier};
use rustkit_dom::{Document, NodeId};
use rustkit_layout::{BoxType, LayoutBox};
use std::collections::{HashMap, HashSet};

/// Each child is looked for in the whole kept tree: from some number on, building their parents costs less.
const MAX_CHILDREN: usize = 64;

/// The elements a dirty set reached (`DirtySet::written`), and for those reached only as the parent of children that
/// came or went, which children.
#[derive(Default, Debug)]
pub(crate) struct Written {
    pub(crate) nodes: Vec<usize>,
    pub(crate) lists: HashMap<usize, Vec<usize>>,
}

/// The parents whose boxes stay.
#[derive(Default)]
pub(crate) struct OpenLists {
    parents: HashMap<usize, Vec<usize>>,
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

/// A box that is a table part, which its neighbours or its parent may wrap.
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
        if wanted.is_empty() || self.lists.values().map(Vec::len).sum::<usize>() > MAX_CHILDREN {
            return (self.nodes.clone(), OpenLists::default());
        }
        let paths = box_paths(tree, &wanted);
        let mut open = OpenLists::default();
        for (parent, path) in paths {
            let changed = &self.lists[&parent];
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
                open.parents.insert(parent, changed.clone());
            }
        }
        let mut nodes: Vec<usize> = self.nodes.iter().copied().filter(|node| !open.parents.contains_key(node)).collect();
        let known: HashSet<usize> = nodes.iter().copied().collect();
        for (parent, changed) in &open.parents {
            nodes.extend(changed.iter().copied().filter(|child| !known.contains(child) && is_child(document, *child, *parent)));
        }
        nodes.sort_unstable();
        nodes.dedup();
        (nodes, open)
    }

    /// Takes the boxes of the children that came, went or moved out of the kept tree. Those that came or moved are put
    /// where they are now as any box that came. The other parents are built again whole.
    pub(crate) fn take_out(&self, tree: &mut LayoutBox) {
        fn walk(b: &mut LayoutBox, changed: &HashSet<usize>) {
            b.children.retain(|c| c.node_id.is_none_or(|node| !changed.contains(&node)));
            for child in &mut b.children {
                walk(child, changed);
            }
        }
        let changed: HashSet<usize> = self.lists.values().flatten().copied().collect();
        if !changed.is_empty() {
            walk(tree, &changed);
        }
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

    /// The parents that cannot take a child as it was built.
    pub(crate) fn refused(&self, found: &HashMap<usize, LayoutBox>) -> Vec<usize> {
        let fits = |child: &usize| {
            found.get(child).filter(|b| b.node_id.is_some()).is_none_or(|b| block_level(b) && lays_out_alone(b) && !list_item(b))
        };
        self.parents.iter().filter(|(_, changed)| !changed.iter().all(fits)).map(|(parent, _)| *parent).collect()
    }
}

/// The writes that can change identity selectors with no box built again (RETAINED-STYLES-SPLICE cluster B).
#[derive(Default, Debug, Clone)]
pub(crate) struct IdentityWrites {
    /// Elements whose class or id was written (their own segment, or `#id`), and parents whose children were replaced.
    own: HashSet<usize>,
    /// Parents, and each child that came or went. `true`: it left from some place.
    lists: HashMap<usize, Vec<(usize, bool)>>,
}

impl IdentityWrites {
    pub(crate) fn of(log: &rustkit_bindings::MutationLog) -> Self {
        use rustkit_bindings::MutationKind;
        let mut writes = Self::default();
        for record in &log.records {
            match (record.kind, record.child, record.attr.as_deref()) {
                (MutationKind::ChildList, Some(child), _) => {
                    writes.lists.entry(record.node).or_default().push((child, record.gap.is_some()));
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

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The elements to name again, with what is under them (`refresh_identities`).
    pub(crate) fn roots(&self, document: &Document) -> Vec<usize> {
        let mut roots: Vec<usize> = self.own.iter().copied().collect();
        for (parent, changed) in &self.lists {
            if !self.own.contains(parent) {
                roots.extend(renamed_children(document, *parent, changed));
            }
        }
        roots
    }
}

/// The children of `parent` whose selector segment counts otherwise after `changed` came or went: a segment counts the
/// siblings of its own tag, and only when there is more than one.
fn renamed_children(document: &Document, parent: usize, changed: &[(usize, bool)]) -> Vec<usize> {
    let Some(parent) = document.get_node(NodeId::new(parent)) else {
        return Vec::new();
    };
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
