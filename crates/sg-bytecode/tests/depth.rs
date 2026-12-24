//! Whether the stack the compiler is left is enough for every program the parser lets through.
//!
//! The parser is held to a budget in bytes; the compiler, the scope analysis and the tree's own `Drop` then recurse
//! over the same tree on what is left of the thread. A script thread has 16 MiB and gives the parser 8, so here each
//! shape is grown to the deepest the parser accepts with 8 MiB and compiled on a thread of exactly 16.
//!
//! An overflow kills the process, so each shape runs in a child: this test binary again, with `SG_DEPTH_CHILD` set.
use sg_bytecode::{compile, CompileError};
use std::process::Command;

/// What a script thread gives the parser, and the thread it has (`rustkit_js::SCRIPT_THREAD_STACK_SIZE`).
const BUDGET: usize = 8 << 20;
const THREAD: usize = 16 << 20;

const SHAPES: &[&str] = &[
    "and", "or", "nullish", "comma", "plus", "exponent", "assign", "ternary", "parens", "unary", "await-like", "arrays",
    "objects", "member", "index", "call", "new", "template", "else-if", "blocks", "ifs", "loops", "labels", "try",
    "switch-case", "arrows", "functions", "methods", "classes", "spread", "destructure",
];

fn program(shape: &str, n: usize) -> String {
    let wrap = |open: &str, core: &str, close: &str| format!("{}{core}{}", open.repeat(n), close.repeat(n));
    match shape {
        "and" => format!("1{}", "&&1".repeat(n)),
        "or" => format!("1{}", "||1".repeat(n)),
        "nullish" => format!("var a; a{}", "??a".repeat(n)),
        "comma" => format!("1{}", ",1".repeat(n)),
        "plus" => format!("1{}", "+1".repeat(n)),
        "exponent" => format!("1{}", "**1".repeat(n)),
        "assign" => format!("var a; {}1", "a=".repeat(n)),
        "ternary" => format!("{}1", "1?1:".repeat(n)),
        "parens" => wrap("(", "1", ")"),
        "unary" => format!("{}1", "!".repeat(n)),
        "await-like" => format!("{}1", "typeof ".repeat(n)),
        "arrays" => wrap("[", "", "]"),
        "objects" => format!("({})", wrap("{a:", "1", "}")),
        "member" => format!("var a = {{}}; a{}", ".a".repeat(n)),
        "index" => format!("var a = []; a{}", "[0]".repeat(n)),
        "call" => format!("function f() {{}} f{}", "()".repeat(n)),
        "new" => format!("function f() {{}} {}f", "new ".repeat(n)),
        "template" => wrap("`${", "1", "}`"),
        "else-if" => format!("if (0) {{}}{}", " else if (0) {}".repeat(n)),
        "blocks" => wrap("{", "", "}"),
        "ifs" => wrap("if (1) {", "", "}"),
        "loops" => wrap("while (0) {", "", "}"),
        "labels" => format!("{};", (0..n).map(|i| format!("l{i}: ")).collect::<String>()),
        "try" => wrap("try {", "", "} catch (e) {}"),
        "switch" => wrap("switch (0) { default: ", "", "}"),
        "switch-case" => wrap("switch (0) { case 0: ", "", "}"),
        "arrows" => format!("{}1", "() => ".repeat(n)),
        "functions" => wrap("function f() {", "", "}"),
        "methods" => format!("({})", wrap("{ m() { return ", "1", " } }")),
        "classes" => format!("({})", wrap("class { m() { return ", "1", " } }")),
        "spread" => wrap("[...", "[]", "]"),
        "destructure" => format!("var {}a{} = {}1{};", "[".repeat(n), "]".repeat(n), "[".repeat(n), "]".repeat(n)),
        other => panic!("no shape {other}"),
    }
}

/// On a thread with room to spare: what the compiler says of the shape at `n`.
fn roomy(shape: &'static str, n: usize) -> Option<CompileError> {
    let thread = std::thread::Builder::new().stack_size(2 << 30).spawn(move || compile(&program(shape, n), BUDGET).err());
    thread.unwrap().join().unwrap()
}

/// The deepest `n` the parser accepts with the budget (the compiler may still refuse it for another reason).
fn deepest(shape: &'static str) -> usize {
    let too_deep = |n| roomy(shape, n) == Some(CompileError::TooDeep);
    let mut hi = 64;
    while !too_deep(hi) {
        hi *= 2;
        assert!(hi <= 1 << 22, "{shape}: never too deep");
    }
    let mut lo = hi / 2;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if too_deep(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lo
}

/// The child: compiles one shape on a thread of exactly the script thread's size and says what came of it.
#[test]
fn child() {
    let Ok(what) = std::env::var("SG_DEPTH_CHILD") else { return };
    let (shape, n) = what.split_once(':').expect("shape:n");
    let n: usize = n.parse().expect("a number");
    let source = program(shape, n);
    // `SG_DEPTH_THREAD` makes the thread smaller, to show that an overflow is seen.
    let size = std::env::var("SG_DEPTH_THREAD").ok().and_then(|s| s.parse().ok()).unwrap_or(THREAD);
    let thread = std::thread::Builder::new().stack_size(size).spawn(move || compile(&source, BUDGET).err());
    let answer = thread.unwrap().join().unwrap();
    println!("SG_DEPTH_ANSWER {answer:?}");
}

#[test]
fn every_shape_the_parser_accepts_compiles_on_a_script_thread() {
    if std::env::var("SG_DEPTH_CHILD").is_ok() {
        return;
    }
    let only = std::env::var("SG_DEPTH_ONLY").ok();
    let mut bad = Vec::new();
    for &shape in SHAPES {
        if only.as_deref().is_some_and(|o| o != shape) {
            continue;
        }
        let began = std::time::Instant::now();
        println!("{shape:12} ...");
        let n = deepest(shape);
        let at = roomy(shape, n);
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child", "--nocapture", "--test-threads", "1"])
            .env("SG_DEPTH_CHILD", format!("{shape}:{n}"))
            .output()
            .expect("the child runs");
        let text = String::from_utf8_lossy(&out.stdout);
        let answer = text.lines().find_map(|l| l.split_once("SG_DEPTH_ANSWER ").map(|(_, a)| a.to_owned()));
        let died = || format!("DIED {:?}", out.status);
        println!("{shape:12} deepest {n:8}  roomy {at:?}  script thread: {}  ({:.0?})", answer.clone().unwrap_or_else(died), began.elapsed());
        if answer.is_none() {
            bad.push(format!("{shape} at {n}: {:?}", out.status));
        }
    }
    assert!(bad.is_empty(), "the compiler ran out of stack on a program the parser accepted:\n{}", bad.join("\n"));
}

/// How long a nested shape takes, by depth (`SG_DEPTH_TIME=shape`).
#[test]
fn timing() {
    let Ok(shape) = std::env::var("SG_DEPTH_TIME") else { return };
    let shape: &'static str = Box::leak(shape.into_boxed_str());
    for n in [4, 8, 10, 12, 14, 16, 18, 20, 22] {
        let began = std::time::Instant::now();
        let at = roomy(shape, n);
        println!("{shape} {n:3} {at:?} {:.0?}", began.elapsed());
        if began.elapsed().as_secs() > 20 {
            break;
        }
    }
}

/// The parser alone on the same shape.
#[test]
fn parse_timing() {
    let Ok(shape) = std::env::var("SG_DEPTH_TIME") else { return };
    for n in [10, 14, 18, 20, 22] {
        let source = program(&shape, n);
        let began = std::time::Instant::now();
        let mut interner = boa_interner::Interner::new();
        let mut parser = boa_parser::Parser::new(boa_parser::Source::from_bytes(&source));
        let parsed = parser.parse_script_unanalyzed(&mut interner);
        let t1 = began.elapsed();
        let ok = parsed.is_ok();
        drop(parsed);
        println!("parse {shape} {n:3} ok={ok} parse {t1:.0?} with drop {:.0?}", began.elapsed());
    }
}
