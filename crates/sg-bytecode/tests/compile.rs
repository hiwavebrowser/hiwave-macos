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
fn errors_say_which_kind_they_are() {
    let error = |source: &str| compile(source, 1 << 20).unwrap_err();
    assert!(matches!(error("var = 1"), CompileError::Syntax(_)));
    assert!(matches!(error("let a; let a;"), CompileError::Syntax(_)));
    assert_eq!(error("({})"), CompileError::Unsupported("object literal"));
    assert_eq!(error("function f() { return arguments; }"), CompileError::Unsupported("arguments"));
}
