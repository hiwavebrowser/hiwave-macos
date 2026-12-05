//! `RegExp.prototype.compile` on a subclass instance (`regexp-compile-legacy`, see
//! third_party/boa_engine/PATCHES.md). With Annex B on (#1681), Boa's `compile` recompiled any
//! RegExp object; ECMA-262 Annex B.2.4.1 with the legacy RegExp features proposal (what test262's
//! `annexB/built-ins/RegExp/prototype/compile/this-subclass-instance.js` asserts) throws a TypeError
//! when the object's [[LegacyFeaturesEnabled]] is false: it was made with a NewTarget other than
//! the realm's own %RegExp%, as `new (class extends RegExp {})(...)` is.

use rustkit_js::{JsRuntime, JsValue};

fn eval_string(rt: &mut JsRuntime, code: &str) -> String {
    match rt.evaluate_script(code).expect("evaluation succeeds") {
        JsValue::String(s) => s,
        other => panic!("{code}: expected a string, got {other:?}"),
    }
}

const TRY: &str = r#"function t(f) { try { return String(f()); } catch (e) { return e.name; } }"#;

#[test]
fn compile_throws_a_type_error_on_a_subclass_instance() {
    let mut rt = JsRuntime::new().expect("runtime");
    rt.evaluate_script(TRY).expect("helper");
    rt.evaluate_script("class R extends RegExp {}")
        .expect("subclass");
    assert_eq!(
        eval_string(&mut rt, "t(() => new R('a').compile('b'))"),
        "TypeError"
    );
    assert_eq!(
        eval_string(
            &mut rt,
            "t(() => RegExp.prototype.compile.call(new R('a'), 'b'))"
        ),
        "TypeError"
    );
    // A RegExp made through Reflect.construct with another NewTarget is a subclass instance too.
    assert_eq!(
        eval_string(
            &mut rt,
            "t(() => Reflect.construct(RegExp, ['a'], R).compile('b'))"
        ),
        "TypeError"
    );
}

#[test]
fn compile_still_recompiles_a_plain_regexp() {
    let mut rt = JsRuntime::new().expect("runtime");
    rt.evaluate_script(TRY).expect("helper");
    assert_eq!(
        eval_string(
            &mut rt,
            "t(() => { var r = new RegExp('a'); return r.compile('b', 'g') === r && r.source + r.flags + r.test('b'); })"
        ),
        "bgtrue"
    );
    assert_eq!(
        eval_string(&mut rt, "t(() => RegExp('a').compile('c').source)"),
        "c"
    );
    assert_eq!(
        eval_string(&mut rt, "t(() => /a/.compile('d').source)"),
        "d"
    );
    // A regex literal evaluated twice makes two objects; both still compile.
    assert_eq!(
        eval_string(
            &mut rt,
            "t(() => { var s = ''; for (var i = 0; i < 2; i++) s += /x/.compile('y' + i).source; return s; })"
        ),
        "y0y1"
    );
    // Recompiling keeps the object compilable.
    assert_eq!(
        eval_string(
            &mut rt,
            "t(() => new RegExp('a').compile('b').compile('c').source)"
        ),
        "c"
    );
}
