//! What a script writes is parsed as if the markup had stood right after the
//! script: each case is compared with a parse of that source.

use rustkit_dom::{Document, DocumentWriter, Node, NodeType};
use std::rc::Rc;

fn dump(node: &Rc<Node>) -> String {
    let inner: Vec<String> = node.children().iter().map(dump).collect();
    match &node.node_type {
        NodeType::Element { tag_name, attributes, .. } => {
            let attrs: String = attributes.iter().map(|(k, v)| format!(" {k}={v}")).collect();
            format!("<{tag_name}{attrs}>{}</>", inner.concat())
        }
        NodeType::Text(data) => format!("{data:?}"),
        NodeType::Comment(data) => format!("<!--{data}-->"),
        _ => inner.concat(),
    }
}

/// The document with `written` written by the script, in pieces of `size`.
fn written(before: &str, written: &str, after: &str, size: usize) -> String {
    let source = format!("{before}<script id=writes></script>{after}");
    let doc = Rc::new(Document::parse_html_scripted(&source, true).unwrap());
    let script = doc.get_element_by_id("writes").unwrap();
    let mut writer = DocumentWriter::new(&doc, &script).unwrap();
    let chars: Vec<char> = written.chars().collect();
    for piece in chars.chunks(size) {
        writer.write(&piece.iter().collect::<String>());
        while writer.run().is_some() {}
    }
    writer.finish();
    dump(doc.root())
}

fn check(before: &str, markup: &str, after: &str) {
    let spliced = format!("{before}<script id=writes></script>{markup}{after}");
    let wanted = dump(Document::parse_html_scripted(&spliced, true).unwrap().root());
    for size in [1, 5, 1000] {
        assert_eq!(written(before, markup, after, size), wanted, "{markup:?} in pieces of {size} after {before:?}");
    }
}

#[test]
fn written_markup_goes_where_the_script_is() {
    for (before, after) in [
        ("<!doctype html><body><p>a</p>", "<p>b</p>"),
        ("<!doctype html><body><div><ul><li>a</li>", "<li>b</li></ul></div>tail"),
        ("<!doctype html><body>text ", " more"),
        ("<!doctype html><body>", ""),
    ] {
        for markup in ["<b id=w>x &amp; y</b>", "word", "<i>1</i><i>2</i>", "<!--c-->", "<script>var a = '<b>';</script><u>u</u>"] {
            check(before, markup, after);
        }
    }
}

#[test]
fn an_element_left_open_takes_what_follows() {
    check("<!doctype html><body><p>a</p>", "<div class=wrap>", "<p>b</p><p>c</p>");
    check("<!doctype html><body><div>", "<section><article>x", "<b>b</b></article></section></div>");
    check("<!doctype html><body><div>", "<p>x", "<div>b</div></div>");
}

#[test]
fn an_end_tag_closes_an_element_the_script_is_in() {
    check("<!doctype html><body><div id=a><p>x</p>", "</div><div id=b>", "<p>y</p></div><p>z</p>");
    check("<!doctype html><body><main><div id=a>", "</div>", "<p>y</p></div></main><p>z</p>");
}

#[test]
fn the_paragraph_or_list_item_the_script_is_in_stays_open() {
    check("<!doctype html><body><p>a ", "<b>x</b> y", " more</p><p>z</p>");
    check("<!doctype html><body><ul><li>a ", "<i>x</i>", " more<li>z</ul>");
    check("<!doctype html><body><ul><li>a ", "<li>b", "</li><li>z</li></ul>");
}

#[test]
fn a_script_in_the_head_writes_into_the_head_or_opens_the_body() {
    let head = "<!doctype html><html><head><title>t</title>";
    check(head, "<link rel=stylesheet href=a.css>", "<meta name=m></head><body><p>b</p></body></html>");
    check(head, "<style>a{}</style><script src=x.js></script>", "</head><body><p>b</p></body></html>");
}

#[test]
fn a_script_in_a_table_cell_or_a_formatting_element() {
    check("<!doctype html><body><table><tr><td>", "<b>x</b>", "y</td><td>z</td></tr></table>");
    check("<!doctype html><body><b>", "<i>x</i>", "y</b>z");
}

#[test]
fn a_written_script_is_answered_at_its_end_tag_and_its_writes_come_first() {
    let doc = Rc::new(Document::parse_html_scripted("<body><script id=s></script><p>after</p>", true).unwrap());
    let mut writer = DocumentWriter::new(&doc, &doc.get_element_by_id("s").unwrap()).unwrap();
    writer.write("<script id=in>1</script><b>outer</b>");
    let inner = writer.run().expect("the written script");
    assert_eq!(doc.get_node(inner).unwrap().get_attribute("id"), Some("in"));
    assert!(doc.get_elements_by_tag_name("b").is_empty(), "the parser is still at the script");
    writer.enter_script();
    writer.write("<i>inner</i>");
    assert!(writer.run().is_none());
    writer.leave_script();
    assert!(writer.run().is_none());
    writer.finish();
    assert_eq!(
        dump(&doc.body().unwrap()),
        "<body><script id=s></><script id=in>\"1\"</><i>\"inner\"</><b>\"outer\"</><p>\"after\"</></>"
    );
}

#[test]
fn a_script_out_of_the_tree_has_no_parser() {
    let doc = Rc::new(Document::parse_html("<body><script id=s></script>").unwrap());
    let script = doc.get_element_by_id("s").unwrap();
    script.remove_from_parent();
    assert!(DocumentWriter::new(&doc, &script).is_none());
}
