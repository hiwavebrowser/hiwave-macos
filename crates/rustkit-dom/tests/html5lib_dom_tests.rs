//! The html5lib tree-construction tests, read back from a `Document`: the
//! parser itself is tested in rustkit-html, this is its DOM sink.

use rustkit_dom::{Document, FragmentContext, Namespace, Node, NodeType, ParseOptions};
use std::path::Path;
use std::rc::Rc;

fn dump(nodes: &[Rc<Node>], depth: usize, out: &mut Vec<String>) {
    let indent = format!("| {}", "  ".repeat(depth));
    for node in nodes {
        match &node.node_type {
            NodeType::DocumentType { name, public_id, system_id } if public_id.is_empty() && system_id.is_empty() => {
                out.push(format!("{indent}<!DOCTYPE {name}>"));
            }
            NodeType::DocumentType { name, public_id, system_id } => {
                out.push(format!("{indent}<!DOCTYPE {name} \"{public_id}\" \"{system_id}\">"));
            }
            NodeType::Text(data) => out.push(format!("{indent}\"{data}\"")),
            NodeType::Comment(data) => out.push(format!("{indent}<!-- {data} -->")),
            NodeType::Element { tag_name, namespace, attributes } => {
                let html = namespace.ends_with("xhtml");
                let prefix = if html { "" } else if namespace.ends_with("svg") { "svg " } else { "math " };
                out.push(format!("{indent}<{prefix}{tag_name}>"));
                let mut attrs: Vec<(String, &String)> = attributes
                    .iter()
                    .map(|(name, value)| match name.split_once(':') {
                        Some(("xlink", local)) if !html && local != "foo" => (format!("xlink {local}"), value),
                        Some(("xml", local @ ("lang" | "space"))) if !html => (format!("xml {local}"), value),
                        Some(("xmlns", "xlink")) if !html => ("xmlns xlink".to_string(), value),
                        None if !html && name == "xmlns" => ("xmlns xmlns".to_string(), value),
                        _ => (name.to_string(), value),
                    })
                    .collect();
                attrs.sort();
                out.extend(attrs.iter().map(|(name, value)| format!("{indent}  {name}=\"{value}\"")));
                let inside = usize::from(html && tag_name == "template");
                if inside == 1 {
                    out.push(format!("{indent}  content"));
                }
                dump(&node.children(), depth + 1 + inside, out);
            }
            NodeType::ProcessingInstruction { target, data } => out.push(format!("{indent}<?{target} {data}>")),
            other => panic!("unexpected {other:?}"),
        }
    }
}

fn parsed(html: &str, context: Option<&str>, scripting: bool) -> String {
    let mut out = Vec::new();
    match context {
        None => dump(&Document::parse_html_scripted(html, scripting).unwrap().root().children(), 0, &mut out),
        Some(context) => {
            let context = match context.split_once(' ') {
                Some(("svg", name)) => FragmentContext::in_namespace(name, Namespace::Svg),
                Some((_, name)) => FragmentContext::in_namespace(name, Namespace::MathMl),
                None => FragmentContext::new(context),
            };
            let options = ParseOptions { scripting, declarative_shadow_roots: false };
            dump(&Document::new().parse_fragment_in(html, context, options), 0, &mut out);
        }
    }
    out.join("\n")
}

#[test]
fn documents_hold_the_trees_of_the_html5lib_tests() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustkit-html/tests/html5lib");
    let known = std::fs::read_to_string(data.join("known_failures.txt")).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(data.join("tree")).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    let (mut passed, mut wrong) = (0, Vec::new());
    for path in files {
        let file = path.file_name().unwrap().to_str().unwrap().to_string();
        let text = std::fs::read_to_string(&path).unwrap();
        for (i, test) in text.strip_prefix("#data\n").unwrap().trim_end_matches('\n').split("\n\n#data\n").enumerate() {
            let id = format!("tree/{file}:{}", i + 1);
            let (head, wanted) = test.split_once("\n#document\n").unwrap_or_else(|| panic!("{id}"));
            let (head, scripting) = match (head.strip_suffix("\n#script-on"), head.strip_suffix("\n#script-off")) {
                (Some(head), _) => (head, true),
                (_, Some(head)) => (head, false),
                _ => (head, false),
            };
            let (html, context) = match head.rsplit_once("#document-fragment\n") {
                Some((html, context)) => (html.strip_suffix('\n').unwrap_or(html), Some(context)),
                None => (head, None),
            };
            let got = parsed(html, context, scripting);
            if got == wanted {
                passed += 1;
            } else if !known.lines().any(|l| l.split_whitespace().next() == Some(&id)) {
                wrong.push(format!("{id}\n{html}\nwanted\n{wanted}\ngot\n{got}"));
            }
        }
    }
    println!("{passed} pass");
    assert!(wrong.is_empty(), "{passed} pass, {} do not:\n\n{}", wrong.len(), wrong.join("\n\n"));
}
