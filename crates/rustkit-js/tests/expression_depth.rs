//! One bound for total expression depth: the native stack that a pass over the parsed tree may need, counted along its deepest
//! path as 2,304 bytes for a link of a left-nested chain (`1+1`, `a.a`, `f()()`) and 6,144 for any other level, must fit in the
//! thread's stack budget, and is never more than 8,192 links. Within it a script runs; over it, it gets a catchable
//! `RangeError`, however the source groups its expressions.
//!
//! Each case runs in a child process, on a page's script thread unless it says otherwise.
use rustkit_js::{JsRuntime, JsValue};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const LINK: usize = 2304;
const LEVEL: usize = 6144;
const MIB: usize = 1 << 20;
/// Room left for what stands around a chain, in links.
const AROUND: usize = 64;

/// A thread to run script on: its stack in bytes, and the budget set for it if any.
#[derive(Clone, Copy)]
struct Stack(usize, Option<usize>);

/// `spawn_script_thread`'s.
const SCRIPT: Stack = Stack(16 * MIB, Some(8 * MIB));
/// Script threads, small to large: one that sets no budget, the smallest a page may be given, a worker's, a page's.
const STACKS: &[(&str, Stack)] = &[
    ("2 MiB, no budget set", Stack(2 * MIB, None)),
    ("8 MiB", Stack(8 * MIB, Some(4 * MIB))),
    ("16 MiB", SCRIPT),
    ("64 MiB", Stack(64 * MIB, Some(32 * MIB))),
];

impl Stack {
    /// The stack its trees may need.
    fn bound(self) -> usize {
        self.1.unwrap_or(MIB).min(8192 * LINK)
    }

    /// The longest chain that fits with something around it.
    fn links(self) -> usize {
        self.bound() / LINK - AROUND
    }
}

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
    // Nests to the right, unlike the other binary operators.
    ("or", "0||", "", ""),
    ("new", "new f(", "", ")"),
    ("optional", "o?.a(", "", ")"),
    ("class", "(class{a=", "", "})"),
];

/// Where a chain may stand.
const PLACES: &[(&str, &str)] = &[
    ("a default parameter", "((a = {c}) => a)()"),
    ("a default parameter of a function", "(function (a = {c}, b) { var d; return () => a; })()"),
    ("a class field", "new (class { a = {c} })"),
    ("a static field", "(class { static a = {c} })"),
    ("a class's computed key", "(class { [{c}]() {} })"),
    ("a computed key", "({ [{c}]: 1 })"),
    ("a destructuring default", "var { q = {c} } = {}; q"),
    ("a destructuring assignment", "var q; ({ q = {c} } = {}); q"),
    ("a template", "`${{c}}`"),
    ("a generator", "(function* () { yield {c}; })().next()"),
    ("an async function", "(async function () { return {c}; })()"),
    ("a loop", "for (var i = {c}, n = 0; n < 1; n++); 1"),
    ("a switch", "switch (1) { case {c}: }"),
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

/// Chart.js, as the browser's own pages ship it: a minified bundle of 200 KB.
const BUNDLE: &str = include_str!("../../hiwave-app/src/ui/chart.umd.min.js");

/// Runs `js`. After `module:` it makes the source of a module instead, which has to parse.
fn run(js: &str) -> String {
    let mut rt = JsRuntime::new().unwrap();
    if let Some(js) = js.strip_prefix("module:") {
        let source = match rt.evaluate_script(&format!("{PRELUDE}(function () {{ {js} }})()")) {
            Ok(JsValue::String(s)) => s,
            other => return format!("?{other:?}"),
        };
        return match rt.begin_module("https://expression-depth.test/case.mjs", &source) {
            Ok(_) => "ok:1".into(),
            Err(e) => format!("ERR:{}", e.split(':').next().unwrap_or("").trim()),
        };
    }
    if js == "bundle" {
        return run_in(&mut rt, &format!("new Function({}); return 1;", serde_json::to_string(BUNDLE).unwrap()));
    }
    run_in(&mut rt, js)
}

fn run_in(rt: &mut JsRuntime, js: &str) -> String {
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
    let size = |name| std::env::var(name).unwrap().parse::<usize>().unwrap();
    let (stack, budget) = (size("EXPRESSION_DEPTH_STACK"), size("EXPRESSION_DEPTH_BUDGET"));
    let thread = std::thread::Builder::new().stack_size(stack).spawn(move || {
        if budget > 0 {
            rustkit_js::set_thread_native_stack_budget(Some(budget));
        }
        run(&js)
    });
    println!("RESULT:{}", thread.unwrap().join().unwrap());
}

fn isolated(js: &str, Stack(stack, budget): Stack) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture", "--test-threads=1"])
        .env("EXPRESSION_DEPTH_CASE", js)
        .env("EXPRESSION_DEPTH_STACK", stack.to_string())
        .env("EXPRESSION_DEPTH_BUDGET", budget.unwrap_or(0).to_string())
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

/// Name, script, the answers allowed, the thread.
type Case = (String, String, &'static [&'static str], Stack);

/// Runs the cases a few at a time and lists the ones whose answer is not among those allowed.
fn check(cases: Vec<Case>) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some((name, js, allowed, stack)) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let got = isolated(js, *stack);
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
    let bound = SCRIPT.bound();
    let mut cases: Vec<Case> = Vec::new();
    for &(name, first, link) in CHAINS {
        let per = links_in(link);
        let make = |groups: usize| format!("function (n) {{ return chain({first:?}, {link:?}, {per}, n * {per}, {groups}); }}");
        for groups in [1, 2, 4, 16, 64] {
            // The longest that parses runs, and its links and groups come to the bound, but for a few levels around it.
            let js = format!(
                "var make = {}, n = limit(make), cost = n * {per} * {LINK} + {groups} * {LEVEL}; (0, eval)(make(n)); \
                 return cost <= {bound} && cost > {bound} - 8 * {LEVEL} - {per} * {LINK} ? 1 : n + ' links, ' + cost + ' bytes';",
                make(groups)
            );
            cases.push((format!("{name}, {groups} groups, at the bound"), js, &["ok:1"], SCRIPT));
            let js = format!("var make = {}; (0, eval)(make(limit(make) + {AROUND})); return 1;", make(groups));
            cases.push((format!("{name}, {groups} groups, over it"), js, &["ERR:RangeError"], SCRIPT));
        }
        for groups in [64, 512] {
            let js = format!("(0, eval)(chain({first:?}, {link:?}, {per}, {}, {groups})); return 1;", groups * 8000 / per * per);
            cases.push((format!("{name}, {groups} groups of 8,000"), js, &["ERR:RangeError"], SCRIPT));
        }
    }
    check(cases);
}

#[test]
fn chains_side_by_side_do_not_add_up() {
    let mut cases: Vec<Case> = Vec::new();
    for &(name, first, link) in CHAINS {
        let per = links_in(link);
        let half = SCRIPT.links() / 2 / per * per;
        let c = |links: usize| format!("chain({first:?}, {link:?}, {per}, {links}, 1)");
        let most = SCRIPT.links() / per * per;
        cases.push((format!("{name}, statements"), format!("(0, eval)(({} + ';').repeat(3)); return 1;", c(most)), &["ok:1"], SCRIPT));
        cases.push((format!("{name}, array elements"), format!("(0, eval)('[' + ({} + ',').repeat(3) + ']'); return 1;", c(most)), &["ok:1"], SCRIPT));
        cases.push((format!("{name}, arguments"), format!("(0, eval)('f(' + ({} + ',').repeat(3) + ')'); return 1;", c(half)), &["ok:1"], SCRIPT));
        cases.push((format!("{name}, both operands"), format!("(0, eval)({0} + '-' + {0} + '-' + {0}); return 1;", c(half)), &["ok:1"], SCRIPT));
        cases.push((format!("{name}, functions"), format!("(0, eval)('(' + ('function(){{return ' + {} + '}},').repeat(3) + '1)'); return 1;", c(half)), &["ok:1"], SCRIPT));
    }
    check(cases);
}

#[test]
fn the_deepest_nesting_with_the_longest_chain_ends_with_an_answer() {
    let either: &'static [&'static str] = &["ok:1", "ERR:RangeError"];
    let mut cases: Vec<Case> = Vec::new();
    for &(nest, open, middle, close) in NESTS {
        for &(name, first, link) in CHAINS {
            let per = links_in(link);
            let most = SCRIPT.links() / per * per;
            let js = |body: &str| {
                format!(
                    "function nest(n, inner) {{ return {open:?}.repeat(n) + inner + {middle:?} + {close:?}.repeat(n); }} \
                     var c = chain({first:?}, {link:?}, {per}, {most}, 1), n = limit(function (n) {{ return nest(n, '1'); }}); {body} return 1;"
                )
            };
            cases.push((format!("{nest} around {name}"), js("(0, eval)('(function(){' + nest(n, c) + '})');"), either, SCRIPT));
            let tail = format!("(0, eval)('(function(){{(' + nest(n, '1') + ')' + {link:?}.repeat({}) + '}})');", most / per);
            cases.push((format!("{nest} under {name}"), js(&tail), either, SCRIPT));
        }
    }
    check(cases);
}

/// Runs the chain as the last argument of `eval`, once.
fn evaluate(name: &str, first: &str, link: &str, links: usize) -> (String, String) {
    let per = links_in(link);
    (name.to_owned(), format!("var c = chain({first:?}, {link:?}, {per}, {}, 1);", links / per * per))
}

#[test]
fn every_script_thread_has_room_for_its_bound() {
    let mut cases: Vec<Case> = Vec::new();
    for &(thread, stack) in STACKS {
        for &(name, first, link) in CHAINS {
            let (name, c) = evaluate(name, first, link, stack.links());
            cases.push((format!("{name}, {thread}"), format!("{c} (0, eval)(c); return 1;"), &["ok:1"], stack));
            let over = format!("{c} (0, eval)(c + {link:?}.repeat({})); return 1;", 2 * AROUND);
            cases.push((format!("{name}, {thread}, over"), over, &["ERR:RangeError"], stack));
            // Calls through a built-in, to near their limit of 1,024 or until the stack runs out. The innermost one that can
            // still parse the chain runs it.
            let deep = format!(
                "{c} var done = 0; function run() {{ if (!done) {{ (0, eval)(c); done = 1; }} }} \
                 (function f(n) {{ if (n > 1000) return run(); \
                 try {{ [1].map(function () {{ f(n + 1); }}); }} catch (e) {{ if (!(e instanceof RangeError)) throw e; run(); }} }})(0); return done;"
            );
            cases.push((format!("{name}, {thread}, deep in calls"), deep, &["ok:1"], stack));
        }
    }
    check(cases);
}

#[test]
fn a_minified_bundle_runs_on_every_script_thread() {
    check(STACKS.iter().map(|&(thread, stack)| (thread.into(), "bundle".into(), &["ok:1"][..], stack)).collect());
}

#[test]
fn a_module_has_the_same_bound() {
    let mut cases: Vec<Case> = Vec::new();
    for &(name, first, link) in CHAINS {
        let (name, c) = evaluate(name, first, link, SCRIPT.links());
        cases.push((format!("{name} in a module"), format!("module:{c} return c + ';export {{}};';"), &["ok:1"], SCRIPT));
        let over = format!("module:{c} return c + {link:?}.repeat({}) + ';export {{}};';", 2 * AROUND);
        cases.push((format!("{name} in a module, over"), over, &["ERR:RangeError"], SCRIPT));
    }
    check(cases);
}

#[test]
fn the_deepest_tree_needs_no_more_stack_than_the_budget() {
    // The budget, and a little for the frames around the parser and the test: nothing is left for a level that costs more
    // than it counts.
    let tight = Stack(8 * MIB + 256 * 1024, SCRIPT.1);
    let mut cases: Vec<Case> = Vec::new();
    for &(name, first, link) in CHAINS {
        let (name, c) = evaluate(name, first, link, SCRIPT.links());
        cases.push((name.clone(), format!("{c} (0, eval)(c); return 1;"), &["ok:1"], tight));
        cases.push((format!("{name} in a default parameter"), format!("{c} (0, eval)('((a = ' + c + ') => a)()'); return 1;"), &["ok:1"], tight));
    }
    for &(name, open, middle, close) in NESTS {
        let js = format!("limit(function (n) {{ return {open:?}.repeat(n) + '1' + {middle:?} + {close:?}.repeat(n); }}); return 1;");
        cases.push((format!("nested {name}"), js, &["ok:1"], tight));
    }
    check(cases);
}

#[test]
fn a_chain_at_the_bound_runs_wherever_an_expression_stands() {
    let mut cases: Vec<Case> = Vec::new();
    for &(name, first, link) in CHAINS {
        let (name, c) = evaluate(name, first, link, SCRIPT.links());
        for &(place, source) in PLACES {
            let (before, after) = source.split_once("{c}").unwrap();
            let js = format!("{c} (0, eval)({before:?} + c + {after:?}); return 1;");
            cases.push((format!("{name} in {place}"), js, &["ok:1"], SCRIPT));
        }
        cases.push((format!("{name} in new Function"), format!("{c} new Function('return ' + c)(); return 1;"), &["ok:1"], SCRIPT));
        cases.push((format!("{name} in new Function's parameters"), format!("{c} new Function('a = ' + c, 'return a')(); return 1;"), &["ok:1"], SCRIPT));
    }
    check(cases);
}

/// The figures behind the bound: the least stack each kind needs for one more level, in bytes. Not a check.
/// `cargo test -p rustkit-js --test expression_depth -- --ignored --nocapture stack_per_level`, in debug and in release.
#[test]
#[ignore = "a measurement"]
fn stack_per_level() {
    const GRAIN: usize = 64 * 1024;
    // The parser does not stop these: the budget is far more than the stack.
    let least = |js: &str, allowed: &str| {
        let (mut no, mut yes) = (0, 128 * MIB);
        while yes - no > GRAIN {
            let middle = (no + yes) / 2;
            if isolated(js, Stack(middle, Some(1 << 40))) == allowed { yes = middle } else { no = middle }
        }
        yes
    };
    let work = std::sync::Mutex::new(Vec::new());
    for &(name, open, middle, close) in NESTS {
        let js = |n: usize| {
            format!("(0, eval)('(function(){{' + {open:?}.repeat({n}) + '1' + {middle:?} + {close:?}.repeat({n}) + '}})'); return 1;")
        };
        work.lock().unwrap().push((format!("nest {name}"), 1000, js(1), js(1000)));
    }
    for &(name, first, link) in CHAINS {
        let per = links_in(link);
        let js = |links: usize, before: &str, after: &str| {
            format!("var c = chain({first:?}, {link:?}, {per}, {}, 1); (0, eval)({before:?} + c + {after:?}); return 1;", links / per * per)
        };
        work.lock().unwrap().push((format!("chain {name}"), 4000, js(per, "", ""), js(4000, "", "")));
        for &(place, source) in PLACES {
            let (before, after) = source.split_once("{c}").unwrap();
            work.lock().unwrap().push((format!("chain {name} in {place}"), 4000, js(per, before, after), js(4000, before, after)));
        }
    }
    let rows = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| loop {
                let Some((name, levels, one, many)) = work.lock().unwrap().pop() else { break };
                let bytes = least(&many, "ok:1").saturating_sub(least(&one, "ok:1")) / levels;
                rows.lock().unwrap().push((bytes, name));
            });
        }
    });
    let mut rows = rows.into_inner().unwrap();
    rows.sort_by(|a, b| b.cmp(a));
    for (bytes, name) in rows {
        println!("LEVEL {bytes:6} {name}");
    }
}
