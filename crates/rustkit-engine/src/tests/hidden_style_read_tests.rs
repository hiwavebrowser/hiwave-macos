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

/// The styles the view holds of the document's hidden elements, as script reads them.
fn notes(engine: &Engine, view: EngineViewId) -> BTreeMap<usize, String> {
    let notes = engine.views[&view].lay.boxless_styles.borrow();
    let document = engine.views[&view].document.clone().expect("document");
    let hidden = notes.iter().filter(|(node, note)| note.hidden && !note.svg && Engine::node_connected(&document, **node));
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
                if reads_nothing(name, step, got, chrome) {
                    continue;
                }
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

/// An element of a shadow tree under a hidden element, read as if it had no style
/// (`docs/layout/HIDDEN_STYLES.md`, Limits).
fn reads_nothing(name: &str, step: usize, got: &str, chrome: &str) -> bool {
    let element = chrome.split(' ').next().unwrap();
    name == "shadow_tree_in_hidden"
        && (1..=2).contains(&step)
        && ["k", "m", "l"].contains(&element)
        && got.trim_start_matches(element).trim_matches([' ', ';']) == "none"
}

/// Each step a task of its own, and the reads in a later one: after every step, or only after the last,
/// the innermost elements first. A build between them keeps or forgets what reads and builds left.
#[test]
fn hidden_elements_read_as_in_chrome_in_later_tasks() {
    let mut wrong = Vec::new();
    for case in cases() {
        let name = case["name"].as_str().unwrap();
        let steps: Vec<&str> = case["chrome"].as_str().unwrap().split(" | ").collect();
        for cold in [false, true] {
            let (mut engine, view) = load(case["html"].as_str().unwrap());
            for (step, chrome) in steps.iter().enumerate() {
                eval(&mut engine, view, &format!("step({step}); 1"));
                if cold && step + 1 < steps.len() {
                    continue;
                }
                let order = if cold { ".reverse()" } else { "" };
                let read = format!("every(document,[]).filter(function(e){{return e.id&&e.id!='s'}}){order}.map(one){order}.join(' / ')");
                let got = eval(&mut engine, view, &read);
                assert_eq!(got.split(" / ").count(), chrome.split(" / ").count(), "{name} step {step}");
                for (got, chrome) in got.split(" / ").zip(chrome.split(" / ")) {
                    let element = chrome.split(' ').next().unwrap();
                    let known = DIFFERENT.contains(&&*format!("{name} {step} {element}"));
                    if got != chrome && !known && !reads_nothing(name, step, got, chrome) {
                        wrong.push(format!("{name} step {step} cold {cold}: chrome {chrome:?}, engine {got:?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} reads differ:\n{}", wrong.len(), wrong.join("\n"));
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
                whole.views[&whole_view].lay.hidden_reads.one_by_one.set(READS_ONE_BY_ONE);
                eval(&mut whole, whole_view, "getComputedStyle(document.head).color");
                let all = notes(&whole, whole_view);
                let mut one = BTreeMap::new();
                for i in 0..count {
                    let i = if order == Order::Backwards { count - 1 - i } else { i };
                    let lay = &single.views[&single_view].lay;
                    lay.hidden_reads.one_by_one.set(0);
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

    // It may read as many after a write: the next build that a read asks for has them all. It did not, so
    // from then on a read has only the way to its element styled.
    for i in 0..4 {
        let before = styled();
        let read = format!("document.getElementById('v').style.width = '{i}px'; getComputedStyle(document.querySelector('.c50 b')).color");
        assert_eq!(eval(&mut engine, view, &read), "rgb(1, 2, 3)");
        let expected = if i == 0 { elements } else { 3 };
        assert_eq!(styled() - before, expected, "round {i}");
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

/// Script for `writes` writes, each of another colour than the one before in any task, with `reads` reads of
/// hidden elements after each: how many read the wrong value.
fn writes_with_reads(writes: usize, reads: usize) -> String {
    format!(
        "var h = document.getElementById('h'), li = document.querySelectorAll('#h li'), wrong = 0; \
         for (var w = 0; w < {writes}; w++) {{ window.n = (window.n || 0) + 1; var c = 'rgb(' + n % 256 + ', 9, 9)'; h.style.color = c; \
         for (var r = 0; r < {reads}; r++) if (getComputedStyle(li[r]).color !== c) wrong++; }} String(wrong)"
    )
}

/// A page that reads many hidden elements after each write pays one build for a write, not two, and does
/// not come to the end of a task's forced builds sooner. When it reads few again, a read styles few again.
#[test]
fn many_reads_after_each_write_cost_one_build_a_write() {
    let builds = |engine: &Engine, view| {
        let stats = engine.relayout_stats(view).unwrap();
        stats.forced_layouts + stats.forced_styles
    };
    for reads in [17, 18, 40] {
        let (mut engine, view) = load(&hidden_list(100));
        assert_eq!(eval(&mut engine, view, &writes_with_reads(200, reads)), "0", "{reads} reads: wrong values");
        let one_task = builds(&engine, view);
        assert!(one_task <= 201, "{reads} reads: {one_task} builds for 200 writes");
        // The same with a task for each write: the build after the task has no read and changes nothing.
        for _ in 0..5 {
            assert_eq!(eval(&mut engine, view, &writes_with_reads(1, reads)), "0");
        }
        let tasks = builds(&engine, view) - one_task;
        assert!(tasks <= 5, "{reads} reads: {tasks} builds for 5 tasks");

        let before = styled();
        eval(&mut engine, view, "document.getElementById('v').style.width = '10px'; 1");
        assert_eq!(styled() - before, 0, "{reads} reads: a build with no read styled hidden elements");
        eval(&mut engine, view, &writes_with_reads(1, 1));
        let before = styled();
        eval(&mut engine, view, &writes_with_reads(1, 1));
        assert_eq!(styled() - before, 2, "{reads} reads: the list and the item");
    }
}

/// The same whatever the first read after the write is: it has the page built, and the hidden ones follow.
#[test]
fn many_reads_after_another_read_cost_one_build_a_write() {
    let hidden = "for (var i = 0; i < 17; i++) see(li[i])";
    let rounds = [
        ("the root first", format!("getComputedStyle(document.documentElement).color; {hidden}")),
        ("every element", "for (var e of document.querySelectorAll('*')) { if (e.localName == 'li') see(e); else getComputedStyle(e).color }".into()),
        ("geometry first", format!("document.body.offsetHeight; {hidden}")),
        ("the top first", format!("getComputedStyle(h).color; {hidden}")),
        ("style, geometry", format!("getComputedStyle(document.body).color; document.body.offsetHeight; {hidden}")),
    ];
    for (name, reads) in rounds {
        let (mut engine, view) = load(&hidden_list(30));
        let run = format!(
            "var h = document.getElementById('h'), li = document.querySelectorAll('#h li'), wrong = 0, c; \
             function see(e) {{ if (getComputedStyle(e).color !== c) wrong++ }} \
             for (var w = 0; w < 100; w++) {{ c = 'rgb(' + w + ', 9, 9)'; h.style.color = c; {reads} }} String(wrong)"
        );
        assert_eq!(eval(&mut engine, view, &run), "0", "{name}: wrong values");
        let stats = engine.relayout_stats(view).unwrap();
        let builds = stats.forced_layouts + stats.forced_styles;
        // Geometry after a style read has the page laid out, which is a build of its own.
        let expected = if name == "style, geometry" { 202 } else { 101 };
        assert!(builds <= expected, "{name}: {builds} builds for 100 writes");
    }
}

/// A page that read many hidden elements and reads none any more pays for one more walk of them. One that
/// does both in turn pays for a walk each time, not for builds.
#[test]
fn a_page_that_stops_reading_hidden_elements_stops_paying() {
    const GEOMETRY: &str = "document.getElementById('v').style.width = (100 + ++n % 50) + 'px'; document.body.offsetHeight;";
    const MANY: &str = "c = 'rgb(' + ++n % 256 + ', 9, 9)'; h.style.color = c; for (var i = 0; i < 17; i++) if (getComputedStyle(li[i]).color !== c) wrong++;";
    let script = |rounds: usize, body: &str| {
        format!(
            "var h = document.getElementById('h'), li = document.querySelectorAll('#h li'), wrong = 0, n = window.n || 0, c; \
             for (var w = 0; w < {rounds}; w++) {{ {body} }} window.n = n; String(wrong)"
        )
    };
    let builds = |engine: &Engine, view| {
        let stats = engine.relayout_stats(view).unwrap();
        stats.forced_layouts + stats.forced_styles
    };
    let (mut engine, view) = load(&hidden_list(100));
    assert_eq!(eval(&mut engine, view, &script(2, MANY)), "0");
    let before = styled();
    assert_eq!(eval(&mut engine, view, &script(200, GEOMETRY)), "0");
    let walked = styled() - before;
    assert!(walked <= 201, "{walked} hidden elements styled for 200 writes that read none");

    let (mut engine, view) = load(&hidden_list(100));
    assert_eq!(eval(&mut engine, view, &script(100, &format!("{GEOMETRY} {MANY}"))), "0");
    let turns = builds(&engine, view);
    assert!(turns <= 203, "{turns} builds for 200 writes");
}
