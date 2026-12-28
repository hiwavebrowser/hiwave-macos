//! `SuppressedError`, `DisposableStack` and `AsyncDisposableStack`.
use super::*;

/// What the programs below print with. `T` is a call's value or its error with the message, `L` an error with everything
/// it hides, `K` an object's own keys, `R` something to dispose of that logs it.
const HELP: &str = r#"var log = [];
function T(f) { var r; try { r = 'ok ' + String(f()); } catch (e) { r = e === null || typeof e !== 'object' ? 'threw ' + String(e) : e.name + ': ' + e.message; } print(r, '|', log.join(' ')); log = []; }
function K(o) { return Reflect.ownKeys(o).map(String).join(); }
function L(e) { return e instanceof SuppressedError ? 'S(' + L(e.error) + ', ' + L(e.suppressed) + ', ' + JSON.stringify(e.message) + ', ' + K(e) + ')' : String(e); }
function R(n, f) { return {n: n, [Symbol.dispose]: function () { log.push(n, this.n === n, arguments.length); if (f) return f(); }}; }
"#;

/// The objects: their names, attributes and prototypes, and what the globals are.
const DISPOSABLE_SHAPE: &[&str] = &[
    r#"function D(o) { Reflect.ownKeys(o).forEach(function (k) { var d = Object.getOwnPropertyDescriptor(o, k); function f(v) { return typeof v === 'function' ? v.name + '/' + v.length + ('prototype' in v ? ' new' : '') : typeof v + ' ' + (typeof v === 'object' ? '' : v); } print(String(k), 'value' in d ? f(d.value) : 'get ' + f(d.get) + ' set ' + f(d.set), d.writable, d.enumerable, d.configurable); }); } D(SuppressedError); D(SuppressedError.prototype); D(DisposableStack); D(DisposableStack.prototype);"#,
    r#"print(Object.getPrototypeOf(SuppressedError) === Error, Object.getPrototypeOf(SuppressedError.prototype) === Error.prototype, Object.getPrototypeOf(DisposableStack) === Function.prototype, Object.getPrototypeOf(DisposableStack.prototype) === Object.prototype); var P = DisposableStack.prototype; print(P.dispose === P[Symbol.dispose], P.dispose === Iterator.prototype[Symbol.dispose], typeof SuppressedError, typeof DisposableStack); ['SuppressedError', 'DisposableStack'].forEach(function (n) { var d = Object.getOwnPropertyDescriptor(globalThis, n); print(d.value === globalThis[n], d.writable, d.enumerable, d.configurable); });"#,
    r#"var s = new DisposableStack(); print(K(s) === '', String(s), Object.isExtensible(s), JSON.stringify(s), s.constructor === DisposableStack, s instanceof DisposableStack); s.x = 1; Object.freeze(s); s.defer(function () { log.push('still'); }); print(s.disposed, K(s)); T(function () { return s.dispose(); }); print(s.disposed); try { (function () { 'use strict'; s.disposed = false; })(); } catch (e) { print(e.name); } try { new s.dispose(); } catch (e) { print(e.name); }"#,
    // How a message names one, whatever has become of its prototype.
    r#"var s = new DisposableStack(); function M(v) { T(function () { return Map.prototype.get.call(v); }); } M(s); M(DisposableStack.prototype); delete DisposableStack.prototype.constructor; M(s); delete DisposableStack.prototype[Symbol.toStringTag]; M(s); Object.setPrototypeOf(s, null); M(s); T(function () { return DisposableStack.prototype.use.call(s, null); }); print(Object.prototype.toString.call(s));"#,
    // Which prototype a new one gets.
    r#"class S extends DisposableStack { constructor() { super(1, 2); this.own = 1; } dispose() { log.push('mine'); return super.dispose(); } } var s = new S(); s.defer(function () { log.push('d'); }); print(s instanceof S, K(s), String(s)); T(function () { return s[Symbol.dispose](); }); s = new S(); s.defer(function () { log.push('d'); }); var m = s.move(); print(m instanceof S, Object.getPrototypeOf(m) === DisposableStack.prototype, K(m)); T(function () { return m.dispose(); }); T(function () { return s.dispose(); });"#,
    r#"[SuppressedError, DisposableStack].forEach(function (C) { [null, 1, {a: 1}, undefined].forEach(function (p) { var N = function () {}.bind(); Object.defineProperty(N, 'prototype', {get: function () { log.push('prototype'); return p; }}); T(function () { var r = Reflect.construct(C, [], N), q = Object.getPrototypeOf(r); return q === C.prototype ? 'own' : q === p; }); }); }); var B = function () {}.bind(); Object.defineProperty(B, 'prototype', {get: function () { throw 'no'; }}); T(function () { return Reflect.construct(DisposableStack, [], B); });"#,
];

/// `SuppressedError(error, suppressed, message)`.
const SUPPRESSED_ERROR: &[&str] = &[
    r#"var e = new SuppressedError(1, 2, 'm'); print(K(e), e.error, e.suppressed, e.message, String(e), Object.prototype.toString.call(e), Error.isError(e), e instanceof SuppressedError, e instanceof Error); ['error', 'suppressed', 'message'].forEach(function (k) { var d = Object.getOwnPropertyDescriptor(e, k); print(k, d.value, d.writable, d.enumerable, d.configurable); }); print(L(new SuppressedError(new SuppressedError(1, 2), new SuppressedError(3, 4, ''), 5)));"#,
    r#"print(L(SuppressedError()), L(SuppressedError(1, 2, 'called')), L(new SuppressedError(1, 2, undefined)), L(new SuppressedError(1, 2, null)), L(new SuppressedError(undefined, null, {toString: function () { return 'text'; }}))); print(K(new SuppressedError(1, 2, 'm', {cause: 3})), 'cause' in new SuppressedError(1, 2, 'm', {cause: 3}));"#,
    // The order: the prototype, then the message's text. The errors are taken as they are.
    r#"var N = function () {}.bind(); Object.defineProperty(N, 'prototype', {get: function () { log.push('prototype'); return null; }}); function O(n) { return {toString: function () { log.push(n); return n; }, valueOf: function () { log.push(n + '.v'); return n; }}; } T(function () { return K(Reflect.construct(SuppressedError, [O('error'), O('suppressed'), O('message'), {get cause() { log.push('cause'); return 1; }}], N)); }); T(function () { return new SuppressedError(1, 2, Symbol('x')); }); T(function () { return new SuppressedError(1, 2, {toString: function () { throw new RangeError('ts'); }}); }); T(function () { return new SuppressedError(1, 2, 7n); });"#,
    r#"class A extends SuppressedError { constructor(a, b) { super(a, b, 'sub'); this.n = 1; } get name() { return 'Mine'; } } var e = new A(5, 6); print(String(e), L(e), e instanceof A, e.n, A.length, Object.getPrototypeOf(A) === SuppressedError);"#,
    r#"Error.stackTraceLimit = 0; print(new SuppressedError(1, 2, 'z').stack); print(new SuppressedError(1, 2).stack); var s = new DisposableStack(); s.defer(function () { throw 1; }); s.defer(function () { throw 2; }); try { s.dispose(); } catch (e) { print(e.stack); } Error.stackTraceLimit = 'x'; print(new SuppressedError(1, 2, 'z').stack); Error.stackTraceLimit = 10; var e = new SuppressedError(1, 2, 'q'); e.stack = 'mine'; print(e.stack, K(e));"#,
    r#"throw new SuppressedError(new Error('a'), new Error('b'), 'not caught');"#,
    r#"var s = new DisposableStack(); s.defer(function () { throw new Error('a'); }); s.defer(function () { throw new Error('b'); }); s.dispose();"#,
];

/// The constructor and the methods on what they do not take.
const DISPOSABLE_REFUSED: &[&str] = &[
    r#"T(function () { return DisposableStack(); }); T(function () { return DisposableStack.call(new DisposableStack()); }); T(function () { return new DisposableStack(1, 2, 3); }); var P = DisposableStack.prototype, g = Object.getOwnPropertyDescriptor(P, 'disposed').get; [undefined, null, 1, 'a', 2n, Symbol('q'), {}, [], P, new Map(), new Error('e'), new DisposableStack()].forEach(function (v) { T(function () { return g.call(v); }); ['dispose', 'use', 'adopt', 'defer', 'move'].forEach(function (k) { T(function () { return P[k].call(v, null, function () {}); }); }); });"#,
    r#"var s = new DisposableStack(); [undefined, null, 1, 'a', '', true, Symbol('q'), 1n, NaN].forEach(function (v) { T(function () { return Object.is(s.use(v), v); }); }); T(function () { return s.use(); }); [{}, [], new Map(), Object('a'), {[Symbol.dispose]: 1}, {[Symbol.dispose]: null}, {[Symbol.dispose]: undefined}, {[Symbol.dispose]: {}}, {[Symbol.dispose]: 'f'}, {[Symbol.asyncDispose]: function () {}}, Object.create(null)].forEach(function (v) { T(function () { return s.use(v) === v; }); }); T(function () { return s.use(function () {}); }); T(function () { return s.dispose(); });"#,
    r#"var s = new DisposableStack(); [undefined, null, 1, -0, 'a', '', false, Symbol('q'), 1n, {}, [], [1, [2]], new Map(), new Error('m'), Object.create(null), s].forEach(function (v) { T(function () { return s.adopt(1, v); }); T(function () { return s.defer(v); }); }); T(function () { return s.adopt(); }); T(function () { return s.defer(); }); T(function () { return s.dispose(); });"#,
    // Once it is disposed of: said before anything is asked of the arguments.
    r#"var s = new DisposableStack(); print(s.disposed); T(function () { return s.dispose(); }); print(s.disposed); T(function () { return s.dispose(); }); var o = {get [Symbol.dispose]() { log.push('asked'); return 1; }}; [null, 1, o].forEach(function (v) { T(function () { return s.use(v); }); T(function () { return s.adopt(v, v); }); T(function () { return s.defer(v); }); }); T(function () { return s.move(); }); T(function () { return s[Symbol.dispose](); }); var m = new DisposableStack(); m.move(); print(m.disposed); T(function () { return m.use(null); }); T(function () { return m.move(); });"#,
];

/// What is kept and in which order it is let go.
const DISPOSABLE_ORDER: &[&str] = &[
    r#"var s = new DisposableStack(), a = R('a'); print(s.use(a) === a, s.adopt('v', function () { 'use strict'; log.push('adopt', this === undefined, arguments.length, arguments[0]); return 1; }), s.defer(function () { 'use strict'; log.push('defer', this === undefined, arguments.length); return 1; }), s.use(null), s.use(undefined)); T(function () { return s.dispose(); }); T(function () { return s.dispose(); });"#,
    // The method is the one found when it was added, looked for once.
    r#"var s = new DisposableStack(), o = {get [Symbol.dispose]() { log.push('get'); return function () { log.push('run', this === o); }; }}; T(function () { s.use(o); s.use(o); }); Object.defineProperty(o, Symbol.dispose, {value: function () { log.push('new'); }}); T(function () { return s.dispose(); }); s = new DisposableStack(); T(function () { return s.use({get [Symbol.dispose]() { throw new RangeError('g'); }}); }); print(s.disposed); T(function () { return s.dispose(); });"#,
    // Finding the method may dispose of the stack or empty it.
    r#"var s = new DisposableStack(), m; s.use(R('a')); T(function () { s.use({get [Symbol.dispose]() { m = s.move(); return function () { log.push('late'); }; }}); }); print(s.disposed, m.disposed); T(function () { return m.dispose(); }); T(function () { return s.dispose(); }); s = new DisposableStack(); s.use(R('b')); T(function () { s.use({get [Symbol.dispose]() { s.dispose(); return function () { log.push('late'); }; }}); }); print(s.disposed); T(function () { return s.dispose(); }); T(function () { return s.move(); }); s = new DisposableStack(); T(function () { s.use({get [Symbol.dispose]() { s.dispose(); return 1; }}); });"#,
    r#"var s = new DisposableStack(); function f() { log.push('f', this === f); } f[Symbol.dispose] = f; print(s.use(f) === f); var P = Object.create(R('p')); s.use(P); s.use(Object.assign([1], {n: 'arr', [Symbol.dispose]: function () { log.push(this.length); }})); var i = [1, 2, 3].values(); i.return = function () { log.push('return'); return {}; }; s.use(i); T(function () { return s.dispose(); });"#,
    r#"var s = new DisposableStack(); s.use(R('a')); s.defer(function () { log.push('b'); }); var m = s.move(); print(m === s, s.disposed, m.disposed); T(function () { return s.dispose(); }); m.use(R('c')); var k = m.move(); T(function () { return m.defer(1); }); T(function () { return k.dispose(); }); T(function () { return k.disposed; });"#,
    // Stacks in stacks, and what a disposer does to its own stack.
    r#"var out = new DisposableStack(), s = new DisposableStack(); s.use(R('in')); out.use(R('first')); out.use(s); out.use(R('last')); T(function () { return out.dispose(); }); print(s.disposed); var t = new DisposableStack(); t.defer(function () { log.push('one'); }); t.defer(function () { log.push(t.disposed, t.dispose()); try { t.defer(function () {}); } catch (e) { log.push(e.name); } try { t.move(); } catch (e) { log.push(e.name); } }); T(function () { return t.dispose(); }); var u = new DisposableStack(); u.use(u); T(function () { return u.dispose(); });"#,
    r#"var s = new DisposableStack(), n = 0, sum = 0; for (var i = 0; i < 3000; i++) { if (i % 3 === 0) s.adopt(i, function (v) { n++; sum = (sum * 31 + v) % 1000003; }); else if (i % 3 === 1) s.use({i: i, [Symbol.dispose]: function () { n++; sum = (sum * 31 + this.i) % 1000003; }}); else s.defer(function () { n++; sum = (sum * 31 + 7) % 1000003; }); } s.dispose(); print(n, sum);"#,
    // Nothing a program puts on the prototypes takes part.
    r#"var out = '', s = new DisposableStack(), P = SuppressedError.prototype; Object.defineProperty(Array.prototype, 0, {get: function () { out += ' BAD get'; }, set: function () { out += ' BAD set'; }, configurable: true}); Array.prototype.push = Array.prototype.pop = function () { out += ' BAD push'; }; Function.prototype.call = Function.prototype.apply = function () { out += ' BAD call'; }; SuppressedError = function () { out += ' BAD error'; }; P.constructor = 1; s.use({[Symbol.dispose]: function () { out += ' a'; }}); s.adopt(1, function (v) { out += ' b' + v; }); s.defer(function () { throw 1; }); s.defer(function () { throw 2; }); try { s.dispose(); } catch (e) { print(e.error, e.suppressed, Object.getPrototypeOf(e) === P, out); }"#,
];

/// Errors on the way: the rest is let go all the same, and each hides the one before it.
const DISPOSABLE_ERRORS: &[&str] = &[
    r#"function X() { var s = new DisposableStack(), a = arguments; for (var i = 0; i < a.length; i++) (function (v) { s.defer(function () { log.push(typeof v); if (typeof v !== 'function') throw v; }); })(a[i]); try { print('no error', s.dispose()); } catch (e) { print(L(e), '|', s.disposed, log.join(' ')); } log = []; } function k() {} X(); X(1); X(1, 2); X(1, 2, 3); X(k, 1, k); X(k, 1, k, 2, k); X(undefined); X(undefined, 1); X(1, undefined); X(undefined, undefined); X(null, 0, ''); X(new Error('a'), new TypeError('b'));"#,
    r#"var s = new DisposableStack(); s.use(R('a', function () { throw 'ea'; })); s.adopt(1, function () { throw 'eb'; }); s.use(R('c')); try { s.dispose(); } catch (e) { print(L(e), log.join(' ')); } try { print(s.dispose()); } catch (e) { print('again'); }"#,
    r#"var inner = new DisposableStack(), out = new DisposableStack(); inner.defer(function () { throw 1; }); inner.defer(function () { throw 2; }); out.defer(function () { throw 3; }); out.use(inner); out.defer(function () { throw 4; }); try { out.dispose(); } catch (e) { print(L(e)); }"#,
    r#"var s = new DisposableStack(), n = 0; for (var i = 0; i < 200; i++) (function (i) { s.defer(function () { throw i; }); })(i); try { s.dispose(); } catch (e) { for (var x = e; x instanceof SuppressedError; x = x.suppressed) { if (x.error !== n) print('wrong', n, x.error); n++; } print(n, x); }"#,
    r#"function deep(n) { return n ? deep(n - 1) : 0; } var s = new DisposableStack(); s.defer(function () { log.push('still'); }); s.defer(function f() { f(); }); try { s.dispose(); } catch (e) { print(e.name, log.join(' ')); }"#,
];

/// For the programs with promises: `ticks` logs the turns, `show` disposes of a stack and prints what happened in which
/// turn, `R` is something to dispose of later.
const LATER: &str = r#"function ticks(n, k) { var p = Promise.resolve(); for (let i = 0; i < n; i++) p = p.then(function () { if (k) log.push(k + i); }); return p; }
function show(n, f) { return function () { var s = new AsyncDisposableStack(); f(s); log = []; ticks(9, 't'); var p = s.disposeAsync(); log.push('|', s.disposed, '|'); p.then(function (v) { log.push('ok ' + v); }, function (e) { log.push('bad ' + L(e)); }); return ticks(16).then(function () { print(n, log.join(' ')); }); }; }
function run(o) { Object.keys(o).reduce(function (p, n) { return p.then(show(n, o[n])); }, Promise.resolve()); }
function F(n, f) { return function () { log.push(n, arguments.length); if (f) return f(); }; }
function fails(e) { return function () { throw e; }; }
"#;

/// `AsyncDisposableStack`: the object and what it refuses.
const ASYNC_SHAPE: &[&str] = &[
    r#"function D(o) { Reflect.ownKeys(o).forEach(function (k) { var d = Object.getOwnPropertyDescriptor(o, k); function f(v) { return typeof v === 'function' ? v.name + '/' + v.length + ('prototype' in v ? ' new' : '') : typeof v + ' ' + (typeof v === 'object' ? '' : v); } print(String(k), 'value' in d ? f(d.value) : 'get ' + f(d.get) + ' set ' + f(d.set), d.writable, d.enumerable, d.configurable); }); } var P = AsyncDisposableStack.prototype; D(AsyncDisposableStack); D(P); print(P.disposeAsync === P[Symbol.asyncDispose], Symbol.dispose in P, Object.getPrototypeOf(P) === Object.prototype, Object.getPrototypeOf(AsyncDisposableStack) === Function.prototype); var d = Object.getOwnPropertyDescriptor(globalThis, 'AsyncDisposableStack'); print(d.writable, d.enumerable, d.configurable); var s = new AsyncDisposableStack(1); print(K(s) === '', String(s), s.disposed);"#,
    r#"var P = AsyncDisposableStack.prototype, Q = DisposableStack.prototype; T(function () { return AsyncDisposableStack(); }); ['use', 'adopt', 'defer', 'move'].forEach(function (m) { [undefined, 1, {}, P, new DisposableStack()].forEach(function (v) { T(function () { return P[m].call(v); }); }); T(function () { return Q[m].call(new AsyncDisposableStack()); }); }); T(function () { return Q.dispose.call(new AsyncDisposableStack()); }); var g = Object.getOwnPropertyDescriptor(P, 'disposed').get; [1, {}, new DisposableStack()].forEach(function (v) { T(function () { return g.call(v); }); });"#,
    r#"function N() { return new AsyncDisposableStack(); } [1, 'a', true, Symbol('s'), 1n, {}, null, undefined].forEach(function (v) { T(function () { return N().use(v); }); T(function () { return N().adopt(1, v); }); T(function () { return N().defer(v); }); }); var ok = function () {}; [[5, ok], [null, ok], [undefined, ok], [undefined, 5], [ok, 5], ['', undefined]].forEach(function (d) { T(function () { var o = {}; Object.defineProperty(o, Symbol.asyncDispose, {get: function () { log.push('later'); return d[0]; }}); Object.defineProperty(o, Symbol.dispose, {get: function () { log.push('now'); return d[1]; }}); return N().use(o) === o; }); }); T(function () { return N().adopt('v', ok); });"#,
    r#"var s = new AsyncDisposableStack(), t = s.move(); print(s.disposed, t.disposed, Object.getPrototypeOf(t) === AsyncDisposableStack.prototype); T(function () { return s.use(null); }); T(function () { return s.adopt(1, 2); }); T(function () { return s.defer(2); }); T(function () { return s.move(); }); class S extends AsyncDisposableStack {} t = new S(); print(t instanceof S, t.move() instanceof S); [null, {a: 1}].forEach(function (p) { var N = function () {}.bind(); Object.defineProperty(N, 'prototype', {value: p}); T(function () { var q = Object.getPrototypeOf(Reflect.construct(AsyncDisposableStack, [], N)); return q === AsyncDisposableStack.prototype ? 'own' : q === p; }); });"#,
    r#"[undefined, 1, {}, AsyncDisposableStack.prototype, new DisposableStack()].forEach(function (v) { var p = AsyncDisposableStack.prototype.disposeAsync.call(v); print(p instanceof Promise); p.then(null, function (e) { print(e.name + ': ' + e.message, e instanceof TypeError); }); }); var s = new AsyncDisposableStack(); print(s.disposeAsync() === s.disposeAsync()); s.disposeAsync().then(function (v) { print(v, arguments.length); });"#,
];

/// Which function is called in which turn, and when the promise is settled.
const ASYNC_ORDER: &[&str] = &[
    r#"run({empty: function (s) {}, nil: function (s) { s.use(null); }, nils: function (s) { s.use(null); s.use(undefined); }, one: function (s) { s.defer(F('d')); }, two: function (s) { s.defer(F('d1')); s.defer(F('d2')); }, three: function (s) { s.adopt(1, F('a')); s.defer(F('b')); s.use({[Symbol.asyncDispose]: F('c')}); }, nilone: function (s) { s.use(null); s.defer(F('d')); }, onenil: function (s) { s.defer(F('d')); s.use(null); }, between: function (s) { s.defer(F('d')); s.use(null); s.use(null); s.defer(F('e')); }, around: function (s) { s.use(null); s.defer(F('d')); s.use(null); }});"#,
    r#"run({now: function (s) { s.use({[Symbol.dispose]: F('n', function () { return ticks(3, 'NO'); })}); }, thenable: function (s) { s.use({[Symbol.dispose]: function () { return {get then() { log.push('NO'); }}; }}); }, both: function (s) { s.use({[Symbol.dispose]: F('n1')}); s.use({[Symbol.dispose]: F('n2')}); }, mixed: function (s) { s.use({[Symbol.dispose]: F('n1')}); s.defer(F('d')); s.use({[Symbol.dispose]: F('n2')}); }});"#,
    r#"run({promise: function (s) { s.defer(F('p', function () { return Promise.resolve(5); })); s.defer(F('q', function () { return ticks(3, 'q'); })); }, thenable: function (s) { s.defer(F('h', function () { return {get then() { log.push('get then'); return function (r) { log.push('then'); r(); }; }}; })); }, constructor: function (s) { s.defer(function () { return Object.defineProperty(Promise.resolve(1), 'constructor', {get: function () { log.push('constructor'); return Promise; }}); }); }, other: function (s) { class Q extends Promise {} s.defer(function () { return Q.resolve(1); }); }, own: function (s) { s.defer(function () { var p = Promise.resolve(1); p.then = function () { log.push('NO'); }; return p; }); }});"#,
    r#"run({calls: function (s) { s.adopt('v', function () { 'use strict'; log.push(String(this), arguments.length, arguments[0]); }); s.defer(function () { 'use strict'; log.push(String(this), arguments.length); }); s.use({n: 'me', [Symbol.asyncDispose]: function () { log.push(this.n, arguments.length); }}); s.use({n: 'now', [Symbol.dispose]: function () { log.push(this.n, arguments.length); }}); }, again: function (s) { s.defer(function () { s.disposeAsync().then(function () { log.push('inner ok'); }); log.push(s.disposed); T(function () { return s.defer(function () {}); }); }); s.defer(F('first')); }, moved: function (s) { s.defer(F('d')); var t = s.move(); t.defer(F('e')); s = t.disposeAsync(); }});"#,
    // A getter that disposes of the stack or moves it.
    r#"var s = new AsyncDisposableStack(), t; T(function () { return s.use({get [Symbol.asyncDispose]() { log.push('get'); s.disposeAsync(); return F('NO'); }}) !== undefined; }); print(s.disposed); s = new AsyncDisposableStack(); T(function () { return s.use({get [Symbol.dispose]() { log.push('get'); t = s.move(); return F('NO'); }}) !== undefined; }); print(s.disposed, t.disposed); t.disposeAsync().then(function () { print('end', log.join()); });"#,
    r#"var s = new AsyncDisposableStack(), n = 0; for (var i = 0; i < 3000; i++) s.defer(function () { n++; }); s.disposeAsync().then(function () { print(n); });"#,
];

/// Errors: which are kept, and which hide which.
const ASYNC_ERRORS: &[&str] = &[
    r#"run({one: function (s) { s.defer(fails(1)); }, now: function (s) { s.use({[Symbol.dispose]: fails(1)}); }, later: function (s) { s.defer(function () { return Promise.reject(1); }); }, nil: function (s) { s.defer(fails(undefined)); }, nils: function (s) { s.defer(fails(undefined)); s.defer(fails(null)); }, many: function (s) { s.defer(fails(1)); s.defer(F('y', function () { return Promise.reject(2); })); s.defer(F('z')); s.defer(fails(3)); }, nowfirst: function (s) { s.use({[Symbol.dispose]: F('later')}); s.use({[Symbol.dispose]: fails(1)}); }, laterthen: function (s) { s.defer(function () { return Promise.reject(2); }); s.defer(fails(1)); }});"#,
    r#"run({nilafter: function (s) { s.defer(fails(1)); s.use(null); }, nilbefore: function (s) { s.use(null); s.defer(fails(1)); }, nilaround: function (s) { s.use(null); s.defer(fails(1)); s.use(undefined); }, three: function (s) { s.defer(F('d')); s.use(null); s.defer(fails(1)); }, constructor: function (s) { s.defer(F('d')); s.defer(function () { return Object.defineProperty(Promise.resolve(1), 'constructor', {get: function () { throw 7; }}); }); }, then: function (s) { s.defer(F('d')); s.defer(function () { return {get then() { throw 8; }}; }); }, thenable: function (s) { s.defer(F('d')); s.defer(function () { return {then: function () { throw 9; }}; }); }});"#,
];

/// Null bindings exercise both declaration forms without a disposer.
const NULL_BINDINGS: &[&str] = &[
    "async function f() { await using x = null; return x; } f().then(x => print(x)); print(1);",
    "{ using x = null; print(x); } print(1);",
];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{HELP}{p}")).collect());
}

#[test]
fn the_objects_are_chromes() {
    check("DISPOSABLE_SHAPE", DISPOSABLE_SHAPE);
}

#[test]
fn suppressed_errors_are_made_as_in_chrome() {
    check("SUPPRESSED_ERROR", SUPPRESSED_ERROR);
}

#[test]
fn a_stack_refuses_what_chromes_does() {
    check("DISPOSABLE_REFUSED", DISPOSABLE_REFUSED);
}

#[test]
fn a_stack_lets_go_in_chromes_order() {
    check("DISPOSABLE_ORDER", DISPOSABLE_ORDER);
}

#[test]
fn errors_while_letting_go_are_chromes() {
    check("DISPOSABLE_ERRORS", DISPOSABLE_ERRORS);
}

#[test]
fn null_bindings_complete_in_both_declaration_forms() {
    same(NULL_BINDINGS.iter().map(|source| (*source).to_owned()).collect());
}

fn check_later(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{HELP}{LATER}{p}")).collect());
}

#[test]
fn the_asynchronous_stack_is_chromes() {
    check("ASYNC_SHAPE", ASYNC_SHAPE);
}

#[test]
fn each_turn_is_chromes() {
    check_later("ASYNC_ORDER", ASYNC_ORDER);
}

#[test]
fn errors_of_later_turns_are_chromes() {
    check_later("ASYNC_ERRORS", ASYNC_ERRORS);
}

#[test]
fn for_await_of_supports_using_and_super_targets() {
    let cases = [
        (
            "var log = []; async function* gen() { yield { name: 'a', [Symbol.dispose]() { log.push('sync-a'); } }; yield { name: 'b', [Symbol.dispose]() { log.push('sync-b'); } }; } (async () => { for await (using r of gen()) { log.push('body-' + r.name); } print(log.join()); })();",
            "body-a,sync-a,body-b,sync-b\n# ok\n",
        ),
        (
            "var log = []; async function* gen() { yield { name: 'a', async [Symbol.asyncDispose]() { await Promise.resolve(); log.push('async-a'); } }; yield { name: 'b', async [Symbol.asyncDispose]() { await Promise.resolve(); log.push('async-b'); } }; } (async () => { for await (await using r of gen()) { log.push('body-' + r.name); if (r.name === 'a') break; } print(log.join()); })();",
            "body-a,async-a\n# ok\n",
        ),
        (
            "var log = []; class B {} class D extends B { async run() { async function* g() { yield 1; yield 2; } for await (super.cur of g()) { log.push(this.cur); } } } (async () => { await new D().run(); print(log.join()); })();",
            "1,2\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run(source).map(|o| o.render()).as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}
