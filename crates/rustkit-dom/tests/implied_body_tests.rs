//! A document always gets a body (HTML §13.2.6.4.4 "in head", anything
//! else): text after a head element, or the end of the file, closes the head.

use rustkit_dom::{Document, Node};
use std::rc::Rc;

fn dump(node: &Rc<Node>) -> String {
    let inner: Vec<String> = node.children().iter().map(dump).collect();
    match node.tag_name() {
        Some(tag) if inner.is_empty() => tag.to_string(),
        Some(tag) => format!("{tag}({})", inner.join(",")),
        None => format!("{:?}", node.text_content()),
    }
}

fn tree(html: &str) -> String {
    dump(&Document::parse_html(html).unwrap().document_element().expect("an html element"))
}

#[test]
fn text_after_a_head_element_is_body_text() {
    assert_eq!(tree("<meta charset=utf-8>hello"), r#"html(head(meta),body("hello"))"#);
    assert_eq!(tree("<title>t</title> hello <b>x</b>"), r#"html(head(title("t")," "),body("hello ",b("x")))"#);
    assert_eq!(tree("hello"), r#"html(head,body("hello"))"#);
    assert_eq!(tree("<style>a{}</style>\u{a0}x"), "html(head(style(\"a{}\")),body(\"\\u{a0}x\"))");
}

#[test]
fn the_end_of_the_file_in_the_head_still_makes_a_body() {
    assert_eq!(tree(""), "html(head,body)");
    assert_eq!(tree("<title>t</title>"), r#"html(head(title("t")),body)"#);
    assert_eq!(tree("<style>a{}"), r#"html(head(style("a{}")),body)"#);
    assert_eq!(tree("<head></head><style>a{}"), r#"html(head(style("a{}")),body)"#);
}

#[test]
fn a_fragment_in_a_head_makes_no_body() {
    let doc = Document::parse_html("").unwrap();
    let nodes = doc.parse_fragment("x<meta name=a>y", "head").unwrap();
    assert_eq!(nodes.iter().map(dump).collect::<Vec<_>>(), ["\"x\"", "meta", "\"y\""]);
}

/// `getElementById` answers the first element in tree order.
#[test]
fn the_first_of_two_elements_with_one_id_has_it() {
    let doc = Document::parse_html("<p id=a></p><b id=a></b><b id=''></b>").unwrap();
    assert_eq!(doc.get_element_by_id("a").unwrap().tag_name(), Some("p"));
    assert!(doc.get_element_by_id("").is_none());
}
