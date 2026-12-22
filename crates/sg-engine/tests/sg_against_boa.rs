//! The in-tree engine against the Boa fork: written programs, then generated ones. Every program must run on both.
//! Run by `cargo test -p sg-engine --test sg_against_boa`.
use sg_engine::{BoaEngine, Engine, SgEngine};

fn on_script_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    rustkit_js::spawn_script_thread("sg-against-boa", f).expect("thread").join().expect("engine panicked")
}

/// Every engine's answer must be the fork's, with the heap moving never and at every allocation.
fn same(programs: Vec<String>) {
    let bad = on_script_thread(move || {
        let mut bad = Vec::new();
        for source in programs {
            let want = BoaEngine::new().expect("engine").run(&source).render();
            for stress in [0, 1] {
                let got = SgEngine::with_stress(stress).try_run(&source).map(|o| o.render());
                if got.as_deref() != Ok(&want) {
                    bad.push(format!("--- stress {stress}\n{source}\n--- boa\n{want}--- sg\n{got:?}\n"));
                }
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{} differ; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
}

const PROGRAMS: &[&str] = &[
    // Numbers: int32 edges, zeros, conversions.
    "print(2147483647 + 1, -2147483648 - 1, 65536 * 65536, 0 * -1 === 0, 1 / (0 * -1), 1 / -0, -0 + 0, 1 / (-1 % 1));",
    "print(7 / 2, 6 / 2, -7 % 3, 7 % -3, 5 % 0, 0 / 0, 1 / 0, -1 / 0, 2 ** 10, 2 ** -1, (-2) ** 3, 1 ** Infinity, NaN ** 0);",
    "print(-2147483648 / -1, -2147483648 % -1, -(-2147483648), ~2147483647, 1 << 31, 1 << 32, -1 >>> 0, -1 >>> 31, -9 >> 1);",
    "print(4294967296.5 | 0, 1e20 | 0, -1e20 | 0, NaN | 0, '0x10' | 0, ' 12 ' * 1, '' * 1, '1x' * 1, '0b101' - 0, '.5' - 0, '-' - 0);",
    "print(0.1 + 0.2, 1e21, 1e-7, 123456789012345680000, 1.5e300 * 1e10, 5e-324, 1e-6, 100, 1.7976931348623157e308, -1e-7, 0.000001234);",
    "print(1 + null, 1 + undefined, 1 + true, '1' + 1, 1 + '1', '3' - 1, '3' * '4', +'', +'a', +true, +null, -'5', ~'5', !'', !'0');",
    "print('inf' - 0, 'Infinity' - 0, '-Infinity' - 0, 'nan' - 0, '1_0' - 0, '1e3' - 0, '0x' - 0, '\\u00a07\\ufeff' - 0, '0xffffffffffffffffffff' - 0);",
    // Comparison.
    "print(null == undefined, null == 0, undefined == 0, '1' == 1, true == 1, 'true' == true, NaN == NaN, NaN != NaN, 0 === -0, '' == 0);",
    "print('a' < 'b', 'a' < 'B', '10' < '9', '10' < 9, null < 1, undefined < 1, NaN >= NaN, !(NaN < 1), 'a' >= 'a', 2 > 1, 1.5 <= 1.5, 1 < 1.5);",
    "var n = 0; if (!(NaN < 1)) n += 1; if (!(NaN >= 1)) n += 2; if (NaN != NaN) n += 4; if (!('a' < 'b')) n += 8; while (!(n >= 10)) n++; print(n);",
    "print('\\ud800' < '\\uffff', '\\ud83d\\ude00' < '\\uffff', '\\ud800' === '\\ud800', '\\ud800');",
    // Order of evaluation and register aliasing.
    "function f() { var a = 1; return a + (a = 5) + a; } print(f()); function g() { var a = 1; a += (a = 10, 2); return a; } print(g());",
    "function f(a) { var b = a++ + a++; a = a++; return a + ',' + b; } print(f(1), f('3'), f(undefined));",
    "function f() { var x = 1; x = x && x + 1; var y = 0; y = y || (y = 3, y + 1); var z = null; z = z ?? z === null; return x + ' ' + y + ' ' + z; } print(f());",
    "function f(x) { x = x > 1 ? x - 1 : x + 1; x = `${x}${x = 7}${x}`; return x; } print(f(1), f(9));",
    "function f(a, b) { return (a < b) + (a > b) * 2 + (a == b) * 4; } print(f(1, 2), f(2, 1), f(2, 2), f('2', 2), f(1), f());",
    "function f() { var a = 1, b = 2; a = b + (b = a); b = a = 9; return a * 100 + b; } print(f());",
    "function f(a) { a ||= 5; a &&= a + 1; var b; b ??= a; b ??= 1; return a + ':' + b; } print(f(0), f(2));",
    // Scopes and closures.
    "function counter() { let n = 0; return () => ++n; } var c = counter(), d = counter(); c(); c(); print(c(), d());",
    "let fs = 0; function g(f) { fs = f; } for (let i = 0; i < 3; i++) { if (i == 1) g(() => i * 10); } print(fs());",
    "function f() { var a, b; for (let i = 0; i < 3; i++) { if (i == 0) a = () => i++; else if (i == 2) b = () => i; } return a() + a() * 10 + b() * 100; } print(f());",
    "function f() { let get; for (let i = 0, g = () => i; i < 2; i++) get = g; return get(); } print(f());",
    "function f() { let x = 1; { let x = 2; { let x = 3; print(x); } print(x); } print(x); } f();",
    "function f() { let t = 0; for (let i = 0; i < 3; i++) { let x; if (i == 0) x = 5; t += x === undefined ? 1 : x; } return t; } print(f());",
    "function outer(a) { let b = 2; function mid(c) { let d = 4; return function inner(e) { return a + b + c + d + e + (a = 100); }; } var i = mid(3); return i(5) + ' ' + i(5); } print(outer(1));",
    "function f(x) { { let x = 1; var g = () => x; } return g() + x; } print(f(10));",
    "function f(a) { return () => { a++; return a; }; } var g = f(1); g(); print(g()); print(f('x')());",
    "print(typeof missing, typeof print, typeof null, typeof 'a', typeof 1, typeof undefined, typeof true, typeof (() => 1)); missing;",
    "x = 5; print(x); function f() { y = x + 1; } f(); print(y); var x; print(x);",
    "'use strict'; var a = 1; function f() { a = 2; } f(); print(a); undeclared = 1;",
    "undefined = 1; NaN = 2; print(undefined, NaN); (function () { 'use strict'; Infinity = 1; })();",
    "print(f()); function f() { return 1; } function f() { return 2; } var f; print(typeof f); f = 3; print(f);",
    "var v = 1; { let v = 2; } print(v); function h(v) { var v; return v; } print(h(4)); function k(v) { var v = 5; return v; } print(k(4));",
    // The temporal dead zone and constants.
    "try { print(a); let a = 1; } catch (e) { print('tdz'); } function f() { try { x = 1; } catch (e) { return 'w'; } let x; } print(f());",
    "function f() { let n = 0; for (let i = 0; i < 2; i++) { try { n += q; } catch (e) { n += 10; } let q = 1; n += q; } return n; } print(f());",
    "function f() { const g = () => z; let r; try { r = g(); } catch (e) { r = 'early'; } const z = 3; return r + g(); } print(f());",
    "function f(n) { switch (n) { case 0: let z = 1; return z; case 1: try { return z; } catch (e) { return 'hole'; } case 2: z = 4; return z; } } print(f(0), f(1)); f(2);",
    "function f() { let x = 1; { try { x; } catch (e) { return 'inner'; } let x = 2; } return 'none'; } print(f()); let y = y;",
    "const c = 1; try { c = 2; } catch (e) { print('const'); } print(c); (function () { const k = 0; k++; })();",
    "const c = 1; c += print('rhs runs');",
    "var f = function g(n) { g = 5; return typeof g + (n ? g(n - 1) : ''); }; print(f(2)); var s = function t() { 'use strict'; t = 1; }; s();",
    "var f = function g() { var g = 3; return g; }; print(f()); f = function g(g) { return g; }; print(f(8)); f = function g() { return () => typeof g; }; print(f()());",
    // Parameters.
    "function f(a, b = a + 1, c = () => a + b) { return a + b + c(); } print(f(1), f(1, 5), f(1, undefined), f(1, null));",
    "function f(a = 1) { var b = a; return () => b++ + a; } print(f()(), f(3)());",
    "function f(a, a) { return a; } print(f(1, 2), f(1)); function g(a, b, c) { var d; return a + ' ' + b + ' ' + c + ' ' + d; } print(g(1), g(1, 2, 3, 4, 5));",
    // Control flow.
    "outer: for (var i = 0; i < 4; i++) { for (var j = 0; j < 4; j++) { if (j == 2) continue outer; if (i == 2) break outer; print(i, j); } } print(i, j);",
    "a: { print(1); if (true) break a; print(2); } b: if (true) { break b; } var n = 0; do { n++; if (n == 2) continue; } while (n < 5); print(n);",
    "function f(x) { switch (x) { default: return 'd'; case 1: case 2: x += 10; case 3: return x; case '3': return 's'; case NaN: return 'nan'; } } print(f(1), f(2), f(3), f('3'), f(NaN), f());",
    "function f(n) { var r = ''; switch (n) { case 0: r += 'a'; case 1: r += 'b'; break; default: r += 'c'; case 2: r += 'd'; } return r; } print(f(0), f(1), f(2), f(3));",
    "for (;;) { break; } while (false) print('no'); var k = 3; while (k--) { if (k == 1) continue; print(k); } print(k);",
    "function f(a, b, c) { if (a && b || c) return 1; if (!(a || b) && !c) return 2; if (!a != !b) return 3; return 4; } print(f(1, 1, 0), f(0, 0, 0), f(0, 1, 0), f(1, 0, 1), f(0, 0, 1));",
    "function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); } print(fib(18)); var even = n => n == 0 ? true : odd(n - 1), odd = n => n == 0 ? false : even(n - 1); print(even(101));",
    // Exceptions.
    "function t(x) { throw x; } try { t('a'); } catch (e) { print(e); } try { try { t(1); } catch (e) { t(e + 1); } } catch (e) { print(e); } t(3);",
    "function f() { try { return g(); } catch { return 'caught'; } } function g() { return missing + 1; } print(f()); function h(e) { try { throw 1; } catch (e) { var e = 2; } return e; } print(h('p'));",
    "function f() { for (var i = 0; i < 3; i++) { try { if (i == 1) continue; if (i == 2) break; throw i; } catch (e) { print('c', e); } } return i; } print(f()); try { undefined(); } catch (e) { print('call'); } null();",
    "function f() { let g; try { throw 5; } catch (e) { g = () => e++; } g(); return g(); } print(f()); 1();",
    "function r(n) { return n ? r(n - 1) + 1 : 0; } print(r(500));",
    // `finally`.
    "function f(n) { try { if (n == 0) return 'r'; if (n == 1) throw 't'; print('body'); } catch (e) { if (n == 1) return e + 'c'; } finally { print('fin', n); if (n == 2) return 'over'; } return 'end'; } print(f(0), f(1), f(2), f(3));",
    "function f() { for (var i = 0; i < 4; i++) { try { if (i == 1) continue; if (i == 2) break; print('t', i); } finally { print('f', i); } } return i; } print(f());",
    "function f() { try { try { return print('a') || 1; } finally { print('b'); } } finally { print('c'); } } print(f()); function g() { a: { try { try { break a; } finally { print(1); } } finally { print(2); } print('no'); } return 3; } print(g());",
    "function f() { let x = 1; try { return x; } finally { x = 2; } } print(f()); function g() { for (;;) { try { return 1; } finally { break; } } return 2; } print(g()); function h() { do { try { throw 1; } finally { continue; } } while (false); return 'swallowed'; } print(h());",
    "function f() { try { try { throw 1; } finally { throw 2; } } catch (e) { return e; } } print(f()); try { try { throw 3; } finally { print('f'); } } catch (e) { print(e); } try { missing; } finally { print('last'); }",
    "function f() { try { throw 1; } catch (e) { throw e + 1; } finally { print('f'); } } try { f(); } catch (e) { print(e); }",
    // Strings and templates.
    "var s = ''; for (var i = 0; i < 40; i++) s += i; print(s); print(`a${1}b${`c${2}`}${''}`, `${null} ${undefined} ${-0} ${1e21}`, `x\\ny`);",
    "function f(a) { return a + a; } print(f(1), f(1.5), f('ab'), f(null), f(undefined), f(true)); print((1, 2), void 0, void print('v'));",
    "print('a\\u0000b', '\\u2028', 'é', '\\ud83d\\ude00' + '\\ud800'); var = ;",
    "let a = 1; let a = 2;",
    "",
];

#[test]
fn written_programs_answer_as_the_fork_does() {
    same(PROGRAMS.iter().map(|p| (*p).to_owned()).collect());
}

/// Objects, arrays, properties, `this` and `new`, with no library but `print`: nothing here may depend on a built-in.
const OBJECTS: &[&str] = &[
    // Literals and keys.
    "var o = {a: 1, 'b c': 2, 3: 'three', [1 + 1]: 'two'}; print(o.a, o['b c'], o[3], o['3'], o[2], o.missing, typeof o, typeof o.a);",
    "var o = {}; o.x = 1; o['y'] = 2; o.x += 5; o.y++; ++o.y; o.z ??= 9; o.z ||= 1; o.x &&= o.x + 1; print(o.x, o.y, o.z, o.x--, o.x, --o.x, o.w++, o.w);",
    "var o = {}; o[1] = 'a'; o['1'] += 'b'; o[1.0] += 'c'; o['01'] = 'd'; o[-0] = 'z'; o[1e21] = 'big'; o[0.5] = 'half'; \
     print(o[1], o['01'], o[0], o['0'], o['1e+21'], o['0.5'], o[true], o[null] = 'n', o['null'], o[undefined], o['-0'], o[4294967295] = 1, o['4294967295']);",
    "var k = {toString() { return 'kk'; }}, o = {}; o[k] = 1; o[k] += 1; o[k]++; print(o.kk, k in o, 'kk' in o, delete o[k], o.kk);",
    "var k = 'dyn'; var o = {[k + '1']() { return 1; }, get [k]() { return 2; }, [k + 2]: 3, v: k}; print(o.dyn1(), o.dyn, o.dyn2, o.v);",
    "var o = {a: 1, a: 2, get b() { return 1; }, b: 3, c: 4, get c() { return 5; }}; print(o.a, o.b, o.c); o.c = 9; print(o.c);",
    "var a = 1, b = 'two'; var o = {a, b, c() { return this.a + this.b; }}; print(o.a, o.b, o.c(), typeof o.c, o.c.name, o.c.length, o.c.prototype);",
    "var n = 0; function id(x) { n = n * 10 + x; return 'k' + x; } var o = {[id(1)]: id(2), [id(3)]: id(4)}; print(n, o.k1, o.k3);",
    // Arrays.
    "var a = [1, 2, , 4]; print(a.length, a[0], a[2], a[3], a[4], 2 in a, 3 in a, 'length' in a, '3' in a, 4 in a); a[6] = 7; print(a.length, a[5]); a.length = 2; print(a.length, a[3], a[1]);",
    "var a = []; for (var i = 0; i < 100; i++) a[a.length] = i * 2; var t = 0; for (var i = 0; i < a.length; i++) t += a[i]; print(t, a.length, a[99], a['99'], a[1.5], a[-1], a['099']);",
    "var m = [[1, 2], [3, 4]]; m[1][0] += 10; m[0][m[0].length] = m[1]; print(m[1][0], m[0].length, m.length, m[0][2][1], m[0][2] === m[1], typeof m);",
    "var a = [1, 2, 3]; a.length = 0; print(a.length, a[0]); a[2] = 1; print(a.length, 0 in a, a[0]); a['5'] = 2; print(a.length); a.x = 9; print(a.length, a.x); a.length = '2'; print(a.length, a[2]);",
    "var a = [1]; try { a.length = -1; } catch (e) { print(e.name); } try { a.length = 1.5; } catch (e) { print(e.name); } a.length = {valueOf() { return 3; }}; print(a.length, a[0]); a.length = 4294967296;",
    "var b = []; b[4294967294] = 1; b[4294967295] = 2; print(b.length, b[4294967295], b[4294967294], b[0]); b.length = 1; print(b.length, b[4294967294], b[4294967295]);",
    "var a = [, 1, , 2]; print(a.length, 0 in a, 1 in a, a[0]); a[10] = 3; print(a.length, 5 in a, 10 in a); a.length = 100000; print(a.length, a[99999], a[10]); a[1] = 9; a[0] = 8; print(a[0], a[1], delete a[0], a[0], a.length);",
    "var a = [1, 2, 3]; print(delete a[1], a.length, a[1], 1 in a, delete a.length, a.length, delete a[7], delete a.nope); a[1] = 5; print(a[1], a.length);",
    "function fill(n) { var a = []; for (var i = 0; i < n; i++) a[i] = [i, [i + 1]]; return a; } var a = fill(300), t = 0; for (var i = 0; i < a.length; i++) t += a[i][0] + a[i][1][0]; print(t);",
    // Strings and other primitives as objects.
    "var s = 'h\\u00e9llo'; print(s.length, s[0], s[1], s[5], s['2'], 'abc'['length'], ''.length, typeof s[0], s[-1], s['01'], 0 in [s], ('a' + 'b').length);",
    "print((5).x, true.y, (1.5)['z'], 'a'.b, (0)[0]); var n = 5; n.x = 1; print(n.x); var s = 'abc'; s.length = 9; s[0] = 'z'; s.w = 1; print(s, s.length, s.w);",
    "(function () { 'use strict'; try { 'abc'.x = 1; } catch (e) { print(e.name); } try { 'abc'.length = 1; } catch (e) { print(e.name); } try { 'abc'[0] = 'z'; } catch (e) { print(e.name); } \
     try { (5).x = 1; } catch (e) { print(e.name); } try { delete 'abc'[0]; } catch (e) { print(e.name); } try { delete 'abc'.length; } catch (e) { print(e.name); } print(delete 'abc'[5], delete (5).x); })();",
    "print(delete 'abc'[0], delete 'abc'.length, delete 'abc'.x, delete 'abc'[3]);",
    // `this`.
    "function f() { return this; } var o = {f: f, g() { return this === o; }, h: () => this === globalThis}; print(f() === globalThis, o.f() === o, o.g(), o.h(), (o.f)() === o, (0, o.f)() === globalThis, o['f']() === o);",
    "'use strict'; function f() { return this; } var o = {f}; print(f(), o.f() === o, (0, o.f)()); function g() { return typeof this; } print(g(), g.length, f.name, this === globalThis);",
    "function P() { this.gx = 1; } P(); print(gx, globalThis.gx); function S() { 'use strict'; return this; } print(S(), typeof new S());",
    "function T() { this.v = 7; this.get = () => this.v; this.inner = function () { return () => this; }; } var t = new T(); var g = t.get; print(g(), t.inner()() === t, (0, t.inner)()() === globalThis);",
    "var o = {v: 1, m() { return [() => () => this.v][0]()(); }, n() { var f = () => { var g = () => this; return g(); }; return f() === this; }}; print(o.m(), o.n());",
    "var f = () => this; var o = {f, g() { return f(); }}; print(o.f() === globalThis, o.g() === globalThis, this === globalThis, typeof this);",
    // `new`, prototypes and `instanceof`.
    "function P(x, y) { this.x = x; this.y = y; } P.prototype.sum = function () { return this.x + this.y; }; var p = new P(1, 2); \
     print(p.sum(), p instanceof P, p.constructor === P, P.prototype.constructor === P, typeof P.prototype, 'sum' in p, p.x, new P(3).y, new P().sum());",
    "function A() { this.a = 1; return {b: 2}; } function B() { this.a = 1; return 5; } function C() { return null; } function D() { return A; } var a = new A, b = new B(); \
     print(a.a, a.b, b.a, a instanceof A, b instanceof B, typeof new C(), new D() === A, new new D()().b);",
    "function A() {} A.prototype.v = 1; function B() {} B.prototype = new A(); B.prototype.w = 2; var b = new B; print(b.v, b.w, b instanceof A, b instanceof B, 'v' in b); \
     b.v = 10; print(b.v, A.prototype.v, new B().v); delete b.v; print(b.v, b.constructor === A);",
    "function F() {} var a = new F(); F.prototype = {z: 1}; var b = new F(); print(a instanceof F, b instanceof F, a.z, b.z, b.constructor === F); F.prototype = 5; var c = new F(); print(c.z, typeof c); \
     try { c instanceof F; } catch (e) { print(e.name); } print(1 instanceof F, null instanceof F);",
    "var base = {hi() { return 'hi ' + this.n; }, n: 'base'}; var o = {__proto__: base, n: 'o'}; var z = {__proto__: null}; var w = {__proto__: 5, '__proto__': base, ['__proto__']: 1}; \
     print(o.hi(), base.hi(), 'hi' in o, 'hi' in z, z.hi, w.n, typeof w.hi);",
    "var m = {f() {}}; try { new m.f(); } catch (e) { print(e.name); } try { new (() => 1)(); } catch (e) { print(e.name); } try { new 5; } catch (e) { print(e.name); } \
     try { new (void 0)(print('arg')); } catch (e) { print(e.name); } var g = {get x() { return 1; }}; try { new g.x(); } catch (e) { print(e.name); }",
    "function f(a, b) {} var g = (x) => x, h = function named() {}, anon = function () {}; print(f.length, f.name, g.length, g.name, h.name, anon.name, typeof f.prototype, g.prototype, f.prototype.constructor === f); \
     f.custom = 1; print(f.custom, 'custom' in f, delete f.custom, f.custom); f.name = 'x'; f.length = 9; print(f.name, f.length, delete f.name, f.name === '', delete f.prototype, 'prototype' in f);",
    "function f() {} f.prototype.a = 1; var saved = f.prototype; f.prototype = saved; (function () { 'use strict'; try { f.name = 'q'; } catch (e) { print(e.name); } })(); print(new f().a, typeof f, typeof new f, f instanceof f);",
    // Accessors.
    "var log = ''; var o = {_v: 1, get v() { log += 'g'; return this._v; }, set v(x) { log += 's'; this._v = x * 2; }}; o.v = 5; o.v += 1; o.v++; print(o.v, o._v, log); \
     var c = {__proto__: o}; c.v = 1; print(c._v, o._v, c.v, log);",
    "var o = {get x() { return 1; }}; o.x = 2; print(o.x); (function () { 'use strict'; try { o.x = 3; } catch (e) { print(e.name); } })(); var s = {set y(v) { this.got = v; }}; print(s.y, s.y = 4, s.got, 'y' in s);",
    "var p = {get g() { return this.tag; }, set g(v) { this.seen = v; }, tag: 'p'}; var o = {__proto__: p, tag: 'o'}; o.g = 1; print(o.g, p.g, o.seen, p.seen, 'g' in o, delete o.g, o.g);",
    "var o = {get a() { return 1; }, set a(v) {}}; print(delete o.a, o.a, 'a' in o); var q = {set b(v) {}, get b() { return 'both'; }}; print(q.b);",
    // Conversion through `valueOf` and `toString`.
    "var n = {valueOf() { return 42; }}, s = {toString() { return 'str'; }}, b = {valueOf() { return {}; }, toString() { return 7; }}; \
     print(n + 1, n * 2, s + 1, `${s}`, n < 50, s == 'str', n == 42, b + 1, -n, n > s, s + n, [n][0] - 2, n == n, n === n, s != 'str', +b, s);",
    "var bad = {valueOf() { return {}; }, toString() { return {}; }}; try { bad + 1; } catch (e) { print(e.name); } try { `${bad}`; } catch (e) { print(e.name); } print(1, bad, 2); try { bad < 1; } catch (e) { print(e.name); } bad == 1;",
    "var log = ''; function v(name, x) { return {valueOf() { log += name; return x; }}; } print(v('a', 1) + v('b', 2), v('c', 1) < v('d', 2), v('e', 2) > v('f', 1), v('g', 1) * v('h', 2), v('i', 3) == 3, 3 == v('j', 3), v('k', 'x') + 'y', log);",
    "var o = {valueOf: 5, toString() { return 'ts'; }}; print(o + 1, o * 1 !== o * 1); var t = {toString: null, valueOf() { return 'vo'; }}; print(`${t}`, t + ''); var u = {valueOf() { return 1; }, toString() { return '2'; }}; print(u + 1, `${u}`, u + '', u in {1: 0}, u in {2: 0});",
    // Order of evaluation and aliasing.
    "var log = []; function k(v) { log[log.length] = v; return v; } var o = {}; o[k('a')] = k('b'); o[k('c')] += k('d'); print(log.length, log[0], log[1], log[2], log[3], o.a, o.c);",
    "function f() { var o = {v: 1}, p = o; o.v = (o = {v: 5}, 9); return p.v + ',' + o.v; } print(f()); \
     function g() { var k = 'a', o = {a: 1, b: 2}; return o[k] + o[k = 'b'] + (o[k] = (k = 'a', 7)) + o.a + o.b; } print(g());",
    "function h() { var o = {f() { return this.n; }, n: 1}; return o.f((o = {n: 2}, 0)) + ',' + o.n; } print(h()); function i() { var o = {x: 1}; return o.x + (o = {x: 5}).x + o.x; } print(i());",
    "function f() { var o = {x: 1}, k = 'x'; o[k] += (k = 'y', 10); o[k] = (o = {y: 3}, 4); return o.x + ',' + o.y + ',' + k; } print(f()); function g(o) { o = o.next; o = o.next.v; return o; } print(g({next: {next: {v: 6}}}));",
    "function f(a) { var x = a.x++ + a.x++; a.x = a.x++; return x + ',' + a.x; } print(f({x: 1}), f({x: '3'}), f({}), f([]));",
    "var u; try { u[print('key')]; } catch (e) { print(e.name); } try { u[print('k2')] = print('v'); } catch (e) { print(e.name); } try { u.x = print('v2'); } catch (e) { print(e.name); } \
     try { u[{toString() { print('never'); }}] += 1; } catch (e) { print(e.name); } try { null[{toString() { print('never'); }}]; } catch (e) { print(e.name); }",
    // Errors.
    "try { null.x; } catch (e) { print(e.name, typeof e.message, typeof e); } try { undefined.x = 1; } catch (e) { print(e.name); } try { var u; u(); } catch (e) { print(e.name); } try { ({}).f(); } catch (e) { print(e.name); } \
     try { 1 in 2; } catch (e) { print(e.name); } try { ({}) instanceof 5; } catch (e) { print(e.name); } try { ({}) instanceof ({}); } catch (e) { print(e.name); } try { 'x' in 'xyz'; } catch (e) { print(e.name); } null[print('key')];",
    "try { nope; } catch (e) { print(e.name, 'name' in e, 'message' in e, e.name = 'Renamed', e.name); throw e; }",
    "var o = {get x() { throw {name: 'Mine', m: 1}; }}; try { o.x; } catch (e) { print(e.m); } var p = {valueOf() { throw 'v'; }}; try { p + 1; } catch (e) { print(e); } try { p < 1; } catch (e) { print(e); } \
     function deep(n) { return n ? {valueOf() { return deep(n - 1) + 1; }} * 1 : 0; } print(deep(50)); o.x;",
    "throw {name: 5};",
    "throw function name() {};",
    "throw {get name() { throw 1; }};",
    "throw {__proto__: {name: 'Inherited'}};",
    "throw [1, 2];",
    "(function () { 'use strict'; var a = []; delete a.length; })();",
    "(function () { 'use strict'; var o = {get x() { return 1; }}; print(delete o.x, delete o.x); undefined.x; })();",
    // Optional chains.
    "var o = {a: {b: 1, f() { return this.b; }}, z: null}; print(o?.a?.b, o.z?.b, o.q?.b.c.d, o.a.f?.(), o.a.g?.(), o.z?.[print('no')], o?.['a'].b, (o.z)?.b, o.a?.f(), o.a?.['f']()); o.a.b.c.d;",
    "var u, n = null, f = () => 'called'; print(u?.x, u?.[0], u?.(), n?.x.y.z(), f?.(), f?.().length, (u?.x).y);",
    "var c = 0, o = {get a() { c++; return {v: c}; }}; print(o?.a.v, o.a?.v, c, o.none?.[c++], c, o.a?.v?.x?.y, c);",
    // The global object.
    "var g1 = 1; print(globalThis.g1, 'g1' in globalThis, globalThis.globalThis === globalThis, this === globalThis); globalThis.g2 = 2; print(g2, typeof g3); g3 = 3; \
     print(globalThis.g3, delete globalThis.g3, typeof g3, delete globalThis.g1, typeof g1); function gf() {} print(typeof globalThis.gf, delete globalThis.gf, typeof gf);",
    "globalThis.undefined = 5; globalThis.NaN = 1; print(undefined, NaN, delete globalThis.NaN, delete globalThis.undefined, delete globalThis.Infinity, 'undefined' in globalThis, globalThis.Infinity);",
    "var x = 1; globalThis.x = 2; print(x); x = 3; print(globalThis.x, this.x, globalThis['x']); delete globalThis.x; try { x; } catch (e) { print(e.name); } globalThis.x = 4; print(x); x++; print(this.x);",
    "(function () { 'use strict'; globalThis.sx = 1; sx = 2; print(globalThis.sx); delete globalThis.sx; try { sx = 3; } catch (e) { print(e.name); } print(typeof sx, 'sx' in globalThis); })();",
    "print(typeof print, 'print' in globalThis, globalThis.print === print); var keep = print; print = 5; keep(print, typeof globalThis.print); delete globalThis.print; keep(typeof print);",
    // Work that moves the heap under live objects.
    "function node(v, next) { return {v, next}; } var list = null; for (var i = 0; i < 1500; i++) list = node(i, list); var sum = 0, n = 0; for (var p = list; p; p = p.next) { sum += p.v; n++; } print(sum, n);",
    "function Vec(x, y) { this.x = x; this.y = y; } Vec.prototype.add = function (o) { return new Vec(this.x + o.x, this.y + o.y); }; Vec.prototype.dot = function (o) { return this.x * o.x + this.y * o.y; }; \
     var v = new Vec(0, 0), one = new Vec(1, 2); for (var i = 0; i < 500; i++) v = v.add(one); print(v.x, v.y, v.dot(one), v instanceof Vec);",
    "function tree(d) { return d ? {l: tree(d - 1), r: tree(d - 1), d} : null; } function count(t) { return t ? 1 + count(t.l) + count(t.r) : 0; } var t = tree(8); print(count(t), t.l.r.d, t.l.l.l.l.l.l.l.l);",
    "var o = {}; for (var i = 0; i < 200; i++) o['k' + i] = 'v' + i; var s = ''; for (var i = 0; i < 200; i += 37) s += o['k' + i]; for (var i = 0; i < 200; i += 2) delete o['k' + i]; print(s, 'k0' in o, 'k1' in o, o.k199, o.k198);",
    "var words = []; for (var i = 0; i < 300; i++) words[i] = {w: 'w' + i % 7, n: i}; var counts = {}; for (var i = 0; i < words.length; i++) { var w = words[i].w; counts[w] = (counts[w] || 0) + 1; } print(counts.w0, counts.w6, counts.w7);",
];

#[test]
fn objects_answer_as_the_fork_does() {
    same(OBJECTS.iter().map(|p| (*p).to_owned()).collect());
}

/// The fork is wrong here (it throws a `ReferenceError`), so V8's answer is the pin: a body `var` named as a parameter
/// is a new binding that starts with the parameter's value when there are default expressions.
#[test]
fn a_var_named_as_a_parameter_beside_a_default_answers_as_v8_does() {
    let got = on_script_thread(|| {
        let source = "function f(a = 1) { var a; var g = () => a; a = 5; return g(); } print(f(), f(3)); \
            function h(a, g = () => a) { var a = 9; return g() + ',' + a; } print(h(2));";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("5 5\n2,9\n# ok\n"));
}

/// The fork ends the whole run here without an exception the program can see, so this is not compared with it:
/// recursion through native code (a getter, `valueOf`) is a `RangeError` like any other recursion.
#[test]
fn recursion_through_native_code_is_a_range_error_the_program_can_catch() {
    let got = on_script_thread(|| {
        let source = "var o = {get x() { return this.x; }}; try { o.x; } catch (e) { print(e.name); } \
            var v = {valueOf() { return v + 1; }}; try { v * 1; } catch (e) { print(e.name); } print('after');";
        [0, 1].map(|stress| SgEngine::with_stress(stress).try_run(source).map(|o| o.render()))
    });
    for got in got {
        assert_eq!(got.as_deref(), Ok("RangeError\nRangeError\nafter\n# ok\n"));
    }
}

#[test]
fn many_locals_spill_and_long_branches_are_compiled_apart() {
    let many: String = (0..400).map(|i| format!("var v{i} = {i}; ")).collect();
    let sum: String = (0..400).map(|i| format!("t += v{i}; v{i}++; ")).collect();
    let spill = format!("function f() {{ {many} var t = 0; {sum} {sum} return t + v399; }} print(f(), f());");
    let long: String = (0..12_000).map(|i| format!("x = x + {i} | 0; ")).collect();
    let far = format!("function f(x, n) {{ for (var i = 0; i < n; i++) {{ if (x < 0) {{ {long} }} else x = -x; }} return x; }} print(f(5, 3));");
    let captured: String = (0..300).map(|i| format!("let c{i} = () => c{} + 1; ", (i + 1) % 300)).collect();
    let slots = format!("function f() {{ {captured} return typeof c299; }} print(f());");
    same(vec![spill, far, slots]);
}

/// Generates programs that end: loops are bounded and functions call only earlier ones.
struct Gen {
    state: u64,
    names: Vec<String>,
    functions: usize,
    next: usize,
    /// Inside a loop or function, where a string must not be able to double each time.
    numeric: bool,
}

impl Gen {
    fn below(&mut self, n: usize) -> usize {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state >> 11) as usize % n
    }

    fn pick(&mut self, list: &[&str]) -> String {
        list[self.below(list.len())].to_owned()
    }

    fn name(&mut self) -> String {
        let i = self.below(self.names.len());
        self.names[i].clone()
    }

    fn expr(&mut self, depth: usize) -> String {
        if depth == 0 || self.below(5) == 0 {
            return match self.below(3) {
                0 => self.pick(&["0", "1", "-1", "2", "7", "2147483647", "-2147483648", "0.5", "-0", "1e10", "NaN", "null", "undefined", "true", "false", "'3'", "'a'", "''", "'0x1f'"]),
                _ => self.name(),
            };
        }
        let d = depth - 1;
        match self.below(12) {
            0..=4 => {
                let op = self.pick(&["+", "+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>", ">>>", "<", "<=", ">", ">=", "==", "!=", "===", "!=="]);
                format!("({} {op} {})", self.expr(d), self.expr(d))
            }
            5 => format!("({} {} {})", self.expr(d), self.pick(&["&&", "||", ","]), self.expr(d)),
            6 => format!("({} ? {} : {})", self.expr(d), self.expr(d), self.expr(d)),
            7 => format!("{}({})", self.pick(&["-", "+", "~", "!", "typeof ", "void "]), self.expr(d)),
            8 => format!("({} = {})", self.name(), self.value(d)),
            9 => {
                let name = self.name();
                self.pick(&["(N++)", "(N--)", "(++N)", "(--N)"]).replace('N', &name)
            }
            10 if self.functions > 0 => format!("f{}({}, {})", self.below(self.functions), self.value(d), self.value(d)),
            _ => format!("`${{{}}}|${{{}}}`", self.expr(d), self.expr(d)),
        }
    }

    /// An expression for storing or passing on.
    fn value(&mut self, depth: usize) -> String {
        let e = self.expr(depth);
        if self.numeric { format!("({e}) {}", self.pick(&["| 0", "* 0.5", "- 1", "% 1000"])) } else { e }
    }

    fn statements(&mut self, depth: usize, in_function: bool) -> String {
        let scope = self.names.len();
        let mut out = String::new();
        for _ in 0..1 + self.below(4) {
            out += &self.statement(depth, in_function);
        }
        self.names.truncate(scope);
        out
    }

    fn declare(&mut self, keyword: &str) -> String {
        let name = format!("v{}", self.next);
        self.next += 1;
        // Now and then the initialiser names the binding itself.
        let early = self.below(20) == 0;
        if early {
            self.names.push(name.clone());
        }
        let text = format!("{keyword} {name} = {};\n", self.value(2));
        if !early {
            self.names.push(name);
        }
        text
    }

    fn statement(&mut self, depth: usize, in_function: bool) -> String {
        if depth == 0 {
            return format!("print({}, {});\n", self.expr(2), self.name());
        }
        let d = depth - 1;
        match self.below(13) {
            0 | 1 => format!("{} {} {};\n", self.name(), self.pick(&["=", "-=", "*=", "|=", "&&=", "??="]), self.value(3)),
            2 => self.declare("let"),
            3 => self.declare("const"),
            4 => format!("if ({}) {{\n{}}} else {{\n{}}}\n", self.expr(3), self.statements(d, in_function), self.statements(d, in_function)),
            5 | 6 => {
                let outer = std::mem::replace(&mut self.numeric, true);
                let (i, n) = (format!("i{}", self.next), 1 + self.below(4));
                self.next += 1;
                let exit = if self.below(3) == 0 { format!("if ({}) {};\n", self.expr(2), self.pick(&["break", "continue"])) } else { String::new() };
                let body = self.statements(d, in_function);
                // The closure sees each turn's own variable.
                let text = format!("let g{i} = () => 0; for (let {i} = 0; {i} < {n}; {i}++) {{ if ({i} == 1) g{i} = () => {i}++;\n{exit}{body}}} print(g{i}(), g{i}());\n");
                self.numeric = outer;
                text
            }
            7 => {
                let catch = format!("catch (e) {{ print('caught', typeof e);\n{}}}", self.statements(d, in_function));
                let finally = format!("finally {{ print('finally');\n{}}}", self.statements(d, in_function));
                let after = match self.below(3) {
                    0 => catch,
                    1 => finally,
                    _ => format!("{catch} {finally}"),
                };
                format!("try {{\n{}}} {after}\n", self.statements(d, in_function))
            }
            8 => format!("if ({}) throw {};\n", self.expr(2), self.expr(1)),
            9 => {
                let cases: String = (0..3).map(|_| format!("case {}: {}{}", self.expr(1), self.statements(d, in_function), self.pick(&["break;\n", ""]))).collect();
                format!("switch ({}) {{ {cases} default: {} }}\n", self.expr(2), self.statements(d, in_function))
            }
            10 if in_function => format!("if ({}) return {};\n", self.expr(2), self.value(2)),
            11 => format!("(() => {{ {} }})();\n", self.statements(d, false)),
            _ => format!("print({}, {});\n", self.expr(3), self.expr(2)),
        }
    }

    fn program(seed: u64) -> String {
        let mut g = Gen { state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1, names: vec!["a".into(), "b".into()], functions: 0, next: 0, numeric: false };
        let mut out = String::from("var a = 1, b = 'x';\n");
        for i in 0..1 + g.below(3) {
            let names = std::mem::replace(&mut g.names, vec!["a".into(), "p".into(), "q".into()]);
            g.numeric = true;
            let default = if g.below(3) == 0 { " = p" } else { "" };
            let body = g.statements(2, true);
            out += &format!("function f{i}(p, q{default}) {{\n{body}return {};\n}}\n", { g.names = vec!["p".into(), "q".into()]; g.value(2) });
            (g.numeric, g.names, g.functions) = (false, names, i + 1);
        }
        out + &g.statements(3, false) + &g.statements(3, false)
    }
}

#[test]
fn generated_programs_answer_as_the_fork_does() {
    let count = std::env::var("SG_GENERATE").ok().and_then(|n| n.parse().ok()).unwrap_or(300);
    let seed = std::env::var("SG_SEED").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    same((seed..seed + count).map(Gen::program).collect());
}
