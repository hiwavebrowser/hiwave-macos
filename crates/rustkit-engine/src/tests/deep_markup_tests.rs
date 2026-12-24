//! A page whose markup nests as deep as the HTML parser lets it (511 elements below `<body>`:
//! `rustkit-dom/tests/html_parser_depth.rs`) is loaded, styled, laid out, painted, hit-tested and
//! dropped on a thread set up the way the content thread sets up a page's: the same stack size, and
//! half of it as the script budget.
//!
//! Each page runs in a child process, because a native stack overflow cannot be caught: it would end
//! the whole test run.
//!
//! Run by `cargo test -p rustkit-engine --lib --features headless deep_markup` (the headless engine suite).

use super::*;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Nested markup far past the parser's bound: (name, start tags, end tags, how many times).
///
/// Not here: nested tables, grids and `<svg>` elements. At this depth their layout does not end in
/// minutes (a debug build: tables and grids were stopped at 300 s, `<svg>` took 184 s). That is time,
/// not stack, and is its own row.
const PAGES: &[(&str, &str, &str, usize)] = &[
    ("blocks", "<div>", "</div>", 5000),
    ("inlines", "<span>", "</span>", 5000),
    ("lists", "<ul><li>", "</li></ul>", 2500),
    ("flex", "<div style='display:flex'>", "</div>", 5000),
    ("positioned", "<div style='position:relative;overflow:hidden'>", "</div>", 5000),
];

/// Markup whose end tags take elements off the parser's stack and leave their content where it is.
/// The tree gets no deeper for it than the stack nests.
const OUT_OF_ORDER: &[(&str, &str, &str, usize)] = &[
    ("forms", "<form><div></form>", "</div>", 1500),
    ("inline forms", "<form><span></form>", "</span>", 1500),
    ("misnested", "<b><i><div></b>", "", 1500),
];

/// The child half: the page named by DEEP_MARKUP_PAGE, on a thread like the content thread's.
#[test]
fn deep_markup_child() {
    let Ok(name) = std::env::var("DEEP_MARKUP_PAGE") else { return };
    let &(_, open, close, n) = PAGES.iter().chain(OUT_OF_ORDER).find(|p| p.0 == name).expect("a known page");
    let html = format!(
        "<!doctype html><html><body style='margin:0'>{}<b id=leaf>leaf</b>{}</body></html>",
        open.repeat(n),
        close.repeat(n)
    );
    let stack = content_stack_bytes();
    let answer = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            rustkit_js::set_thread_native_stack_budget(Some(stack / 2));
            let mut engine =
                Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
            let id = engine.create_page_view(Bounds::new(0, 0, 1280, 800)).expect("page view");
            engine.load_html(id, &html).expect("load_html");
            engine.relayout(id).expect("relayout");
            // A layout the page's own script asks for, the leaf's depth, and a hit test.
            let script = "var leaf = document.getElementById('leaf'), depth = 0; \
                for (var e = leaf; e && e !== document.body; e = e.parentElement) depth++; \
                var hit = document.elementFromPoint(1, 1); \
                depth + ' ' + (leaf.getBoundingClientRect().height >= 0) + ' ' + (hit !== null)";
            engine.execute_script(id, script).expect("script")
            // The engine, and the page's tree with it, is dropped here, on this stack.
        })
        .expect("thread")
        .join()
        .expect("the page's thread ended");
    println!("DEEP_MARKUP_ANSWER:{answer}");
}

fn in_a_child(name: &str) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["deep_markup_tests::deep_markup_child", "--exact", "--nocapture", "--test-threads=1"])
        .env("DEEP_MARKUP_PAGE", name)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() > Duration::from_secs(300) {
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
        Some(status) => match out.lines().find_map(|l| l.split_once("DEEP_MARKUP_ANSWER:").map(|(_, a)| a)) {
            Some(answer) => answer.to_string(),
            None => format!("ENDED WITHOUT AN ANSWER ({status})"),
        },
    }
}

#[test]
fn markup_nested_to_the_parsers_bound_is_laid_out_painted_and_dropped() {
    let mut wrong = Vec::new();
    for &(name, ..) in PAGES {
        let started = Instant::now();
        let answer = in_a_child(name);
        eprintln!("DEEP_MARKUP {name}: {answer} ({} ms)", started.elapsed().as_millis());
        // The leaf is as deep as the parser lets an element be (511 below `<body>`), it has a box,
        // and the hit test came back.
        if !answer.contains("511 true true") {
            wrong.push(format!("{name}: {answer}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} pages:\n{}", wrong.len(), PAGES.len(), wrong.join("\n"));
}

#[test]
fn markup_whose_ends_are_out_of_order_is_laid_out_painted_and_dropped() {
    let mut wrong = Vec::new();
    for &(name, ..) in OUT_OF_ORDER {
        let started = Instant::now();
        let answer = in_a_child(name);
        eprintln!("DEEP_MARKUP {name}: {answer} ({} ms)", started.elapsed().as_millis());
        let depth: String = answer.chars().filter(char::is_ascii_digit).collect();
        let depth: usize = depth.parse().unwrap_or(0);
        if !answer.contains(" true true") || !(400..=511).contains(&depth) {
            wrong.push(format!("{name}: {answer}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} pages:\n{}", wrong.len(), OUT_OF_ORDER.len(), wrong.join("\n"));
}
