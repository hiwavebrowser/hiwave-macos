//! Builds of a part of the page keep what is on record of all other elements, so what is on record of an element that
//! left the document would stay. A whole build starts the records anew; this is for a page that rarely has one.

use super::*;

/// Fewer records than this are never looked through.
const FEW: usize = 1024;

/// Whether `node` is in `document`'s tree, or in a shadow tree in it.
pub(crate) fn is_connected(document: &Document, node: &Rc<Node>) -> bool {
    let mut at = node.clone();
    loop {
        if Rc::ptr_eq(&at, document.root()) {
            return true;
        }
        // A shadow tree is in the document through its host.
        match at.parent().or_else(|| at.shadow_host()) {
            Some(parent) => at = parent,
            None => return false,
        }
    }
}

/// Drops what is on record of elements that left the document, when the records have doubled since it last did. Each
/// relayout looks, and each forced read: that one without `memo`, which it does not add to.
pub(crate) fn drop_if_doubled(lay: &layout_ctx::ViewLayout, mut memo: Option<&mut StyleMemo>, document: &Document) {
    let held = |memo: &Option<&mut StyleMemo>| {
        memo.as_ref().map_or(0, |memo| memo.memoized() + memo.stale.len()) + lay.boxless_styles.borrow().len() + lay.pseudo_styles.borrow().len() + lay.container_facts.borrow().len()
    };
    if held(&memo) <= FEW.max(2 * lay.records_kept.get()) {
        return;
    }
    let mut known = HashMap::new();
    let mut here = |raw: usize| *known.entry(raw).or_insert_with(|| Engine::node_connected(document, raw));
    if let Some(memo) = memo.as_mut() {
        memo.styles.retain(|node, _| here(node.raw()));
        memo.pseudos.retain(|(node, _), _| here(node.raw()));
        memo.stale.retain(|node| here(node.raw()));
    }
    lay.boxless_styles.borrow_mut().retain(|node, _| here(*node));
    lay.pseudo_styles.borrow_mut().retain(|(node, _), _| here(*node));
    lay.container_facts.borrow_mut().retain(here);
    lay.records_kept.set(held(&memo));
}

pub(crate) const FLOATS_MOVED: &str = "a float came or went beside containers";
pub(crate) const UNSETTLED: &str = "container sizes had not settled";
pub(crate) const SVG_MOVES: &str = "an svg's paint moves";
/// Not misses: what these find is built again with what was written.
pub(crate) const MOVED: &str = "animated when the tree was kept";
pub(crate) const PATCHED: &str = "put in while other things were around";

/// Why the kept box tree cannot take in a build of some elements only, if it cannot: something no write is on record
/// for changed since it was built (`Surroundings`), a float did (`BuildFacts::floats_moved`), the sizes of containers
/// had not settled, or an svg's paint moves.
pub(crate) fn outdated(lay: &layout_ctx::ViewLayout, around: &forced_reuse::Surroundings) -> Option<&'static str> {
    let unsettled = lay.script_unlaid_unsettled.get().then_some(UNSETTLED);
    let moved = lay.container_facts.borrow().floats_moved.then_some(FLOATS_MOVED);
    let before = lay.script_unlaid_around.borrow();
    // A zoom lays the page out at once (`Engine::rescale`), and that build is a whole one.
    debug_assert!(before.as_ref().is_none_or(|before| before.same_scale(around)), "a tree of another zoom");
    let other = before.as_ref().filter(|before| *before != around).map(|before| before.first_difference(around));
    // An svg's moving paint is in its raster, not in a box that could be built alone.
    let svg = (lay.animations.borrow().svg_moving() || lay.script_unlaid_svg_moved.get()).then_some(SVG_MOVES);
    [unsettled, other, moved, svg].into_iter().flatten().find(|why| counts(why))
}

/// Whether the check that says `why` counts. Always, but for tests that show what goes wrong without it.
pub(crate) fn counts(why: &str) -> bool {
    #[cfg(test)]
    let ignored = IGNORED.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let ignored = "";
    why != ignored
}

#[cfg(test)]
thread_local! {
    /// The check that does not count (`counts`).
    pub(crate) static IGNORED: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    /// How often [`note_patched`] had something to note.
    pub(crate) static PATCHED_ELSEWHERE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The boxes of `patched` were put into the kept tree as they are in `around`. Where that is not what the tree was kept
/// in, the next build of a part builds them again: by then the pointer may be back where it was, and nothing else would
/// tell that these boxes are of another time. What the tree says it was kept in stays, as the rest of it is from then.
pub(crate) fn note_patched(lay: &layout_ctx::ViewLayout, patched: &[usize], around: &forced_reuse::Surroundings) {
    if lay.script_unlaid_around.borrow().as_ref() == Some(around) || !counts(PATCHED) {
        return;
    }
    #[cfg(test)]
    PATCHED_ELSEWHERE.with(|c| c.set(c.get() + 1));
    lay.build_again(patched.iter().copied());
}

/// Parts of a table stand in boxes that no element has: whether `fresh` would stand in others than `kept` did.
pub(crate) fn other_table_part(kept: &LayoutBox, fresh: &LayoutBox) -> bool {
    let (was, is) = (kept.style.display, fresh.style.display);
    was != is && (was.is_table_internal() || is.is_table_internal())
}

/// Whether `fresh` may need such a box between it and `parent`.
pub(crate) fn needs_table_box(parent: &LayoutBox, fresh: &LayoutBox) -> bool {
    let (above, is) = (parent.style.display, fresh.style.display);
    let of_table = is.is_table_internal() || above.is_table() || above.is_table_internal();
    of_table && !parent.children.first().is_some_and(|first| first.style.display == is)
}

/// Drops the styles on record of what has no box at and under `roots`, which are built again: an element that is
/// not met this time has none.
pub(crate) fn forget_under(lay: &layout_ctx::ViewLayout, document: &Document, roots: &[usize]) {
    let (mut boxless, mut pseudos) = (lay.boxless_styles.borrow_mut(), lay.pseudo_styles.borrow_mut());
    if boxless.is_empty() && pseudos.is_empty() {
        return;
    }
    let mut under: Vec<Rc<Node>> = roots.iter().filter_map(|root| document.get_node(rustkit_dom::NodeId::new(*root))).collect();
    let mut met = HashSet::new();
    while let Some(node) = under.pop() {
        met.insert(node.id.raw());
        under.extend(node.children());
        under.extend(node.shadow_root());
    }
    boxless.retain(|node, _| !met.contains(node));
    pseudos.retain(|(node, _), _| !met.contains(node));
}

#[cfg(all(test, feature = "headless"))]
mod tests {
    use super::*;
    use crate::restyle_plan::{set_retained_styles_for_test, splices_for_test};

    /// Elements come, shown and hidden, and go again, turn after turn.
    #[test]
    fn what_left_the_document_is_forgotten() {
        set_retained_styles_for_test(Some(RetainedStyles::Boxes));
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        let html = "<!doctype html><style>p::before{content:'a'}.h{display:none}.c{container-type:inline-size}\
                    @container (min-width:1px){b{color:red}}</style><body><div id=o></div><div id=r>r</div></body>";
        engine.load_html(view, html).expect("load");
        let (spliced, mut most) = (splices_for_test().0, 0);
        for turn in 0..120 {
            let script = format!(
                "var o = document.getElementById('o'), d = document.createElement('div');\
                 d.innerHTML = '<div class=c><p><b>{turn}</b></p></div>'.repeat(10) + '<div class=h>' + '<i>{turn}</i>'.repeat(20) + '</div>';\
                 if (o.firstChild) o.firstChild.remove(); o.append(d); getComputedStyle(d.lastChild.lastChild).color"
            );
            engine.execute_script(view, &script).expect("script");
            let view = &engine.views[&view];
            let memo = view.retained_styles.as_ref().map_or(0, |memo| memo.memoized());
            most = most.max(memo + view.lay.boxless_styles.borrow().len() + view.lay.pseudo_styles.borrow().len());
        }
        set_retained_styles_for_test(None);
        assert!(splices_for_test().0 - spliced > 60, "{:?}", splices_for_test());
        assert!(most <= FEW + 400, "{most} records for a page of 80 elements");
    }
}
