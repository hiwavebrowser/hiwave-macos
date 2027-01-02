//! Tools to compare this parser with another on recorded pages, and to time
//! hostile markup. Each reads one `HTML_CASE` and is run in its own process.

use rustkit_dom::{Document, Node, NodeType};
use std::fmt::Write;
use std::rc::Rc;
use std::time::Instant;

fn dump(nodes: Vec<Rc<Node>>, out: &mut String) {
    // An explicit stack: a page may be nested deeper than ours.
    let mut pending: Vec<(Rc<Node>, usize)> = nodes.into_iter().rev().map(|n| (n, 0)).collect();
    while let Some((node, depth)) = pending.pop() {
        let _ = write!(out, "{:depth$}", "");
        match &node.node_type {
            NodeType::Element { tag_name, namespace, attributes } => {
                let _ = write!(out, "<{}{tag_name}", if namespace.ends_with("xhtml") { "" } else { "~" });
                let mut attrs: Vec<_> = attributes.iter().collect();
                attrs.sort();
                for (name, value) in attrs {
                    let _ = write!(out, " {name}={value:?}");
                }
                out.push('>');
            }
            NodeType::Text(data) => drop(write!(out, "{data:?}")),
            NodeType::Comment(data) => drop(write!(out, "<!--{data:?}")),
            NodeType::DocumentType { name, .. } => drop(write!(out, "<!DOCTYPE {name}>")),
            other => drop(write!(out, "{other:?}")),
        }
        out.push('\n');
        if let Some(root) = node.shadow_root() {
            pending.extend(root.children().into_iter().rev().map(|n| (n, depth + 1)));
        }
        pending.extend(node.children().into_iter().rev().map(|n| (n, depth + 1)));
    }
}

/// `HTML_CASE` is a page: writes its tree as a document, and as the
/// `innerHTML` of a few elements, to `HTML_OUT.<context>`.
#[test]
#[ignore = "a tool: needs HTML_CASE and HTML_OUT"]
fn trees() {
    let (Ok(page), Ok(out)) = (std::env::var("HTML_CASE"), std::env::var("HTML_OUT")) else { return };
    let html = String::from_utf8_lossy(&std::fs::read(page).unwrap()).into_owned();
    for context in ["document", "div", "template", "select", "tr"] {
        let mut tree = String::new();
        if context == "document" {
            dump(Document::parse_html_scripted(&html, true).unwrap().root().children(), &mut tree);
        } else {
            dump(Document::new().parse_fragment(&html, context).unwrap(), &mut tree);
        }
        std::fs::write(format!("{out}.{context}"), tree).unwrap();
    }
}

fn distinct(n: usize) -> String {
    (0..n).map(|i| format!("<b id=b{i}>")).collect()
}

/// `HTML_CASE` names the markup: prints the time to parse it.
#[test]
#[ignore = "a tool: needs HTML_CASE"]
fn hostile() {
    let Ok(case) = std::env::var("HTML_CASE") else { return };
    const N: usize = 50_000;
    let html = match case.as_str() {
        "deep-div" => "<div>".repeat(N),
        "deep-b" => "<b>".repeat(N),
        "deep-svg" => format!("<svg>{}", "<g>".repeat(N)),
        "deep-table" => "<table><tr><td>".repeat(N / 3),
        "misnest" => "<b><p>".repeat(N / 50),
        "misnest-a" => "<a><div>".repeat(N / 50),
        "foster" => format!("<table>{}", "<i>x</i>".repeat(N)),
        "foster-text" => format!("<table>{}", "x<tr>".repeat(N)),
        "a-under-objects" => "<object>".repeat(N) + &"<a>".repeat(N),
        "text-between-tables" => "<table>x<tr>y</table>".repeat(N),
        "body-tags" => (0..N).fold("<body>".to_string(), |s, i| s + "<body a" + &i.to_string() + ">"),
        "end-tags" => "</p>".repeat(N),
        "end-tags-deep" => format!("{}{}", "<div>".repeat(1000), "</x>".repeat(N)),
        "attributes" => format!("<p{}>", (0..N).fold(String::new(), |s, i| s + " a" + &i.to_string() + "=1")),
        "attribute-20mb" => format!("<p a='{}'>", "x&amp;".repeat(4 << 20)),
        "text-20mb" => "x &amp; ".repeat(20 << 17),
        "comment-20mb" => format!("<!--{}", "--".repeat(10 << 20)),
        "references" => "&".repeat(1 << 20),
        "less-than" => "<".repeat(1 << 20),
        "raw-ends" => format!("<textarea>{}", "</textareb>".repeat(N)),
        "div-heading-ends" => "<div>".repeat(N) + &"</h1>".repeat(N),
        "div-forms" => "<div>".repeat(N) + &"<form>".repeat(N),
        "table-div" => format!("<table>{}", "<div>".repeat(N)),
        "heading-object" => format!("<h1><object>{}{}", "<div>".repeat(N), "</h1>".repeat(N)),
        "b-around-div" => format!("<b>{}{}", "<div>".repeat(N), "</b>".repeat(N)),
        "div-tables" => "<div>".repeat(N) + &"<table></table>".repeat(N),
        "templates" => "<template>".repeat(N),
        "b-children" => format!("<b><p>{}</b>", "<br>".repeat(N)),
        "distinct-b" => distinct(N),
        "distinct-b-ends" => distinct(N) + "<p>x" + &"</b>".repeat(N),
        "reopened" => format!("<div>{}</div>{}", distinct(N / 5), "<div>x</div>".repeat(N / 5)),
        "many-siblings" => "<p>x".repeat(N * 4),
        other => panic!("no case {other}"),
    };
    let start = Instant::now();
    let doc = Document::parse_html_scripted(&html, true).unwrap();
    println!("{case}: parsed {} bytes in {:?}, {} nodes", html.len(), start.elapsed(), doc.live_node_count());
    let start = Instant::now();
    drop(doc);
    println!("{case}: freed in {:?}", start.elapsed());
}
