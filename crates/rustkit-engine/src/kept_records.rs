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

/// Drops what is on record of elements that left the document, when the records have doubled since it last did.
pub(crate) fn drop_if_doubled(lay: &layout_ctx::ViewLayout, memo: &mut StyleMemo, document: &Document) {
    let held = |memo: &StyleMemo| {
        memo.memoized() + memo.stale.len() + lay.boxless_styles.borrow().len() + lay.pseudo_styles.borrow().len() + lay.container_facts.borrow().len()
    };
    if held(memo) <= FEW.max(2 * lay.records_kept.get()) {
        return;
    }
    let mut known = HashMap::new();
    let mut here = |raw: usize| *known.entry(raw).or_insert_with(|| Engine::node_connected(document, raw));
    memo.styles.retain(|node, _| here(node.raw()));
    memo.pseudos.retain(|(node, _), _| here(node.raw()));
    memo.stale.retain(|node| here(node.raw()));
    lay.boxless_styles.borrow_mut().retain(|node, _| here(*node));
    lay.pseudo_styles.borrow_mut().retain(|(node, _), _| here(*node));
    lay.container_facts.borrow_mut().retain(here);
    lay.records_kept.set(held(memo));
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
