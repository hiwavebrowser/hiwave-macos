//! Which `<meta http-equiv=Content-Security-Policy>` give a document a policy, and that it stays. The pages of
//! `tools/parity_oracle/frame_load_cases.json` have the same from Chrome 148.

use crate::*;
use std::rc::Rc;

fn page(head: &str, body: &str) -> Document {
    Document::parse_html(&format!("<html><head>{head}</head><body>{body}</body></html>")).unwrap()
}

fn meta(doc: &Document, pairs: &[(&str, &str)]) -> Rc<Node> {
    doc.create_node(NodeType::Element {
        tag_name: "meta".into(),
        namespace: String::from("http://www.w3.org/1999/xhtml"),
        attributes: pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    })
}

const A: &str = r#"<meta http-equiv="content-SECURITY-policy" content="frame-src a">"#;

#[test]
fn a_policy_meta_counts_in_the_head_only_and_in_order() {
    assert!(page("", "<p>x").meta_policies().is_empty());
    assert!(page("", A).meta_policies().is_empty());
    assert!(page(r#"<meta name=x content=y><meta http-equiv=refresh content=1>"#, "").meta_policies().is_empty());
    let two = format!("{A}<meta http-equiv=Content-Security-Policy content='frame-src b'>");
    assert_eq!(page(&two, A).meta_policies(), ["frame-src a", "frame-src b"]);
}

#[test]
fn a_templates_contents_bring_no_policy() {
    // As the parser puts them in, in a template inside another, and in a template the parser moves (the end tag
    // of an element it is misnested in).
    let referrer = r#"<meta name=referrer content=no-referrer>"#;
    for holder in ["<template>@</template>", "<template><div><template>@</template></div></template>"] {
        let doc = page(&holder.replace('@', &format!("{A}{referrer}")), "");
        assert!(doc.meta_policies().is_empty(), "{holder}");
        assert_eq!(doc.meta_referrer_policy(), None, "{holder}");
    }
    let doc = page("", &format!("<b><p><template>{referrer}</template></b>x</p>"));
    assert_eq!(doc.meta_referrer_policy(), None, "moved");
    // What stands behind the template counts.
    let doc = page(&format!("<template>x</template>{A}{referrer}"), "");
    assert_eq!(doc.meta_policies(), ["frame-src a"]);
    assert_eq!(doc.meta_referrer_policy(), Some("no-referrer"));
}

#[test]
fn a_child_a_script_gives_the_template_itself_counts() {
    let doc = page("<template id=t></template>", "");
    let t = doc.get_element_by_id("t").unwrap();
    t.append_child(meta(&doc, &[("http-equiv", "Content-Security-Policy"), ("content", "frame-src a")]));
    t.append_child(meta(&doc, &[("name", "referrer"), ("content", "origin")]));
    assert_eq!(doc.meta_policies(), ["frame-src a"]);
    assert_eq!(doc.meta_referrer_policy(), Some("origin"));
}

#[test]
fn a_meta_of_svg_is_another_element() {
    let doc = page("", "");
    let attributes = [("http-equiv", "Content-Security-Policy"), ("content", "frame-src a")];
    doc.head().unwrap().append_child(doc.create_node(NodeType::Element {
        tag_name: "meta".into(),
        namespace: String::from("http://www.w3.org/2000/svg"),
        attributes: attributes.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    }));
    assert!(doc.meta_policies().is_empty());
}

#[test]
fn one_a_script_puts_in_counts_and_stays_when_it_goes() {
    let (doc, other) = (page("", ""), page("", ""));
    let m = meta(&doc, &[("http-equiv", "Content-Security-Policy"), ("content", "frame-src a")]);
    assert!(doc.meta_policies().is_empty(), "made, not yet in");
    doc.head().unwrap().append_child(m.clone());
    assert_eq!(doc.meta_policies(), ["frame-src a"]);
    m.remove_from_parent();
    assert_eq!(doc.meta_policies(), ["frame-src a"]);
    assert!(other.meta_policies().is_empty(), "another document's");
    for _ in 0..3 {
        doc.head().unwrap().append_child(m.clone());
        m.remove_from_parent();
    }
    assert_eq!(doc.meta_policies(), ["frame-src a"], "one it has already is not another one");
}
