//! What the compiler emits and refuses. What the code does is tested against the Boa fork in `sg-engine`.
use sg_bytecode::{compile, verify, CompileError, Function};
use std::rc::Rc;

fn main(source: &str) -> Rc<Function> {
    let f = compile(source, 1 << 20).expect("compiles");
    assert_eq!(verify(&f), Ok(()));
    f
}

fn ops(f: &Function) -> Vec<&'static str> {
    f.code.iter().map(|op| op.name()).collect()
}

#[test]
fn a_parse_may_use_the_stack_it_is_given_and_no_more() {
    let run = |depth: usize, stack: usize| {
        let source = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(move || compile(&source, stack).err());
        thread.unwrap().join().unwrap()
    };
    assert_eq!(run(100, 32 << 20), None);
    assert_eq!(run(100_000, 1 << 20), Some(CompileError::TooDeep));
    assert_eq!(run(100, 1), Some(CompileError::TooDeep));
}

/// A long sum nests to the left without the parser recursing, so its depth is counted, and the count is held against
/// the same budget: about 450 links fit in 1 MiB, and never more than 8,192. (A sum that fits may still be more than
/// one function's registers hold, which is another answer.)
#[test]
fn a_long_expression_is_held_to_the_stack_it_is_given() {
    let too_deep = |links: usize, stack: usize| {
        let source = format!("1{}", "+1".repeat(links));
        let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(move || compile(&source, stack).err());
        thread.unwrap().join().unwrap() == Some(CompileError::TooDeep)
    };
    assert!(!too_deep(300, 1 << 20));
    assert!(too_deep(1_000, 1 << 20));
    assert!(!too_deep(5_000, 16 << 20));
    assert!(too_deep(9_000, 32 << 20));
}

#[test]
fn a_counted_loop_is_five_instructions_with_no_check_or_copy() {
    let f = main("function f(n) { let s = 0; for (let i = 0; i < n; i++) s = s + i; return s; }");
    assert_eq!(ops(&f.functions[0]), ["LoadInt", "LoadInt", "JumpNotLt", "Add", "Inc", "Loop", "Return", "ReturnUndefined"]);
}

#[test]
fn only_captured_bindings_get_an_environment() {
    let f = main("function f() { let a = 1, b = 2; return () => a; }");
    let text = f.functions[0].to_string();
    assert!(text.contains("NewEnv r3, r0, 1"), "{text}");
    assert_eq!(text.matches("StoreEnv").count(), 1, "{text}");
    let arrow = ops(&f.functions[0].functions[0]);
    assert_eq!(arrow, ["LoadEnv", "CheckHole", "Return", "ReturnUndefined"]);
}

#[test]
fn a_hole_is_written_only_for_a_binding_read_too_early() {
    let holes = |body: &str| main(&format!("function f() {{ {body} }}")).functions[0].to_string().matches("hole").count();
    assert_eq!(holes("for (;;) { const a = 1; a + a; }"), 0);
    assert_eq!(holes("for (;;) { a; const a = 1; }"), 1);
}

#[test]
fn a_function_says_whether_it_has_an_arguments_object_and_which_kind() {
    let f = main(
        "function plain(a) { return a; } function sloppy(a, b) { return arguments; } function strict(a) { 'use strict'; return arguments; } \
         function defaults(a = 1) { return arguments; } function named(arguments) { return arguments; } function outer(a) { return () => arguments; } \
         function twice(a, a) { return arguments; } function local() { let arguments = 1; return arguments; }",
    );
    let of = |name: &str| f.functions.iter().find(|g| g.name == name).unwrap_or_else(|| panic!("{name}")).clone();
    let kind = |name: &str| (of(name).flags.arguments, of(name).flags.mapped);
    assert_eq!([kind("plain"), kind("named"), kind("local")], [(false, false); 3]);
    assert_eq!([kind("sloppy"), kind("outer"), kind("twice")], [(true, true); 3]);
    assert_eq!([kind("strict"), kind("defaults")], [(true, false); 2]);
    assert!(!of("outer").functions[0].flags.arguments, "an arrow function reads the one outside it");
    // One instruction for each parameter that is a variable of its own, and none where nothing is shared.
    let text = of("sloppy").to_string();
    assert!(text.lines().next().is_some_and(|l| l.ends_with(" arguments mapped")), "{text}");
    assert_eq!(text.matches("MapArgument").count(), 2, "{text}");
    assert!(text.contains("MapArgument r4, r5, 0, 0") && text.contains("MapArgument r4, r5, 1, 1"), "{text}");
    assert_eq!(of("strict").to_string().matches("MapArgument").count(), 0);
    let twice = of("twice").to_string();
    assert_eq!((twice.matches("MapArgument").count(), twice.matches("MapArgument r4, r5, 1, 0").count()), (1, 1), "{twice}");
    let again = sg_bytecode::assemble(&text).expect("parses");
    assert_eq!((again.flags, again.to_string()), (of("sloppy").flags, text));
}

/// The parser takes a literal's pattern as it stands; what is wrong with it is said in Chrome's words, wherever it is.
#[test]
fn a_literal_s_pattern_is_checked_here() {
    let error = |source: &str| compile(source, 1 << 20).err();
    for source in ["/(/gi;", "function f() { return () => /(/gi; }", "if (0) { [`${/(/gi}`] }", "class A { a = /(/gi }"] {
        let wrong = "Invalid regular expression: /(/gi: Unterminated group".to_owned();
        assert_eq!(error(source), Some(CompileError::Syntax(wrong)), "{source}");
    }
    assert!(matches!(error("/a/gg"), Some(CompileError::Syntax(_))));
    assert!(matches!(error("/a/uv"), Some(CompileError::Syntax(_))));
    assert!(matches!(error("/a"), Some(CompileError::Syntax(_))));
    let deep = format!("/{}{}/v", "[".repeat(1000), "]".repeat(1000));
    assert_eq!(error(&deep), Some(CompileError::Unsupported("this regular expression")));
    let text = main("/a\\/[/]/gy").to_string();
    assert!(text.contains("RegExp r") && text.contains(", 130\n") && text.contains("a\\u005c/[/]"), "{text}");
}

/// What the first function inside `f` that stops when called says it lacks, looking in the order they were made.
fn not_built(f: &sg_bytecode::Function) -> Option<&'static str> {
    f.functions.iter().find_map(|inner| inner.not_built.or_else(|| not_built(inner)))
}

#[test]
fn a_function_with_something_not_built_is_made_and_stops_when_called() {
    for (source, what, name, length) in [
        ("var o = { m(a, b) { if (false) import('./a.js', { with: { type: 'json' } }); } };", "import attributes", "m", 2),
        ("class A { m() { if (false) import('./a.js', { with: { type: 'json' } }); } }", "import attributes", "m", 0),
        ("function f(a) { if (false) import('./a.js', { with: { type: 'json' } }); }", "import attributes", "f", 1),
        ("var h = function (a, b, c) { delete a; };", "delete of a name", "h", 3),
        ("var k = (a = 1, b) => { delete a; };", "delete of a name", "k", 0),
    ] {
        let main = compile(source, 1 << 20).expect(source);
        assert_eq!((main.not_built, not_built(&main)), (None, Some(what)), "{source}");
        let f = main.functions.iter().find(|f| f.not_built.is_some()).or_else(|| main.functions[0].functions.iter().find(|f| f.not_built.is_some())).expect(source);
        assert_eq!((f.name.as_str(), f.length, f.code.len()), (name, length, 2), "{source}");
        sg_bytecode::verify(f).expect(source);
    }
    // The program's own code is not a function a program can leave uncalled.
    let error = |source: &str| compile(source, 1 << 20).unwrap_err();
    assert!(compile("async function* g() {}", 1 << 20).is_ok());
    assert!(compile("class A { *g() {} }", 1 << 20).is_ok());
    assert!(compile("var o = { m(a, b) { return super.x; } };", 1 << 20).is_ok());
    assert!(compile("class A { m() { super.x += 1; } }", 1 << 20).is_ok());
    assert_eq!(error("delete a"), CompileError::Unsupported("delete of a name"));
}

#[test]
fn errors_say_which_kind_they_are() {
    let error = |source: &str| compile(source, 1 << 20).unwrap_err();
    assert!(matches!(error("var = 1"), CompileError::Syntax(_)));
    assert!(matches!(error("let a; let a;"), CompileError::Syntax(_)));
    assert_eq!(error("delete a"), CompileError::Unsupported("delete of a name"));
    // A private name is made once for each time the class is.
    let private = compile("class A { #a = 1; #b() {} }", 1 << 20).expect("compiles").to_string();
    assert_eq!(private.matches("NewPrivate").count(), 2, "{private}");
    // A class is strict code, and the key is run by a function that is not.
    assert_eq!(error("class A { [o.k = 1]() {} }"), CompileError::Unsupported("a class's computed key in sloppy code"));
    assert!(compile("'use strict'; class A { [o.k = 1]() {} }", 1 << 20).is_ok());
    // An array pattern asks its iterator through one instruction for each element, and closes it on both ways out.
    let pattern = compile("var [a, , ...b] = c; var { d, ...e } = f;", 1 << 20).expect("compiles").to_string();
    let count = |op: &str| pattern.matches(op).count();
    assert_eq!((count("IteratorNext"), count("IteratorRest"), count("IteratorClose"), count("CopyRest")), (2, 1, 2, 1), "{pattern}");
    // A rest parameter is the frame's business: the function says it has one, and its text says so too.
    let rest = compile("function f(a, ...b) { return b; }", 1 << 20).expect("compiles");
    assert!(rest.functions[0].flags.rest && !rest.flags.rest);
    let text = rest.functions[0].to_string();
    assert!(text.lines().next().is_some_and(|l| l.ends_with(" rest")), "{text}");
    let again = sg_bytecode::assemble(&text).expect("parses");
    assert_eq!((again.flags, again.to_string()), (rest.functions[0].flags, text));
    // Arguments with a spread among them are passed as an array.
    let spread = compile("f(...a); new F(...a); [...a]; ({ ...a });", 1 << 20).expect("compiles").to_string();
    let count = |op: &str| spread.matches(op).count();
    assert_eq!((count("CallList"), count("ConstructList"), count("Spread"), count("CopyProps")), (1, 1, 3, 1), "{spread}");
}

/// Each place in the source has its own strings, also where the text is the same.
#[test]
fn a_tagged_template_is_a_call_with_its_strings() {
    let f = main("t`a${1}\\n${2}\\x`; t`a`; t`a`;");
    let text = f.to_string();
    assert_eq!((text.matches("LoadTemplate").count(), text.matches(": Call ").count()), (3, 3), "{text}");
    assert_eq!(f.templates.iter().map(|t| t.len()).collect::<Vec<_>>(), [3, 1, 1]);
    assert!(f.templates[0][2].cooked.is_none() && f.templates[0][1].cooked != Some(f.templates[0][1].raw), "{text}");
    assert_eq!(f.templates[1], f.templates[2]);
}
