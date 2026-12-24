//! The HTML parser bounds the depth of the tree it builds, as Chrome's does: while more than 512
//! elements are open, a new element or comment becomes a sibling of the open element it would have
//! gone into, and text still goes into that open element. So 600 nested `<div>`s make a tree 511 deep
//! below `<body>`, with 90 `<div>`s side by side at the bottom.
//!
//! Each case is `open` repeated `n` times, the text "x", the comment `<!--c-->`, `close` repeated `n`
//! times, then `<p id=after>y</p>`, parsed as a whole document or, for the `inner_` cases, as the
//! `innerHTML` of `<body>`, where one element fewer is open at the start. Expected values: Chrome for
//! Testing 148.0.7778.216, from `docs/diagnostics/2026-12-21/html_parser_depth_cases.mjs`. Each case
//! runs in a child process, because a tree without the bound can be too deep for this thread to walk
//! or free.
//!
//! Run by `cargo test -p rustkit-dom --test html_parser_depth` (the every-crate suites).

use rustkit_dom::{Document, Node, NodeType};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

const CASES: &str = include_str!("../../../docs/diagnostics/2026-12-21/html_parser_depth_cases.json");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-21/html_parser_depth_cft148.json");

/// The SVG namespace. An element's namespace comes from the open element it was written inside,
/// also when the bound puts it beside that element. (MathML elements are not counted: this parser
/// does not give them their namespace at any depth, which is a separate gap.)
const SVG: &str = "http://www.w3.org/2000/svg";

/// What the Chrome script measures, measured here. A depth counts the element's element ancestors up
/// to and not counting `<body>`; the walk keeps its own stack, so it is safe on a tree of any depth.
fn measure(case: &Value) -> Value {
    let (open, close) = (case["open"].as_str().unwrap(), case["close"].as_str().unwrap());
    let n = case["n"].as_u64().unwrap() as usize;
    let inner = format!("{}x<!--c-->{}<p id=after>y</p>", open.repeat(n), close.repeat(n));
    let fragment = case["fragment"].as_bool().unwrap();
    let page = format!(
        "<!doctype html><html><head></head><body>{}</body></html>",
        if fragment { "" } else { inner.as_str() }
    );
    let doc = Document::parse_html(&page).expect("parses");
    let body = doc.body().expect("a body");
    if fragment {
        for node in doc.parse_fragment(&inner, "body").expect("parses") {
            body.append_child(node);
        }
    }
    let (mut elements, mut depth, mut at_depth, mut after_depth) = (0u64, 0u64, 0u64, -1i64);
    let mut svg_elements = 0u64;
    let (mut text_parent_depth, mut text_parent_children, mut comment_parent_depth) = (-1i64, -1i64, -1i64);
    let mut todo: Vec<(Rc<Node>, u64)> = vec![(body, 0)];
    while let Some((node, level)) = todo.pop() {
        for child in node.children() {
            if matches!(&child.node_type, NodeType::Text(data) if data == "x") {
                text_parent_depth = level as i64;
                text_parent_children = node.children().len() as i64;
            }
            if matches!(&child.node_type, NodeType::Comment(data) if data == "c") {
                comment_parent_depth = level as i64;
            }
            if !child.is_element() {
                continue;
            }
            if child.get_attribute("id") == Some("after") {
                after_depth = level as i64 + 1;
            } else {
                elements += 1;
                if matches!(&child.node_type, NodeType::Element { namespace, .. } if namespace == SVG) {
                    svg_elements += 1;
                }
                match (level + 1).cmp(&depth) {
                    std::cmp::Ordering::Greater => (depth, at_depth) = (level + 1, 1),
                    std::cmp::Ordering::Equal => at_depth += 1,
                    std::cmp::Ordering::Less => {}
                }
            }
            todo.push((child, level + 1));
        }
    }
    json!({
        "elements": elements,
        "depth": depth,
        "at_depth": at_depth,
        "text_parent_depth": text_parent_depth,
        "text_parent_children": text_parent_children,
        "comment_parent_depth": comment_parent_depth,
        "after_depth": after_depth,
        "svg_elements": svg_elements,
    })
}

/// The child half: measures the case named by HPD_CASE, prints it, and leaves without freeing the tree.
#[test]
fn child() {
    let Ok(name) = std::env::var("HPD_CASE") else { return };
    let cases: BTreeMap<String, Value> = serde_json::from_str(CASES).unwrap();
    println!("HPD_RESULT:{}", measure(&cases[&name]));
    std::process::exit(0);
}

fn isolated(name: &str) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture", "--test-threads=1"])
        .env("HPD_CASE", name)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if start.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    match status {
        None => "TIMEOUT".to_string(),
        Some(s) => match out.lines().find_map(|l| l.split_once("HPD_RESULT:").map(|(_, r)| r)) {
            Some(r) => r.to_string(),
            None => format!("CRASH(status {s})"),
        },
    }
}

#[test]
fn deeply_nested_markup_makes_the_tree_chrome_makes() {
    let cases: BTreeMap<String, Value> = serde_json::from_str(CASES).unwrap();
    let chrome: BTreeMap<String, Value> = serde_json::from_str(CHROME).unwrap();
    assert_eq!(cases.len(), chrome.len());
    let mut wrong = Vec::new();
    for (name, want) in &chrome {
        let got = isolated(name);
        if serde_json::from_str::<Value>(&got).ok().as_ref() != Some(want) {
            wrong.push(format!("{name}:\n  chrome {want}\n  here   {got}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
