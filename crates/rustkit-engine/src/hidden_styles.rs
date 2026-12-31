//! YAHOO-Y1: the computed styles of elements that generate no box because they are in a hidden part
//! of the page: under a `display: none` element, or in `<head>`. No build styles them by itself. A read
//! has the elements from the top of the hidden part down to the one read styled, and nothing beside
//! them (`docs/layout/HIDDEN_STYLES.md`).

use super::*;

/// How many reads of hidden elements are answered one by one after a build of the page. The next one
/// has every hidden element styled in one build: a page that reads thousands of them (`getComputedStyle`
/// over `querySelectorAll('*')`) pays for one walk, not for thousands of restyles. A build that a read
/// asks for does so at once while the page goes on reading as many (`HiddenReads::many`).
pub(crate) const READS_ONE_BY_ONE: u32 = 16;

#[cfg(test)]
thread_local! {
    /// The hidden elements styled on this thread.
    pub(crate) static HIDDEN_STYLED: Cell<usize> = const { Cell::new(0) };
}

/// Which hidden elements a build styles.
#[derive(Debug, Default)]
pub(crate) enum HiddenScope {
    #[default]
    Nothing,
    /// The elements read and those above them, up to the top of their hidden part (raw NodeIds).
    Reads(std::collections::HashSet<usize>),
    Everything,
}

impl HiddenScope {
    fn wants(&self, node: usize) -> bool {
        match self {
            HiddenScope::Nothing => false,
            HiddenScope::Reads(nodes) => nodes.contains(&node),
            HiddenScope::Everything => true,
        }
    }

    fn of_reads(document: &Document, reads: &[rustkit_bindings::HiddenRead]) -> Self {
        let mut nodes = std::collections::HashSet::new();
        for read in reads {
            let mut path = Vec::new();
            let mut at = document.get_node(rustkit_dom::NodeId::new(read.node));
            while let Some(n) = at {
                path.push(n.id.raw());
                if n.id.raw() == read.root {
                    nodes.extend(path);
                    break;
                }
                at = n.parent();
            }
        }
        HiddenScope::Reads(nodes)
    }
}

/// How a page reads its hidden elements.
#[derive(Debug, Default)]
pub(crate) struct HiddenReads {
    /// Reads answered one by one (`style_hidden_reads`) since the last build of the page.
    pub(crate) one_by_one: Cell<u32>,
    /// The hidden elements read since then, also those that had a style.
    pub(crate) elements: Cell<u32>,
    /// `READS_ONE_BY_ONE` or more were read between the last two builds with a read between them.
    many: Cell<bool>,
}

impl HiddenReads {
    /// Whether the page, going by what it did before, reads many after the next build.
    fn expected_many(&self) -> bool {
        let read = self.elements.get();
        self.one_by_one.get() >= READS_ONE_BY_ONE || self.many.get() && (read == 0 || read >= READS_ONE_BY_ONE)
    }

    /// A build of the page starts, `asked` for by a read or not: whether it styles every hidden element.
    /// A build with no read after it says nothing about the page (the one at a task's end).
    fn at_build(&self, asked: bool) -> bool {
        let limit = self.one_by_one.replace(0) >= READS_ONE_BY_ONE;
        let read = self.elements.get();
        if limit || read > 0 {
            self.many.set(limit || self.many.get() && read >= READS_ONE_BY_ONE);
        }
        // The read after the last one by one asks for a build with nothing written: its reads go on.
        if !(limit && asked) {
            self.elements.set(0);
        }
        asked && self.many.get()
    }
}

impl layout_ctx::ViewLayout {
    /// A read has the page built for the writes before it, which happens before anything asks for hidden
    /// elements. Ask for the one read, when it was in a hidden part and the page reads many of them: the
    /// build then styles them all.
    pub(crate) fn expect_hidden_reads(&self, document: &Document, probe: &rustkit_bindings::ForcedReadProbe) {
        let mut wanted = self.hidden_styles.wanted.borrow_mut();
        if probe.read != "computed_style" || !wanted.is_empty() || !self.hidden_reads.expected_many() {
            return;
        }
        let Some(node) = probe.read_node else {
            return;
        };
        let head = document.head().map(|head| head.id.raw());
        let notes = self.boxless_styles.borrow();
        let mut up = document.get_node(rustkit_dom::NodeId::new(node)).and_then(|n| n.parent());
        while let Some(n) = up {
            let root = n.id.raw();
            let top = |b: &layout_ctx::BoxlessStyle| !b.hidden && b.box_.style.display == rustkit_css::Display::None;
            if Some(root) == head || notes.get(&root).is_some_and(top) {
                wanted.push(rustkit_bindings::HiddenRead { root, node });
                return;
            }
            up = n.parent();
        }
    }

    /// Forget the style of every element under `node`, which has no box: what reads left of them, and what
    /// builds left while they were shown. A read of one has it styled again. For whatever builds a part
    /// of the page and keeps the rest. `held` stays as it is until the next build looks: this runs for each
    /// hidden element that a build comes to.
    pub(crate) fn forget_hidden_notes(&self, node: &Rc<Node>) {
        let mut notes = self.boxless_styles.borrow_mut();
        if notes.is_empty() {
            return;
        }
        let mut stack = vec![node.clone()];
        while let Some(n) = stack.pop() {
            if !Rc::ptr_eq(&n, node) {
                notes.remove(&n.id.raw());
            }
            stack.extend(n.children().iter().cloned());
            stack.extend(n.shadow_root());
        }
    }

    /// Whether a read left a style of this hidden element. Not svg content's.
    pub(crate) fn has_hidden_style(&self, node: usize) -> bool {
        self.hidden_styles.held.get() && self.boxless_styles.borrow().get(&node).is_some_and(|n| n.hidden && !n.svg)
    }
}

/// Style the hidden elements script asked for beside the styles there are, which are current. The build
/// goes from `<body>` down to the top of each hidden part and builds nothing else. `false`, with the reads
/// still wanted, when that takes a build of the page.
pub(crate) fn style_hidden_reads(
    lctx: &layout_ctx::LayoutCtx,
    lay: &Rc<layout_ctx::ViewLayout>,
    document: &Rc<Document>,
    building: &layout_ctx::BuildView,
    sheets: &Rc<Vec<Stylesheet>>,
    javascript_enabled: bool,
) -> bool {
    let reads = lay.hidden_styles.wanted.borrow().clone();
    if reads.is_empty() {
        return false;
    }
    if lay.hidden_reads.one_by_one.get() >= READS_ONE_BY_ONE {
        info!(reads = lay.hidden_reads.one_by_one.get(), "Many reads of hidden elements: a build styles every one");
        return false;
    }
    let started = std::time::Instant::now();
    let head = document.head().map(|head| head.id.raw());
    let body = document.body().map(|body| body.id.raw());
    let mut roots: Vec<usize> = reads.iter().map(|read| read.root).filter(|root| Some(*root) != head).collect();
    roots.sort_unstable();
    roots.dedup();
    // `<body>` hidden itself is built like any hidden element. For `<head>` alone, `<body>` is gone
    // through with nothing in it to build.
    let plan = match roots.iter().any(|root| Some(*root) == body) {
        true => Ok(RestylePlan { roots: Vec::new(), path: Default::default(), pending: HashMap::new() }),
        false => restyle_plan(document, &roots),
    };
    let Ok(mut plan) = plan else {
        return false;
    };
    if roots.is_empty() {
        plan.path.extend(body);
    }
    lctx.install_web_fonts_for(&building.font_site);
    let missed = restyle_styles(lctx, lay, document, building, sheets, javascript_enabled, plan);
    if let Some(why) = missed {
        // The build took the reads.
        *lay.hidden_styles.wanted.borrow_mut() = reads;
        debug!(why, "Style of hidden elements: restyle missed, a build of the page");
        return false;
    }
    lay.hidden_reads.one_by_one.set(lay.hidden_reads.one_by_one.get() + 1);
    debug!(reads = reads.len(), ms = started.elapsed().as_secs_f64() * 1000.0, "Styled hidden elements for a read");
    true
}

impl layout_ctx::LayoutCtx {
    /// At the start of a build: which hidden elements it styles.
    pub(crate) fn begin_hidden_styles(&self, document: &Document) {
        self.with_building_lay(|lay| {
            let reads = lay.hidden_styles.wanted.take();
            let in_place = lay.styles_in_place.get();
            let everything = !in_place && lay.hidden_reads.at_build(!reads.is_empty());
            let scope = match reads.is_empty() {
                true => HiddenScope::Nothing,
                false if everything => HiddenScope::Everything,
                false => HiddenScope::of_reads(document, &reads),
            };
            *lay.hidden_scope.borrow_mut() = Rc::new(scope);
            // A restyle keeps the notes outside what it builds; `held` tells `under_hidden` they
            // exist (#1670 R1).
            let held = lay.boxless_styles.borrow().values().any(|n| n.hidden);
            lay.hidden_styles.held.set(held);
        });
    }

    /// Which hidden elements this build styles, and whether beside the styles there are. `None` with no view.
    fn hidden_scope(&self) -> Option<(Rc<HiddenScope>, bool)> {
        self.with_building_lay(|lay| (lay.hidden_scope.borrow().clone(), lay.styles_in_place.get()))
    }

    /// The style a read left of a hidden element.
    fn hidden_note_style(&self, node: usize) -> Option<rustkit_layout::LayoutStyle> {
        self.with_building_lay(|lay| {
            let notes = lay.boxless_styles.borrow();
            notes.get(&node).filter(|n| n.hidden && !n.svg).map(|n| n.box_.style.clone())
        })
        .flatten()
    }

    /// `node`, which a restyle builds, is not hidden: a style a read left while it was goes.
    pub(crate) fn note_shown(&self, node: &Rc<Node>) {
        self.with_building_lay(|lay| {
            if lay.has_hidden_style(node.id.raw()) {
                lay.boxless_styles.borrow_mut().remove(&node.id.raw());
            }
        });
    }

    /// `<head>`'s computed style (`display: none` whatever is declared:
    /// it never generates a box here) and its subtree's, for script
    /// (YAHOO-Y1). `root_ancestor` is `<html>`'s chain entry.
    pub(crate) fn note_head_styles(
        &self,
        head: &Rc<Node>,
        stylesheets: &[Stylesheet],
        css_vars: &HashMap<String, String>,
        root_ancestor: &[Ancestor],
        html_style: &ComputedStyle,
    ) {
        let Some((scope, in_place)) = self.hidden_scope() else {
            return;
        };
        if !in_place {
            self.with_building_lay(|lay| {
                // Only reads leave styles here.
                if lay.hidden_styles.held.get() {
                    lay.boxless_styles.borrow_mut().remove(&head.id.raw());
                    lay.forget_hidden_notes(head);
                }
            });
        }
        if !scope.wants(head.id.raw()) {
            return;
        }
        let NodeType::Element { tag_name, attributes, .. } = &head.node_type else {
            return;
        };
        let _relational = RelationalNodeScope::enter(Some(head.clone()));
        let siblings = head.parent().map(|p| {
            p.children().iter().filter(|c| matches!(c.node_type, NodeType::Element { .. })).count()
        });
        let sib = SiblingContext {
            index: 0,
            count: siblings.unwrap_or(1).max(1),
            type_index: 0,
            type_count: 1,
            has_children: Engine::node_has_children(head),
        };
        let mut style = self.compute_style_for_element(
            tag_name,
            attributes,
            stylesheets,
            css_vars,
            root_ancestor,
            &[],
            sib,
            Some(html_style),
        );
        self.resolve_computed_values(&mut style, Some(html_style));
        style.display = rustkit_css::Display::None;
        let mut styled = LayoutBox::new(BoxType::Block, style);
        styled.node_id = Some(head.id.raw());
        self.note_boxless_style_as(&styled, Some(html_style), true, false);
        self.note_hidden_subtree_styles(
            head,
            "head",
            attributes,
            stylesheets,
            css_vars,
            root_ancestor,
            &styled.style,
            false,
        );
    }

    /// YAHOO-Y1: style what this build wants (`HiddenScope`) of the elements under `node`, one that
    /// generates no box (`display: none`, `<head>`), for `getComputedStyle` alone. Chrome reads each
    /// such element's own computed value (an abspos `inline-block` in `<head>` reads `block`); with
    /// nothing styled they read `none`, and ad-block bait checks took that for an ad blocker.
    /// Cascade and computed values only: no boxes, no transitions, no memo, no restyle bookkeeping.
    /// `ancestors` are `node`'s, `style` is its computed style. A build with no view (nothing can
    /// read the notes) styles nothing. `svg`: `node` is an inline svg whose content a read asked for
    /// (`ViewLayout::svg_walked`), and all of it is styled.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_hidden_subtree_styles(
        &self,
        node: &Rc<Node>,
        tag_lower: &str,
        attributes: &rustkit_dom::AttrMap,
        stylesheets: &[Stylesheet],
        css_vars: &HashMap<String, String>,
        ancestors: &[Ancestor],
        style: &ComputedStyle,
        svg: bool,
    ) {
        let Some((scope, in_place)) = self.hidden_scope() else {
            return;
        };
        // A restyle keeps the notes of what it does not build. Under an element it built they may be
        // stale: forgotten, a read asks for them again.
        if !in_place && !svg && RESTYLE_BUILD.with(|b| b.borrow().is_some()) {
            self.with_building_lay(|lay| lay.forget_hidden_notes(node));
        }
        let scope = match svg {
            true => &HiddenScope::Everything,
            false => &*scope,
        };
        self.style_hidden_children(node, tag_lower, attributes, stylesheets, css_vars, ancestors, style, svg, scope, in_place);
    }

    /// `note_hidden_subtree_styles`' walk. `in_place`: the notes there are are current, and an element
    /// on the way that has one keeps it.
    #[allow(clippy::too_many_arguments)]
    fn style_hidden_children(
        &self,
        node: &Rc<Node>,
        tag_lower: &str,
        attributes: &rustkit_dom::AttrMap,
        stylesheets: &[Stylesheet],
        css_vars: &HashMap<String, String>,
        ancestors: &[Ancestor],
        style: &ComputedStyle,
        svg: bool,
        scope: &HiddenScope,
        in_place: bool,
    ) {
        let children: Vec<Rc<Node>> = node
            .children()
            .iter()
            .filter(|c| matches!(c.node_type, NodeType::Element { .. }))
            .cloned()
            .collect();
        // Each child after the last one wanted is only counted.
        let Some(last) = children.iter().rposition(|c| scope.wants(c.id.raw())) else {
            return;
        };
        let carried = match document_rule_index(stylesheets) {
            Some(ix) => ix.reads.ancestor_entry_attributes(attributes),
            None => attributes.clone(),
        };
        let mut chain: Vec<Ancestor> = Vec::with_capacity(ancestors.len() + 1);
        chain.push(Rc::new((
            tag_lower.to_string(),
            element_classes(attributes),
            attributes.get("id").cloned(),
            Some(Rc::new(carried)),
        )));
        chain.extend(ancestors.iter().cloned());
        let mut type_totals: HashMap<String, usize> = HashMap::new();
        for c in &children {
            if let NodeType::Element { tag_name, .. } = &c.node_type {
                *type_totals.entry(lower_tag(tag_name).into_owned()).or_insert(0) += 1;
            }
        }
        let mut type_seen: HashMap<String, usize> = HashMap::new();
        let mut preceding: Vec<SiblingKey> = Vec::with_capacity(children.len());
        for child in &children[..=last] {
            let NodeType::Element { tag_name, attributes, .. } = &child.node_type else {
                continue;
            };
            let t = lower_tag(tag_name).into_owned();
            let live = self.live_attributes(child, &t, attributes);
            // Metadata elements read `display: none` from the no-style
            // fallback, as in Chrome; a site's `<head>` holds hundreds, and
            // styling them would cost every build. They still count as
            // siblings for `:nth-child()`.
            if matches!(
                &*t,
                "script" | "style" | "meta" | "link" | "title" | "base" | "template" | "noscript"
            ) {
                *type_seen.entry(t.clone()).or_insert(0) += 1;
                let state = ElementState::of(&t, &live);
                preceding.push((t, element_classes(&live), attributes.get("id").cloned(), state));
                continue;
            }
            let wanted = scope.wants(child.id.raw());
            let kept = (wanted && in_place && !svg).then(|| self.hidden_note_style(child.id.raw())).flatten();
            let sib = SiblingContext {
                index: preceding.len(),
                count: children.len(),
                type_index: type_seen.get(&t).copied().unwrap_or(0),
                type_count: type_totals.get(&t).copied().unwrap_or(1),
                has_children: Engine::node_has_children(child),
            };
            if wanted {
                #[cfg(test)]
                if kept.is_none() {
                    HIDDEN_STYLED.with(|n| n.set(n.get() + 1));
                }
                let child_style = kept.unwrap_or_else(|| {
                    let mut child_style = {
                        let _relational = RelationalNodeScope::enter(Some(child.clone()));
                        let _own = shadow_tree::OwnRules::install(child, &t, &live, &chain, sib);
                        self.compute_style_for_element(
                            tag_name,
                            &live,
                            stylesheets,
                            css_vars,
                            &chain,
                            &preceding,
                            sib,
                            Some(style),
                        )
                    };
                    self.resolve_computed_values(&mut child_style, Some(style));
                    // The build's blockification (CSS Display 3 §2.7), for the
                    // value script reads; `none` and `contents` stay.
                    let out_of_flow = matches!(
                        child_style.position,
                        rustkit_css::Position::Absolute | rustkit_css::Position::Fixed
                    );
                    if out_of_flow {
                        child_style.float = rustkit_css::Float::None;
                    }
                    let is_item = style.blockifies_children();
                    if is_item || out_of_flow || child_style.float != rustkit_css::Float::None {
                        child_style.display = child_style.display.blockified();
                    }
                    let mut noted = LayoutBox::new(BoxType::Block, child_style);
                    noted.node_id = Some(child.id.raw());
                    self.note_boxless_style_as(&noted, Some(style), true, svg);
                    noted.style
                });
                self.style_hidden_children(
                    child, &t, &live, stylesheets, css_vars, &chain, &child_style, svg, scope, in_place,
                );
            }
            *type_seen.entry(t.clone()).or_insert(0) += 1;
            let state = ElementState::of(&t, &live);
            preceding.push((t, element_classes(&live), attributes.get("id").cloned(), state));
        }
    }
}
