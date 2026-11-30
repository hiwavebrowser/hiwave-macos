//! Object literals (OBJ-LITERAL): a literal of plain `name: value` data
//! properties is created from a template of its final shape and its values
//! stored by slot. Every observable property of the result stays what the
//! per-property defines give: key order, a repeated key's first position and
//! last value, attributes, evaluation order, a throw part-way, a `yield`
//! inside, and the literals the template path declines (array-index keys,
//! `__proto__`, accessors, computed keys, spread).
//!
//! The expected text is V8's (node v22.20.0) output for the same script; all
//! of it is fixed by the spec's PropertyDefinitionEvaluation.
//! Runs in `cargo test -p rustkit-js` (CI and the batch gate).

use rustkit_js::{JsRuntime, JsValue};

const PROBE: &str = r#"(function () {
  var out = [];
  function d(o, k) { var p = Object.getOwnPropertyDescriptor(o, k); return [p.writable, p.enumerable, p.configurable].join(''); }
  var x = 7, y = 'y';
  var a = { a: 1, b: 2 };
  out.push(JSON.stringify(a), d(a, 'a') + d(a, 'b'));
  var dup = { a: 1, b: 2, a: 3 };
  out.push(Object.keys(dup).join(','), JSON.stringify(dup));
  var sh = { x, y, z: x + 1 };
  out.push(JSON.stringify(sh));
  var num = { 1: 'one', a: 'A', 0: 'zero' };
  out.push(Object.keys(num).join(','));
  var pr = { __proto__: null, a: 1 };
  out.push(String(Object.getPrototypeOf(pr)), Object.keys(pr).join(','));
  var acc = { a: 1, get b() { return 2; } };
  out.push(acc.b, typeof Object.getOwnPropertyDescriptor(acc, 'b').get);
  var order = [];
  var ev = { p: order.push('p'), q: order.push('q'), p: order.push('p2') };
  out.push(order.join(','), JSON.stringify(ev));
  try { ({ a: 1, b: (function () { throw new Error('mid'); })() }); } catch (e) { out.push(e.message); }
  function* g() { var o = { a: yield 1, b: 2 }; return o; }
  var it = g(); it.next(); out.push(JSON.stringify(it.next('A').value));
  function mk(i) { return { k: i, v: i * 2 }; }
  var s = 0; for (var i = 0; i < 1000; i++) { var o = mk(i); s += o.k + o.v; } out.push(s);
  var m = mk(1); m.extra = 1; delete m.k; out.push(Object.keys(m).join(','));
  var proto = Object.getPrototypeOf(mk(2)) === Object.prototype; out.push(proto);
  var fn = { f: function () {}, g: () => 1 }; out.push(fn.f.name + ',' + fn.g.name);
  var sym = Symbol('s'); var withSym = { a: 1, [sym]: 2 }; out.push(Object.getOwnPropertySymbols(withSym).length);
  var sp = { ...{ a: 1 }, b: 2 }; out.push(JSON.stringify(sp));
  var nested = { a: { b: { c: 1 } } }; out.push(JSON.stringify(nested));
  out.push(Object.isExtensible(mk(3)), Object.isFrozen(Object.freeze(mk(4))));
  return out.join('|');
})()"#;

const EXPECTED: &str = r#"{"a":1,"b":2}|truetruetruetruetruetrue|a,b|{"a":3,"b":2}|{"x":7,"y":"y","z":8}|0,1,a|null|a|2|function|p,q,p2|{"p":3,"q":2}|mid|{"a":"A","b":2}|1498500|v,extra|true|f,g|1|{"a":1,"b":2}|{"a":{"b":{"c":1}}}|true|true"#;

#[test]
fn object_literals_keep_every_observable_property_of_the_per_property_defines() {
    let mut rt = JsRuntime::new().unwrap();
    let got = rt.evaluate_script(PROBE).unwrap();
    match got {
        JsValue::String(s) => assert_eq!(s, EXPECTED),
        other => panic!("{other:?}"),
    }
}
