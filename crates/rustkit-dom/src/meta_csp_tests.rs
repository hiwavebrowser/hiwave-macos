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
fn one_a_script_puts_in_counts_and_stays_when_it_goes() {
    let (doc, other) = (page("", ""), page("", ""));
    let m = meta(&doc, &[("http-equiv", "Content-Security-Policy"), ("content", "frame-src a")]);
    assert!(doc.meta_policies().is_empty(), "made, not yet in");
    doc.head().unwrap().append_child(m.clone());
    assert_eq!(doc.meta_policies(), ["frame-src a"]);
    m.remove_from_parent();
    assert_eq!(doc.meta_policies(), ["frame-src a"]);
    assert!(other.meta_policies().is_empty(), "another document's");
}
