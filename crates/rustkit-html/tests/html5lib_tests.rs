//! The html5lib tokenizer and tree-construction tests (`html5lib/`, copied by
//! `scripts/import_html5lib_tests.py`). `known_failures.txt` lists what does
//! not pass and why; a listed test that passes fails here too.

mod support;

use rustkit_html::tokenizer::{TextState, Token, Tokenizer};
use rustkit_html::{parse, parse_fragment, FragmentContext, Namespace, ParseOptions};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use support::Tree;

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/html5lib")
}

fn files(kind: &str) -> Vec<(String, String)> {
    let mut files: Vec<_> = std::fs::read_dir(data().join(kind))
        .unwrap()
        .map(|f| f.unwrap().path())
        .map(|p| (p.file_name().unwrap().to_str().unwrap().to_string(), std::fs::read_to_string(&p).unwrap()))
        .collect();
    files.sort();
    files
}

/// Print the counts by file and compare the failures with the list.
fn judge(kind: &str, results: Vec<(String, usize, Result<(), String>)>) {
    let known = std::fs::read_to_string(data().join("known_failures.txt")).unwrap();
    let known: Vec<&str> =
        known.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_whitespace().next()).filter(|l| l.starts_with(kind)).collect();
    let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let (mut wrong, mut fixed, mut failed) = (Vec::new(), Vec::new(), 0);
    for (file, number, result) in results {
        let count = counts.entry(file.clone()).or_default();
        count.1 += 1;
        let id = format!("{kind}/{file}:{number}");
        match result {
            Ok(()) => {
                count.0 += 1;
                if known.contains(&id.as_str()) {
                    fixed.push(id);
                }
            }
            Err(why) => {
                failed += 1;
                if !known.contains(&id.as_str()) {
                    wrong.push(format!("{id}\n{why}"));
                }
            }
        }
    }
    let total: usize = counts.values().map(|c| c.1).sum();
    let mut summary = format!("{kind}: {} of {total} pass\n", total - failed);
    for (file, (passed, all)) in &counts {
        summary.push_str(&format!("  {passed:4}/{all:<4} {file}\n"));
    }
    println!("{summary}");
    assert!(wrong.is_empty(), "{summary}\n{} new failures:\n\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(fixed.is_empty(), "pass now, take them off the list: {fixed:?}");
}

/// The sections of one tree test, by name.
fn sections(test: &str) -> BTreeMap<&str, String> {
    let mut sections: BTreeMap<&str, String> = BTreeMap::new();
    let mut current = "#data";
    sections.insert(current, String::new());
    for line in test.split('\n') {
        if current != "#document" && matches!(line, "#document-fragment" | "#script-on" | "#script-off" | "#document") {
            current = line;
            sections.insert(current, String::new());
            continue;
        }
        let section = sections.get_mut(current).unwrap();
        section.push_str(line);
        section.push('\n');
    }
    for section in sections.values_mut() {
        section.pop();
    }
    sections
}

fn tree_of(html: &str, context: Option<&str>, scripting: bool) -> String {
    let options = ParseOptions { scripting, declarative_shadow_roots: false };
    let Some(context) = context else { return parse(html, Tree::new(), options).dump() };
    let context = match context.split_once(' ') {
        Some(("svg", name)) => FragmentContext::in_namespace(name, Namespace::Svg),
        Some(("math", name)) => FragmentContext::in_namespace(name, Namespace::MathMl),
        _ => FragmentContext::new(context),
    };
    parse_fragment(html, Tree::new(), context, options).dump()
}

#[test]
fn tree_construction() {
    let mut results = Vec::new();
    for (file, text) in files("tree") {
        let text = text.strip_prefix("#data\n").unwrap();
        for (i, test) in text.trim_end_matches('\n').split("\n\n#data\n").enumerate() {
            let sections = sections(test);
            let html = &sections["#data"];
            let context = sections.get("#document-fragment").map(String::as_str);
            let modes: &[bool] = match (sections.contains_key("#script-on"), sections.contains_key("#script-off")) {
                (true, _) => &[true],
                (_, true) => &[false],
                _ => &[false, true],
            };
            let wanted = &sections["#document"];
            let result = modes.iter().try_for_each(|scripting| {
                let got = tree_of(html, context, *scripting);
                if got == *wanted {
                    return Ok(());
                }
                let context = context.map_or(String::new(), |c| format!(" in <{c}>"));
                Err(format!("{html}{context}\nscripting {scripting}, wanted\n{wanted}\ngot\n{got}"))
            });
            results.push((file.clone(), i + 1, result));
        }
    }
    judge("tree", results);
}

/// `\uXXXX` in a "double escaped" test.
fn unescape(text: &str) -> Option<String> {
    let mut units = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("\\u") {
        units.extend(rest[..at].encode_utf16());
        units.push(u16::from_str_radix(&rest[at + 2..at + 6], 16).ok()?);
        rest = &rest[at + 6..];
    }
    units.extend(rest.encode_utf16());
    // A lone surrogate cannot be in our input.
    String::from_utf16(&units).ok()
}

fn unescape_value(value: &Value) -> Option<Value> {
    Some(match value {
        Value::String(s) => Value::String(unescape(s)?),
        Value::Array(items) => Value::Array(items.iter().map(unescape_value).collect::<Option<_>>()?),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| Some((unescape(k)?, unescape_value(v)?))).collect::<Option<_>>()?)
        }
        other => other.clone(),
    })
}

fn tokens_of(input: &str, state: &str, last_start_tag: Option<&str>) -> Value {
    let mut tokenizer = Tokenizer::new(input);
    let cdata = state == "CDATA section state";
    tokenizer.set_state(match state {
        "Data state" => TextState::Data,
        "PLAINTEXT state" => TextState::PlainText,
        "RCDATA state" => TextState::RcData,
        "RAWTEXT state" => TextState::RawText,
        "Script data state" => TextState::ScriptData,
        _ if cdata => TextState::CData,
        _ => panic!("unknown state {state}"),
    });
    if let Some(tag) = last_start_tag {
        tokenizer.set_last_start_tag(tag);
    }
    let mut output: Vec<Value> = Vec::new();
    while let Some(token) = tokenizer.next_token(cdata) {
        let value = match token {
            Token::Eof => break,
            Token::Characters(text) => {
                if let Some(last) = output.last_mut().filter(|t| t[0] == "Character") {
                    last[1] = json!(format!("{}{text}", last[1].as_str().unwrap()));
                    continue;
                }
                json!(["Character", text])
            }
            Token::Comment(comment) => match comment.target {
                Some(target) => json!(["ProcessingInstruction", target, comment.data]),
                None => json!(["Comment", comment.data]),
            },
            Token::EndTag { name } => json!(["EndTag", name]),
            Token::StartTag { name, attrs, self_closing } => {
                let attrs: serde_json::Map<String, Value> = attrs.into_iter().map(|(n, v)| (n, json!(v))).collect();
                if self_closing {
                    json!(["StartTag", name, attrs, true])
                } else {
                    json!(["StartTag", name, attrs])
                }
            }
            Token::Doctype { name, public_id, system_id, force_quirks } => {
                json!(["DOCTYPE", name, public_id, system_id, !force_quirks])
            }
        };
        output.push(value);
    }
    Value::Array(output)
}

#[test]
fn tokenizer() {
    let mut results = Vec::new();
    for (file, text) in files("tokenizer") {
        for (i, line) in text.lines().enumerate() {
            let mut test: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{file}:{}: {e}", i + 1));
            if test["doubleEscaped"] == true {
                let Some(unescaped) = unescape_value(&test) else { continue };
                test = unescaped;
            }
            let input = test["input"].as_str().unwrap();
            let states = match &test["initialStates"] {
                Value::Array(states) => states.iter().map(|s| s.as_str().unwrap()).collect(),
                _ => vec!["Data state"],
            };
            let result = states.iter().try_for_each(|state| {
                let got = tokens_of(input, state, test["lastStartTag"].as_str());
                if got == test["output"] {
                    return Ok(());
                }
                Err(format!("{input:?} in {state}\nwanted {}\ngot    {got}", test["output"]))
            });
            results.push((file.clone(), i + 1, result));
        }
    }
    judge("tokenizer", results);
}

/// Write the trees of every `.html` file in the folder `HTML_PAGES`, as a
/// document and as `innerHTML`, to the folder `HTML_TREES`, to compare with another browser's.
#[test]
#[ignore = "a tool: needs HTML_PAGES and HTML_TREES"]
fn dump_pages() {
    let (Ok(pages), Ok(trees)) = (std::env::var("HTML_PAGES"), std::env::var("HTML_TREES")) else { return };
    for path in std::fs::read_dir(pages).unwrap().map(|f| f.unwrap().path()) {
        if path.extension().is_some_and(|e| e == "html") {
            let html = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let html = html.strip_prefix('\u{feff}').unwrap_or(&html);
            let page = path.file_stem().unwrap().to_str().unwrap();
            let write = |name: String, tree| std::fs::write(Path::new(&trees).join(name), tree).unwrap();
            write(format!("{page}.tree"), tree_of(html, None, false));
            for context in ["div", "template", "select", "tr"] {
                write(format!("{page}.{context}.tree"), tree_of(html, Some(context), false));
            }
        }
    }
}
