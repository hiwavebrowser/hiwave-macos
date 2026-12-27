//! `with` statement contract shared by both runtime builds (including nested `with` as used by
//! HTML inline event handler attributes, closures capturing `with` scopes, `Symbol.unscopables`,
//! `this` binding, RHS evaluation order, `typeof`, and script completion values).
use rustkit_js::{JsRuntime, JsValue};

fn text(rt: &mut JsRuntime, src: &str) -> String {
    match rt.evaluate_script(src).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{src} -> {other:?}"),
    }
}

#[test]
fn with_statement_nested_scopes_closures_unscopables_and_this() {
    let mut rt = JsRuntime::new().unwrap();
    // Nested `with` matching HTML inline event handler pattern: `with (doc) { with (el) { ... } }`.
    assert_eq!(
        text(
            &mut rt,
            "var doc = { title: 'Doc', tag: 'D', who: function () { return this.title; } }; \
             var el = { id: 'btn', tag: 'E', clickMe: function () { return this.id; } }; \
             var handler = (function (__rk_doc, __rk_el) { \
               return function (event) { \
                 with (__rk_doc) { with (__rk_el) { \
                   return [event, title, id, tag, who(), clickMe(), typeof missingName].join('|'); \
                 } } \
               }; \
             })(doc, el); \
             handler('go');"
        ),
        "go|Doc|btn|E|Doc|btn|undefined"
    );

    // Assignments, compound assignments, updates, and ResolveBinding-before-RHS order.
    assert_eq!(
        text(
            &mut rt,
            "var o = { x: 10, y: 1 }; \
             var outer = 5; \
             with (o) { \
               x = 20; \
               y += 4; \
               x++; \
               outer = 99; \
             } \
             [o.x, o.y, outer, 'outer' in o].join(',');"
        ),
        "21,5,99,false"
    );

    // ResolveBinding happens before RHS: deleting o.a inside RHS still writes to o.a.
    assert_eq!(
        text(
            &mut rt,
            "var o = { a: 1 }, a = 2; \
             with (o) { a = (delete o.a, 7); } \
             [o.a, a].join(',');"
        ),
        "7,2"
    );

    // Symbol.unscopables hides matching properties from `with`.
    assert_eq!(
        text(
            &mut rt,
            "var hidden = 'outer'; \
             var o = { hidden: 'inner', visible: 'ok' }; \
             o[Symbol.unscopables] = { hidden: true, visible: false }; \
             var out; \
             with (o) { out = hidden + '|' + visible; } \
             out;"
        ),
        "outer|ok"
    );

    // Closures created inside `with` capture the `with` environment object.
    assert_eq!(
        text(
            &mut rt,
            "var f; \
             var bag = { val: 'v1' }; \
             with (bag) { f = function () { return val; }; } \
             var first = f(); \
             bag.val = 'v2'; \
             first + '|' + f();"
        ),
        "v1|v2"
    );

    // `with (null)` and `with (undefined)` throw TypeError.
    assert_eq!(
        text(
            &mut rt,
            "var errs = []; \
             try { with (null) {} } catch (e) { errs.push(e.name); } \
             try { with (undefined) {} } catch (e) { errs.push(e.name); } \
             errs.join(',');"
        ),
        "TypeError,TypeError"
    );

    // Classic script completion value of `with`.
    assert_eq!(text(&mut rt, "with ({ k: 'done' }) { k; }"), "done");

    // `delete` inside `with`: own configurable/non-configurable, outer local, global let,
    // configurable global, non-configurable var global, and missing (unresolvable) name.
    assert_eq!(
        text(
            &mut rt,
            "let globalLet = 'gl'; \
             var globalVar = 'gv'; \
             globalThis.globalConf = 'gc'; \
             (function (param) { \
               var localVar = 'lv'; \
               let localLet = 'll'; \
               var obj = { delMe: 1 }; \
               Object.defineProperty(obj, 'keepMe', { value: 2, configurable: false }); \
               with (obj) { \
                 var r1 = delete delMe; \
                 var r2 = delete keepMe; \
                 var r3 = delete param; \
                 var r4 = delete localVar; \
                 var r5 = delete localLet; \
                 var r6 = delete globalLet; \
                 var r7 = delete globalVar; \
                 var r8 = delete globalConf; \
                 var r9 = delete neverExistedAnywhere; \
               } \
               return [ \
                 r1, 'delMe' in obj, \
                 r2, obj.keepMe, \
                 r3, param, \
                 r4, localVar, \
                 r5, localLet, \
                 r6, globalLet, \
                 r7, globalVar, \
                 r8, 'globalConf' in globalThis, \
                 r9 \
               ].join(','); \
             })('p');"
        ),
        "true,false,false,2,false,p,false,lv,false,ll,false,gl,false,gv,true,false,true"
    );

    // Strict mode rejects `with` with a SyntaxError.
    let err = rt.evaluate_script("'use strict'; with ({}) {}").unwrap_err().to_string();
    assert!(err.contains("SyntaxError") || err.to_lowercase().contains("strict") || err.to_lowercase().contains("with"), "{err}");
}
