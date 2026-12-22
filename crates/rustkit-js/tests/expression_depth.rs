//! One bound for total expression depth: 8,192 links of left-nested chains (`1+1`, `a.a`, `f()()`) on one path of the tree,
//! however the source groups them. At the bound a script runs; over it, it gets a catchable `RangeError`.
//!
//! Each case runs in a child process, on a page's script thread.
use rustkit_js::{JsRuntime, JsValue};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const LINKS: usize = 8192;

/// name, first operand, link
const CHAINS: &[(&str, &str, &str)] = &[
    ("plus", "1", "+1"),
    ("times", "1", "*1"),
    ("comma", "1", ",1"),
    ("member", "o", ".a"),
    ("element", "o", "[0]"),
    ("call", "f", "()"),
    ("template", "f", "``"),
    ("and", "1", "&&1"),
    ("or", "0", "||0"),
    ("nullish", "null", "??null"),
    ("less", "1", "<1"),
    ("equal", "1", "==1"),
    ("shift", "1", "<<1"),
    ("bits", "1", "|1"),
    ("instanceof", "1", " instanceof f"),
    ("calls_and_members", "o", ".f().a"),
];

/// name, what opens a level, what stands in the middle, what closes it
const NESTS: &[(&str, &str, &str, &str)] = &[
    ("parens", "(", "", ")"),
    ("array", "[", "", "]"),
    ("object", "({a:", "", "})"),
    ("arrow", "()=>", "", ""),
    ("function", "(function(){return ", "", "})"),
    ("conditional", "1?1:", "", ""),
    ("argument", "f(", "", ")"),
    ("element", "o[", "", "]"),
    ("template", "`${", "", "}`"),
    ("unary", "- ", "", ""),
    ("assignment", "x=", "", ""),
    ("power", "1**", "", ""),
    ("new", "new f(", "", ")"),
    ("optional", "o?.a(", "", ")"),
    ("class", "(class{a=", "", "})"),
];

/// `chain`: `links` links shared out over `groups` pairs of parentheses, each around the ones before it. `limit`: the
/// deepest `make(n)` that parses.
const PRELUDE: &str = r#"
var o = {}; o.a = o; o[0] = o; o.f = function () { return o; };
var f = function () { return f; }, x;
function chain(first, link, per, links, groups) {
    var s = first, each = Math.floor(links / per / groups);
    for (var g = 0; g < groups; g++) {
        var n = g == groups - 1 ? links / per - each * (groups - 1) : each;
        s = '(' + s + link.repeat(n) + ')';
    }
    return s;
}
function parses(s) { try { (0, eval)('(function(){' + s + '})'); return true; } catch (e) { if (e instanceof RangeError) return false; throw e; } }
function limit(make) {
    var lo = 1, hi = 1 << 16;
    while (hi - lo > 1) { var m = (lo + hi) >> 1; if (parses(make(m))) lo = m; else hi = m; }
    return lo;
}
"#;

fn run(js: &str) -> String {
    let mut rt = JsRuntime::new().unwrap();
    let source =
        format!("{PRELUDE}(function () {{ try {{ return 'ok:' + (function () {{ {js} }})(); }} catch (e) {{ return 'ERR:' + e.name; }} }})()");
    match rt.evaluate_script(&source) {
        Ok(JsValue::String(s)) => s,
        other => format!("?{other:?}"),
    }
}

#[test]
fn child() {
    let Ok(js) = std::env::var("EXPRESSION_DEPTH_CASE") else { return };
    let thread = rustkit_js::spawn_script_thread("expression-depth", move || run(&js)).unwrap();
    println!("RESULT:{}", thread.join().unwrap());
}

fn isolated(js: &str) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture", "--test-threads=1"])
        .env("EXPRESSION_DEPTH_CASE", js)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            return "did not end".into();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    match text.split_once("RESULT:") {
        Some((_, result)) => result.lines().next().unwrap_or("").to_owned(),
        None => format!("ended by {}", out.status),
    }
}

/// Runs the cases a few at a time and lists the ones whose answer is not among those allowed.
fn check(cases: Vec<(String, String, &[&str])>) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some((name, js, allowed)) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let got = isolated(js);
                    if !allowed.contains(&got.as_str()) {
                        wrong.lock().unwrap().push(format!("{name}: {got}, not {allowed:?}"));
                    }
                }
            });
        }
    });
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort();
    assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

fn links_in(link: &str) -> usize {
    if link == ".f().a" { 3 } else { 1 }
}

#[test]
fn a_chain_has_one_bound_however_it_is_grouped() {
    let mut cases: Vec<(String, String, &[&str])> = Vec::new();
    for &(name, first, link) in CHAINS {
        let per = links_in(link);
        // The most whole links within the bound, and the first number over it.
        let (most, over) = (LINKS / per * per, LINKS / per * per + per);
        for groups in [1, 2, 4, 16] {
            let run = |links| format!("(0, eval)(chain({first:?}, {link:?}, {per}, {links}, {groups})); return 1;");
            cases.push((format!("{name}, {groups} groups, at the bound"), run(most), &["ok:1"]));
            cases.push((format!("{name}, {groups} groups, over it"), run(over), &["ERR:RangeError"]));
        }
        for groups in [64, 512] {
            let js = format!("(0, eval)(chain({first:?}, {link:?}, {per}, {}, {groups})); return 1;", groups * 8000 / per * per);
            cases.push((format!("{name}, {groups} groups of 8,000"), js, &["ERR:RangeError"]));
        }
    }
    check(cases);
}

#[test]
fn chains_side_by_side_do_not_add_up() {
    let mut cases: Vec<(String, String, &[&str])> = Vec::new();
    for &(name, first, link) in CHAINS {
        let per = links_in(link);
        let half = LINKS / 2 / per * per;
        let c = |links: usize| format!("chain({first:?}, {link:?}, {per}, {links}, 1)");
        let most = LINKS / per * per;
        cases.push((format!("{name}, statements"), format!("(0, eval)(({} + ';').repeat(3)); return 1;", c(most)), &["ok:1"]));
        cases.push((format!("{name}, array elements"), format!("(0, eval)('[' + ({} + ',').repeat(3) + ']'); return 1;", c(most)), &["ok:1"]));
        cases.push((format!("{name}, arguments"), format!("(0, eval)('f(' + ({} + ',').repeat(3) + ')'); return 1;", c(half)), &["ok:1"]));
        cases.push((format!("{name}, both operands"), format!("(0, eval)({0} + '-' + {0} + '-' + {0}); return 1;", c(half)), &["ok:1"]));
        cases.push((format!("{name}, functions"), format!("(0, eval)('(' + ('function(){{return ' + {} + '}},').repeat(3) + '1)'); return 1;", c(half)), &["ok:1"]));
    }
    check(cases);
}

#[test]
fn the_deepest_nesting_with_the_longest_chain_ends_with_an_answer() {
    let either: &[&str] = &["ok:1", "ERR:RangeError"];
    let mut cases: Vec<(String, String, &[&str])> = Vec::new();
    for &(nest, open, middle, close) in NESTS {
        for &(name, first, link) in CHAINS {
            let per = links_in(link);
            let most = LINKS / per * per;
            let js = |body: &str| {
                format!(
                    "function nest(n, inner) {{ return {open:?}.repeat(n) + inner + {middle:?} + {close:?}.repeat(n); }} \
                     var c = chain({first:?}, {link:?}, {per}, {most}, 1), n = limit(function (n) {{ return nest(n, '1'); }}); {body} return 1;"
                )
            };
            cases.push((format!("{nest} around {name}"), js("(0, eval)('(function(){' + nest(n, c) + '})');"), either));
            let tail = format!("(0, eval)('(function(){{(' + nest(n, '1') + ')' + {link:?}.repeat({}) + '}})');", most / per);
            cases.push((format!("{nest} under {name}"), js(&tail), either));
        }
    }
    check(cases);
}
