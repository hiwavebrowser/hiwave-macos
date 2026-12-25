//! `Promise`: its lists, and what must stop while it is not built.
use super::*;

/// `say` prints a value when a handler gets it. `ticks` starts a chain beside it, so that every line has its turn.
const TICKS: &str = "function ticks(n) { var p = Promise.resolve(); for (let i = 1; i <= n; i++) p = p.then(() => { print('-- turn ' + i); }); } \
     var say = (x) => (v) => { print(x + ' ' + q(v)); return v; };\n";

/// When each handler runs.
const PROMISE_ORDER: &[&str] = &[
    "Promise.resolve(1).then(say('a')).then(say('b')).then(say('c')); Promise.resolve(2).then(say('x')).then(say('y'));",
    "Promise.resolve(0).then(() => Promise.resolve(4)).then(say('after a returned promise'));",
    "Promise.resolve(0).then(() => ({ then(f) { print('then called'); f(4); } })).then(say('after a returned thenable'));",
    "Promise.resolve(0).then(() => { var p = Promise.resolve(4); p.then = function (a, b) { print('own then called'); return Promise.prototype.then.call(this, a, b); }; return p; }).then(say('after a promise with its own then'));",
    "new Promise((f) => f(Promise.resolve(4))).then(say('resolved with a promise'));",
    "new Promise((f) => f({ get then() { print('then read'); return (g) => { print('then called'); g(5); }; } })).then(say('resolved with a thenable')); print('end of program');",
    "Promise.resolve(Promise.resolve(4)).then(say('Promise.resolve of a promise'));",
    "Promise.reject(1).catch(say('caught')).then(say('then')); Promise.reject(2).then(say('no')).then(say('no')).catch(say('caught late'));",
    "Promise.resolve(1).finally(() => { print('finally'); }).then(say('after finally')); Promise.reject(2).finally(() => { print('finally of a rejected one'); }).catch(say('caught after finally'));",
    "Promise.resolve(1).finally(() => Promise.resolve(9)).then(say('after finally that returned a promise'));",
    "Promise.resolve(1).finally(() => { throw 3; }).catch(say('finally threw'));",
    "var f, p = new Promise((g) => { f = g; }); p.then(say('1')); p.then(say('2')); f(0); p.then(say('3')); f(9); print('end of program');",
    "Promise.try(() => 1).then(say('try')); Promise.try(() => { throw 2; }).catch(say('try threw')); Promise.try((a, b) => Promise.resolve(a + b), 1, 2).then(say('try with a promise'));",
    "var r = Promise.withResolvers(); r.promise.then(say('withResolvers')); r.resolve(Promise.reject(3)); r.promise.catch(say('caught'));",
    "Promise.resolve().then(() => { print('job 1'); Promise.resolve().then(() => print('made by job 1')); }).then(() => print('after job 1')); Promise.resolve().then(() => print('job 2')); throw new RangeError('the program');",
    "var p = new Promise((f) => f({ then(f, r) { f({ then(g) { print('inner then'); g(1); } }); r(2); throw 3; } })); p.then(say('ok'), say('no'));",
    "var p = Promise.resolve(1), c = p.then(5, 6); c.then(say('passed through')); Promise.reject(2).then(null, null).catch(say('passed through, rejected'));",
];

/// What is read and called, and in which order.
const PROMISE_READS: &[&str] = &[
    "class P extends Promise { static get [Symbol.species]() { print('species read'); return Promise; } } var p = P.resolve(1); var c = p.then((v) => v); print(c instanceof P, c.constructor === Promise); print(p.finally(() => {}) instanceof P); print(p.catch(() => {}) instanceof P);",
    "var p = Promise.resolve(1); Object.defineProperty(p, 'constructor', { get() { print('constructor read'); return Promise; } }); p.then(); p.catch(); p.finally(() => {}); Promise.resolve(p); print(Promise.resolve(p) === p);",
    "var p = { then(a, b) { print('then', q(a), q(b), this === p); return 'made'; } }; print(Promise.prototype.catch.call(p, 5)); t(() => Promise.prototype.finally.call(p, 5));",
    "var p = { constructor: Promise, then(a, b) { print('then', q(a), q(b), a.length, b.length, 'prototype' in a); return a; } }; var f = Promise.prototype.finally.call(p, () => 7); var r = f(1); print(r instanceof Promise); r.then((v) => print(q(v)));",
    "var kept; var C = function (e) { kept = e; e(1, 2); }; t(() => Promise.resolve.call(C, 1)); C = function (e) { }; t(() => Promise.resolve.call(C, 1)); C = function (e) { e(() => {}, 5); }; t(() => Promise.reject.call(C, 1)); C = function (e) { e(undefined, undefined); e(() => {}, () => {}); }; t(() => Promise.resolve.call(C, 1)); C = function (e) { e(() => {}, undefined); t(() => e(() => {}, () => {})); }; t(() => Promise.resolve.call(C, 1)); C = function (e) { e(undefined, () => {}); t(() => e(() => {}, () => {})); }; t(() => Promise.resolve.call(C, 1)); C = function (e) { print(e.length, q(e.name), 'prototype' in e); throw 8; }; t(() => Promise.resolve.call(C, 1));",
    "var C = function (e) { e((v) => 'from resolve', (v) => 'from reject'); }; [['resolve', 1], ['reject', 1], ['try', () => 1], ['try', () => { throw 1; }]].forEach((c) => { print(c[0], q(Promise[c[0]].call(C, c[1])) , Promise[c[0]].call(C, c[1]) instanceof C); }); var r = Promise.withResolvers.call(C); print(Object.keys(r).join(), r.resolve(), r.reject());",
    "new Promise(function (f, r) { print(f.length, q(f.name), r.length, q(r.name), 'prototype' in f, Object.getOwnPropertyNames(f).join(), q(f(1)), q(r(1)), this === undefined, arguments.length); t(() => new f()); }); function sloppy() { print(this === globalThis); } new Promise(sloppy); Promise.resolve().then(sloppy); Promise.resolve().then(function () { 'use strict'; print(q(this), arguments.length); });",
    "var p; p = new Promise((f) => { Promise.resolve().then(() => f(p)); }); p.catch((e) => print(q(e))); var r; r = Promise.resolve(1).then(() => r); r.catch((e) => print(q(e))); class P extends Promise {} var s = P.withResolvers(); s.resolve(s.promise); s.promise.catch((e) => print(q(e)));",
    "class P extends Promise { constructor(e) { print('P made'); super(e); } then(a, b) { print('P then'); return super.then(a, b); } } print('make'); var x = P.reject(P.resolve(2)); print(x instanceof P); print('resolve'); var y = P.resolve(x); print(y === x); print('finally'); x.finally(() => {}); print('Promise.resolve of a P'); print(Promise.resolve(x) === x); print('end');",
    "class P extends Promise {} P.prototype.constructor = P; var p = new P((f) => f(1)); print(Object.getPrototypeOf(p) === P.prototype, Object.prototype.toString.call(p), String(p)); function F() {} F.prototype = null; print(Object.getPrototypeOf(Reflect.construct(Promise, [() => {}], F)) === Promise.prototype); var n = 0; var NT = (function () {}).bind(); Object.defineProperty(NT, 'prototype', { get() { print('prototype read'); return null; } }); t(() => Reflect.construct(Promise, [5], NT)); Reflect.construct(Promise, [() => print('executor')], NT);",
    "var x = 0; [undefined, null, 1, {}, Promise].forEach((s) => { class P extends Promise { static get [Symbol.species]() { return s; } } t(() => P.resolve(1).then(() => {}).constructor === Promise); }); [undefined, null, 1, {}, function () {}].forEach((c) => { var p = Promise.resolve(1); p.constructor = c; t(() => p.then(() => {}) instanceof Promise); t(() => p.finally(() => {}) instanceof Promise); });",
    "var th = { get then() { print('then read'); throw 4; } }; new Promise((f) => f(th)).catch((e) => print('no', q(e))); Promise.resolve(th).catch((e) => print('no', q(e))); Promise.resolve().then(() => th).catch((e) => print('no', q(e))); Promise.reject(th).catch((e) => print('kept', e === th));",
    "Object.defineProperty(Object.prototype, 'then', { configurable: true, get() { print('then of', Array.isArray(this) ? 'an array' : Object.keys(this).join()); return undefined; } }); Promise.resolve([1]).then(() => print('array')); Promise.try(() => ({ y: 1 })).then(() => print('try')); print(Object.keys(Promise.withResolvers()).join()); Promise.resolve({ x: 1 }).then(() => print('object')); Promise.resolve(1).then(() => print('number')); Number.prototype.then = () => print('never'); Promise.resolve(2).then(() => print('number'));",
];

/// Names, attributes and what is refused.
const PROMISE_SHAPE: &[&str] = &[
    "print(typeof Promise, Promise.length, Promise.name); print(Object.getOwnPropertyNames(Promise).join()); print(Object.getOwnPropertySymbols(Promise).map(String).join()); print(Object.getOwnPropertyNames(Promise.prototype).join()); print(Object.getOwnPropertySymbols(Promise.prototype).map(String).join()); print(a(globalThis, 'Promise'), a(Promise, 'prototype'), a(Promise, Symbol.species), a(Promise.prototype, Symbol.toStringTag), a(Promise.prototype, 'constructor'));",
    "for (var o of [Promise, Promise.prototype]) for (var n of Object.getOwnPropertyNames(o)) if (!['all', 'allSettled', 'any', 'race'].includes(n) && typeof o[n] === 'function') { print(n, w(o, n), o[n].length, q(o[n].name), 'prototype' in o[n]); if (o[n] !== Promise) t(() => new o[n]()); }",
    "t(() => Promise()); t(() => Promise(() => {})); t(() => new Promise()); t(() => new Promise(5)); t(() => new Promise({})); t(() => new Promise('ab')); t(() => new Promise(Symbol('s'))); t(() => new Promise(null)); t(() => new Promise([1])); t(() => { new Promise(() => { throw 1; }).catch(() => {}); return 'fine'; }); t(() => Promise.call(Promise.resolve(1), () => {}));",
    "[undefined, null, 1, 'a', {}, []].forEach((v) => { t(() => Promise.prototype.then.call(v)); t(() => Promise.prototype.catch.call(v)); t(() => Promise.prototype.finally.call(v)); });",
    "[undefined, null, 1, 'a', {}, print].forEach((v) => { ['resolve', 'reject', 'withResolvers', 'try'].forEach((n) => t(() => { Promise[n].call(v, [])}));});",
    "t(() => { Promise.try().catch((e) => print(q(e))); }); t(() => { Promise.try(5).catch((e) => print(q(e))); }); t(() => { Promise.try({}).catch((e) => print(q(e))); }); print(q(Promise.resolve(1)), String(Promise.reject(1).catch(() => {}))); print(Object.keys(Promise.withResolvers()).join(), a(Promise.withResolvers(), 'resolve').replace(/^fn /, ''));",
];

/// Chains that must not use the native stack.
const PROMISE_LONG: &[&str] = &[
    "var p = Promise.resolve(0); for (var i = 0; i < 200000; i++) p = p.then((v) => v + 1); p.then((v) => print(v));",
    "var f, p = new Promise((g) => { f = g; }), c = p; for (var i = 0; i < 200000; i++) c = c.then((v) => v + 1); c.then((v) => print(v)); f(0);",
    "var p = Promise.resolve(0); for (let i = 0; i < 100000; i++) { let was = p; p = new Promise((f) => f(was)); } p.then((v) => print(v));",
    "var p = Promise.reject(5); for (var i = 0; i < 200000; i++) p = p.then((v) => v); p.catch((v) => print(v));",
    "var o = 7; for (let i = 0; i < 100000; i++) { let was = o; o = { then(f) { f(was); } }; } Promise.resolve(o).then((v) => print(v));",
    "var n = 0; (function more() { if (++n < 200000) Promise.resolve().then(more); else print(n); })();",
    "var p = Promise.resolve(1), n = 0; for (var i = 0; i < 200000; i++) p.then(() => { n++; }); p.then(() => print(n));",
    "function f(n) { return n ? new Promise((g) => g(f(n - 1))) : 0; } f(500).then((v) => print(v)); t(() => { f(100000); });",
];

/// Random trees of promises, thenables and handlers. Each is a program's worth of random numbers; the program prints a
/// hash of everything that ran and in which turn. `trees(n, n + 1, true)` prints it itself.
const TREES: &str = r#"var state = 1, log = '', left = 0, made = 0, pool = [], open = [];
class Sub extends Promise {}
function below(n) { state ^= state << 13; state ^= state >>> 17; state ^= state << 5; return (state >>> 0) % n; }
function show(v) { return v === undefined ? 'u' : typeof v === 'number' ? '' + v : Error.isError(v) ? v.name + ':' + v.message : v instanceof Sub ? 'S' : v instanceof Promise ? 'P' : 'o'; }
function say(what, v) { log += what + '=' + show(v) + ' '; }
function one() { return pool[below(pool.length)]; }
function thenable() {
  var id = ++made, kind = below(8), v = kind < 6 ? value(1) : 0;
  if (kind === 7) return { get then() { say('get' + id); throw id; } };
  return { then(f, r) {
    say('then' + id);
    if (kind === 0) f(v); else if (kind === 1) r(v); else if (kind === 2) { f(v); r(id); } else if (kind === 3) { r(v); f(id); }
    else if (kind === 4) { f(v); throw id; } else if (kind === 5) throw v; else open.push(f, r);
  } };
}
function value(deep) {
  var k = below(deep ? 6 : 10);
  return k < 4 ? ++made : k < 5 ? undefined : k < 8 ? one() : k < 9 ? thenable() : { then: made };
}
function handler() {
  var id = ++made, kind = below(9);
  if (kind === 0) return below(2) ? undefined : id;
  return function (v) {
    say('h' + id, v);
    if (kind === 1) throw id;
    if (kind === 2) throw value(0);
    if (kind === 3 && open.length) open[below(open.length)](value(0));
    if (kind === 4) act();
    if (kind === 5) { act(); act(); }
    return kind === 6 ? undefined : value(0);
  };
}
function make() {
  var C = below(4) ? Promise : Sub, k = below(7), r;
  if (k === 0) return C.reject(value(0));
  if (k === 1) return new C((f, r) => { open.push(f, r); });
  if (k === 2) return new C((f, r) => { if (below(2)) f(value(0)); else r(value(0)); if (below(2)) throw ++made; });
  if (k === 3) { r = C.withResolvers(); open.push(r.resolve, r.reject); return r.promise; }
  if (k === 4) return C.try(below(2) ? handler() : () => value(0), ++made);
  return C.resolve(value(0));
}
function act() {
  if (left-- <= 0) return;
  var k = below(12), p = one(), self;
  try {
    if (k < 5) pool.push(p.then(handler(), handler()));
    else if (k < 6) pool.push(p.catch(handler()));
    else if (k < 7) pool.push(p.finally(handler()));
    else if (k < 8 && open.length) say('call', open[below(open.length)](value(0)));
    else if (k < 9) { self = p.then((v) => { say('self', v); return self; }); pool.push(self); }
    else if (k < 10) p.then = Promise.prototype.then;
    else pool.push(make());
  } catch (e) { say('threw', e); }
}
function hash(s) { var h = 0x811c9dc5; for (var i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x01000193); return (h >>> 0).toString(16); }
function trees(from, to, whole) {
  if (from >= to) return;
  state = Math.imul(from + 1, 0x9e3779b1) | 1; log = ''; left = 60; made = 0; open = []; pool = [Promise.resolve(0), Promise.reject(-1), new Promise((f, r) => { open.push(f, r); })];
  for (var i = 0, n = 8 + below(16); i < n; i++) act();
  var turns = 0, none = Promise.resolve();
  (function turn() {
    if (turns < 40) { log += '|'; if (turns % 4 === 1) act(); if (turns < 24 && turns % 5 === 2) open[below(open.length)](value(0)); turns++; none.then(turn); return; }
    print(from, log.length, hash(log)); if (whole) print(log);
    trees(from + 1, to, whole);
  })();
}
"#;

fn trees(from: usize, to: usize, each: usize) -> Vec<String> {
    (from..to).step_by(each).map(|n| format!("{TREES}trees({n}, {}, false);\n", n + each)).collect()
}

/// What this part lacks must stop the program instead of answering. A program leaves the list when the part answers
/// it, and goes into a recorded list.
const MUST_STOP: &[&str] = &[
    "Promise.all([1]).then((v) => print(v));",
    "print(typeof Promise.allSettled);",
    "if ('any' in Promise) print(Promise.any.length);",
    "Promise.resolve().then(() => Promise.race([1])).catch(() => print('caught'));",
];

#[test]
fn what_promise_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}

#[test]
fn handlers_run_when_they_do_in_chrome() {
    as_chrome("PROMISE_ORDER", PROMISE_ORDER.iter().map(|p| format!("{SHOW}{TICKS}{p}\nticks(8);\n")).collect());
}

#[test]
fn promises_read_and_call_what_they_do_in_chrome() {
    as_chrome("PROMISE_READS", showing(PROMISE_READS));
}

#[test]
fn promise_looks_as_in_chrome() {
    as_chrome("PROMISE_SHAPE", showing(PROMISE_SHAPE));
}

#[test]
fn a_chain_may_be_as_long_as_memory_lets_it() {
    as_chrome_unmoved("PROMISE_LONG", showing(PROMISE_LONG));
}

#[test]
fn random_trees_run_as_in_chrome() {
    as_chrome_unmoved("PROMISE_TREES", trees(0, 1000, 100));
}

#[test]
fn random_trees_run_as_in_chrome_with_a_heap_that_moves() {
    as_chrome("PROMISE_TREES_MOVED", trees(1000, 1010, 5));
}
