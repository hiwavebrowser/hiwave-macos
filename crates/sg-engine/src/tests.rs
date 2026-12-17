use super::*;

fn run(src: &str) -> String {
    // Boa's realm wants the script thread (its stack and native-stack budget), as every host runs it.
    let src = src.to_owned();
    rustkit_js::spawn_script_thread("sg-engine-test", move || {
        BoaEngine::new().expect("engine").run(&src).render()
    })
    .expect("thread")
    .join()
    .expect("engine panicked")
}

#[test]
fn print_joins_arguments_with_a_space_and_ends_ok() {
    assert_eq!(run("print(1, 'a', null, undefined, [1, 2], {}); print();"), "1 a null undefined 1,2 [object Object]\n\n# ok\n");
}

#[test]
fn a_thrown_error_is_its_name_and_the_lines_before_it_survive() {
    assert_eq!(run("print('before'); null.x;"), "before\n# throw TypeError\n");
    assert_eq!(run("print('x'); undefinedName;"), "x\n# throw ReferenceError\n");
    assert_eq!(run("class MyError extends Error {} MyError.prototype.name = 'MyError'; throw new MyError('m');"), "# throw MyError\n");
}

#[test]
fn a_syntax_error_is_a_syntax_error() {
    assert_eq!(run("var = ;"), "# throw SyntaxError\n");
}

#[test]
fn a_thrown_non_error_is_uncaught() {
    assert_eq!(run("throw 1;"), "# throw Uncaught\n");
    assert_eq!(run("throw 'text: with a colon';"), "# throw Uncaught\n");
}

#[test]
fn an_unprintable_value_does_not_end_the_program() {
    assert_eq!(run("print(Symbol('s'))"), "Symbol(s)\n# ok\n");
    assert_eq!(run("print({ toString() { throw 1 } })"), "<unprintable>\n# ok\n");
}

#[test]
fn a_thrown_object_with_a_name_is_that_name_and_the_message_is_never_read() {
    assert_eq!(run("throw { name: 'Custom', message: 'm' };"), "# throw Custom\n");
    assert_eq!(run("throw { name: 1 };"), "# throw Uncaught\n");
    assert_eq!(run("throw null;"), "# throw Uncaught\n");
}

#[test]
fn the_source_is_carried_exactly() {
    // Quotes, backslashes, newlines, a line separator and a non-BMP character survive the trip into the evaluator.
    assert_eq!(run("print(\"a\\\"b\", 'c\\\\d', 'x\\u2028y', '\u{1F600}');\nprint(2)"), "a\"b c\\d x\u{2028}y \u{1F600}\n2\n# ok\n");
}

#[test]
fn global_var_and_function_declarations_are_global_and_lexical_ones_are_local() {
    assert_eq!(run("var v = 1; function f() { return 2; } let l = 3; print(globalThis.v, typeof globalThis.f, typeof globalThis.l);"), "1 function undefined\n# ok\n");
}

#[test]
fn an_empty_entry_and_an_entry_with_a_newline_are_kept_exactly() {
    // Must-fix 1: a lone `print('')` is one empty line (not no lines), and `print('a\nb')` is ONE entry, not two.
    assert_eq!(run("print('')"), "\n# ok\n");
    let outcome = rustkit_js::spawn_script_thread("sg-engine-test", || BoaEngine::new().expect("engine").run("print('a\\nb'); print('')"))
        .expect("thread")
        .join()
        .expect("engine panicked");
    assert_eq!(outcome.lines, vec!["a\nb".to_owned(), String::new()]);
}

#[test]
fn promise_jobs_run_to_completion_and_cannot_change_the_end() {
    // Must-fix 2: jobs print after the synchronous run; a rejection or a failing job is ignored; the end is the sync run's.
    assert_eq!(run("print('a'); Promise.resolve().then(() => print('job')); print('b');"), "a\nb\njob\n# ok\n");
    assert_eq!(run("Promise.reject(1); print('r');"), "r\n# ok\n");
    assert_eq!(run("Promise.resolve().then(() => { throw new Error('x'); }); print('r');"), "r\n# ok\n");
    assert_eq!(run("Promise.resolve().then(() => print('after throw')); throw new TypeError('t');"), "after throw\n# throw TypeError\n");
}

#[test]
fn a_throwing_name_getter_is_uncaught() {
    // Must-fix 3.
    assert_eq!(run("throw { get name() { throw 1; } };"), "# throw Uncaught\n");
    assert_eq!(run("throw { name: '' };"), "# throw \n");
}

#[test]
fn one_engine_is_one_run() {
    // Must-fix 4: `run` consumes the engine, so a second program cannot see the first one's lines. This is the compile-time
    // half (the trait takes `self`); the runtime half is that a fresh engine starts with no lines.
    assert_eq!(run("print(1)"), "1\n# ok\n");
    assert_eq!(run("print(2)"), "2\n# ok\n");
}

#[test]
fn lone_surrogates_are_made_well_formed() {
    assert_eq!(run("print('a\\ud800b')"), "a\u{FFFD}b\n# ok\n");
}
