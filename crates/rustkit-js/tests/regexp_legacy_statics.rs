//! The legacy RegExp statics (`regexp-legacy-statics`, see third_party/boa_engine/PATCHES.md;
//! REGEXP-LEGACY-STATICS). JetStream 2.2's first test, WSL, reads `RegExp.lastMatch.length` after
//! every `test` in its lexer; without the statics it stopped at 5.2 s with "cannot convert 'null'
//! or 'undefined' to object".
//!
//! Expected values: Chrome for Testing 148.0.7778.216,
//! docs/diagnostics/2026-11-24/regexp_legacy_statics_cft148.txt.
//!
//! The scripts here are the page's (`evaluate_document_script`): a match made by the embedder's own
//! code leaves the statics alone (`regexp-statics-embedder`, the last tests).

use rustkit_js::{JsRuntime, JsValue};

fn eval(rt: &mut JsRuntime, code: &str) -> JsValue {
    rt.evaluate_document_script(code).expect("evaluation succeeds")
}

fn eval_string(rt: &mut JsRuntime, code: &str) -> String {
    match eval(rt, code) {
        JsValue::String(s) => s,
        other => panic!("{code}: expected a string, got {other:?}"),
    }
}

#[test]
fn the_legacy_statics_follow_the_last_successful_match() {
    let mut rt = JsRuntime::new().expect("runtime");
    assert_eq!(eval_string(&mut rt, "RegExp.lastMatch"), "");
    eval(&mut rt, r#"/b(c)(d)?/.test("abcz")"#);
    let read = |rt: &mut JsRuntime, name: &str| eval_string(rt, &format!("RegExp[{name:?}]"));
    assert_eq!(read(&mut rt, "lastMatch"), "bc");
    assert_eq!(read(&mut rt, "$&"), "bc");
    assert_eq!(read(&mut rt, "$1"), "c");
    assert_eq!(read(&mut rt, "$2"), "");
    assert_eq!(read(&mut rt, "$3"), "");
    assert_eq!(read(&mut rt, "lastParen"), "");
    assert_eq!(read(&mut rt, "leftContext"), "a");
    assert_eq!(read(&mut rt, "rightContext"), "z");
    assert_eq!(read(&mut rt, "input"), "abcz");
    assert_eq!(read(&mut rt, "$_"), "abcz");
    // A failed match leaves them as they were.
    eval(&mut rt, r#"/x/.test("nomatch")"#);
    assert_eq!(read(&mut rt, "lastMatch"), "bc");
    // Only input/$_ can be set; the other setters change nothing.
    eval(&mut rt, r#"RegExp.input = "set"; RegExp.lastMatch = "ignored";"#);
    assert_eq!(read(&mut rt, "input"), "set");
    assert_eq!(read(&mut rt, "lastMatch"), "bc");
}

#[test]
fn the_statics_are_configurable_non_enumerable_accessors_with_setters() {
    let mut rt = JsRuntime::new().expect("runtime");
    assert_eq!(
        eval_string(
            &mut rt,
            "var d = Object.getOwnPropertyDescriptor(RegExp, 'lastMatch'); \
             [d.enumerable, d.configurable, typeof d.get, typeof d.set].join()"
        ),
        "false,true,function,function"
    );
    // Chrome answers whatever the this value: no TypeError.
    eval(&mut rt, "Object.getOwnPropertyDescriptor(RegExp, 'lastMatch').get.call({})");
}

#[test]
fn the_wsl_lexer_pattern_reads_the_match_length() {
    let mut rt = JsRuntime::new().expect("runtime");
    assert_eq!(
        eval_string(&mut rt, "var t = '  foo'; /^\\s+/.test(t); String(RegExp.lastMatch.length)"),
        "2"
    );
}

/// The statics belong to a realm: a match made in one realm is not visible through another
/// realm's `RegExp` (frames run in their own realms on the same thread).
#[test]
fn a_match_in_one_realm_is_not_visible_from_another() {
    use boa_engine::{Context, Source};
    let mut context = Context::default();
    let other = context.create_realm().expect("realm");
    context
        .eval(Source::from_bytes(r#"/se(cr)et/.test("a secret here")"#))
        .expect("match in the first realm");
    let outer = context.enter_realm(other);
    let seen = context
        .eval(Source::from_bytes("[RegExp.lastMatch, RegExp.input, RegExp.$1].join('|')"))
        .expect("read in the second realm")
        .to_string(&mut context)
        .expect("string")
        .to_std_string_escaped();
    context.enter_realm(outer);
    assert_eq!(seen, "||", "the second realm sees nothing from the first realm's match");
    let first = context
        .eval(Source::from_bytes("RegExp.lastMatch"))
        .expect("read in the first realm")
        .to_string(&mut context)
        .expect("string")
        .to_std_string_escaped();
    assert_eq!(first, "secret", "the first realm still sees its own match");
}

/// REGEXP-STATICS-EMBEDDER: what the page's last match set, as the page reads it.
fn page_statics(rt: &mut JsRuntime) -> String {
    eval_string(rt, "[RegExp.$1, RegExp.lastMatch, RegExp.input, RegExp.leftContext].join('|')")
}

/// REGEXP-STATICS-EMBEDDER (`regexp-statics-embedder`): the bindings' own scripts run regexes on paths a
/// page triggers (an index test on a style read, CSS.supports, a selector), and each match overwrote the
/// page's `RegExp.$1`: `if (/(\d+)/.test(x)) el.style.left = RegExp.$1 + 'px'` wrote `px`. A regex the
/// embedder's code runs, through every built-in that matches, leaves what the page's last match set.
#[test]
fn the_embedders_own_matches_leave_the_page_statics() {
    let mut rt = JsRuntime::new().expect("runtime");
    eval(&mut rt, "/(\\d+)/.test('x42')");
    assert_eq!(page_statics(&mut rt), "42|42|x42|x");
    rt.evaluate_script(
        "/(z)/.test('z'); /(w)/.exec('w'); 'a-b'.split(/-/); 'abc'.replace(/(b)/, 'x'); 'abc'.replace(/(c)/g, function (m) { return m; }); \
         'q1'.match(/(\\d)/g); 'q2'.match(/(\\d)/); 'q3'.search(/(\\d)/); [...'q4'.matchAll(/(\\d)/g)]; 'q5'.replaceAll(/(\\d)/g, '');",
    )
    .expect("the embedder's script");
    assert_eq!(page_statics(&mut rt), "42|42|x42|x");
    // A function of the embedder's that the page calls is the embedder's code too, and so is its eval.
    rt.evaluate_script("function embedderTest(s) { return /(h)/.test(s) && eval('/(v)/.test(\\'v\\')'); }")
        .expect("define");
    eval(&mut rt, "embedderTest('h')");
    assert_eq!(page_statics(&mut rt), "42|42|x42|x");
}

/// REGEXP-STATICS-EMBEDDER: a page's code still updates the statics wherever it runs: a page function
/// the embedder calls (an event listener, a callback handed to a built-in the embedder calls), the
/// page's `eval` and `Function`, and a page callback the embedder's own `replace` calls.
#[test]
fn the_pages_matches_update_the_statics_wherever_they_run() {
    let mut rt = JsRuntime::new().expect("runtime");
    eval(
        &mut rt,
        "function pageTest(s) { /(\\w)(\\d)/.test(s); return s; } \
         function pageReplacer(m) { /(r)/.test('r' + m); return m; }",
    );
    rt.evaluate_script("pageTest('a7')").expect("the embedder calls the page");
    assert_eq!(page_statics(&mut rt), "a|a7|a7|");
    rt.evaluate_script("['b8'].forEach(pageTest)").expect("through a built-in");
    assert_eq!(page_statics(&mut rt), "b|b8|b8|");
    rt.evaluate_script("'c9'.replace(/c9/, pageReplacer)").expect("as a replacer");
    assert_eq!(page_statics(&mut rt), "r|r|rc9|");
    eval(&mut rt, "eval(\"/(e)/.test('e1')\")");
    assert_eq!(page_statics(&mut rt), "e|e|e1|");
    eval(&mut rt, "Function(\"return /(f)/.test('f1')\")()");
    assert_eq!(page_statics(&mut rt), "f|f|f1|");
}
