//! A read of an element in a hidden part of the page styles that element and those above it, and
//! nothing else (`docs/layout/HIDDEN_STYLES.md`). Expected values are Chrome's
//! (`tools/parity_oracle/hidden_style_cases.json`, `css_cases_log.mjs`).

use super::*;
use crate::hidden_styles::{HIDDEN_STYLED, READS_ONE_BY_ONE};
use std::collections::BTreeMap;

const CASES: &str = include_str!("../../../../tools/parity_oracle/hidden_style_cases.json");

fn load(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, html).expect("load");
    (engine, view)
}

fn eval(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let out = engine.execute_script(view, script).expect("script");
    out.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&out).to_string()
}

fn cases() -> Vec<serde_json::Value> {
    let file: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    file["cases"].as_array().unwrap().clone()
}

/// The styles the view holds of hidden elements, as script reads them.
fn notes(engine: &Engine, view: EngineViewId) -> BTreeMap<usize, String> {
    let notes = engine.views[&view].lay.boxless_styles.borrow();
    let hidden = notes.iter().filter(|(_, note)| note.hidden && !note.svg);
    hidden
        .map(|(node, note)| {
            let own = if note.own_vars { custom_property_lines(&note.box_.style.custom_properties) } else { String::new() };
            (*node, boxless_style_lines(note) + &own)
        })
        .collect()
}

fn styled() -> usize {
    HIDDEN_STYLED.with(Cell::get)
}

/// What reads otherwise than in Chrome, however the elements are styled: a container query under a
/// container that has no box, `display` of text in an svg, and `::slotted()` under a hidden host.
const DIFFERENT: [&str; 4] = ["containers 1 b", "svg 0 u", "hidden_host 0 a", "hidden_host 1 a"];

#[test]
fn hidden_elements_read_as_in_chrome() {
    let mut wrong = Vec::new();
    let mut different = Vec::new();
    for case in cases() {
        let (mut engine, view) = load(case["html"].as_str().unwrap());
        let got = eval(&mut engine, view, case["js"].as_str().unwrap());
        let name = case["name"].as_str().unwrap();
        for (step, (got, chrome)) in got.split(" | ").zip(case["chrome"].as_str().unwrap().split(" | ")).enumerate() {
            for (got, chrome) in got.split(" / ").zip(chrome.split(" / ")) {
                let read = format!("{name} {step} {}", chrome.split(' ').next().unwrap());
                if got != chrome && DIFFERENT.contains(&&*read) {
                    different.push(read);
                } else if got != chrome {
                    wrong.push(format!("{name} step {step}: chrome {chrome:?}, engine {got:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} reads differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(different, DIFFERENT);
}

/// Every hidden element has the same style, every property of it, whether the elements are read one by
/// one or styled all in one build: read forwards, backwards, and each with nothing styled before it.
#[test]
fn a_read_styles_an_element_as_a_build_of_every_hidden_element_does() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Order {
        Forwards,
        Backwards,
        Alone,
    }
    const READ: &str = "var e = every(document, [])";
    let mut compared = 0;
    for case in cases() {
        let (name, html) = (case["name"].as_str().unwrap(), case["html"].as_str().unwrap());
        for order in [Order::Forwards, Order::Backwards, Order::Alone] {
            let (mut whole, whole_view) = load(html);
            let (mut single, single_view) = load(html);
            for step in 0..case["steps"].as_u64().unwrap() {
                let run = format!("step({step}); document.documentElement.setAttribute('data-step', {step}); document.body.offsetHeight; 1");
                eval(&mut whole, whole_view, &run);
                eval(&mut single, single_view, &run);
                let count: usize = eval(&mut single, single_view, &format!("{READ}; String(e.length)")).parse().unwrap();
                whole.views[&whole_view].lay.hidden_reads.set(READS_ONE_BY_ONE);
                eval(&mut whole, whole_view, &format!("{READ}; e.forEach(function (e) {{ getComputedStyle(e).color }}); 1"));
                let all = notes(&whole, whole_view);
                let mut one = BTreeMap::new();
                for i in 0..count {
                    let i = if order == Order::Backwards { count - 1 - i } else { i };
                    let lay = &single.views[&single_view].lay;
                    lay.hidden_reads.set(0);
                    if order == Order::Alone {
                        // A build of the page forgets the element read before.
                        one.extend(notes(&single, single_view));
                        eval(&mut single, single_view, &format!("document.body.style.paddingLeft = '{}px'; 1", i + 1));
                        let left = notes(&single, single_view);
                        assert!(left.is_empty(), "{name} step {step}: {left:?} still styled after a build of the page");
                    }
                    eval(&mut single, single_view, &format!("{READ}; getComputedStyle(e[{i}]).color"));
                }
                one.extend(notes(&single, single_view));
                assert_eq!(
                    one.keys().collect::<Vec<_>>(),
                    all.keys().collect::<Vec<_>>(),
                    "{name} step {step} {order:?}: the elements styled"
                );
                for (node, lines) in &all {
                    let got = &one[node];
                    let differ: Vec<_> = lines.lines().zip(got.lines()).filter(|(a, b)| a != b).collect();
                    assert!(got == lines, "{name} step {step} {order:?} node {node}: {differ:?}");
                    compared += 1;
                }
            }
        }
    }
    assert!(compared > 300, "{compared} styles compared");
}

fn hidden_list(count: usize) -> String {
    let items: String = (0..count).map(|i| format!("<li class=c{i}><b>{i}</b></li>")).collect();
    format!(
        "<!doctype html><style>#h{{display:none}} b{{color:rgb(1,2,3)}}</style><body><p id=v>v</p>\
         <div id=h><ul>{items}</ul></div></body>"
    )
}

/// What a read costs does not depend on how much is hidden, and it leaves nothing for later builds to do.
#[test]
fn a_read_styles_the_way_to_its_element_and_no_later_build_does() {
    let cost = |count: usize| {
        let (mut engine, view) = load(&hidden_list(count));
        let forced = |engine: &Engine| {
            let stats = engine.relayout_stats(view).unwrap();
            (stats.forced_layouts, stats.forced_styles)
        };
        let (before, cascades, builds) = (styled(), cascades_for_test(), forced(&engine));
        assert_eq!(eval(&mut engine, view, "getComputedStyle(document.querySelector('.c50 b')).color"), "rgb(1, 2, 3)");
        let first = (styled() - before, cascades_for_test() - cascades);
        assert_eq!(forced(&engine), builds, "a read of a hidden element built the page");
        // Its neighbour shares the way down to the list.
        eval(&mut engine, view, "getComputedStyle(document.querySelector('.c51 b')).color");
        let second = styled() - before - first.0;
        for i in 0..4 {
            eval(&mut engine, view, &format!("document.getElementById('v').style.width = '{}px'; 1", 100 + i));
        }
        assert_eq!(styled() - before, first.0 + second, "a build with no read styled hidden elements");
        (first, second)
    };
    let small = cost(100);
    assert_eq!(small.0.0, 3, "the list, the item and its content");
    assert_eq!(small.1, 2, "the item and its content");
    assert_eq!(small, cost(5_000));
}

/// A page that reads every hidden element pays for one walk of them, not for a restyle per read.
#[test]
fn many_reads_style_every_hidden_element_once() {
    let (mut engine, view) = load(&hidden_list(1_000));
    let before = styled();
    let reads = "Array.from(document.querySelectorAll('#h *')).filter(function (e) { return getComputedStyle(e).display == 'none' }).length";
    assert_eq!(eval(&mut engine, view, &format!("String({reads})")), "0");
    let stats = engine.relayout_stats(view).unwrap();
    assert_eq!(stats.hidden_reads, u64::from(READS_ONE_BY_ONE));
    assert_eq!((stats.forced_layouts, stats.forced_styles), (0, 1));
    let elements = 2_001;
    assert!(styled() - before <= elements + 2 * READS_ONE_BY_ONE as usize, "{} styled", styled() - before);

    // That was for the page as it was: after a write, a read has only the way to its element styled.
    for i in 0..3 {
        let before = styled();
        let read = format!("document.getElementById('v').style.width = '{i}px'; getComputedStyle(document.querySelector('.c50 b')).color");
        assert_eq!(eval(&mut engine, view, &read), "rgb(1, 2, 3)");
        assert_eq!(styled() - before, 3, "round {i}: the list, the item and its content");
    }
}

/// The element's style is there for a read in the task that wrote it: one build for the write, none for
/// the read.
#[test]
fn a_write_and_a_read_of_a_hidden_element_cost_one_style_build() {
    let (mut engine, view) = load(&hidden_list(100));
    let got = eval(
        &mut engine,
        view,
        "var b = document.querySelector('.c7 b'), out = []; \
         for (var i = 0; i < 5; i++) { document.getElementById('h').style.color = b.style.color = 'rgb(' + i + ', 0, 0)'; \
         out.push(getComputedStyle(b).color, getComputedStyle(b.parentNode).color); } out.join(' ')",
    );
    let expected: Vec<String> = (0..5).map(|i| format!("rgb({i}, 0, 0) rgb({i}, 0, 0)")).collect();
    assert_eq!(got, expected.join(" "));
    let stats = engine.relayout_stats(view).unwrap();
    assert!(stats.forced_layouts + stats.forced_styles <= 5, "{} layouts, {} styles", stats.forced_layouts, stats.forced_styles);
}

/// An svg that was hidden when script read it has its content styled once it is shown.
#[test]
fn an_svg_read_while_hidden_has_its_content_styled_when_shown() {
    let (mut engine, view) = load(
        "<!doctype html><style>.off{display:none} #r{font-size:19px}</style><body><p>v</p><div id=h class=off>\
         <svg id=g width=10 height=10><g id=k><rect id=r></rect></g></svg></div></body>",
    );
    let read = |engine: &mut Engine, id: &str| eval(engine, view, &format!("getComputedStyle(document.getElementById('{id}')).fontSize"));
    assert_eq!(read(&mut engine, "g"), "16px");
    eval(&mut engine, view, "document.getElementById('h').style.color = 'red'; document.getElementById('h').className = ''; 1");
    assert_eq!(read(&mut engine, "r"), "19px");
}
