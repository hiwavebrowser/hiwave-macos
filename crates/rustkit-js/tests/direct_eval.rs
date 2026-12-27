//! Direct `eval` contract shared by both runtime builds (ECMA-262 §13.3.6.1 / §19.2.1.3):
//! caller lexical/var scope access, TDZ and const enforcement, strict vs sloppy declarations,
//! shadowed `eval`, indirect `eval` control, non-string pass-through, `this`/`arguments`/`new.target`,
//! closures returned from `eval`, nested direct `eval`, spread arguments, and completion values.
use rustkit_js::{JsRuntime, JsValue};

fn text(rt: &mut JsRuntime, src: &str) -> String {
    match rt.evaluate_script(src).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{src} -> {other:?}"),
    }
}

#[test]
fn direct_eval_reads_and_writes_caller_bindings_and_enforces_tdz_and_const() {
    let mut rt = JsRuntime::new().unwrap();
    assert_eq!(
        text(
            &mut rt,
            "(function (p) { \
               var v = 10; \
               let l = 20; \
               const c = 30; \
               var r1 = eval('p + v + l + c'); \
               eval('p += 1; v += 2; l += 3;'); \
               var constErr = ''; \
               try { eval('c = 99'); } catch (e) { constErr = e.name; } \
               return [r1, p, v, l, c, constErr].join(','); \
             })(5);"
        ),
        "65,6,12,23,30,TypeError"
    );

    // Outer closure + block + catch bindings + closure returned from eval.
    assert_eq!(
        text(
            &mut rt,
            "(function outer(a) { \
               let b = 2; \
               function inner(c) { \
                 let out = []; \
                 try { throw 'boom'; } catch (err) { \
                   out.push(eval('a + b + c + \":\" + err')); \
                 } \
                 let inc = eval('() => { a += 10; b += 20; return a + b; }'); \
                 out.push(inc()); \
                 out.push(a + ',' + b); \
                 return out.join('|'); \
               } \
               return inner(3); \
             })(1);"
        ),
        "6:boom|33|11,22"
    );

    // TDZ inside direct eval throws ReferenceError.
    assert_eq!(
        text(
            &mut rt,
            "(function () { \
               try { let x = eval('x'); return 'no-throw:' + x; } catch (e) { return e.name; } \
             })();"
        ),
        "ReferenceError"
    );
}

#[test]
fn direct_eval_strict_and_sloppy_declarations_and_shadowing() {
    let mut rt = JsRuntime::new().unwrap();
    // Sloppy direct eval: `var` leaks into caller function and is configurable/deletable; `let`/`const` stay local.
    assert_eq!(
        text(
            &mut rt,
            "var outerVar = 'global'; \
             (function () { \
               eval('var created = 42; var outerVar = \"shadowed\"; let localOnly = 7; const alsoLocal = 8;'); \
               var seen = [created, outerVar, typeof localOnly, typeof alsoLocal].join(','); \
               var del = delete created; \
               return [seen, del, typeof created].join('|'); \
             })() + '|' + outerVar;"
        ),
        "42,shadowed,undefined,undefined|true|undefined|global"
    );

    // Strict caller or strict eval source keeps `var` local to eval.
    assert_eq!(
        text(
            &mut rt,
            "(function () { \
               'use strict'; \
               eval('var strictLeaked = 1;'); \
               return typeof strictLeaked; \
             })() + ',' + (function () { \
               eval('\"use strict\"; var innerStrict = 2;'); \
               return typeof innerStrict; \
             })();"
        ),
        "undefined,undefined"
    );

    // Sloppy eval `var` clashing with an enclosing block `let` throws SyntaxError.
    assert_eq!(
        text(
            &mut rt,
            "(function () { \
               { \
                 let clash = 1; \
                 try { eval('var clash = 2'); return 'no-throw'; } catch (e) { return e.name + ':' + clash; } \
               } \
             })();"
        ),
        "SyntaxError:1"
    );

    // Shadowed `eval` calls the shadowing binding; indirect `(0, eval)` runs in global scope.
    assert_eq!(
        text(
            &mut rt,
            "globalThis.indirectMarker = 'G'; \
             (function () { \
               let localOnly = 'L'; \
               let direct = eval('localOnly'); \
               let indirect = (0, eval)('typeof localOnly + \":\" + indirectMarker'); \
               let shadowed = (function (eval) { return eval('hello'); })(function (s) { return 'custom:' + s; }); \
               return [direct, indirect, shadowed].join('|'); \
             })();"
        ),
        "L|undefined:G|custom:hello"
    );
}

#[test]
fn direct_eval_this_arguments_new_target_nested_non_string_and_completion() {
    let mut rt = JsRuntime::new().unwrap();
    // Non-string arguments returned unchanged; zero args returns undefined.
    assert_eq!(
        text(
            &mut rt,
            "(function () { \
               var obj = { k: 1 }; \
               return [eval() === undefined, eval(123), eval(obj) === obj, eval(null) === null].join(','); \
             })();"
        ),
        "true,123,true,true"
    );

    // `this`, `arguments`, `new.target`, arrow `this`, nested direct eval, spread args, and completion values.
    assert_eq!(
        text(
            &mut rt,
            "function Box(v) { \
               void arguments; \
               this.v = v; \
               this.seen = eval('this.v + \":\" + arguments[0] + \":\" + (new.target === Box)'); \
               var arrow = () => eval('this.v + \":\" + eval(\"v * 2\")'); \
               this.arrowSeen = arrow(); \
             } \
             var b = new Box(9); \
             var spread = (function (x) { return eval(...['if (true) { x + 5; }']); })(7); \
             [b.seen, b.arrowSeen, spread].join('|');"
        ),
        "9:9:true|9:18|12"
    );

    // SG also preserves implicit `arguments` for direct `eval` even when the caller never mentions `arguments`.
    #[cfg(feature = "sg")]
    assert_eq!(
        text(&mut rt, "(function (v) { return eval('arguments[0] + \":\" + v'); })(9);"),
        "9:9"
    );

    // Top-level global direct eval sees top-level `let`/`const`/`var`.
    assert_eq!(
        text(
            &mut rt,
            "let topLet = 'TL'; const topConst = 'TC'; var topVar = 'TV'; \
             eval('topLet + \":\" + topConst + \":\" + topVar');"
        ),
        "TL:TC:TV"
    );
}

#[test]
fn direct_eval_inside_with_sees_object_env_nested_handlers_this_and_delete() {
    let mut rt = JsRuntime::new().unwrap();

    // Basic `with (o) { eval(...) }`: read, write, compound assign, update, typeof, method `this`, and unscopables.
    assert_eq!(
        text(
            &mut rt,
            "var hidden = 'outer'; \
             var o = { x: 10, tag: 'OBJ', hidden: 'inner', m() { return this.tag + ':' + this.x; } }; \
             o[Symbol.unscopables] = { hidden: true }; \
             with (o) { \
               var r1 = eval('x'); \
               eval('x = 12; x += 3; x++;'); \
               var r2 = eval('m()'); \
               var r3 = eval('hidden + \":\" + typeof x + \":\" + typeof noSuchName'); \
             } \
             [r1, o.x, r2, r3].join('|');"
        ),
        "10|16|OBJ:16|outer:number:undefined"
    );

    // Nested HTML-handler style `with (doc) { with (el) { eval(...) } }` + `delete` + nested `eval` inside `with`.
    assert_eq!(
        text(
            &mut rt,
            "globalThis.delGlobal = 99; \
             var doc = { title: 'DOC', shared: 'fromDoc', keep: 1 }; \
             var el = { id: 'EL', shared: 'fromEl', dropMe: 7 }; \
             with (doc) { \
               with (el) { \
                 var seen = eval('title + \":\" + id + \":\" + shared'); \
                 var d1 = eval('delete dropMe'); \
                 var d2 = eval('delete delGlobal'); \
                 var d3 = eval('delete neverExisted'); \
                 var deep = eval('with ({ z: 5 }) { eval(\"title + id + z\") }'); \
               } \
             } \
             [seen, d1, 'dropMe' in el, d2, 'delGlobal' in globalThis, d3, deep].join('|');"
        ),
        "DOC:EL:fromEl|true|false|true|false|true|DOCEL5"
    );

    // Interleaved `eval('var ...')` and `with (o)`: inner `with` shadows outer `eval_vars`,
    // inner `eval_vars` shadows outer `with`, and `var` inside `with` updates `o.p` if present
    // while creating the binding in the enclosing function's var environment.
    assert_eq!(
        text(
            &mut rt,
            "(function () { \
               eval('var ev = \"fromEval\";'); \
               var o = { ev: 'fromWith', p: 1 }; \
               var a, b; \
               with (o) { \
                 a = eval('ev'); \
                 eval('var p = 2; var fresh = 3;'); \
                 b = (function () { eval('var ev = \"innerEval\";'); return eval('ev'); })(); \
               } \
               return [a, b, o.p, p === undefined, fresh, 'fresh' in o].join('|'); \
             })();"
        ),
        "fromWith|innerEval|2|true|3|false"
    );
}

#[test]
fn direct_eval_in_es_modules_and_async_generators() {
    use rustkit_js::{FetchedModule, ModuleState};

    let mut rt = JsRuntime::new().unwrap();

    // Direct `eval` inside `async function*` reads params/locals and supports async-generator declarations.
    rt.evaluate_script(
        "globalThis.__agOut = []; \
         async function* gen(seed) { \
           let step = seed + 1; \
           yield eval('seed * 10 + step'); \
           eval('async function* inner() { yield 77; } globalThis.__innerGen = inner;'); \
           for await (const v of globalThis.__innerGen()) { yield v; } \
         } \
         (async () => { \
           for await (const x of gen(4)) globalThis.__agOut.push(x); \
         })();",
    )
    .unwrap();
    rt.run_jobs().unwrap();
    assert_eq!(text(&mut rt, "globalThis.__agOut.join(',')"), "45,77");

    // Direct `eval` inside ES module reads local/const/import bindings and mutates exported `let` live.
    rt.set_module_base("https://example.test/index.html");
    let handle = rt
        .begin_module(
            "https://example.test/main.js",
            "import { base, live, bump } from './dep.js'; \
             const local = 10; \
             const r1 = eval('base + local + live'); \
             bump(); \
             const r2 = eval('live'); \
             let tdz = ''; \
             try { eval('later'); } catch (e) { tdz = e.name; } \
             let later = 1; \
             globalThis.__modEval = [r1, r2, tdz, eval('later')].join('|');",
        )
        .unwrap();
    let reqs = rt.take_module_requests();
    assert_eq!(reqs.len(), 1);
    rt.supply_module(
        &reqs[0],
        Ok(FetchedModule {
            final_url: "https://example.test/dep.js".into(),
            source: "export const base = 5; export let live = 2; export function bump() { eval('live = 42'); }".into(),
        }),
    );
    assert_eq!(rt.poll_module(&handle), ModuleState::Done);
    assert_eq!(text(&mut rt, "globalThis.__modEval"), "17|42|ReferenceError|1");
}
