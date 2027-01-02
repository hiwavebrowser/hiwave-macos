//! Cached script-query selector preparation and live-DOM `node_matches` entry points.

use super::*;

/// Cached parse + feature flags for a single script query selector string.
pub(crate) struct PreparedQuery {
    pub(crate) valid: bool,
    pub(crate) prepared: Rc<PreparedSelector>,
    pub(crate) has_focus: bool,
    pub(crate) form_state: bool,
    pub(crate) carry: bool,
    pub(crate) reads_siblings: bool,
    /// [`PreparedSelector::reads_node`].
    pub(crate) reads_node: bool,
}

impl SelectorMatcher {
    /// Focus-aware `node_matches` for DOM script queries (`querySelector`/`matches`/`closest`).
    /// Reuses the cached `has_focus` flag in [`PreparedQuery`] so `:focus` is not scanned per node.
    pub(crate) fn node_matches_with_focus(
        &self,
        node: &Rc<Node>,
        selector: &str,
        checked: &HashMap<usize, bool>,
        focus_lay: Option<&Rc<layout_ctx::ViewLayout>>,
    ) -> Option<bool> {
        let query = Self::query_selector_prepared(selector);
        if !query.valid {
            return None;
        }
        let _focus = focus_lay
            .filter(|_| query.has_focus)
            .map(|lay| WalkFocusScope::enter(lay.focus_chain.borrow().clone(), lay.focus_visible.get()));
        self.node_matches_prepared_inner(
            node,
            &query.prepared,
            query.form_state,
            query.carry,
            query.reads_siblings,
            query.reads_node,
            checked,
        )
    }

    /// Does the element `node` match `selector`, read from the live DOM?
    /// `None` when the selector list is invalid (script throws `SyntaxError`).
    pub(crate) fn node_matches(
        &self,
        node: &Rc<Node>,
        selector: &str,
        checked: &HashMap<usize, bool>,
    ) -> Option<bool> {
        self.node_matches_with_focus(node, selector, checked, None)
    }

    /// `node_matches` for a selector already validated and prepared once (`svg_paint_rules`).
    pub(crate) fn node_matches_prepared(
        &self,
        node: &Rc<Node>,
        prepared: &PreparedSelector,
        form_state: bool,
        carry: bool,
        reads_siblings: bool,
        checked: &HashMap<usize, bool>,
    ) -> Option<bool> {
        self.node_matches_prepared_inner(node, prepared, form_state, carry, reads_siblings, true, checked)
    }

    /// Whether `selector` is a valid selector list, with its prepared form and precomputed flags,
    /// for the one selector a query keeps asking about. The last answer is kept: a query visits
    /// every node with the same string.
    pub(crate) fn query_selector_prepared(selector: &str) -> Rc<PreparedQuery> {
        thread_local! {
            static LAST: std::cell::RefCell<Option<(String, Rc<PreparedQuery>)>> =
                const { std::cell::RefCell::new(None) };
        }
        if let Some(hit) = LAST.with(|l| {
            l.borrow()
                .as_ref()
                .filter(|(s, _)| s == selector)
                .map(|(_, q)| q.clone())
        }) {
            return hit;
        }
        let text = selector;
        // The matcher reads a selector as the style sheet parser leaves it. White space goes last: `#a\ ` ends in an escape.
        let encoded = rustkit_css::encode_selector_escapes(text);
        let selector = encoded.trim_matches([' ', '\t', '\n', '\r', '\u{c}']);
        let valid = Self::selector_list_is_valid(selector) && crate::selector_syntax::is_selector_list(text);
        let prepared = SelectorMatcher.prepared_selector(selector);
        let has_focus = selector.contains(":focus");
        let form_state = mentions_form_state(selector);
        let carry = selector.contains(['[', ':']);
        let reads_node = prepared.reads_node();
        let reads_siblings = selector.contains(":has")
            || selector.contains(['+', '~', '\\'])
            || selector.contains("child")
            || selector.contains("of-type");
        let query = Rc::new(PreparedQuery {
            valid,
            prepared,
            has_focus,
            form_state,
            carry,
            reads_siblings,
            reads_node,
        });
        LAST.with(|l| *l.borrow_mut() = Some((text.to_string(), query.clone())));
        query
    }
}
