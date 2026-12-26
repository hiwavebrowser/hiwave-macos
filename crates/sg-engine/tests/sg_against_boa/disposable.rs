//! `SuppressedError` and `DisposableStack`.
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

/// What needs a promise, and the declaration.
const MUST_STOP: &[&str] = &[
    "print(typeof AsyncDisposableStack);",
    "new AsyncDisposableStack();",
    "{ using x = null; } print(1);",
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
fn what_is_not_built_stops() {
    must_stop(MUST_STOP);
}
