//! `Promise`: its lists.
use super::*;
use sg_builtins::{announce, end_of_turn, late_handlers, queue_call, queue_microtask};
use sg_vm::{intrinsic, model::Model, Args, Attrs, Halt, Local, Scope, Store, Vm};
use std::cell::RefCell;
use std::sync::{atomic::AtomicU64, Arc};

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
    "new Promise(function (f, r) { print(f.length, q(f.name), r.length, q(r.name), 'prototype' in f, Object.getOwnPropertyNames(f).join(), q(f(1)), q(r(1)), this === undefined, arguments.length); try { new f(); } catch (e) { print(e.name); } }); function sloppy() { print(this === globalThis); } new Promise(sloppy); Promise.resolve().then(sloppy); Promise.resolve().then(function () { 'use strict'; print(q(this), arguments.length); });",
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
    "for (var o of [Promise, Promise.prototype]) for (var n of Object.getOwnPropertyNames(o)) if (!['all', 'allSettled', 'any', 'race'].includes(n) && typeof o[n] === 'function') { print(n, w(o, n), o[n].length, q(o[n].name), 'prototype' in o[n]); if (o[n] !== Promise) try { new o[n](); } catch (e) { print(e.name); } }",
    "t(() => Promise()); t(() => Promise(() => {})); t(() => new Promise()); t(() => new Promise(5)); t(() => new Promise({})); t(() => new Promise('ab')); t(() => new Promise(Symbol('s'))); t(() => new Promise(null)); t(() => new Promise([1])); t(() => { new Promise(() => { throw 1; }).catch(() => {}); return 'fine'; }); t(() => Promise.call(Promise.resolve(1), () => {}));",
    "[undefined, null, 1, 'a', {}, []].forEach((v) => { t(() => Promise.prototype.then.call(v)); t(() => Promise.prototype.catch.call(v)); t(() => Promise.prototype.finally.call(v)); });",
    "[undefined, null, 1, 'a', {}].forEach((v) => { ['resolve', 'reject', 'withResolvers', 'try'].forEach((n) => t(() => { Promise[n].call(v, [])}));});",
    "t(() => { Promise.try().catch((e) => print(q(e))); }); t(() => { Promise.try(5).catch((e) => print(q(e))); }); t(() => { Promise.try({}).catch((e) => print(q(e))); }); print(q(Promise.resolve(1)), String(Promise.reject(1).catch(() => {}))); print(Object.keys(Promise.withResolvers()).join(), a(Promise.withResolvers(), 'resolve').slice(3));",
    // What `Promise.try` was given is called directly when nothing goes with it, and applied otherwise.
    "[undefined, null, true, 5, -0, 1.5, NaN, 'a', '', Symbol('s'), {}, [], [1, 2], new Map()].forEach((v) => { Promise.try(v).catch((e) => print(e.name, e.message)); Promise.try(v, 1).catch((e) => print(e.name, e.message)); }); Promise.try().catch((e) => print(e.message)); Promise.try((...x) => x.length, 1, 2).then(print);",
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
    "function f(n) { return n ? new Promise((g) => g(f(n - 1))) : 0; } f(100).then(print, (e) => print(e.message)); t(() => { f(100000); });",
    // Ten times as deep, which Chrome still runs: room past the first case in every kind of build.
    "function f(n) { return n ? new Promise((g) => g(f(n - 1))) : 0; } f(1000).then(print, (e) => print(e.message));",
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

/// When the handlers of the four that take many promises run.
const PROMISE_MANY_ORDER: &[&str] = &[
    "Promise.all([1, Promise.resolve(2), 3]).then(say('all')); Promise.all([]).then(say('all of nothing'));",
    "Promise.allSettled([1, Promise.reject(2)]).then(say('allSettled')); Promise.allSettled([]).then(say('allSettled of nothing'));",
    "Promise.any([Promise.reject(1), 2]).then(say('any')); Promise.any([]).catch((e) => print('any of nothing', q(e), q(e.errors))); Promise.any([Promise.reject(1), Promise.reject(2)]).catch((e) => print('any failed', q(e), q(e.errors)));",
    "Promise.race([new Promise(() => {}), 2, 3]).then(say('race')); Promise.race([]).then(say('never'));",
    "Promise.all([Promise.resolve(1).then(say('first')), Promise.reject(7)]).catch(say('all rejected'));",
];

/// What the four read and call, in which order, and what they do with an iterator.
const PROMISE_MANY: &[&str] = &[
    "var C = function (e) { print('constructed'); e((v) => print('resolved', q(v)), (v) => print('rejected', q(v))); }; C.resolve = function (v) { print('resolve', q(v), this === C); return { then(a, b) { print('then', a.length, b.length, q(a.name)); a(v); a('again'); } }; }; Promise.all.call(C, [1, 2]); Promise.allSettled.call(C, [1, 2]); Promise.any.call(C, [1, 2]); Promise.race.call(C, [1, 2]);",
    "var C = function (e) { e((v) => print('resolved', q(v)), (v) => print('rejected', q(v))); }; C.resolve = (v) => ({ then(a, b) { b(v); b('again'); } }); Promise.any.call(C, [1, 2]); Promise.all.call(C, [1, 2]); Promise.allSettled.call(C, [1, 2]);",
    "var C = function (e) { e(() => {}, (v) => print('rejected', q(v))); }; Object.defineProperty(C, 'resolve', { get() { print('resolve read'); return (v) => Promise.resolve(v); } }); ['all', 'allSettled', 'any', 'race'].forEach((n) => { print(n); Promise[n].call(C, [1, 2, 3]); });",
    "var it = (what) => ({ [Symbol.iterator]() { print('opened'); if (what === 'open') throw 'open'; return { get next() { print('next read'); var n = 0; return () => { print('next'); if (what === 'next') throw 'next'; if (what === 'primitive') return 5; return { get done() { print('done'); if (what === 'done') throw 'done'; return n++ > 0; }, get value() { print('value'); if (what === 'value') throw 'value'; return n; } }; }; }, return() { print('return'); return {}; } }; } }); ['none', 'open', 'next', 'primitive', 'done', 'value'].forEach((w) => { ['all', 'allSettled', 'any', 'race'].forEach((n) => { print('# ' + n + ' ' + w); Promise[n](it(w)).then((v) => print(n, w, 'ok', q(v)), (e) => print(n, w, 'no', q(e))); }); });",
    "function it(ret) { return { [Symbol.iterator]() { return { next() { return { value: 1, done: false }; }, get return() { print('return read'); return ret; } }; } }; } var was = Promise.resolve; Promise.resolve = () => { throw 'resolve'; }; [undefined, null, 5, () => { print('return called'); }, () => { throw 'return'; }].forEach((r) => { ['all', 'allSettled', 'any', 'race'].forEach((n) => { Promise[n](it(r)).catch((e) => print(n, q(r), q(e))); }); });",
    "function it() { return { [Symbol.iterator]() { return { next() { return { value: 1, done: false }; }, return() { print('return called'); return {}; } }; } }; } [() => 5, () => ({}), () => ({ then: 5 }), () => ({ get then() { throw 'then'; } }), () => ({ then() { throw 'called'; } }), 7, undefined].forEach((r, i) => { Promise.resolve = r; ['all', 'allSettled', 'any', 'race'].forEach((n) => { Promise.prototype.then.call(Promise[n](it()), undefined, (e) => print(i, n, q(e))); }); });",
    "[undefined, null, 5, {}, 'ab', { [Symbol.iterator]: 5 }, { [Symbol.iterator]: () => 5 }].forEach((v) => { ['all', 'allSettled', 'any', 'race'].forEach((n) => { Promise[n](v).then((r) => print(n, q(v), 'ok', q(r)), (e) => print(n, q(v), q(e))); }); });",
    "var a = [Promise.resolve(1), Promise.reject(2)]; Promise.allSettled(a).then((v) => { print(q(v)); print(a[0] === v[0], Object.getOwnPropertyNames(v[1]).join()); }); Promise.any([Promise.reject(1)]).catch((e) => { print(Object.getOwnPropertyNames(e).filter((n) => n !== 'stack').join(), a_(e)); function a_(e) { return a2(e, 'errors') + ' ' + a2(e, 'message'); } function a2(o, k) { var p = Object.getOwnPropertyDescriptor(o, k); return p ? q(p.value) + p.writable + p.enumerable + p.configurable : 'none'; } });",
    "class P extends Promise { constructor(e) { print('P made'); super(e); } then(a, b) { print('P then'); return super.then(a, b); } } print('all'); var x = P.all([1, P.resolve(2)]); print(x instanceof P); print('resolve'); var y = P.resolve(x); print(y === x); print('finally'); x.finally(() => {}); print('Promise.resolve of a P'); print(Promise.resolve(x) === x); print('end');",
    "Object.prototype.then = undefined; Object.defineProperty(Object.prototype, 'then', { configurable: true, get() { print('then of', Array.isArray(this) ? 'an array' : Object.keys(this).join()); return undefined; } }); Promise.all([1]).then(() => print('all')); Promise.allSettled([1]).then(() => print('allSettled')); Promise.any([]).catch(() => print('any')); Promise.resolve({ x: 1 }).then(() => print('object')); Promise.resolve(1).then(() => print('number')); Number.prototype.then = () => print('never'); Promise.resolve(2).then(() => print('number'));",
    "var r = [], F; var C = function (e) { e((v) => print('resolved', q(v)), (v) => print('rejected', q(v))); }; C.resolve = () => ({ then(a, b) { r.push([a, b]); } }); Promise.allSettled.call(C, [1, 2]); print(r[0][0](1), r[0][1](2), r[0][0] === r[1][0]); r[1][1]('second'); r[1][0]('late'); r = []; Promise.all.call(C, [1, 2]); print(r[0][1] === r[1][1], r[0][0](5), r[0][0](6), r[1][0](7)); r = []; Promise.any.call(C, [1, 2]); print(r[0][0] === r[1][0], r[0][1](5), r[0][1](6), r[1][1](7)); r = []; Promise.race.call(C, [1, 2]); print(r[0][0] === r[1][0], r[0][1] === r[1][1]);",
    "var r = [], C = function (e) { e((v) => { print('resolved', q(v)); return 'from resolve'; }, (v) => { print('rejected', q(v)); return 'from reject'; }); }; C.resolve = () => ({ then(a, b) { r.push([a, b]); return 'ignored'; } }); ['all', 'allSettled', 'any', 'race'].forEach((n) => { r = []; print(n, Promise[n].call(C, [1, 2]) instanceof C); r.forEach((f, i) => f.forEach((g, j) => print(n, i, j, q(g(i * 10 + j)), q(g('again'))))); });",
    "var C = function (e) { e((v) => { print('resolved', q(v)); throw 'in resolve'; }, (v) => { print('rejected', q(v)); throw 'in reject'; }); }; C.resolve = (v) => ({ then(a, b) { (v ? a : b)(v); } }); ['all', 'allSettled', 'any', 'race'].forEach((n) => [[], [1], [0], [1, 0]].forEach((x) => { print(n, q(x)); t(() => Promise[n].call(C, x) instanceof C); })); t(() => Promise.all.call(C, 5)); C.resolve = 5; t(() => Promise.any.call(C, []));",
    "[undefined, null, 5].forEach((v) => { Promise.resolve = () => v; ['all', 'allSettled', 'any', 'race'].forEach((n) => { Promise.prototype.then.call(Promise[n]([1]), undefined, (e) => print(n, q(e))); }); });",
    "Object.defineProperty(Array.prototype, 'then', { configurable: true, get() { print('then of', q([...this])); return undefined; } }); Promise.all([1, 2]).then((v) => { print(q([...v])); delete Array.prototype.then; }); var now = { then(f) { f('now'); } }, C = function (e) { e((v) => print('resolved', v.length, v[0], v[1]), print); }; C.resolve = (v) => v; Promise.all.call(C, [now, now]);",
    "var late; var a = Promise.all([new Promise((f) => { late = f; }), Promise.reject('first'), Promise.reject('second')]); a.catch((e) => { print(e); late(1); }); Promise.race([Promise.reject('r'), Promise.resolve('s')]).catch((e) => print('race', e)); Promise.any([new Promise(() => {}), Promise.reject(1), Promise.resolve('won'), Promise.resolve('late')]).then((v) => print('any', v)); Promise.allSettled([a, Promise.reject(0)]).then((v) => print(q(v)));",
];

/// Their names, attributes and errors.
const PROMISE_MANY_SHAPE: &[&str] = &[
    "for (var n of ['all', 'allSettled', 'any', 'race']) { print(n, w(Promise, n), Promise[n].length, q(Promise[n].name), 'prototype' in Promise[n]); try { new Promise[n](); } catch (e) { print(e.name); } } print(Object.getOwnPropertyNames(Promise).join());",
    "[undefined, null, 1, 'a', {}, []].forEach((v) => { ['all', 'allSettled', 'any', 'race'].forEach((n) => t(() => { Promise[n].call(v, [])}));});",
    "Promise.any([]).catch((e) => { print(Object.getPrototypeOf(e) === AggregateError.prototype, Error.isError(e), e instanceof AggregateError, String(e), Object.getOwnPropertyNames(e).filter((n) => n !== 'stack').map((n) => n + ' ' + w(e, n)).join()); var was = e.errors; Promise.any([]).catch((o) => print(o.errors === was, o === e)); }); Promise.allSettled([1, Promise.reject(2)]).then((v) => v.forEach((o) => print(Object.getPrototypeOf(o) === Object.prototype, Object.keys(o).map((n) => n + ' ' + w(o, n)).join())));",
];

/// How many elements they take.
const PROMISE_MOST: &[&str] = &[
    "var th = { then() {} }, C = function (e) { e(() => print('resolved'), (v) => print('rejected', q(v))); }; C.resolve = () => th; function it(n) { var i = 0, r = { value: 1, done: false }; return { [Symbol.iterator]() { return { next() { if (++i > n) r.done = true; return r; }, return() { print('closed at', i); return {}; } }; } }; } Promise.all.call(C, it(1048574)); print('done'); Promise.all.call(C, it(1048575));",
    "var th = { then() {} }, C = function (e) { e(() => print('resolved'), (v) => print('rejected', q(v))); }; C.resolve = () => th; function it(n) { var i = 0, r = { value: 1, done: false }; return { [Symbol.iterator]() { return { next() { if (++i > n) r.done = true; return r; }, return() { print('closed at', i); return {}; } }; } }; } Promise.any.call(C, it(1048574)); print('done'); Promise.any.call(C, it(1048575));",
    "var th = { then() {} }, C = function (e) { e(() => print('resolved'), (v) => print('rejected', q(v))); }; C.resolve = () => th; function it(n) { var i = 0, r = { value: 1, done: false }; return { [Symbol.iterator]() { return { next() { if (++i > n) r.done = true; return r; }, return() { print('closed at', i); return {}; } }; } }; } Promise.allSettled.call(C, it(1048575)); Promise.race.call(C, it(1048575)); print('done');",
    "Promise.all(Array.from({ length: 200000 }, (_, i) => i)).then((v) => print(v.length, v[199999]));",
];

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
fn the_four_that_take_many_answer_when_they_do_in_chrome() {
    as_chrome(
        "PROMISE_MANY_ORDER",
        PROMISE_MANY_ORDER.iter().map(|p| format!("{SHOW}{TICKS}{p}\nticks(8);\n")).collect(),
    );
}

#[test]
fn the_four_that_take_many_read_what_they_do_in_chrome() {
    as_chrome("PROMISE_MANY", showing(PROMISE_MANY));
}

#[test]
fn the_four_that_take_many_look_as_in_chrome() {
    as_chrome("PROMISE_MANY_SHAPE", showing(PROMISE_MANY_SHAPE));
}

#[test]
fn the_four_take_as_many_elements_as_in_chrome() {
    as_chrome_unmoved("PROMISE_MOST", showing(PROMISE_MOST));
}

/// `queueMicrotask`: itself, what it refuses, how it calls, and its place among the jobs of promises.
const MICROTASKS: &[&str] = &[
    "print(queueMicrotask.length, queueMicrotask.name, 'prototype' in queueMicrotask, queueMicrotask(() => 5)); try { new queueMicrotask(() => 0); } catch (e) { print(e.name); }",
    "t(() => queueMicrotask()); [undefined, null, 5, 'f', {}, [], Symbol()].forEach((v) => t(() => queueMicrotask(v))); t(() => queueMicrotask.call(undefined, () => print('called with undefined'))); t(() => queueMicrotask.call(null, () => print('called with null')));",
    "queueMicrotask(function () { 'use strict'; print(this, arguments.length); }); queueMicrotask(function () { print(this === globalThis, arguments.length); }); queueMicrotask(Object); queueMicrotask(print.bind(null, 'bound', 1), 'ignored');",
    "print('start'); queueMicrotask(() => { print('a'); queueMicrotask(() => { print('c'); Promise.resolve().then(() => print('e')); queueMicrotask(() => print('f')); }); }); Promise.resolve().then(() => print('b')).then(() => print('d')); print('end');",
    "Promise.reject(1).catch(() => print('caught')); queueMicrotask(() => print('one')); Promise.resolve({ then(f) { print('then'); f(); } }).then(() => print('after')); queueMicrotask(() => print('two'));",
    "var n = 0; function more() { if (++n < 100000) queueMicrotask(more); else print(n); } more(); var f = () => { n; }; for (var i = 0; i < 1000; i++) queueMicrotask(f); queueMicrotask(() => print('the same function a thousand times'));",
];

#[test]
fn microtasks_run_when_they_do_in_chrome() {
    as_chrome_prepared("MICROTASKS", showing(MICROTASKS), WithMicrotasks);
}

/// `queueMicrotask` is the browser's and not the language's, so the engine does not bring it itself.
#[derive(Clone)]
struct WithMicrotasks;

impl Prepared for WithMicrotasks {
    fn prepare<S: Store>(&self, engine: &mut SgEngine<S>) {
        engine.add_function("queueMicrotask", 1, queue_microtask);
    }
}

/// The host puts a function of its own in the queue, with something the function keeps. What one throws the host gets.
#[test]
fn the_host_may_queue_a_call() {
    on_script_thread(|| {
        let vm = realm(1);
        let cx = vm.scope();
        run(&vm, "var said = []; Promise.resolve().then(() => said.push('promise'));").unwrap();
        for word in ["one", "two"] {
            let call = cx.closure("", 0, says_and_throws, false, 1).unwrap();
            cx.set_slot(call, 0, cx.string(word).unwrap());
            queue_call(&cx, call).unwrap();
        }
        run(&vm, "Promise.resolve().then(() => said.push('last'));").unwrap();
        for word in ["one", "two"] {
            assert_eq!(vm.run_jobs(), Err(Halt::Throw));
            assert_eq!(text(&cx, cx.caught().unwrap()), word);
        }
        assert_eq!(vm.run_jobs(), Ok(()));
        run(&vm, "print(said.join());").unwrap();
        assert_eq!(vm.output(), ["promise,last"]);
    });
}

fn says_and_throws<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    Err(cx.throw(cx.slot(args.callee(), 0)?))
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

// ---- what the host and the interpreter use ----

fn realm(stress: u32) -> Vm<Model> {
    let mut vm = Vm::new(Model::new(1 << 17, stress)).expect("room");
    assert!(sg_builtins::install(&vm).is_ok(), "the library fits an empty heap");
    vm.set_native_stack(1 << 20);
    vm
}

fn run(vm: &Vm<Model>, source: &str) -> Result<(), Halt> {
    let main = sg_bytecode::compile(source, 1 << 20).unwrap_or_else(|e| panic!("{e:?}: {source}"));
    vm.run(vm.load(&main).expect("verifies")).map(|_| ())
}

fn text(cx: &Scope<'_, Model>, value: Local) -> String {
    String::from_utf16_lossy(&cx.to_units(value).expect("a text"))
}

/// Endless rows of jobs are stopped, and do not go on at the next turn. What is queued then runs.
#[test]
fn the_interrupt_drops_the_jobs_that_wait() {
    on_script_thread(|| {
        let mut vm = realm(0);
        // Two rows: the job that is stopped has left the queue, and that of the other row waits in it.
        run(
            &vm,
            "var n = 0, on = true; function more() { n++; if (on) Promise.resolve().then(more); } more(); more();",
        )
        .unwrap();
        let word = Arc::new(AtomicU64::new(7));
        vm.set_interrupt(word.clone(), 7);
        assert_eq!(vm.run_jobs(), Err(Halt::Interrupted));
        vm.set_interrupt(word, 8);
        run(&vm, "print(n > 100); n = 0; on = false;").unwrap();
        assert_eq!(vm.run_jobs(), Ok(()));
        run(&vm, "print(n); Promise.resolve('next').then(print);").unwrap();
        assert_eq!(vm.run_jobs(), Ok(()));
        assert_eq!(vm.output(), ["true", "0", "next"]);
        // Jobs that call nothing come to the interrupt word as well.
        run(&vm, "for (var i = 0; i < 10000; i++) Promise.resolve(1).then();").unwrap();
        vm.set_interrupt(Arc::new(AtomicU64::new(9)), 9);
        assert_eq!(vm.run_jobs(), Err(Halt::Interrupted));
    });
}

/// The functions of an odd constructor may throw in a job. No promise takes that: the host does, and the rest goes on.
#[test]
fn what_a_job_throws_is_the_hosts() {
    on_script_thread(|| {
        let vm = realm(1);
        let source = "function C(e) { e(() => { throw 'thrown'; }, () => {}); } var p = Promise.resolve(1); p.constructor = { [Symbol.species]: C }; \
                      p.then(); Promise.resolve('after').then(print); p.then();";
        run(&vm, source).unwrap();
        for _ in 0..2 {
            assert_eq!(vm.run_jobs(), Err(Halt::Throw));
            let cx = vm.scope();
            assert_eq!(text(&cx, cx.caught().unwrap()), "thrown");
        }
        assert_eq!(vm.run_jobs(), Ok(()));
        assert_eq!(vm.output(), ["after"]);
    });
}

/// Runs `source` and its jobs, then `before` where another task would run, then the task that announces, in which
/// `during` runs for each, then `after`: what was announced, and what got a handler late.
fn reported(source: &str, before: &str, during: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let (mut told, mut late) = (Vec::new(), Vec::new());
    let vm = realm(1);
    run(&vm, source).unwrap();
    vm.run_jobs().unwrap();
    let announces = end_of_turn(&vm).unwrap();
    run(&vm, before).unwrap();
    vm.run_jobs().unwrap();
    if announces {
        let during = vm.load(&sg_bytecode::compile(during, 1 << 20).expect("compiles")).expect("verifies");
        announce(&vm, |cx, _, reason| {
            told.push(text(cx, reason));
            cx.vm().run(during).map(|_| ())
        })
        .unwrap();
    }
    run(&vm, after).unwrap();
    late_handlers(&vm, |cx, _, reason| Ok(late.push(text(cx, reason)))).unwrap();
    assert_eq!(late_handlers(&vm, |_, _, _| panic!("each once")), Ok(()));
    (told, late)
}

/// The cases as Chrome's `unhandledrejection` and `rejectionhandled` had them.
#[test]
fn a_rejection_nobody_handles_is_announced_once() {
    on_script_thread(|| {
        let catch = "p.catch(() => 0);";
        for (source, before, during, after, told, late) in [
            ("Promise.reject('a'); var b = Promise.reject('b'); Promise.reject('c'); b.catch(() => 0); Promise.reject('d');", "", "", "", "a c d", ""),
            ("var p = Promise.reject(1); Promise.resolve().then(() => 0).then(() => 0).then(() => { p.catch(() => 0); });", "", "", "", "", ""),
            ("var p = Promise.reject(1);", catch, "", "", "", ""),
            ("var p = Promise.reject(1);", "", catch, "", "1", ""),
            ("var p = Promise.reject(1);", "", "", catch, "1", "1"),
            ("var p = Promise.reject(1);", "", "", "p.catch(() => 0); p.catch(() => 0);", "1", "1"),
            ("var p = Promise.reject(1); p.then(() => 0); p.then(() => 0).then(() => 0);", "", "", "", "1 1", ""),
            ("new Promise((f, r) => { f(1); r(2); throw 3; }); new Promise((f, r) => { r(1); r(2); throw 3; });", "", "", "", "1", ""),
            ("new Promise((f) => f(Promise.reject(1))); Promise.reject(2).finally(() => 0);", "", "", "", "1 2", ""),
            ("new Promise((f) => f({ then() { throw 1; } })); Promise.resolve().then(() => { throw 2; });", "", "", "", "1 2", ""),
            ("class P extends Promise {} P.reject(1); P.reject(2).catch(() => 0);", "", "", "", "1", ""),
            // One rejected by a listener belongs to the turn that is running then.
            ("Promise.reject(1); Promise.reject(2);", "", "Promise.reject('later');", "", "1 2", ""),
            ("for (var i = 0; i < 500; i++) { Promise.reject(i).catch(() => 0); if (i % 100 === 7) Promise.reject(i); }", "", "", "", "7 107 207 307 407", ""),
        ] {
            let got = reported(source, before, during, after);
            assert_eq!((got.0.join(" ").as_str(), got.1.join(" ").as_str()), (told, late), "{source}{before}{during}{after}");
        }
    });
}

#[test]
fn turns_are_announced_one_by_one() {
    on_script_thread(|| {
        let vm = realm(1);
        for source in
            ["Promise.reject(1); Promise.reject(2);", "Promise.reject(3);", "Promise.reject(4).catch(() => 0);"]
        {
            run(&vm, source).unwrap();
            vm.run_jobs().unwrap();
            assert_eq!(end_of_turn(&vm), Ok(!source.contains("catch")));
        }
        let told = RefCell::new(Vec::new());
        let tell = |fails: bool| {
            announce(&vm, |cx, _, reason| {
                told.borrow_mut().push(text(cx, reason));
                if fails {
                    Err(Halt::Interrupted)
                } else {
                    Ok(())
                }
            })
        };
        // A report that is stopped leaves the others of its turn.
        assert_eq!(tell(true), Err(Halt::Interrupted));
        assert_eq!((tell(false), told.borrow().join(" ")), (Ok(()), "1 2".to_owned()));
        assert_eq!((tell(false), told.borrow().join(" ")), (Ok(()), "1 2 3".to_owned()));
        assert_eq!((tell(false), told.borrow().join(" ")), (Ok(()), "1 2 3".to_owned()));
    });
}

/// `wait(value, f)` is `await value` in a function that goes on as `f(value, whether it was thrown)`.
fn realm_that_waits(stress: u32) -> Vm<Model> {
    let vm = realm(stress);
    vm.set_resume(|cx, suspended, value, throws| {
        cx.call(suspended, cx.undefined(), &[value, cx.boolean(throws)]).map(|_| ())
    });
    {
        let cx = vm.scope();
        let promises = [
            cx.function("wait", 2, |cx, args| {
                (cx.vm().promises().wait)(cx, args.get(0), args.get(1)).map(|()| cx.undefined())
            }),
            cx.function("make", 0, |cx, _| (cx.vm().promises().make)(cx)),
            cx.function("resolve", 2, |cx, args| {
                (cx.vm().promises().resolve)(cx, args.get(0), args.get(1)).map(|()| cx.undefined())
            }),
            cx.function("reject", 2, |cx, args| {
                (cx.vm().promises().reject)(cx, args.get(0), args.get(1)).map(|()| cx.undefined())
            }),
        ];
        for (name, function) in ["wait", "make", "resolve", "reject"].into_iter().zip(promises) {
            cx.define(cx.at(intrinsic::GLOBAL), cx.key(name).unwrap(), function.unwrap(), Attrs::HIDDEN).unwrap();
        }
    }
    vm
}

/// The turns are those of the same programs with `await` in Chrome.
#[test]
fn a_suspended_function_goes_on_when_await_does_in_chrome() {
    on_script_thread(|| {
        for (source, turn, end) in [
            ("wait(1, on);", 0, "1 false"),
            ("wait(Promise.resolve(1), on);", 0, "1 false"),
            ("wait(Promise.reject(1), on);", 0, "1 true"),
            ("wait({ then(f) { f(1); } }, on);", 1, "1 false"),
            ("class P extends Promise {} wait(P.resolve(1), on);", 2, "1 false"),
            ("var p = Promise.resolve(1); p.constructor = Promise; wait(p, on);", 0, "1 false"),
            ("var p = Promise.resolve(1); p.constructor = Object; wait(p, on);", 2, "1 false"),
            ("var p = Promise.resolve(1); p.then = () => print('called'); wait(p, on);", 0, "1 false"),
            ("Promise.prototype.then = () => print('called'); wait(Promise.resolve(1), on);", 0, "1 false"),
            ("Promise.resolve = () => print('called'); wait(1, on);", 0, "1 false"),
            ("var p = make(); p.then(on); resolve(p, 1);", 0, "1 undefined"),
            ("var p = make(); p.then(on); resolve(p, Promise.resolve(1));", 2, "1 undefined"),
            ("var p = make(); p.catch(on); reject(p, 1);", 0, "1 undefined"),
        ] {
            let vm = realm_that_waits(1);
            let start = "var turn = 0, none = Promise.resolve(), then = none.then, on = (v, thrown) => print(turn + ': ' + v + ' ' + thrown); ";
            let ticks = " (function tick() { then.call(none, () => { if (++turn < 6) tick(); }); })();";
            run(&vm, &format!("{start}{source}{ticks}")).unwrap();
            vm.run_jobs().unwrap();
            assert_eq!(vm.output(), [format!("{turn}: {end}")], "{source}");
        }
        // A `constructor` that throws: so does the `await`, at once.
        let vm = realm_that_waits(1);
        run(&vm, "var p = Promise.resolve(1); Object.defineProperty(p, 'constructor', { get() { throw 'read'; } }); try { wait(p, print); } catch (e) { print(e); }").unwrap();
        assert_eq!((vm.run_jobs(), vm.output()), (Ok(()), vec!["read".to_owned()]));
    });
}

/// Without the library, or without a way to go on, the program stops: it is not told of an error it could catch.
#[test]
fn a_realm_without_promises_stops_the_program() {
    on_script_thread(|| {
        let bare = Vm::new(Model::new(1 << 14, 0)).expect("room");
        assert_eq!(bare.run_jobs(), Ok(()));
        let cx = bare.scope();
        assert!(matches!((bare.promises().make)(&cx), Err(Halt::Unsupported(_))));
        assert!(matches!((bare.promises().wait)(&cx, cx.int(1), cx.int(2)), Err(Halt::Unsupported(_))));
        drop(cx);
        let vm = realm(0);
        let cx = vm.scope();
        (vm.promises().wait)(&cx, cx.int(1), cx.int(2)).unwrap();
        drop(cx);
        assert!(matches!(vm.run_jobs(), Err(Halt::Unsupported("await"))));
    });
}

/// A job may ask for the jobs to be run: the outer run goes on with them, in their order.
#[test]
fn jobs_do_not_run_inside_a_job() {
    on_script_thread(|| {
        let vm = realm(1);
        {
            let cx = vm.scope();
            let drain = cx.function("drain", 0, |cx, _| cx.vm().run_jobs().map(|()| cx.undefined())).unwrap();
            cx.define(cx.at(intrinsic::GLOBAL), cx.key("drain").unwrap(), drain, Attrs::HIDDEN).unwrap();
        }
        run(&vm, "Promise.resolve(1).then(() => { Promise.resolve(3).then(print); drain(); print(1); }); Promise.resolve(2).then(print);").unwrap();
        vm.run_jobs().unwrap();
        assert_eq!(vm.output(), ["1", "2", "3"]);
    });
}

/// A job that waits cannot be put in the queue again: a debug build refuses it, wherever in the queue it is.
#[test]
#[cfg(debug_assertions)]
fn a_job_waits_only_once() {
    for (queued, again) in
        [(&[0][..], &[0][..]), (&[0, 1], &[0]), (&[0, 1], &[1]), (&[0, 1, 2], &[1]), (&[0, 1], &[2, 0])]
    {
        let twice = move |refused: bool| {
            sg_engine::spawn_script_thread("jobs", move || {
                let vm = realm(0);
                let cx = vm.scope();
                let jobs = [(); 4].map(|()| cx.object_with(cx.null(), sg_vm::Class::Ordinary, 5).unwrap());
                queued.iter().for_each(|&i| cx.enqueue(jobs[i], jobs[i]));
                if refused {
                    again.windows(2).for_each(|two| cx.set_slot(jobs[two[0]], 0, jobs[two[1]]));
                    cx.enqueue(jobs[again[0]], jobs[again[again.len() - 1]]);
                } else {
                    cx.enqueue(jobs[3], jobs[3]);
                }
            })
            .expect("thread")
            .join()
            .is_err()
        };
        assert_eq!((twice(false), twice(true)), (false, true), "{queued:?} {again:?}");
    }
}
