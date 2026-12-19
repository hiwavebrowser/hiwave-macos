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
fn sloppy_arguments_callee_caller_is_the_calling_function() {
    assert_eq!(
        run("function test1(flag) { if (flag !== true) { test2(); } else { print('called'); } } function test2() { arguments.callee.caller(true); } test1();"),
        "called\n# ok\n"
    );
    assert_eq!(
        run("function test1(flag) { if (flag !== true) { test2(); } else { print('called'); } } function test2() { var explicit = arguments.callee.caller; explicit(true); } test1();"),
        "called\n# ok\n"
    );
}

#[test]
fn function_prototype_caller_keeps_the_throw_type_error_accessor() {
    assert_eq!(
        run("var caller = Object.getOwnPropertyDescriptor(Function.prototype, 'caller'); var args = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments'); print(caller.get === args.get, caller.set === args.set, caller.get === caller.set);"),
        "true true true\n# ok\n"
    );
    assert_eq!(
        run("function f() { print(f.caller === g); } function g() { f(); } g();"),
        "true\n# ok\n"
    );
}

#[test]
fn sloppy_functions_share_one_caller_getter() {
    assert_eq!(
        run("function a() {} function b() {} print(Object.getOwnPropertyDescriptor(a, 'caller').get === Object.getOwnPropertyDescriptor(b, 'caller').get);"),
        "true\n# ok\n"
    );
}

#[test]
fn object_rest_before_a_comma_is_a_syntax_error() {
    assert_eq!(run("var rest; 0, {...rest,} = {};"), "# throw SyntaxError\n");
    assert_eq!(run("var rest; for ({...rest,} in [{}]) ;"), "# throw SyntaxError\n");
    assert_eq!(run("var rest; for ({...rest,} of [{}]) ;"), "# throw SyntaxError\n");
    assert_eq!(
        run("var src = { a: 1 }; print(JSON.stringify({...src,}));"),
        "{\"a\":1}\n# ok\n"
    );
    assert_eq!(
        run("var rest; print(JSON.stringify(({...rest} = {}))); print(JSON.stringify(rest));"),
        "{}\n{}\n# ok\n"
    );
    assert_eq!(
        run("var rest; print(JSON.stringify(({a: {...rest},} = {a: {}}))); print(JSON.stringify(rest));"),
        "{\"a\":{}}\n{}\n# ok\n"
    );
}

#[test]
fn regexp_identity_escape_of_slash_keeps_source() {
    assert_eq!(run("print(/\\//.source); print(eval('/\\\\//').source);"), "\\/\n\\/\n# ok\n");
}

#[test]
fn regexp_source_escapes_slash_only_when_needed() {
    assert_eq!(run("print(new RegExp('/').source);"), "\\/\n# ok\n");
    assert_eq!(run("print(new RegExp('\\\\\\\\/').source);"), "\\\\\\/\n# ok\n");
    assert_eq!(run("print(/[/]/.source);"), "[/]\n# ok\n");
    assert_eq!(run("print(/[\\/]/.source);"), "[\\/]\n# ok\n");
    assert_eq!(run("print(new RegExp('').source);"), "(?:)\n# ok\n");
    assert_eq!(run("print(new RegExp('\\\\\\n').source);"), "\\n\n# ok\n");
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

#[test]
fn the_shells_state_cannot_be_reached_by_the_program_or_its_jobs() {
    // R2 should-fix (a): a job (or the program) that writes the reserved names, or calls them, cannot change the end or the lines.
    assert_eq!(run("Promise.resolve().then(() => { globalThis.__sg_end = 'Hijack'; globalThis.__sg_entry = () => 'x'; });"), "# ok\n");
    assert_eq!(run("print('a'); __sg_run('print(\"again\"); throw 1'); delete globalThis.__sg_end; print('b');"), "a\nb\n# ok\n");
    assert_eq!(run("throw new RangeError('r'); "), "# throw RangeError\n");
    assert_eq!(run("Promise.resolve().then(() => { __sg_run = 1; }); throw new RangeError('r');"), "# throw RangeError\n");
}

#[test]
fn a_job_that_replaces_the_reader_functions_changes_nothing() {
    // The discriminating half of the test above: the program throws and prints, then a job tries to make the shell read
    // "normal" and "no lines". With writable entry points this would give `# ok` and no `kept` line.
    assert_eq!(
        run("print('kept'); Promise.resolve().then(() => { globalThis.__sg_end = () => null; globalThis.__sg_count = () => 0; }); throw new RangeError('r');"),
        "kept\n# throw RangeError\n"
    );
}

#[test]
fn escaped_get_and_set_are_class_field_names_across_asi() {
    // Spec: FieldDefinition uses PropertyName, so an escaped get/set is a field name, not the
    // getter/setter keyword. A line terminator then separates it from the next element.
    assert_eq!(
        run("class C { \\u0067et\n a = 1; static \\u0073et\n b = 2; } var c = new C(); print(Object.keys(c).join(','), c.a, c.b, Object.keys(C).join(','));"),
        "get,a,b 1 2 set\n# ok\n"
    );
    assert_eq!(
        run("class C { g\\u0065t\n a() { return 1; } static s\\u0065t\n b() { return 2; } } var c = new C(); print(Object.keys(c).join(','), c.a(), c.b(), Object.keys(C).join(','));"),
        "get 1 2 set\n# ok\n"
    );
}

#[test]
fn escaped_get_is_not_the_getter_keyword_and_same_line_method_stays_syntax_error() {
    assert_eq!(run("class C { g\\u0065t a() { return 1; } }"), "# throw SyntaxError\n");
    assert_eq!(run("class C { g\\u0065t value() {} }"), "# throw SyntaxError\n");
    assert_eq!(
        run("class C { get a() { return 3; } set a(v) {} } print(new C().a);"),
        "3\n# ok\n"
    );
}

#[test]
fn error_prototype_stack_getter_throws_on_non_object_this() {
    // Spec: get Error.prototype.stack throws TypeError when this is not an Object.
    assert_eq!(
        run("var get = Object.getOwnPropertyDescriptor(Error.prototype, 'stack').get; function caught(v) { try { get.call(v); return 'no-throw'; } catch (e) { return e.name; } } print(caught(undefined), caught(null), caught(1), caught(''), caught(true));"),
        "TypeError TypeError TypeError TypeError TypeError\n# ok\n"
    );
}

#[test]
fn error_prototype_stack_getter_returns_undefined_without_error_data() {
    assert_eq!(
        run("var get = Object.getOwnPropertyDescriptor(Error.prototype, 'stack').get; print(String(get.call({})), String(get.call(Error.prototype)), typeof get.call(new Error('x')));"),
        "undefined undefined string\n# ok\n"
    );
}
