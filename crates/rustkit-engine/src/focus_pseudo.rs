//! CH2.E22: the page's focus as the cascade sees it. `:focus` matches the
//! focused element, `:focus-within` it and the elements above it (a shadow
//! root's host included), `:focus-visible` the focused element when it was
//! focused from the keyboard, or by the pointer on a control that takes
//! typed text, or by script after either (Chromium 143's heuristic,
//! `tools/parity_oracle/focus_pseudo_log.mjs`).
//!
//! The view keeps the chain and the flag (`ViewLayout::focus_chain`,
//! `focus_visible`); the build marks the elements from them like the
//! hovered chain (`live_attributes`), and a focus change is a pointer
//! restyle: the elements a focus rule can match are built again, and a
//! change of paint only skips layout (`Engine::repaint_restyled`).
//!
//! Tab and Shift+Tab move the focus through the page's focusable elements
//! (HTML §6.6.3 sequential focus navigation: a positive `tabindex` first,
//! in its order, then tree order).

use super::*;

/// First in a [`layout_ctx::ViewLayout::focus_chain`] without a focused element: while the old one hears `blur`, the
/// focus is nowhere, and what holds the old one and the next keeps `:focus-within` (Chrome 148).
const NOBODY: usize = usize::MAX;

impl Engine {
    /// The page's focus moved to `target` (raw NodeId), or away (`None`):
    /// the chain the focus pseudo-classes match, and whether the focused
    /// element matches `:focus-visible`, as the view's next build reads
    /// them. Returns whether a rule of the view's sheets can see the
    /// change (a pointer restyle is then due).
    pub(crate) fn note_page_focus(&mut self, id: EngineViewId, target: Option<usize>) -> bool {
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let (chain, visible) = Self::focus_at(&view.lay, view.document.as_deref(), target);
        let before = view.lay.focus_chain.borrow().clone();
        let was_visible = view.lay.focus_visible.get();
        if before == chain && was_visible == visible {
            return false;
        }
        let restyles = Self::focus_change_restyles(view, (&before, was_visible), (&chain, visible));
        let Some(view) = self.views.get_mut(&id) else {
            return false;
        };
        view.pointer_restyle |= restyles;
        *view.lay.focus_chain.borrow_mut() = chain;
        view.lay.focus_visible.set(visible);
        restyles
    }

    /// The chain and the flag of [`Self::note_page_focus`] for `target`.
    fn focus_at(lay: &layout_ctx::ViewLayout, document: Option<&Document>, target: Option<usize>) -> (Vec<usize>, bool) {
        let node = target.and_then(|raw| document?.get_node(rustkit_dom::NodeId::new(raw)));
        let visible = target.is_some() && (!lay.focus_by_pointer.get() || node.as_ref().is_some_and(Self::takes_typed_text));
        (node.map(Self::focus_chain_of).unwrap_or_default(), visible)
    }

    /// What script's own moves of the focus are told to, in the task they are made in: the next build, a read's too,
    /// has the focus where it is, and the answer names what the move can restyle, which goes on record as a write.
    pub(crate) fn focus_moves_for(&self, id: EngineViewId) -> Option<rustkit_bindings::FocusMoves> {
        use rustkit_bindings::FocusChange;
        let view = self.views.get(&id)?;
        let (document, lay) = (view.document.clone()?, view.lay.clone());
        let nothing = || FocusChange::Of { rules: Vec::new(), outline: Vec::new() };
        Some(Rc::new(move |target, next| {
            // The sheets of shadow trees are not in the index asked here: the restyle after the task covers them.
            if document.has_shadow_roots() {
                return nothing();
            }
            let (mut chain, visible) = Self::focus_at(&lay, Some(&document), target);
            if target.is_none() && next.is_some() {
                let to = Self::focus_at(&lay, Some(&document), next).0;
                let both = |raw: &usize| *raw != NOBODY && to.contains(raw);
                chain = std::iter::once(NOBODY).chain(lay.focus_chain.borrow().iter().copied().filter(both)).collect();
            }
            let before = (lay.focus_chain.replace(chain.clone()), lay.focus_visible.replace(visible));
            // The keys go with it, and the first focus of a text control gives it an edit state of what it shows.
            let keys = (lay.focused_node.get().map(|n| n.raw()), target.and_then(|raw| Self::keys_control(&document, raw)));
            let controls = forced_reuse::RecordedControls::known(&lay);
            Self::set_focus_in(&lay, Some(&document), keys.1);
            controls.written(&lay);
            if before == (chain.clone(), visible) && keys.0 == keys.1 {
                return nothing();
            }
            let index = lay.rule_reads.borrow();
            let Some(reads) = index.as_ref().map(|index| &index.reads) else {
                return FocusChange::Anything;
            };
            if reads.focus.anywhere || reads.focus_within.anywhere || reads.focus_visible.anywhere {
                return FocusChange::Anything;
            }
            let rules = Self::focus_rule_changes(&document, reads, (&before.0, before.1), (&chain, visible));
            let mut outline = Self::outline_changes((&before.0, before.1), (&chain, visible));
            if keys.0 != keys.1 {
                // The caret is drawn in the box of the control that has the keys.
                outline.extend([keys.0, keys.1].into_iter().flatten());
                outline.sort_unstable();
                outline.dedup();
            }
            // What the kept boxes were built with is as it is now, but for what goes on record.
            if let Some(around) = lay.script_unlaid_around.borrow_mut().as_mut() {
                around.focus_moved((&before.0, before.1, keys.0), (&chain, visible, keys.1));
            }
            FocusChange::Of { rules: with_later_siblings(&document, rules), outline }
        }))
    }

    /// Whether some rule of the view's sheets can match differently after
    /// the focus went from `before` to `now` (chain, `:focus-visible`).
    fn focus_change_restyles(view: &ViewState, before: (&[usize], bool), now: (&[usize], bool)) -> bool {
        let index = view.lay.rule_reads.borrow();
        let Some(reads) = index.as_ref().map(|index| &index.reads) else {
            return false;
        };
        if reads.focus.anywhere || reads.focus_within.anywhere || reads.focus_visible.anywhere {
            return true;
        }
        !Self::focus_changes(view.document.as_deref(), reads, before, now).is_empty()
    }

    /// The elements a rule can restyle from a focus change, each with how
    /// many of its later siblings the rule reaches (as
    /// [`Self::pointer_changes`]): the elements that gained or lost
    /// `:focus-within`, the old and the new focused element for `:focus`,
    /// and the ones that gained or lost `:focus-visible` (whatever the
    /// sheets say: the UA's outline reads it).
    pub(crate) fn focus_changes(
        document: Option<&Document>,
        reads: &SelectorReads,
        before: (&[usize], bool),
        now: (&[usize], bool),
    ) -> Vec<(usize, usize)> {
        let mut changes = document.map(|d| Self::focus_rule_changes(d, reads, before, now)).unwrap_or_default();
        changes.extend(Self::outline_changes(before, now).into_iter().map(|raw| (raw, 0)));
        changes
    }

    /// The UA's `:focus-visible` outline styles every element: one that gains or loses it is always restyled.
    fn outline_changes(before: (&[usize], bool), now: (&[usize], bool)) -> Vec<usize> {
        let (was, is) = (before.0.first().filter(|_| before.1), now.0.first().filter(|_| now.1));
        if was == is {
            return Vec::new();
        }
        [was, is].into_iter().flatten().copied().collect()
    }

    /// [`Self::focus_changes`] by the page's own rules.
    fn focus_rule_changes(
        document: &Document,
        reads: &SelectorReads,
        before: (&[usize], bool),
        now: (&[usize], bool),
    ) -> Vec<(usize, usize)> {
        let mut changes = Vec::new();
        for raw in Self::in_one_chain(before.0, now.0).into_iter().filter(|raw| *raw != NOBODY) {
            changes.extend(Self::pointer_changes(document, &reads.focus_within, raw));
        }
        let focused = |chain: &[usize]| chain.first().copied().filter(|raw| *raw != NOBODY);
        let (was, is) = (focused(before.0), focused(now.0));
        if was != is {
            for raw in [was, is].into_iter().flatten() {
                changes.extend(Self::pointer_changes(document, &reads.focus, raw));
            }
        }
        for raw in Self::outline_changes(before, now) {
            changes.extend(Self::pointer_changes(document, &reads.focus_visible, raw));
        }
        changes
    }

    /// An element and the elements above it, innermost first, crossing
    /// from a shadow root to its host.
    fn focus_chain_of(node: Rc<Node>) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut node = Some(node);
        while let Some(n) = node {
            if n.is_element() {
                chain.push(n.id.raw());
            }
            node = n.parent().or_else(|| n.shadow_host());
        }
        chain
    }

    /// Whether the element takes typed text (Chromium's
    /// `MayTriggerVirtualKeyboard`): a text-like `<input>`, a `<textarea>`,
    /// an editing host. A pointer focus on one matches `:focus-visible`.
    fn takes_typed_text(node: &Rc<Node>) -> bool {
        let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
            return false;
        };
        match tag_name.to_lowercase().as_str() {
            "textarea" => true,
            "input" => {
                let kind = attributes.get("type").map(|t| t.to_ascii_lowercase()).unwrap_or_default();
                !matches!(
                    kind.as_str(),
                    "checkbox" | "radio" | "button" | "submit" | "reset" | "image" | "file" | "color" | "range" | "hidden"
                )
            }
            _ => Self::editing_host_of(node).is_some_and(|(host, _)| host == node.id.raw()),
        }
    }

    /// The element's tab index when it is focusable (HTML §6.6.2, the
    /// cases the bindings' `isFocusable` takes): its `tabindex`, else 0
    /// for a control that is not disabled, a link, an editing host, a
    /// media element with controls.
    pub(crate) fn focus_tab_index(node: &Rc<Node>) -> Option<i32> {
        let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
            return None;
        };
        let tag = tag_name.to_lowercase();
        let control = matches!(tag.as_str(), "input" | "select" | "textarea" | "button");
        if control && attributes.contains_key("disabled") {
            return None;
        }
        if let Some(index) = attributes.get("tabindex").and_then(|t| t.trim().parse::<i32>().ok()) {
            return Some(index);
        }
        let focusable = match tag.as_str() {
            "input" => !attributes.get("type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")),
            "select" | "textarea" | "button" => true,
            "a" | "area" => attributes.contains_key("href"),
            // A media element showing its controls (Chrome 148: tabIndex 0).
            "video" | "audio" => attributes.contains_key("controls"),
            _ => Self::editing_host_of(node).is_some_and(|(host, _)| host == node.id.raw()),
        };
        focusable.then_some(0)
    }

    /// The element a press on `node` focuses: it or the nearest element
    /// above it that is focusable (a click in a button's label focuses
    /// the button). `None`: the press takes the focus away.
    pub(crate) fn pointer_focus_target(node: &Rc<Node>) -> Option<usize> {
        let mut at = Some(node.clone());
        while let Some(n) = at {
            if Self::focus_tab_index(&n).is_some() && !Self::focus_blocked(&n) {
                return Some(n.id.raw());
            }
            at = n.parent();
        }
        None
    }

    /// Whether an element is kept from the focus by what is above it: an
    /// `inert` ancestor (or itself), or, for a form control, a disabled
    /// `<fieldset>` it is in outside that fieldset's first `<legend>`
    /// (HTML §4.10.18.2; Chromium 143 skips both in the Tab order).
    pub(crate) fn focus_blocked(node: &Rc<Node>) -> bool {
        let control = matches!(
            &node.node_type,
            NodeType::Element { tag_name, .. }
                if matches!(tag_name.to_lowercase().as_str(), "input" | "select" | "textarea" | "button")
        );
        let mut child = node.clone();
        let mut at = Some(node.clone());
        while let Some(n) = at {
            if let NodeType::Element { tag_name, attributes, .. } = &n.node_type {
                if attributes.contains_key("inert") {
                    return true;
                }
                if control && !Rc::ptr_eq(&n, node) && tag_name.eq_ignore_ascii_case("fieldset") && attributes.contains_key("disabled") {
                    let first_legend = n.children().into_iter().find(|c| {
                        matches!(&c.node_type, NodeType::Element { tag_name, .. } if tag_name.eq_ignore_ascii_case("legend"))
                    });
                    if !first_legend.is_some_and(|legend| Rc::ptr_eq(&legend, &child)) {
                        return true;
                    }
                }
            }
            child = n.clone();
            at = n.parent().or_else(|| n.shadow_host());
        }
        false
    }

    /// The page's focused element (raw NodeId): a button or a link too,
    /// which take no keys as a control does.
    pub(crate) fn page_focus(&self, id: EngineViewId) -> Option<usize> {
        self.views.get(&id)?.lay.focus_chain.borrow().first().copied()
    }

    /// A button Enter and Space click (Chromium 143): `<button>` and the
    /// button-like `<input>` types, not disabled.
    pub(crate) fn is_key_activated_button(&self, id: EngineViewId, raw: usize) -> bool {
        let Some(node) = self.node(id, raw) else {
            return false;
        };
        let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
            return false;
        };
        if attributes.contains_key("disabled") {
            return false;
        }
        match tag_name.to_lowercase().as_str() {
            "button" => true,
            "input" => attributes
                .get("type")
                .is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "button" | "submit" | "reset")),
            _ => false,
        }
    }

    /// A checkbox or a radio button: Space clicks it at the keyup, as it
    /// does a button, and no key types into it (Chrome 148).
    pub(crate) fn is_checkable_input(&self, id: EngineViewId, raw: usize) -> bool {
        let Some(node) = self.node(id, raw) else {
            return false;
        };
        let NodeType::Element { tag_name, attributes, .. } = &node.node_type else {
            return false;
        };
        tag_name.eq_ignore_ascii_case("input")
            && !attributes.contains_key("disabled")
            && attributes
                .get("type")
                .is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "checkbox" | "radio"))
    }

    /// Tab (Shift+Tab: `backward`): the focus moves to the next (previous)
    /// element of the page's sequential focus order, from the focused one
    /// (from the start, or the end, when nothing is focused). Past the
    /// last one the page keeps no focus. The focus is the keyboard's, so
    /// it matches `:focus-visible`.
    pub(crate) fn sequential_focus(&mut self, id: EngineViewId, backward: bool) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(document) = view.document.clone() else {
            return;
        };
        let layout = view.layout.clone();
        // A focusable element that is rendered (it has a box: not
        // `display: none`, which a `[hidden]` element is unless the author
        // shows it) and visible, not inert or in a disabled fieldset, with
        // tabindex >= 0: the flattened tabindex-ordered focus navigation
        // scope (HTML §6.6.3). A shadow host and a slot in a shadow tree own
        // a scope of their own (the host's shadow tree; the slot's assigned
        // nodes, or its fallback content), ordered by itself and walked in
        // the owner's place, after the owner when that is a stop. A host
        // with a negative tabindex keeps its tree out; one that delegates
        // its focus is no stop. Open, closed and user-agent roots alike.
        struct Entry {
            raw: Option<usize>,
            index: i32,
            scope: Vec<Entry>,
        }
        fn stop(node: &Rc<Node>, layout: Option<&LayoutBox>) -> Option<i32> {
            let index = Engine::focus_tab_index(node).filter(|i| *i >= 0)?;
            let shown = match layout {
                None => true,
                Some(layout) => box_of_node(layout, node.id.raw())
                    .is_some_and(|b| b.style.visibility == rustkit_css::Visibility::Visible),
            };
            (shown && !Engine::focus_blocked(node)).then_some(index)
        }
        fn collect(nodes: Vec<Rc<Node>>, layout: Option<&LayoutBox>, out: &mut Vec<Entry>) {
            for node in nodes {
                if !matches!(node.node_type, NodeType::Element { .. }) {
                    continue;
                }
                let root = node.shadow_root();
                if root.is_some() || node.is_shadow_slot() {
                    let tab_index = Engine::focus_tab_index(&node);
                    if root.is_some() && tab_index.is_some_and(|i| i < 0) {
                        continue;
                    }
                    let delegates = root
                        .as_ref()
                        .and_then(|r| r.shadow_root_init())
                        .is_some_and(|init| init.delegates_focus);
                    let raw = stop(&node, layout)
                        .filter(|_| !delegates)
                        .map(|_| node.id.raw());
                    let members = match &root {
                        Some(root) => root.children(),
                        None => {
                            let assigned = node.assigned_nodes();
                            if assigned.is_empty() {
                                node.children()
                            } else {
                                assigned
                            }
                        }
                    };
                    let mut scope = Vec::new();
                    collect(members, layout, &mut scope);
                    order_scope(&mut scope);
                    out.push(Entry {
                        raw,
                        index: tab_index.unwrap_or(0),
                        scope,
                    });
                    continue;
                }
                if let Some(index) = stop(&node, layout) {
                    out.push(Entry {
                        raw: Some(node.id.raw()),
                        index,
                        scope: Vec::new(),
                    });
                }
                collect(node.children(), layout, out);
            }
        }
        // A positive tabindex comes first, in its order; then the rest, in
        // tree order.
        fn order_scope(scope: &mut [Entry]) {
            scope.sort_by_key(|e| if e.index > 0 { (0, e.index) } else { (1, 0) });
        }
        fn flatten(scope: Vec<Entry>, order: &mut Vec<usize>) {
            for entry in scope {
                order.extend(entry.raw);
                flatten(entry.scope, order);
            }
        }
        let mut scope = Vec::new();
        collect(document.root().children(), layout.as_deref(), &mut scope);
        order_scope(&mut scope);
        let mut order: Vec<usize> = Vec::new();
        flatten(scope, &mut order);
        let current = view.lay.focus_chain.borrow().first().copied();
        let at = current.and_then(|raw| order.iter().position(|r| *r == raw));
        let next = match (at, backward) {
            (Some(at), false) => order.get(at + 1),
            (Some(at), true) => at.checked_sub(1).and_then(|at| order.get(at)),
            (None, false) => order.first(),
            (None, true) => order.last(),
        }
        .copied();
        if let Some(view) = self.views.get_mut(&id) {
            view.lay.focus_by_pointer.set(false);
        }
        self.move_focus(id, next);
    }

    /// The host turn that gives the page's focus to what it marked `autofocus`, when elements with it went in since
    /// the last one and the page is laid out. A frame's elements are not asked for.
    pub(crate) fn autofocus_turn(&self, id: EngineViewId) -> Option<String> {
        let view = self.views.get(&id).filter(|v| v.layout.is_some())?;
        let candidates = view.document.as_ref()?.take_autofocus_candidates();
        if candidates.is_empty() || self.is_frame_view(id) {
            return None;
        }
        let ids: Vec<String> = candidates.iter().map(|n| n.raw().to_string()).collect();
        Some(format!("return __rk.autofocus([{}]);", ids.join(",")))
    }

    /// [`Self::autofocus_turn`], run: before a load's `load`, at its end and at each live turn. Only the page's own
    /// focus moves, never the window's keyboard, so typing in the address bar stays there.
    pub(crate) fn flush_autofocus(&mut self, id: EngineViewId) {
        let Some(turn) = self.autofocus_turn(id) else { return };
        if let Err(e) = self.execute_host_turn(id, &turn, &[]) {
            debug!(?id, error = %e, "autofocus: a focus listener threw");
        }
    }

    /// Focus `target` (raw NodeId) as the user does: a control or an
    /// editing host takes the keys, the page's focus follows (its
    /// listeners run), and the view is restyled when a rule reads it.
    pub(crate) fn move_focus(&mut self, id: EngineViewId, target: Option<usize>) {
        let control = target.and_then(|raw| {
            let node = self.node(id, raw)?;
            Self::form_control(&node).or_else(|| Self::editing_host_of(&node).filter(|(host, _)| *host == raw))
        });
        let before = self.views.get(&id).and_then(|v| v.lay.focused_node.get());
        self.set_focus(id, control.map(|(raw, _)| raw));
        // The control that took (or lost) the keys paints its caret.
        if let Some(view) = self.views.get_mut(&id) {
            view.pointer_restyle |= before != view.lay.focused_node.get();
        }
        let told = self.views.get(&id).and_then(|v| v.bindings.as_ref()).map(|bindings| {
            if let Err(e) = bindings.set_focus(target) {
                debug!(?id, error = %e, "focus listener threw");
            }
        });
        if told.is_some() {
            if let Err(e) = self.flush_script_dom_writes(id, Some(RelayoutCause::HoverOrFocus)) {
                debug!(?id, error = %e, "relayout after focus events failed");
            }
        } else {
            self.note_page_focus(id, target);
        }
        self.settle_pointer_restyle(id);
    }
}

/// The elements of `changes`, each with as many of its later siblings as the rule reaches.
fn with_later_siblings(document: &Document, changes: Vec<(usize, usize)>) -> Vec<usize> {
    let mut all = Vec::new();
    for (raw, reach) in changes {
        all.push(raw);
        let mut next = document.get_node(rustkit_dom::NodeId::new(raw)).and_then(|n| n.next_sibling());
        let mut left = reach;
        while let Some(node) = next.filter(|_| left > 0) {
            if node.is_element() {
                all.push(node.id.raw());
                left -= 1;
            }
            next = node.next_sibling();
        }
    }
    all.sort_unstable();
    all.dedup();
    all
}
