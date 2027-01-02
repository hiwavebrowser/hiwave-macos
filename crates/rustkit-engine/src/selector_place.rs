//! What a compound left of a combinator asks of the element itself, its place in the tree above all, and when that
//! element is looked up (CH2.E51).

use super::*;

/// The element under test for the parts of `compound` that need it, while the scope lives: found from the subject's,
/// which is the one in `RELATIONAL_NODE` outside of it.
fn name(find: impl FnOnce(&Rc<Node>) -> Option<Rc<Node>>) -> RelationalNodeScope {
    #[cfg(test)]
    ELEMENTS_LOOKED_UP.with(|n| n.set(n.get() + 1));
    let subject = RELATIONAL_NODE.with(|n| n.borrow().clone());
    RelationalNodeScope::enter(subject.and_then(|n| find(&n)))
}

impl AncestorCompound {
    /// Whether the compound matches `ancestors[idx]` of the subject.
    pub(crate) fn holds_for_ancestor(&self, ancestors: &[Ancestor], idx: usize) -> bool {
        let needs_node = self.needs_node();
        let ancestor: &AncestorKey = &ancestors[idx];
        if needs_node && !self.names_fit(&ancestor.0, &ancestor.1, ancestor.2.as_ref()) {
            return false;
        }
        let _element = needs_node.then(|| name(|subject| chain_ancestor_node(subject, idx, ancestor)));
        self.matches_ancestor_in_chain(ancestors, idx)
    }

    /// Whether it matches `siblings[idx]`, an earlier sibling of the subject.
    pub(crate) fn holds_for_sibling(&self, siblings: &[SiblingKey], idx: usize, ancestors: &[Ancestor]) -> bool {
        let needs_node = self.needs_node_as_sibling();
        let sibling = &siblings[idx];
        if needs_node && !self.names_fit(&sibling.0, &sibling.1, sibling.2.as_ref()) {
            return false;
        }
        let _element = needs_node.then(|| name(|subject| chain_sibling_node(subject, idx, sibling)));
        self.matches_sibling_in_chain(sibling, ancestors)
    }

    /// Whether the element's own tag, classes and id allow a match: asked before the element is looked up in the
    /// tree for the parts that need it, as most rules end here for most ancestors.
    pub(crate) fn names_fit(&self, tag_name: &str, classes: &[String], id: Option<&String>) -> bool {
        !self.never
            && self.tag.as_deref().is_none_or(|t| t.eq_ignore_ascii_case(tag_name))
            && self.classes.iter().all(|req| classes.iter().any(|c| c == req))
            && self.id.as_deref().is_none_or(|req| id.is_some_and(|el| el == req))
    }

    /// The compound as a member of `:is()` or `:not()` that reads the element's place ([`Undecided::ByPlace`]), for the
    /// element the walk names. Such a member holds no combinator, here or deeper.
    pub(crate) fn holds_in_place(
        &self,
        node: Option<&Rc<Node>>,
        tag: &str,
        classes: &[String],
        id: Option<&String>,
        attributes: Option<&rustkit_dom::AttrMap>,
    ) -> bool {
        self.matches_carried(tag, classes, id, attributes)
            && node.is_none_or(|node| self.structural_holds_for(node))
            && self.any_of.iter().filter(|alts| alts.undecidable()).all(|alts| {
                alts.compounds.iter().any(|a| a.matches_carried(tag, classes, id, attributes))
                    || alts.placed.iter().any(|a| a.holds_in_place(node, tag, classes, id, attributes))
            })
            && !self.not_placed.iter().any(|a| a.holds_in_place(node, tag, classes, id, attributes))
    }
}
