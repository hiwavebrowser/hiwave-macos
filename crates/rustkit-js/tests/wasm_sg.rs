//! Shared WebAssembly contract tests (W5a + W5b) run identically on Boa and SG:
//! validate, Module, Instance, exports (incl. 42, i64 BigInt, multi-value), error classes,
//! imports, start functions, JS <-> Wasm <-> JS re-entry, panic unwinding, promises,
//! funcref tables, globals, watchdog interruption, and module input handoff.
use rustkit_js::{JsRuntime, JsValue, Watchdog};
use std::time::Duration;

/// (module (func (export "answer") (result i32) i32.const 42))
const ANSWER_42: &str = "new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,0,1,127,3,2,1,0,7,10,1,6,97,110,115,119,101,114,0,0,10,6,1,4,0,65,42,11])";
/// (module (func (export "add") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add))
const ADD: &str = "new Uint8Array([0,97,115,109,1,0,0,0,1,7,1,96,2,127,127,1,127,3,2,1,0,7,7,1,3,97,100,100,0,0,10,9,1,7,0,32,0,32,1,106,11])";
/// (module (func (export "big") (result i64) i64.const -1))
const BIG: &str = "new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,0,1,126,3,2,1,0,7,7,1,3,98,105,103,0,0,10,6,1,4,0,66,127,11])";
/// (module (import "env" "f" (func (param i32) (result i32))) (func (export "g") (param i32) (result i32) local.get 0 call 0))
const IMP: &str = "new Uint8Array([0,97,115,109,1,0,0,0,1,6,1,96,1,127,1,127,2,9,1,3,101,110,118,1,102,0,0,3,2,1,0,7,5,1,1,103,0,1,10,8,1,6,0,32,0,16,0,11])";
/// (module (func (export "t") unreachable))
const TRAP: &str = "new Uint8Array([0,97,115,109,1,0,0,0,1,4,1,96,0,0,3,2,1,0,7,5,1,1,116,0,0,10,5,1,3,0,0,11])";
/// (import "env" "cb" (func (param i32) (result i32))), inner(x) = x + 1, outer(x) = cb(x)
const REENTRY: &str = "new Uint8Array([0,97,115,109,1,0,0,0,1,6,1,96,1,127,1,127,2,10,1,3,101,110,118,2,99,98,0,0,3,3,2,0,0,7,17,2,5,105,110,110,101,114,0,1,5,111,117,116,101,114,0,2,10,16,2,7,0,32,0,65,1,106,11,6,0,32,0,16,0,11])";
/// (module (func (export "spin") (loop (br 0))))
const SPIN: &str = "new Uint8Array([0,97,115,109,1,0,0,0,1,4,1,96,0,0,3,2,1,0,7,8,1,4,115,112,105,110,0,0,10,9,1,7,0,3,64,12,0,11,11])";

fn rt() -> JsRuntime {
    let mut rt = JsRuntime::new().expect("runtime");
    rt.enable_webassembly().expect("WebAssembly");
    rt
}

fn eval(rt: &mut JsRuntime, src: &str) -> String {
    match rt.evaluate_script(src).expect("script") {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn wasm_disabled_by_default_and_enabled_on_request() {
    let mut off = JsRuntime::new().expect("runtime");
    assert_eq!(eval(&mut off, "typeof WebAssembly"), "undefined");

    let mut on = rt();
    assert_eq!(
        eval(
            &mut on,
            &format!(
                "[typeof WebAssembly, Object.prototype.toString.call(WebAssembly), \
                  WebAssembly.validate({ANSWER_42}), WebAssembly.validate(new Uint8Array([1,2,3])), \
                  new WebAssembly.Instance(new WebAssembly.Module({ANSWER_42})).exports.answer(), \
                  new WebAssembly.Instance(new WebAssembly.Module({ADD})).exports.add(20, 22), \
                  new WebAssembly.Instance(new WebAssembly.Module({BIG})).exports.big()].join('|')"
            )
        ),
        "object|[object WebAssembly]|true|false|42|42|-1"
    );
}

#[test]
fn wasm_module_input_handoff_and_error_classes() {
    let fixture = include_str!("fixtures/wasm_input.js");
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/wasm_input_cft148.json")).unwrap();
    let actual: serde_json::Value =
        serde_json::from_str(&eval(&mut rt(), &format!("{fixture}()"))).unwrap();
    assert_eq!(actual, expected);

    let mut rt = rt();
    assert_eq!(
        eval(
            &mut rt,
            &format!(
                "var r = []; \
                 try {{ new WebAssembly.Module(new Uint8Array([1,2,3])); }} catch (e) {{ r.push(e instanceof WebAssembly.CompileError && e instanceof Error); }} \
                 try {{ new WebAssembly.Instance(new WebAssembly.Module({IMP}), {{ env: {{ f: 1 }} }}); }} catch (e) {{ r.push(e instanceof WebAssembly.LinkError); }} \
                 try {{ new WebAssembly.Instance(new WebAssembly.Module({TRAP})).exports.t(); }} catch (e) {{ r.push(e instanceof WebAssembly.RuntimeError); }} \
                 r.join(',')"
            )
        ),
        "true,true,true"
    );
}

#[test]
fn wasm_imports_reentry_throws_promises_tables_and_globals() {
    let mut rt = rt();
    // Imports, JS -> Wasm -> JS -> Wasm re-entry, and thrown object identity across Wasm frames.
    assert_eq!(
        eval(
            &mut rt,
            &format!(
                "var sentinel = {{ tag: 'same' }}; \
                 var inst = new WebAssembly.Instance(new WebAssembly.Module({IMP}), {{ env: {{ f: function (x) {{ if (x < 0) throw sentinel; return x * 3; }} }} }}); \
                 var caught = null; \
                 try {{ inst.exports.g(-1); }} catch (e) {{ caught = e; }} \
                 var inst2 = new WebAssembly.Instance(new WebAssembly.Module({REENTRY}), {{ env: {{ cb: function (x) {{ return inst2.exports.inner(x * 10); }} }} }}); \
                 [inst.exports.g(14), caught === sentinel, inst2.exports.outer(4)].join('|')"
            )
        ),
        "42|true|41"
    );

    // Promise forms: WebAssembly.compile and WebAssembly.instantiate.
    rt.evaluate_script(&format!(
        "var pOut = []; \
         WebAssembly.instantiate({ANSWER_42}).then(function (r) {{ pOut.push(r.instance.exports.answer()); }}); \
         WebAssembly.compile(new Uint8Array([0])).catch(function (e) {{ pOut.push(e.name); }});"
    ))
    .unwrap();
    assert_eq!(eval(&mut rt, "pOut.join('|')"), "42|CompileError");

    // Table and Global objects.
    assert_eq!(
        eval(
            &mut rt,
            &format!(
                "var tbl = new WebAssembly.Table({{ element: 'funcref', initial: 2, maximum: 4 }}); \
                 var f = new WebAssembly.Instance(new WebAssembly.Module({ANSWER_42})).exports.answer; \
                 tbl.set(1, f); \
                 var g = new WebAssembly.Global({{ value: 'i32', mutable: true }}, 40); \
                 g.value = 42; \
                 var g64 = new WebAssembly.Global({{ value: 'i64', mutable: true }}, 100n); \
                 g64.value = -5n; \
                 [tbl.length, tbl.get(0) === null, tbl.get(1) === f, tbl.grow(1), tbl.length, g.value, g64.value].join('|')"
            )
        ),
        "2|true|true|2|3|42|-5"
    );
}

#[test]
fn wasm_watchdog_stops_infinite_loop() {
    let watchdog = Watchdog::spawn();
    let stamp = watchdog.thread_stamp();
    let mut rt = rt();
    rt.set_view_control(Some(watchdog.view_control()));
    rt.evaluate_script(&format!(
        "var caught = false; var inst = new WebAssembly.Instance(new WebAssembly.Module({SPIN}));"
    ))
    .expect("setup");
    rt.begin_turn(&stamp, Duration::from_millis(120));
    let err = rt.evaluate_script("try { inst.exports.spin(); } catch (e) { caught = true; }");
    let hit = rt.take_deadline_hit();
    rt.end_turn(&stamp);
    assert!(err.is_err() && hit, "watchdog must interrupt infinite wasm loop: err={err:?} hit={hit}");
    assert_eq!(eval(&mut rt, "String(caught)"), "false");
}

#[test]
fn wasm_memory_buffer_live_sharing_and_refresh_contract() {
    // (module (import "m" "mem" (memory 1))
    //   (func (export "load") (param i32) (result i32) local.get 0 i32.load8_u)
    //   (func (export "store") (param i32 i32) local.get 0 local.get 1 i32.store8))
    const MEM_RW: &str = "new Uint8Array([0,97,115,109,1,0,0,0,\
        1,11,2,96,1,127,1,127,96,2,127,127,0,\
        2,10,1,1,109,3,109,101,109,2,0,1,\
        3,3,2,0,1,\
        7,16,2,4,108,111,97,100,0,0,5,115,116,111,114,101,0,1,\
        10,22,2,7,0,32,0,45,0,0,11,9,0,32,0,32,1,58,0,0,11])";
    // (module (memory (export "mem") 1) (data (i32.const 0) "\x2a"))
    const MEM_EXPORT: &str = "new Uint8Array([0,97,115,109,1,0,0,0,\
        5,3,1,0,1,\
        7,7,1,3,109,101,109,2,0,\
        11,7,1,0,65,0,11,1,42])";

    let mut rt = rt();
    assert_eq!(
        eval(
            &mut rt,
            &format!(
                "var mem = new WebAssembly.Memory({{ initial: 1, maximum: 2 }}); \
                 var b1 = mem.buffer, b2 = mem.buffer; \
                 var u8 = new Uint8Array(b1); \
                 var inst = new WebAssembly.Instance(new WebAssembly.Module({MEM_RW}), {{ m: {{ mem: mem }} }}); \
                 u8[4] = 99; \
                 var wasmRead = inst.exports.load(4); \
                 inst.exports.store(8, 123); \
                 var jsRead = u8[8]; \
                 var xfer = ''; \
                 try {{ b1.transfer(); }} catch (e) {{ xfer = e.constructor.name; }} \
                 var expMem = new WebAssembly.Instance(new WebAssembly.Module({MEM_EXPORT})).exports.mem; \
                 var expByte = new Uint8Array(expMem.buffer)[0]; \
                 [b1 === b2, b1.byteLength, wasmRead, jsRead, xfer, expMem.buffer.byteLength, expByte].join('|')"
            )
        ),
        "true|65536|99|123|TypeError|65536|42"
    );

    // Chrome 148 refresh/zero-grow contract fixture (`wasm_refresh.js`).
    let fixture = include_str!("fixtures/wasm_refresh.js");
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/wasm_refresh_cft148.json")).unwrap();
    let actual: serde_json::Value =
        serde_json::from_str(&eval(&mut rt, &format!("{fixture}()"))).unwrap();
    assert_eq!(actual, expected);
}
