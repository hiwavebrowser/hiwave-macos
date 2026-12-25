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
fn using_is_an_identifier_when_it_is_not_a_declaration() {
    assert_eq!(
        run("var using = [], x = 0; { using[x] = null; } print(using[0]);"),
        "null\n# ok\n"
    );
    assert_eq!(
        run("{\n  using\n  letv = \"x\";\n  print(typeof letv);\n  var using, letv;\n}"),
        "string\n# ok\n"
    );
    assert_eq!(
        run("var using, of = [[9], [8], [7]], result = []; for (using of of [0, 1, 2]) { result.push(using); } print(result.length, result[0]);"),
        "1 7\n# ok\n"
    );
    assert_eq!(
        run("for (using x in [1, 2, 3]) {}"),
        "# throw SyntaxError\n"
    );
    assert_eq!(
        run("for (using of = null; ; ) { break; } print(1);"),
        "1\n# ok\n"
    );
}

#[test]
fn using_for_head_after_a_line_break_keeps_the_identifier() {
    assert_eq!(
        run("var using = 0; for (\nusing of [6]) print(using);"),
        "6\n# ok\n"
    );
}

#[test]
fn using_declaration_in_a_classic_for_head_needs_an_initializer() {
    assert_eq!(run("for (using of; ; ) break;"), "# throw SyntaxError\n");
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
fn using_calls_symbol_dispose_at_block_exit() {
    assert_eq!(
        run("var resource = { disposed: false }; resource[Symbol.dispose] = function () { this.disposed = true; }; { using x = resource; } print(resource.disposed);"),
        "true\n# ok\n"
    );
}

#[test]
fn using_of_a_number_throws_type_error() {
    assert_eq!(
        run("try { using x = 1; print('ok'); } catch (e) { print(e.name); }"),
        "TypeError\n# ok\n"
    );
}

#[test]
fn await_using_in_a_classic_for_head_is_a_syntax_error() {
    assert_eq!(
        run("async function f() { for (await using x = null; false; ) {} }"),
        "# throw SyntaxError\n"
    );
}

#[test]
fn await_using_in_a_for_of_head_is_a_syntax_error() {
    assert_eq!(
        run("async function f() { for (await using x of []) {} }"),
        "# throw SyntaxError\n"
    );
}

#[test]
fn using_non_callable_dispose_names_the_symbol() {
    assert_eq!(
        run("try { using x = { [Symbol.dispose]: 1 }; print('ok'); } catch (e) { print(e.name, e.message); }"),
        "TypeError Symbol(Symbol.dispose) is not a function\n# ok\n"
    );
}

#[test]
fn finally_return_overrides_a_catch_throw() {
    assert_eq!(
        run("function f() { try { throw 'try'; } catch (e) { throw 'catch'; } finally { return 'finally'; } } print(f());"),
        "finally\n# ok\n"
    );
}

#[test]
fn finally_keeps_a_suspended_throw_across_a_call() {
    assert_eq!(
        run("function g() { return 1; } function f() { try { throw 'try'; } catch (e) { throw 'catch'; } finally { g(); throw new Error('finally'); } } try { f(); print('no'); } catch (e) { print(e.message); }"),
        "finally\n# ok\n"
    );
}

#[test]
fn for_of_using_disposer_throw_at_iteration_end_is_caught() {
    assert_eq!(
        run("function T() { return { [Symbol.dispose]() { throw new Error('a'); } }; } try { for (using x of [T()]) { print('body'); } } catch (e) { print(e.name, e.message); }"),
        "body\nError a\n# ok\n"
    );
}

#[test]
fn for_of_using_body_throw_keeps_the_body_error() {
    assert_eq!(
        run("function T() { return { [Symbol.dispose]() { throw new Error('a'); } }; } try { for (using x of [T()]) { throw new Error('body'); } } catch (e) { print(e.name, e.error.message, e.suppressed.message); }"),
        "SuppressedError a body\n# ok\n"
    );
}

#[test]
fn generator_return_keeps_the_value_after_using_dispose() {
    assert_eq!(
        run("function* g() { using a = { [Symbol.dispose]() {} }; yield 1; } var it = g(); it.next(); print(JSON.stringify(it.return(9)));"),
        "{\"value\":9,\"done\":true}\n# ok\n"
    );
}

#[test]
fn generator_return_through_finally_keeps_the_value_after_using_dispose() {
    assert_eq!(
        run("function* g() { try { using a = { [Symbol.dispose]() {} }; yield 1; } finally {} } var it = g(); it.next(); print(JSON.stringify(it.return(3)));"),
        "{\"value\":3,\"done\":true}\n# ok\n"
    );
}

#[test]
fn async_generator_return_keeps_the_value_after_using_dispose() {
    assert_eq!(
        run("async function* g() { using a = { [Symbol.dispose]() {} }; yield 1; } var it = g(); it.next().then(function () { return it.return(9); }).then(function (r) { print(JSON.stringify(r)); });"),
        "{\"value\":9,\"done\":true}\n# ok\n"
    );
}

#[test]
fn using_in_a_for_head_stays_an_identifier_when_it_is_not_a_declaration() {
    // Contextual `using` in a for head is an identifier unless the next token starts a binding.
    assert_eq!(
        run("var n = 0; for (using = 0; using < 2; using++) n++; print(n, using);"),
        "2 2\n# ok\n"
    );
    assert_eq!(
        run("var n = 0; for (using in { a: 1 }) n++; print(n, using);"),
        "1 a\n# ok\n"
    );
    assert_eq!(
        run("var n = 0, s = ''; for (using of [1, 2]) { n++; s += using; } print(n, s);"),
        "2 12\n# ok\n"
    );
    assert_eq!(
        run("function using() { return false; } var n = 0; for (using(); false; ) n++; print(n);"),
        "0\n# ok\n"
    );
    assert_eq!(
        run("try { eval('for (await using; false; ) {}'); print('parsed'); } catch (e) { print(e.name); }"),
        "SyntaxError\n# ok\n"
    );
    assert_eq!(
        run("async function f() { var using = 1; var n = 0; for (await using; false; ) n++; return n; } f().then(function (v) { print(v); });"),
        "0\n# ok\n"
    );
}

#[test]
fn using_for_head_declarations_still_parse() {
    assert_eq!(
        run("var n = 0; for (using x = null; n < 1; n++) {} print(n);"),
        "1\n# ok\n"
    );
    assert_eq!(
        run("var n = 0; for (using x of [null]) n++; print(n);"),
        "1\n# ok\n"
    );
    assert_eq!(
        run("var n = 0; for (using of = null; n < 1; n++) {} print(n);"),
        "1\n# ok\n"
    );
    assert_eq!(
        run("async function f() { for (await using x = null; false; ) {} }"),
        "# throw SyntaxError\n"
    );
    assert_eq!(
        run("for (using x in { a: 1 }) {}"),
        "# throw SyntaxError\n"
    );
}

#[test]
fn using_in_a_classic_for_head_requires_an_initializer() {
    // IsConstantDeclaration is true for using, so a classic for head needs an initializer.
    assert_eq!(run("for (using x;;) break;"), "# throw SyntaxError\n");
    assert_eq!(
        run("for (using x, y = null;;) break;"),
        "# throw SyntaxError\n"
    );
    assert_eq!(
        run("for (using x = null, y;;) break;"),
        "# throw SyntaxError\n"
    );
    assert_eq!(
        run("for (using of, x = null;;) break;"),
        "# throw SyntaxError\n"
    );
}

#[test]
fn using_still_disposes_on_return() {
    assert_eq!(
        run("var resource = { disposed: false }; resource[Symbol.dispose] = function () { this.disposed = true; }; function f() { using x = resource; return 1; } print(f()); print(resource.disposed);"),
        "1\ntrue\n# ok\n"
    );
    assert_eq!(
        run("var resource = { disposed: false }; resource[Symbol.dispose] = function () { this.disposed = true; }; function f() { using x = resource; for (var i = 0; i < 1; i++) { return 2; } } print(f()); print(resource.disposed);"),
        "2\ntrue\n# ok\n"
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

/// As Chrome 148 answers.
#[test]
fn function_prototype_has_four_caller_and_arguments_accessors() {
    assert_eq!(
        run("var c = Object.getOwnPropertyDescriptor(Function.prototype, 'caller'), a = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments'); \
             print([c.get, c.set, a.get, a.set].map(function (f) { return f.name + ' ' + f.length + ' ' + ('prototype' in f); }).join()); \
             print(c.get === c.set, c.get === a.get, c.enumerable, c.configurable, a.enumerable, a.configurable);"),
        "get caller 0 false,set caller 1 false,get arguments 0 false,set arguments 1 false\nfalse false false true false true\n# ok\n"
    );
    assert_eq!(
        run("function f() { print(f.caller === g); } function g() { f(); } g();"),
        "true\n# ok\n"
    );
}

#[test]
fn caller_inside_a_generator_looks_no_further_than_its_frame() {
    assert_eq!(
        run("function g() {} function* gen() { yield g.caller; } function deep(n) { var a, b, c; return n ? deep(n - 1) : gen().next().value; } print(deep(40));"),
        "null\n# ok\n"
    );
    assert_eq!(
        run("function g() { return g.caller; } function* gen() { yield g(); } print(gen().next().value);"),
        "null\n# ok\n"
    );
}

/// As Chrome 148 answers.
#[test]
fn a_sloppy_function_has_no_caller_or_arguments_of_its_own() {
    assert_eq!(
        run("function f(a) {} var made = new Function('return 1'); print(Object.getOwnPropertyNames(f), Object.getOwnPropertyNames(made)); \
             print('caller' in f, f.caller, f.arguments, made.caller, made.arguments); f.caller = 1; f.arguments = 1; \
             (function () { 'use strict'; f.caller = 2; f.arguments = 2; })(); print(Object.getOwnPropertyNames(f), f.caller, f.arguments); \
             Object.defineProperty(f, 'caller', {value: 5}); print(f.caller);"),
        "length,name,prototype length,name,prototype\ntrue null null null null\nlength,name,prototype null null\n5\n# ok\n"
    );
}

#[test]
fn caller_and_arguments_of_any_other_function_throw() {
    assert_eq!(
        run("var others = {strict: function () { 'use strict'; }, cls: class {}, method: {m() {}}.m, arrow: () => 1, gen: function* () {}, as: async function () {}, \
             bound: (function () {}).bind(null), builtin: Math.max, getter: Object.getOwnPropertyDescriptor({get g() { return 1; }}, 'g').get, proto: Function.prototype}; \
             function throws(f) { try { f(); return false; } catch (e) { return e instanceof TypeError; } } \
             Object.keys(others).forEach(function (k) { var f = others[k]; \
               print(k, throws(function () { f.caller; }), throws(function () { f.arguments; }), throws(function () { f.caller = 1; }), throws(function () { f.arguments = 1; })); });"),
        "strict true true true true\ncls true true true true\nmethod true true true true\narrow true true true true\ngen true true true true\nas true true true true\n\
         bound true true true true\nbuiltin true true true true\ngetter true true true true\nproto true true true true\n# ok\n"
    );
}

#[test]
fn function_arguments_of_a_running_call_are_what_it_was_passed() {
    assert_eq!(
        run("function f(a, b) { var x = f.arguments; return [Object.prototype.toString.call(x), x.length, Array.from(x).join('-'), x.callee === f, x === arguments].join(); } print(f(1, 2, 3)); print(f()); \
             function outer(a) { return inner(); } function inner() { return outer.arguments[0]; } print(outer(7)); \
             function rec(n) { return n ? rec(n - 1) : rec.arguments[0]; } print(rec(2)); print(f.arguments, outer.arguments);"),
        "[object Arguments],3,1-2-3,true,false\n[object Arguments],0,,true,false\n7\n0\nnull null\n# ok\n"
    );
    // Where the call's arguments are not on the stack as they were passed.
    assert_eq!(
        run("function rest(a, ...r) { return rest.arguments; } function preset(a, b = 1) { return preset.arguments; } print(rest(1, 2), preset(1)); \
             function g() {} function* gen() { yield g.arguments; } print(gen().next().value);"),
        "null null\nnull\n# ok\n"
    );
}
