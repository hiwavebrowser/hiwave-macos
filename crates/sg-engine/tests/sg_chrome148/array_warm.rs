//! Appending, `push` and `pop` on the store's short way, after it has been taken many times and something it leans on
//! then changes: what every array inherits from, or the array itself.
use super::*;

const HELPERS: &str = "function app(a, n) { for (var i = 0; i < n; i++) a[i] = i; return a; } \
function psh(a, n) { for (var i = 0; i < n; i++) a.push(i); return a; } \
function warm() { for (var w = 0; w < 40; w++) { app([], 6); psh([], 6); psh([1], 1).pop(); } } \
function tried(f) { try { return String(f()); } catch (e) { return e.name; } } warm(); ";

const ARRAY_WARM: &[&str] = &[
    // What is inherited stands in the way from now on.
    "Object.defineProperty(Array.prototype, 2, {value: 'ro', writable: false, configurable: true}); var a = app([], 4); print(a.length, a.join(), a.hasOwnProperty(2)); print(tried(function () { return psh([], 4).length; })); delete Array.prototype[2]; print(app([], 4).join(), psh([], 4).join());",
    "Object.defineProperty(Object.prototype, 1, {set: function (v) { print('set', v); }, configurable: true}); print(app([], 3).join()); print(psh([], 3).join()); delete Object.prototype[1]; print(app([], 3).join());",
    // What an array inherits from is changed, not written to.
    "var old = Object.getPrototypeOf(Array.prototype), mid = Object.create(old); Object.defineProperty(mid, 1, {set: function (v) { print('mid', v); }}); Object.setPrototypeOf(Array.prototype, mid); print(app([], 3).join()); print(psh([], 3).join()); Object.setPrototypeOf(Array.prototype, old); print(app([], 3).join());",
    "var old = Object.getPrototypeOf(Array.prototype); Object.setPrototypeOf(Array.prototype, new Proxy(old, {set: function (t, k, v, r) { print('trap', String(k)); return Reflect.set(t, k, v, r); }})); print(app([], 2).join()); print(psh([], 2).join()); Object.setPrototypeOf(Array.prototype, old);",
    // One array with a prototype of its own, between arrays on the short way.
    "var p = []; Object.defineProperty(p, 1, {set: function (v) { print('own', v); }}); var b = []; Object.setPrototypeOf(b, p); app(b, 3); print(b.length, b.hasOwnProperty(1)); print(app([], 3).join()); var c = []; Object.setPrototypeOf(c, p); psh(c, 3); print(c.length, c.hasOwnProperty(1));",
    // An element on a prototype, shown through a hole.
    "Array.prototype.push(7); print(Array.prototype.length, app([], 2).join(), psh([], 2).join()); var h = [1]; h.length = 3; Array.prototype[2] = 'up'; print(h.pop(), h.length, h.pop(), h.length); print(Array.prototype.pop(), Array.prototype.length);",
    // The array itself is closed, sealed, frozen or has a fixed length.
    "print(tried(function () { return Object.preventExtensions([]).push(1); })); var n = Object.preventExtensions([]); n[0] = 1; print(n.length); var m = Object.preventExtensions([1, 2]); print(m.pop(), m.length); m[1] = 5; print(m.length, m.push ? m.join() : '');",
    "print(tried(function () { return Object.seal([1, 2]).pop(); })); print(tried(function () { return Object.freeze([1, 2]).pop(); })); print(tried(function () { return Object.seal([1]).push(2); }));",
    "var f = [1]; Object.defineProperty(f, 'length', {writable: false}); f[1] = 2; print(f.length, tried(function () { return f.push(2); }), tried(function () { return f.pop(); }), f.join());",
    "var e = []; Object.defineProperty(e, 'length', {writable: false}); print(tried(function () { return e.pop(); }), tried(function () { return e.push(1); }));",
];

fn programs() -> Vec<String> {
    ARRAY_WARM.iter().map(|p| format!("{HELPERS}{p}")).collect()
}

#[test]
fn a_warm_short_way_answers_as_chrome_does() {
    against_recorded("ARRAY_WARM", "ARRAY_WARM", programs(), |want, got| want == got);
}
