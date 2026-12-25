//! Which elements a document has to consider for `autofocus` (HTML 6.6.7): those with the attribute when they went into
//! it, in the order they did. What Chrome 148 does with them: `docs/diagnostics/2026-12-23/autofocus_cft148.json`.

use super::*;
use crate::*;

fn page(body: &str) -> Document {
    Document::parse_html(&format!("<html><body>{body}</body></html>")).unwrap()
}

fn taken(doc: &Document) -> Vec<String> {
    let ids = doc.take_autofocus_candidates();
    ids.into_iter().map(|id| doc.get_node(id).unwrap().get_attribute("id").unwrap().to_string()).collect()
}

fn field(doc: &Document, id: &str) -> Rc<Node> {
    let attributes = [("id", id), ("autofocus", "")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    doc.create_node(NodeType::Element {
        tag_name: "input".into(),
        namespace: "http://www.w3.org/1999/xhtml".into(),
        attributes,
    })
}

#[test]
fn parsed_ones_come_in_order_and_once() {
    let doc = page("<input id=a><p><input id=b autofocus></p><input id=c autofocus=false>");
    assert_eq!(taken(&doc), ["b", "c"]);
    assert!(taken(&doc).is_empty());
}

#[test]
fn an_inserted_one_counts_when_it_reaches_the_document() {
    let doc = page("<p id=p></p><p id=q></p>");
    let (p, q) = (doc.get_element_by_id("p").unwrap(), doc.get_element_by_id("q").unwrap());
    let holder = doc.create_node(NodeType::DocumentFragment);
    let (a, b) = (field(&doc, "a"), field(&doc, "b"));
    holder.append_child(a.clone());
    holder.append_child(b.clone());
    assert!(taken(&doc).is_empty(), "not in the document yet");
    for n in [&a, &b] {
        n.remove_from_parent();
        q.append_child(n.clone());
    }
    // Moved: it goes behind the others, wherever it now is.
    a.remove_from_parent();
    p.append_child(a);
    assert_eq!(taken(&doc), ["b", "a"]);
}

#[test]
fn a_subtree_and_a_shadow_tree_are_looked_through() {
    let doc = page("<p id=p></p>");
    let p = doc.get_element_by_id("p").unwrap();
    let host = doc.create_node(NodeType::Element {
        tag_name: "div".into(),
        namespace: "http://www.w3.org/1999/xhtml".into(),
        attributes: Default::default(),
    });
    let root = doc.attach_shadow(&host, ShadowRootInit::open()).unwrap();
    root.append_child(field(&doc, "s"));
    host.append_child(field(&doc, "k"));
    assert!(taken(&doc).is_empty());
    p.append_child(host);
    assert_eq!(taken(&doc), ["s", "k"]);
    root.append_child(field(&doc, "t"));
    assert_eq!(taken(&doc), ["t"]);
}

#[test]
fn each_document_has_its_own() {
    let (one, two) = (page("<input id=a autofocus>"), page("<input id=b autofocus>"));
    assert_eq!(taken(&two), ["b"]);
    assert_eq!(taken(&one), ["a"]);
}

fn steps(run: impl FnOnce()) -> usize {
    let before = STEPS.with(|s| s.get());
    run();
    STEPS.with(|s| s.get()) - before
}

#[test]
fn many_fields_are_looked_at_once_each() {
    let doc = page("<p id=p></p>");
    let p = doc.get_element_by_id("p").unwrap();
    let work = steps(|| {
        for i in 0..20_000 {
            p.append_child(field(&doc, &format!("f{i}")));
        }
        let got = taken(&doc);
        assert_eq!((got.len(), got[0].as_str()), (MOST, "f0"));
    });
    assert!(work <= 2 * 20_000, "{work}");
    // Room again.
    p.append_child(field(&doc, "z"));
    assert_eq!(taken(&doc), ["z"]);
}

/// Documents nobody shows are never asked: they cost the shown one nothing, and go once freed.
#[test]
fn many_documents_are_looked_at_about_once_each() {
    let shown = page("<input id=a autofocus>");
    let mut kept = Vec::new();
    let work = steps(|| kept.extend((0..2_000).map(|_| page("<input id=b autofocus>"))));
    assert!(work <= 4 * 2_000, "{work}");
    assert_eq!(steps(|| assert_eq!(taken(&shown), ["a"])), 1);
    drop(kept);
    let work = steps(|| (0..5_000).for_each(|_| drop(page("<input id=b autofocus>"))));
    assert!(work <= 4 * 5_000, "{work}");
    assert!(CANDIDATES.with(|all| all.borrow().documents.len()) < 100);
}
