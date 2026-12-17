use super::*;

fn run(src: &str) -> String {
    // Boa's realm wants the script thread (its stack and native-stack budget), as every host runs it.
    let src = src.to_owned();
    rustkit_js::spawn_script_thread("sg-engine-test", move || {
        let mut e = BoaEngine::new().expect("engine");
        e.run(&src).render()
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
