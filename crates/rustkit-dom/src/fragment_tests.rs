//! The fragment parser makes its nodes in the document that asked, each once, and leaves nothing else there.
//! It used to build a document of its own, whose nodes were then copied one by one.

use super::{Document, Node, NodeType, QuirksMode, NODES_MADE};
use std::rc::Rc;

fn dump(node: &Rc<Node>) -> String {
    let inner = || node.children().iter().map(dump).collect::<Vec<_>>().join(",");
    match &node.node_type {
        NodeType::Text(text) => format!("'{text}'"),
        NodeType::Comment(data) => format!("!{data}"),
        NodeType::Element { tag_name, .. } => {
            let id = node.get_attribute("id").map(|id| format!("#{id}")).unwrap_or_default();
            format!("{tag_name}{id}({})", inner())
        }
        other => format!("{other:?}"),
    }
}

fn page() -> Document {
    Document::parse_html("<!doctype html><body>").unwrap()
}

#[test]
fn a_node_is_made_once() {
    let doc = page();
    let live = doc.live_node_count();
    let rows: String = (0..1_000)
        .map(|i| format!("<li class=row id=r{i}><input type=checkbox><label>item {i}</label><button></button></li>"))
        .collect();
    let before = NODES_MADE.with(|made| made.get());
    let nodes = doc.parse_fragment(&rows, "ul").unwrap();
    let made = NODES_MADE.with(|made| made.get()) - before;
    assert_eq!(nodes.len(), 1_000);
    assert_eq!(doc.live_node_count() - live, 5_000, "five of each row");
    assert!(made <= 5_010, "{made} nodes made for 5000");
    // The nursery holds the rows till the turn's end, and they what is in them. Then all are gone.
    drop(nodes);
    assert_eq!(doc.live_node_count() - live, 5_000);
    doc.clear_nursery();
    assert_eq!(doc.live_node_count(), live);
}

/// Chrome for Testing 148.0.7778.216: what the context element's `innerHTML` makes of it, and the element
/// `getElementById('x')` names then. Some are made by the parser in another order than they end up in.
#[test]
fn the_tree_and_its_first_id_are_chromes() {
    for (context, html, tree, x) in [
        (
            "div",
            "<table id=a><div id=x>1</div><tr><td id=x>2</table>",
            "div#x('1'),table#a(tbody(tr(td#x('2'))))",
            "div#x('1')",
        ),
        (
            "div",
            "<table><caption id=x>c</caption><i id=x>i</i></table>tail",
            "i#x('i'),table(caption#x('c')),'tail'",
            "i#x('i')",
        ),
        ("div", "<b id=x>1<p>2</b>3</p>", "b#x('1'),p(b#x('2'),'3')", "b#x('1')"),
        ("div", "<b><i><p>x</b>y</i>z</p>", "b(i()),i(),p(i(b('x'),'y'),'z')", ""),
        ("div", "<a>1<a>2", "a('1'),a('2')", ""),
        ("ul", "a<!--c-->&amp;b<li>1<li>2", "'a',!c,'&b',li('1'),li('2')", ""),
        ("div", "<!doctype html><html id=x class=c><head><title>t</title><body id=y>z", "title('t'),'z'", ""),
        ("div", "<table>x<tr>y</table>z", "'xy',table(tbody(tr())),'z'", ""),
        ("tr", "<td>1<td>2</tr>3", "td('1'),td('23')", ""),
        ("div", "<form id=x>1<form id=y>2</form>3</form>", "form#x('12'),'3'", "form#x('12')"),
    ] {
        let doc = page();
        let nodes = doc.parse_fragment(html, context).unwrap();
        for node in &nodes {
            assert!(node.parent().is_none() && node.previous_sibling().is_none() && node.next_sibling().is_none(), "{html}");
            assert!(Rc::ptr_eq(&doc.get_node(node.id).unwrap(), node), "{html}");
        }
        assert_eq!(nodes.iter().map(dump).collect::<Vec<_>>().join(","), tree, "{html}");
        let body = doc.body().unwrap();
        for node in nodes {
            body.append_child(node);
        }
        // What the parser moved about is held by the tree alone.
        doc.clear_nursery();
        drop(crate::take_detached());
        assert_eq!(body.children().iter().map(dump).collect::<Vec<_>>().join(","), tree, "{html}");
        assert_eq!(doc.first_element_with_id("x").map(|found| dump(&found)).unwrap_or_default(), x, "{html}");
    }
}

#[test]
fn nothing_else_of_the_document_changes() {
    let doc = page();
    let tree = dump(&doc.body().unwrap());
    let nodes = doc
        .parse_fragment(
            "<!doctype x><html lang=a><meta name=referrer content=no-referrer><input autofocus><svg></svg>\
             <meta http-equiv=Content-Security-Policy content='frame-src a'>",
            "div",
        )
        .unwrap();
    assert_eq!(doc.quirks_mode(), QuirksMode::NoQuirks);
    assert!(doc.has_svg());
    assert_eq!(doc.meta_referrer_policy(), None);
    assert!(doc.meta_policies().is_empty());
    assert!(doc.take_autofocus_candidates().is_empty());
    assert_eq!(doc.document_element().unwrap().get_attribute("lang"), None);
    assert_eq!(dump(&doc.body().unwrap()), tree);
    // They count when they come into the document.
    let body = doc.body().unwrap();
    let input = nodes.iter().find(|n| n.tag_name() == Some("input")).unwrap().id;
    for node in nodes {
        body.append_child(node);
    }
    assert_eq!(doc.meta_referrer_policy(), Some("no-referrer"));
    assert_eq!(doc.take_autofocus_candidates(), [input]);
}
