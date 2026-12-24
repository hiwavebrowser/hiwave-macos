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
    "var a = {b: function() { return this === a; }}; print((a.b)(), (a?.b)(), a.b?.(), (a.b)?.(), a?.b?.(), (a?.b)?.(), ((a.b))(), ((a?.b))?.()); \
     var n = null; print((n?.b)?.(), n?.b(), n?.b?.()); var k = 'b'; print((a[k])(), (a?.[k])(), (a?.[k])?.());",
];

#[test]
fn objects_answer_as_the_fork_does() {
    same(OBJECTS.iter().map(|p| (*p).to_owned()).collect());
}

const BUILTINS: &[&str] = &[
    // Object: the constructor and what hangs off it.
    "print(typeof Object, Object.name, Object.length, typeof Object.prototype, Object.prototype.constructor === Object, Object.getPrototypeOf(Object.prototype), \
     Object.getPrototypeOf({}) === Object.prototype, Object.getPrototypeOf(Object) === Function.prototype);",
    "var o = new Object(); o.a = 1; var p = Object(o); print(p === o, typeof Object(1), typeof Object('s'), typeof Object(null), typeof Object(undefined), Object.keys(Object(null)).length, typeof new Object(true));",
    "var o = {b: 1, a: 2, 1: 'x', 0: 'y'}; print(Object.keys(o), Object.values(o), Object.entries(o).length, Object.entries(o)[2][0], Object.entries(o)[2][1], Object.keys(1).length);",
    "print(Object.keys('ab'), Object.keys([5, , 7]), Object.getOwnPropertyNames([5, 6]), Object.getOwnPropertyNames('ab'), Object.values('hi'), Object.entries('z')[0]);",
    "var o = {}; o.b = 1; o[2] = 1; o.a = 1; o[1] = 1; Object.defineProperty(o, 'h', {value: 1}); o['-1'] = 1; o['01'] = 1; print(Object.keys(o), Object.getOwnPropertyNames(o));",
    "try { Object.keys(null); } catch (e) { print(e.name); } try { Object.values(undefined); } catch (e) { print(e.name); } try { Object.getOwnPropertyNames(null); } catch (e) { print(e.name); }",
    // Descriptors.
    "var o = {}; Object.defineProperty(o, 'x', {value: 1}); o.x = 2; var d = Object.getOwnPropertyDescriptor(o, 'x'); \
     print(o.x, Object.keys(o).length, d.value, d.writable, d.enumerable, d.configurable, Object.keys(d), delete o.x, o.x);",
    "var o = {}; Object.defineProperty(o, 'x', {value: 1}); try { Object.defineProperty(o, 'x', {value: 2}); } catch (e) { print(e.name, e instanceof TypeError); } \
     Object.defineProperty(o, 'x', {value: 1}); print(o.x); try { Object.defineProperty(o, 'y', {get() {}, value: 1}); } catch (e) { print(e.name); } \
     try { Object.defineProperty(1, 'y', {}); } catch (e) { print(e.name); } try { Object.defineProperty(o, 'z', 1); } catch (e) { print(e.name); } \
     try { Object.defineProperty(o, 'w', {get: 1}); } catch (e) { print(e.name); } try { Object.defineProperty(o, 'w', {set: {}}); } catch (e) { print(e.name); } print('w' in o, 'y' in o);",
    "var o = {}, n = 0; Object.defineProperty(o, 'v', {get() { return n * 2; }, set(x) { n = x; }, enumerable: true, configurable: true}); o.v = 21; \
     var d = Object.getOwnPropertyDescriptor(o, 'v'); print(o.v, typeof d.get, typeof d.set, d.enumerable, d.configurable, 'value' in d, 'writable' in d, d.get.name, d.set.name, Object.keys(d));",
    "var log = ''; var desc = {get enumerable() { log += 'e'; return 1; }, get configurable() { log += 'c'; return 0; }, get value() { log += 'v'; return 7; }, get writable() { log += 'w'; return ''; }}; \
     var o = Object.defineProperty({}, 'p', desc); var d = Object.getOwnPropertyDescriptor(o, 'p'); print(log, d.value, d.writable, d.enumerable, d.configurable);",
    "var o = {a: 1}; Object.defineProperty(o, 'a', {get() { return 'got'; }}); var d = Object.getOwnPropertyDescriptor(o, 'a'); print(o.a, d.set, d.enumerable, d.configurable); \
     Object.defineProperty(o, 'a', {value: 5}); d = Object.getOwnPropertyDescriptor(o, 'a'); print(o.a, d.writable, d.enumerable, d.configurable, 'get' in d);",
    "var o = Object.defineProperties({}, {a: {value: 1, enumerable: true}, b: {get() { return this.a + 1; }}}); print(o.a, o.b, Object.keys(o), Object.getOwnPropertyNames(o)); \
     var t = {}; try { Object.defineProperties(t, {a: {value: 1}, b: 5}); } catch (e) { print(e.name, 'a' in t); }",
    "var o = {a: 1, get b() { return 2; }}; var d = Object.getOwnPropertyDescriptors(o); print(Object.keys(d), d.a.value, typeof d.b.get, d.b.set, d.a.writable, Object.getOwnPropertyDescriptor(o, 'zz'), \
     Object.getOwnPropertyDescriptor('abc', 1).value, Object.getOwnPropertyDescriptor('abc', 1).writable, Object.getOwnPropertyDescriptor([1, 2], 'length').writable, Object.getOwnPropertyDescriptor('abc', 'length').value);",
    "var k = {toString() { return 'p'; }}; var o = {p: 1}; print(Object.hasOwn(o, k), o.hasOwnProperty(k), Object.getOwnPropertyDescriptor(o, k).value, o.propertyIsEnumerable(k)); \
     try { Object.prototype.hasOwnProperty.call(null, {toString() { print('key first'); return 'a'; }}); } catch (e) { print(e.name); }",
    "var a = [1, 2, 3]; Object.defineProperty(a, 'length', {value: 1}); print(a.length, '' + a); Object.defineProperty(a, 'length', {writable: false}); \
     try { a.push(1); } catch (e) { print(e.name, a.length); } a[5] = 1; print(a.length, 5 in a); Object.defineProperty(a, 0, {value: 'z', writable: false}); a[0] = 'q'; print(a[0]); \
     try { Object.defineProperty(a, 'length', {value: 0}); } catch (e) { print(e.name, a.length); } Object.defineProperty(a, 'length', {value: 1}); print(a.length);",
    // Prototypes.
    "var p = {hi() { return 'hi ' + this.n; }}; var o = Object.create(p, {n: {value: 'x', enumerable: true}}); var q = Object.create(null); q.a = 1; \
     print(o.hi(), Object.getPrototypeOf(o) === p, Object.getPrototypeOf(q), 'toString' in q, Object.keys(q)); try { Object.create(1); } catch (e) { print(e.name); } try { Object.create(); } catch (e) { print(e.name); }",
    "var a = {x: 1}, b = {}; print(Object.setPrototypeOf(b, a) === b, b.x, Object.getPrototypeOf(b) === a); try { Object.setPrototypeOf(a, b); } catch (e) { print(e.name); } \
     print(Object.setPrototypeOf(1, null), typeof Object.getPrototypeOf('s'), Object.getPrototypeOf(Object.getPrototypeOf(1)) === Object.prototype); \
     try { Object.setPrototypeOf(undefined, null); } catch (e) { print(e.name); } try { Object.setPrototypeOf({}, 1); } catch (e) { print(e.name); } try { Object.getPrototypeOf(null); } catch (e) { print(e.name); } \
     try { Object.setPrototypeOf(Object.preventExtensions({}), {}); } catch (e) { print(e.name); } try { Object.setPrototypeOf(Object.prototype, {}); } catch (e) { print(e.name); } \
     print(Object.setPrototypeOf(Object.prototype, null) === Object.prototype);",
    "var o = {}; var p = {x: 1}; o.__proto__ = p; print(o.x, o.__proto__ === p, Object.keys(o).length, '__proto__' in o, o.hasOwnProperty('__proto__')); o.__proto__ = 5; print(o.__proto__ === p); \
     o.__proto__ = null; print(o.__proto__, o.x); var q = {__proto__: p, y: 2}; print(q.x, Object.getPrototypeOf(q) === p, Object.keys(q)); var r = {'__proto__': null}; print(Object.getPrototypeOf(r)); \
     var s = {['__proto__']: 7}; print(Object.getPrototypeOf(s) === Object.prototype, Object.keys(s));",
    "var d = Object.getOwnPropertyDescriptor(Object.prototype, '__proto__'); print(typeof d.get, typeof d.set, d.enumerable, d.configurable, d.get.name, d.set.name, d.get.call(1) === Object.getPrototypeOf(1), d.set.call(1, {})); \
     try { d.get.call(null); } catch (e) { print(e.name); } try { d.set.call(undefined, {}); } catch (e) { print(e.name); } try { d.set.call(Object.preventExtensions({}), {}); } catch (e) { print(e.name); }",
    // Freezing.
    "'use strict'; var o = Object.freeze({a: 1, b: {c: 1}}); try { o.a = 2; } catch (e) { print(e.name); } try { o.z = 1; } catch (e) { print(e.name); } try { delete o.a; } catch (e) { print(e.name); } o.b.c = 5; \
     print(o.a, o.b.c, Object.isFrozen(o), Object.isSealed(o), Object.isExtensible(o), Object.isFrozen(1), Object.freeze(1), Object.isFrozen({}), Object.isFrozen(Object.preventExtensions({})), Object.isSealed('s'));",
    "var o = Object.seal({a: 1}); o.a = 2; o.b = 3; print(delete o.a, o.a, o.b, Object.isSealed(o), Object.isFrozen(o), Object.isExtensible(o), Object.seal(o) === o); \
     var d = Object.getOwnPropertyDescriptor(o, 'a'); print(d.writable, d.configurable); var f = Object.freeze({get g() { return 1; }, set g(v) {}}); print(Object.isFrozen(f), typeof Object.getOwnPropertyDescriptor(f, 'g').set);",
    "var a = Object.freeze([1, 2]); a[0] = 9; a[5] = 1; a.length = 0; print('' + a, a.length, Object.isFrozen(a)); try { a.push(3); } catch (e) { print(e.name); } try { a.pop(); } catch (e) { print(e.name); } \
     try { a.sort(); } catch (e) { print(e.name); } try { a.reverse(); } catch (e) { print(e.name); } print('' + a.concat(3), '' + a.slice(1));",
    "var o = {a: 1}; print(Object.preventExtensions(o) === o, Object.isExtensible(o), Object.preventExtensions(1), Object.isExtensible(1)); o.b = 2; o.a = 3; print(o.b, o.a, delete o.a, 'a' in o); \
     try { Object.defineProperty(o, 'c', {value: 1}); } catch (e) { print(e.name); } o.__proto__ = {zz: 1}; print(o.zz); try { Object.setPrototypeOf(o, {}); } catch (e) { print(e.name); } print(Object.setPrototypeOf(o, Object.prototype) === o);",
    // The rest of Object.
    "print(Object.is(NaN, NaN), Object.is(0, -0), Object.is(-0, -0), Object.is('a', 'a'), Object.is({}, {}), Object.is(), Object.hasOwn({a: 1}, 'a'), Object.hasOwn({}, 'toString'), Object.hasOwn('abc', 1), Object.hasOwn([1], 'length'));",
    "var t = {a: 1}; var r = Object.assign(t, {b: 2, a: 3}, null, 'xy', {get c() { return t.b + 1; }}, 5, true); print(r === t, t.a, t.b, t.c, t[0], t[1], Object.keys(t)); \
     try { Object.assign(null, {}); } catch (e) { print(e.name); } try { Object.assign(Object.freeze({a: 1}), {a: 2}); } catch (e) { print(e.name); } \
     var seen = ''; Object.assign({set a(v) { seen += 'a' + v; }, set b(v) { seen += 'b' + v; }}, {b: 1, a: 2}); print(seen, typeof Object.assign(1));",
    "var o = {a: 1}; print(o.hasOwnProperty('a'), o.hasOwnProperty('toString'), o.propertyIsEnumerable('a'), [1].propertyIsEnumerable('length'), [1].propertyIsEnumerable(0), Object.prototype.isPrototypeOf(o), \
     o.isPrototypeOf(Object.create(o)), o.isPrototypeOf(1), o.isPrototypeOf(o), o.valueOf() === o, o.toLocaleString(), o.toString(), typeof Object.prototype.valueOf.call(1));",
    "var t = Object.prototype.toString; print(t.call(undefined), t.call(null), t.call(1), t.call('s'), t.call(true), t.call([]), t.call(function() {}), t.call({}), t.call(new Error('x')), t.call(new TypeError('x')), t.call(Object(1)));",
    "var o = {}; print('' + o, o + 1, [] + [], [] + {}, [1, 2] + 3, +[], +[5], +[1, 2], [] == false, [0] == false, [1] == 1, '' + [null], '' + [undefined, 1], `${[1, [2, 3]]}`, {} + '', [] == '', [[]] == 0);",
    "var o = {toString() { return 'ts'; }}; var v = {valueOf() { return 42; }}; var n = Object.create(null); print('' + o, o + 1, v + 1, '' + v, `${v}`, v > 41, o == 'ts', [o, v] + ''); \
     try { '' + n; } catch (e) { print(e.name); } try { n + 1; } catch (e) { print(e.name); } try { [n] + ''; } catch (e) { print(e.name); }",
    "print([] instanceof Array, [] instanceof Object, {} instanceof Object, Object.create(null) instanceof Object, (function() {}) instanceof Function, (function() {}) instanceof Object, \
     [].constructor === Array, ({}).constructor === Object, Array instanceof Function, Object instanceof Object, Function instanceof Function, print instanceof Function);",
    // Function.prototype.
    "function f(a, b) { return this.v + a + b; } var o = {v: 1}; print(f.call(o, 2, 3), f.apply(o, [2, 3]), f.apply(o), f.call(), f.apply(o, {length: 2, 0: 5, 1: 6}), f.apply(o, null), f.apply(o, undefined), f.call(o, 1));",
    "'use strict'; function t() { return typeof this + ':' + this; } print(t.call(1), t.call('s'), t.call(null), t.call(), t.apply(undefined), t.apply(true, []), t.bind(7)()); \
     var sloppy = (0, function() { return function() { return typeof this; }; })(); print(sloppy.call(1) === 'number');",
    "function s() { return typeof this; } print(s.call(1), s.call('s'), s.call(null) === 'object', s.call(undefined) === 'object', s.apply(true), s.bind(5)(), s.call(null, 1, 2));",
    "function f() {} try { f.apply(null, 1); } catch (e) { print(e.name); } try { Function.prototype.call.call(1); } catch (e) { print(e.name); } try { Function.prototype.apply.call({}, null, []); } catch (e) { print(e.name); } \
     try { f.apply(null, 'str'); } catch (e) { print(e.name); } try { Function.prototype.bind.call({}); } catch (e) { print(e.name); } try { Function.prototype.toString.call({}); } catch (e) { print(e.name); }",
    "function f(a, b, c) { return [this.v, a, b, c].join('|'); } var g = f.bind({v: 'T'}, 1); var h = g.bind({v: 'ignored'}, 2); \
     print(g(2, 3), h(3), g.name, h.name, g.length, h.length, typeof g.prototype, g.hasOwnProperty('prototype'), Object.getPrototypeOf(g) === Function.prototype, Object.getOwnPropertyNames(g));",
    "function P(x, y) { this.x = x; this.y = y; } P.prototype.sum = function() { return this.x + this.y; }; var B = P.bind({nope: 1}, 1); var BB = B.bind(null); var o = new B(2), q = new BB(5); \
     print(o.x, o.y, o.sum(), o instanceof P, o instanceof B, o instanceof BB, Object.getPrototypeOf(o) === P.prototype, q.y, q instanceof B, {} instanceof B, 1 instanceof B, o.nope);",
    "function f(a, b) {} Object.defineProperty(f, 'length', {value: 5.7}); Object.defineProperty(f, 'name', {value: 7}); var g = f.bind(); print(g.length, g.name === 'bound ', f.bind(null, 1, 2, 3, 4, 5, 6).length); \
     var h = function() {}; Object.defineProperty(h, 'length', {value: Infinity}); print(h.bind().length); Object.defineProperty(h, 'length', {value: -Infinity}); print(h.bind().length); \
     Object.defineProperty(h, 'length', {value: 'x'}); print(h.bind().length); delete h.length; print(h.bind().length, (() => 1).bind().name, (function named() {}).bind().bind().name);",
    "var arrow = () => typeof this; var m = {k: 1, f() { return this.k; }}; var u = m.f.bind({k: 2}); print(arrow.bind({})(), arrow.call(1) === arrow(), u(), u.call({k: 3}), u.apply({k: 4}), m.f.call({k: 5})); \
     try { new (arrow.bind())(); } catch (e) { print(e.name); } try { new (m.f.bind())(); } catch (e) { print(e.name); }",
    "print(typeof Function, Function.prototype.constructor === Function, typeof Function.prototype, Function.prototype(), Function.prototype(1, 2), Function.prototype.length, Function.prototype.name === '', \
     Object.getPrototypeOf(Function.prototype) === Object.prototype, Function.length, Function.name, (function() {}).constructor === Function, Object.getPrototypeOf(Function) === Function.prototype);",
    "function count() { return 0; } function sum(a, b, c) { return a + b + c; } var big = []; for (var i = 0; i < 1000; i++) big.push(i); \
     print(sum.apply(null, big), Function.prototype.apply.call(sum, null, [1, 2, 3]), sum.call.call(sum, null, 4, 5, 6), sum.call.apply(sum, [null, 7, 8, 9]), sum.bind.call(sum, null, 1)(2, 3), sum.apply.bind(sum, null)([4, 4, 4]));",
    // Errors.
    "var e = new Error('boom'); print(e.message, e.name, e.toString(), '' + e, e instanceof Error, Object.keys(e).length, e.hasOwnProperty('message'), e.hasOwnProperty('name'), Object.getPrototypeOf(e) === Error.prototype);",
    "var kinds = [Error, TypeError, RangeError, ReferenceError, SyntaxError, EvalError, URIError]; for (var i = 0; i < kinds.length; i++) { var K = kinds[i], e = new K('m' + i); \
     print(K.name, K.length, e.name, e.message, e instanceof Error, e instanceof K, K.prototype.name, K.prototype.message === '', Object.getPrototypeOf(K) === (i ? Error : Function.prototype), \
     Object.getPrototypeOf(K.prototype) === (i ? Error.prototype : Object.prototype), K.prototype.constructor === K, K.prototype.hasOwnProperty('toString'), '' + e, K.prototype.hasOwnProperty('name'), K.prototype.hasOwnProperty('message')); }",
    "var e = TypeError(42), f = new Error(undefined), g = new Error('m', {cause: 0}), h = new Error('m', {}), k = new RangeError({toString() { return 'ts'; }}), c = new Error('m', 5); \
     print(e.message === '42', e instanceof TypeError, f.hasOwnProperty('message'), f.message === '', g.cause, g.hasOwnProperty('cause'), h.hasOwnProperty('cause'), 'cause' in h, k.message, \
     Object.getOwnPropertyDescriptor(g, 'cause').enumerable, Object.getOwnPropertyDescriptor(e, 'message').enumerable, Object.getOwnPropertyDescriptor(e, 'message').writable, 'cause' in c, \
     new Error('m', {get cause() { return 'got'; }}).cause, Object.getOwnPropertyNames(g));",
    "var t = Error.prototype.toString; print(t.call({}), t.call({name: 'N'}), t.call({message: 'M'}), t.call({name: 'N', message: 'M'}), t.call({name: '', message: 'M'}), t.call({name: undefined, message: undefined}), \
     t.call({name: '', message: ''}) === '', t.call({name: 1, message: 2}), t.call(new RangeError('r'))); try { t.call(1); } catch (e) { print(e.name); } try { t.call(undefined); } catch (e) { print(e.name); }",
    "try { null.x; } catch (e) { print(e instanceof TypeError, e.constructor === TypeError, e.name, Object.getPrototypeOf(e) === TypeError.prototype, e.hasOwnProperty('message'), typeof e.message); } \
     try { undefinedName; } catch (e) { print(e instanceof ReferenceError, e.constructor === ReferenceError, '' + e === 'ReferenceError: ' + e.message); } try { [].length = -1; } catch (e) { print(e instanceof RangeError, e instanceof Error); } \
     try { (void 0)(); } catch (e) { print(e instanceof TypeError); } try { new (function() {}.bind())(); print('made'); } catch (e) { print(e.name); }",
    "function MyErr(m) { this.message = m; } MyErr.prototype = Object.create(Error.prototype); MyErr.prototype.name = 'MyErr'; MyErr.prototype.constructor = MyErr; \
     try { throw new MyErr('bad'); } catch (e) { print('' + e, e instanceof Error, e instanceof MyErr, e.toString === Error.prototype.toString); } \
     function Sub(m) { var e = Error.call(this, m); return e; } Sub.prototype = Object.create(Error.prototype); var s = new Sub('via call'); print(s.message, s instanceof Sub, s instanceof Error, Object.getPrototypeOf(s) === Error.prototype);",
    "TypeError.prototype.name = 'Renamed'; try { null.x; } catch (e) { print(e.name, '' + (e instanceof TypeError)); } Error.prototype.toString = function() { return 'custom'; }; print('' + new RangeError('x')); \
     var E = Error; Error = function() { return {message: 'fake'}; }; print(new E('real').message, new Error('x').message); try { null.y; } catch (e) { print(e instanceof E); }",
    "function MyErr() {} MyErr.prototype = Object.create(Error.prototype); MyErr.prototype.name = 'Mine'; throw new MyErr();",
    "throw new RangeError('r');",
    "var e = new SyntaxError('x'); e.name = 'Custom'; throw e;",
    "Object.defineProperty(1, 'x', {});",
    "[].reduce(function() {});",
    "new Array(-1);",
    "Object.setPrototypeOf(Object.prototype, {});",
    // Array: making one.
    "var a = new Array(3), b = Array(1, 2), c = new Array('3'), d = Array(), e = new Array(0); print(a.length, 0 in a, '' + b, b.length, c.length, c[0], d.length, e.length, Array.length, Array.name, Array.prototype.length, \
     Array.isArray(Array.prototype)); try { new Array(-1); } catch (x) { print(x.name); } try { Array(1.5); } catch (x) { print(x.name); } print(Array(4294967295).length, Array(true).length, Array(null)[0], Array(undefined).length);",
    "print(Array.isArray([]), Array.isArray({length: 0}), Array.isArray(), Array.isArray(new Array()), Array.isArray(Object.create(Array.prototype)), Array.of(7).length, '' + Array.of(1, 2, 3), Array.of().length, Array.of(undefined).length); \
     function C(n) { this.made = n; } var o = Array.of.call(C, 'a', 'b'); print(o.made, o.length, o[0], o[1], o instanceof C, Array.isArray(o), Array.isArray(Array.of.call(null, 1)), Array.isArray(Array.of.call(() => 1, 1)));",
    "function Sub() { var a = Array.apply(this, arguments0); return a; } var arguments0 = [1, 2, 3]; print(Array.apply(null, arguments0).length, Array.call(null, 5).length, new Array(5, 6).length, Array.prototype.constructor === Array); \
     function A2() {} A2.prototype = Object.create(Array.prototype); var x = new A2(); x.push(1, 2); print(x.length, Array.isArray(x), x instanceof Array, '' + x, x.join('-'), Object.keys(x));",
    // Array: both ends.
    "var a = []; print(a.push(), a.push(1), a.push(2, 3), '' + a, a.pop(), a.pop(), a.length, [].pop(), a.push.length); var o = {length: 2}; \
     print(Array.prototype.push.call(o, 'x'), o[2], o.length, Array.prototype.pop.call(o), o.length, 2 in o); var e = {}; print(Array.prototype.pop.call(e), e.length, Array.prototype.push.call(e), e.length);",
    "var a = [1, 2, 3]; print(a.shift(), '' + a, a.unshift(8, 9), '' + a, a.unshift(), [].shift(), a.length); var h = [1, , 3]; h.shift(); print(h.length, 0 in h, h[1]); h.unshift(0); print(h.length, 1 in h, '' + h); \
     var o = {length: 1, 0: 'z'}; Array.prototype.unshift.call(o, 'y'); print(o[0], o[1], o.length); var e = {}; print(Array.prototype.shift.call(e), e.length, Array.prototype.unshift.call(e), e.length);",
    "var o = {length: 4294967295, 4294967294: 'last'}; try { Array.prototype.push.call(o, 'more'); } catch (e) { print(e.name); } print(o.length, o[4294967295]); \
     var big = {length: 9007199254740991}; try { Array.prototype.push.call(big, 1); } catch (e) { print(e.name, big.length); } try { Array.prototype.unshift.call(big, 1); } catch (e) { print(e.name); } \
     print(Array.prototype.pop.call({length: 4294967297, 4294967296: 'far'}));",
    // Array: copies.
    "var a = [1, 2, 3, 4, 5]; print('' + a.slice(), '' + a.slice(1), '' + a.slice(1, 3), '' + a.slice(-2), '' + a.slice(-3, -1), a.slice(3, 1).length, '' + a.slice(0, 100), '' + a.slice(NaN), \
     '' + a.slice(undefined, undefined), '' + a.slice('1', '2'), a.slice() === a, '' + a.slice(-100, 2), '' + a.slice(1.9, 3.9), a.slice(Infinity).length, '' + a.slice(-Infinity, 1)); \
     var h = [1, , 3].slice(0); print(h.length, 1 in h); print(Array.prototype.slice.call({length: 3, 0: 'a', 2: 'c'}).length, '' + Array.prototype.slice.call('abc', 1), Array.isArray(Array.prototype.slice.call('abc')));",
    "var a = [1, 2, 3, 4, 5], s = ''; s += a.splice(1, 2) + '|' + a + ' '; s += a.splice(1, 0, 'x', 'y') + '|' + a + ' '; s += a.splice(-1) + '|' + a + ' '; s += a.splice() + '|' + a + ' '; \
     s += a.splice(1) + '|' + a + ' '; s += a.splice(0, 0, 7, 8, 9) + '|' + a + ' '; s += a.splice(1, 1, 'r') + '|' + a + ' '; s += a.splice(0, 100, 1).length + '|' + a + ' '; \
     s += a.splice(undefined) + '|' + a.length + ' '; a = [1, 2, 3]; s += a.splice(1, undefined) + '|' + a + ' '; s += a.splice(-100, 1) + '|' + a + ' ' + a.splice(0, -5).length + a.splice(5, 5).length; print(s);",
    "var a = [1, , 3, , 5]; var r = a.splice(1, 2); print(r.length, 0 in r, 1 in r, a.length, 1 in a, '' + a); var o = {length: 3, 0: 'a', 1: 'b', 2: 'c'}; var q = Array.prototype.splice.call(o, 1, 1, 'X', 'Y'); \
     print(Array.isArray(q), '' + q, o.length, o[1], o[2], o[3]); var g = [1, 2, 3, 4, 5, 6]; g.splice(1, 3, 'only'); print('' + g, g.length, 4 in g); var w = [0, 1, , 3, , 5]; w.splice(0, 1); print(w.length, 1 in w, 3 in w, '' + w);",
    "var a = [1, 2]; var b = a.concat(3, [4, [5]], [], [,], 'six'); print(b.length, '' + b, b[4].length, 5 in b, b[6], a.concat() === a, [].concat({length: 1, 0: 'x'}).length, Array.prototype.concat.call(1, 2).length, \
     typeof Array.prototype.concat.call(1, 2)[0], [].concat([, , ]).length, 0 in [].concat([, 1]), [].concat(null, undefined).length);",
    // Array: text.
    "print([1, 2, 3].join(), [1, 2, 3].join('-'), [1, 2, 3].join(''), [null, undefined, 1].join(), [[1, 2], [3]].join(';'), [].join(), [1].join(undefined), [1, 2].join(null), [1, [2, [3, [4]]]] + '', \
     Array.prototype.join.call({length: 2, 0: 'a', 1: 'b'}, '+'), Array.prototype.join.call('abc', '.'), [, , ].join('x'), [1, 2].join({toString() { return '<>'; }}), Array.prototype.join.call(5), [true, false].join());",
    "var o = {join() { return 'J'; }}; print(Array.prototype.toString.call(o), Array.prototype.toString.call({}), Array.prototype.toString.call(1), Array.prototype.toString.call({join: 1}), [1, 2].toString(), \
     '' + [{toString() { return 'el'; }}, {valueOf() { return 1; }, toString() { return 'ts'; }}]); var a = [1]; a.join = function() { return 'mine'; }; print('' + a, a.toString(), `${a}`); \
     Object.prototype.toString = function() { return 'replaced'; }; print(Array.prototype.toString.call({}), '' + {});",
    // Array: order.
    "var a = [1, 2, 3]; print(a.reverse() === a, '' + a, '' + [1, 2, 3, 4].reverse(), '' + [].reverse()); var h = [1, , 3, , ]; h.reverse(); print(h.length, 0 in h, 1 in h, 2 in h, 3 in h, h[1], h[3]); \
     var o = {length: 3, 0: 'a', 2: 'c'}; Array.prototype.reverse.call(o); print(o[0], 1 in o, o[2]); var p = {length: 2, 1: 'only'}; Array.prototype.reverse.call(p); print(p[0], 1 in p);",
    "print('' + [3, 1, 2].sort(), '' + [10, 9, 1, 100].sort(), '' + ['b', undefined, 'a', , 'c'].sort(), '' + [true, 'a', null, 1, {}, [2]].sort(), '' + [].sort(), '' + [1].sort(), ['b', undefined, , 'a'].sort().length, \
     '' + ['\\ud83d\\ude00', '\\uffff', 'a'].sort().map(function(s) { return s.length; }), '' + [-1, -2, 0, 5, -10].sort(), '' + ['B', 'a', 'C', 'b'].sort());",
    "var a = [5, 1, 4, 2, 3]; print('' + a.sort(function(x, y) { return x - y; }), '' + a.sort(function(x, y) { return y - x; }), a.sort() === a); var people = []; for (var i = 0; i < 40; i++) people.push({k: i % 3, i: i}); \
     people.sort(function(x, y) { return x.k - y.k; }); var s = ''; for (var i = 0; i < people.length; i++) s += people[i].k + '' + people[i].i + ' '; print(s); \
     try { [1, 2].sort(1); } catch (e) { print(e.name); } try { [1, 2].sort(null); } catch (e) { print(e.name); } try { [1, 2].sort({}); } catch (e) { print(e.name); } \
     print('' + [2, 1].sort(undefined), '' + [3, undefined, 1, undefined].sort(function(x, y) { return y - x; }), '' + [2, 1, 3].sort(function() { return 0; }), '' + [1, 2, 3].sort(function(x, y) { return (y > x) + ''; }));",
    "var o = {length: 3, 0: 'c', 1: 'a', 2: 'b'}; print(Array.prototype.sort.call(o) === o, o[0], o[1], o[2]); var h = [3, , 1]; h.sort(); print(h.length, '' + h, 2 in h, 1 in h); \
     var u = [undefined, 3, , undefined, 1]; u.sort(); print(u.length, '' + u, 2 in u, 3 in u, 4 in u); var p = {length: 4, 0: 'z', 3: 'a'}; Array.prototype.sort.call(p); print(p[0], p[1], 2 in p, 3 in p);",
    "var seed = 7, a = []; for (var i = 0; i < 300; i++) { seed = (seed * 1103515245 + 12345) % 2147483648; a.push(seed % 1000); } var copy = a.slice(); a.sort(function(x, y) { return x - y; }); var ok = true; \
     for (var i = 1; i < a.length; i++) if (a[i - 1] > a[i]) ok = false; var total = 0; for (var i = 0; i < a.length; i++) total += a[i] * (i + 1); copy.sort(); print(ok, a[0], a[150], a[299], a.length, total, copy[0], copy[150], copy[299]);",
    // Array: searching.
    "var a = [1, 2, NaN, 2, undefined, , '2']; print(a.indexOf(2), a.indexOf(2, 2), a.indexOf(2, -3), a.indexOf(NaN), a.indexOf(undefined), a.indexOf('2'), a.indexOf(9), a.lastIndexOf(2), a.lastIndexOf(2, 2), a.lastIndexOf(2, -5), \
     a.lastIndexOf(2, -100), a.lastIndexOf(undefined), a.includes(NaN), a.includes(undefined), a.includes(2, 4), a.includes('2', -1), [,].includes(undefined), [,].indexOf(undefined), [-0].includes(0), [0].indexOf(-0), \
     a.indexOf(1, 100), a.lastIndexOf(1, undefined), a.lastIndexOf(1), a.indexOf(1, -100), a.includes(1, 1), a.lastIndexOf('2', 100), [].indexOf(1), [].lastIndexOf(1), [].includes(), [undefined].includes(), 1 / [1, -0].indexOf(0));",
    "var a = [5, 12, 8, 130, 44]; function big(v) { return v > 10; } print(a.some(big), a.every(big), [].some(big), [].every(big), a.find(big), a.findIndex(big), a.findLast(big), a.findLastIndex(big), a.find(function() {}), \
     a.findIndex(function() {}), [, 1].find(function(v, i) { return i === 0; }), [, 1].findIndex(function(v) { return v === undefined; }), [1, , 3].some(function(v) { return v === undefined; }), \
     [1, , 3].every(function(v) { return v !== undefined; }), [1, 2].findLast(function(v, i, arr) { return arr.length === 2 && i === 0; }), [].findLastIndex(big), a.find(function(v) { return this.limit < v; }, {limit: 100}));",
    "print([1, 2, 3].at(0), [1, 2, 3].at(-1), [1, 2, 3].at(3), [1, 2, 3].at(-4), [1, 2, 3].at('1'), [1, 2, 3].at(), [1, 2, 3].at(NaN), [1, 2, 3].at(1.9), [1, 2, 3].at(-1.9), Array.prototype.at.call('xyz', -1), [].at(0), [, 5].at(0), \
     '' + [1, 2, 3].fill(0), '' + [1, 2, 3].fill(9, 1), '' + [1, 2, 3].fill(9, -2, -1), '' + [1, 2, 3].fill(9, 5), '' + new Array(3).fill('x'), '' + [1, 2, 3].fill(), '' + [1, 2, 3].fill(7, 1, 100), '' + [1, 2, 3].fill(7, 2, 1), \
     Array.prototype.fill.call({length: 2}, 'f')[1], 0 in new Array(2).fill());",
    // Array: one call per element.
    "var log = []; [1, , 3].forEach(function(v, i, arr) { log.push(v + ':' + i + ':' + arr.length + ':' + (this === undefined)); }); print(log.join(' '), [1].forEach(function() { return 1; })); \
     var m = [1, , 3].map(function(v) { return v * 2; }); print(m.length, 1 in m, '' + m, '' + [1, 2, 3, 4].filter(function(v) { return v % 2; }), '' + [3, 4].map(function(v, i) { return this.k + v + i; }, {k: 10}), [].map(function() {}).length, \
     '' + [1, , 3].filter(function() { return true; }), [1, , 3].filter(function() { return true; }).length);",
    "'use strict'; var seen = []; [1].forEach(function() { seen.push(this === undefined); }); [1].map(function() { seen.push(this); }, 5); [1].filter(function() { seen.push(typeof this); }, 'str'); \
     [1].some(function() { seen.push(this); }, null); [1].find(function() { seen.push(this === undefined); }); [1].every((v) => { seen.push(typeof this); return true; }, 9); print(seen.join());",
    "var a = [1, 2, 3]; var seen = []; a.forEach(function(v, i) { seen.push(v); if (i === 0) { a.push(4); a[1] = 'changed'; delete a[2]; } }); print(seen.join(), a.length); var b = [1, 2, 3, 4]; \
     print('' + b.map(function(v, i) { if (i === 0) b.length = 2; return v; }), '' + b.filter(function(v, i) { b[i + 1] = 9; return true; })); var c = [1, 2, 3]; \
     print(c.find(function(v, i) { if (i === 0) c.length = 1; return i === 2; }), c.findLastIndex(function(v, i) { c.length = 0; return v === undefined; }), '' + [1, 2, 3].reverse().map(function(v, i, s) { s[2] = 'late'; return v; }));",
    "var ms = ['forEach', 'map', 'filter', 'some', 'every', 'find', 'findIndex', 'findLast', 'findLastIndex', 'reduce', 'reduceRight']; var out = []; for (var i = 0; i < ms.length; i++) { \
     try { [][ms[i]](); out.push('no throw'); } catch (e) { out.push(e.name); } try { [][ms[i]]({}); } catch (e) { out.push(e instanceof TypeError); } \
     try { Array.prototype[ms[i]].call(null, function() {}); } catch (e) { out.push(e.name); } try { Array.prototype[ms[i]].call({get length() { out.push('len'); return 0; }}, 1); } catch (e) { out.push(e.name); } } print(out.join());",
    "print([1, 2, 3].reduce(function(a, b) { return a + b; }), [1, 2, 3].reduce(function(a, b) { return a + b; }, 10), [1, 2, 3].reduceRight(function(a, b) { return a + '' + b; }), \
     [[1], [2]].reduce(function(a, b) { return a.concat(b); }, []).length, [, 5, , 7].reduce(function(a, b, i) { return a + ':' + b + '@' + i; }), [5].reduce(function() { return 'never'; }), [].reduce(function() {}, 'init'), \
     [1, 2].reduce(function(a, b, i, arr) { return arr.length + i; }, undefined), [, 5, , 7, , ].reduceRight(function(a, b, i) { return a + ':' + b + '@' + i; }), [1, 2, 3].reduceRight(function(a, b, i) { return a + i; }, 0), \
     [3].reduceRight(function() {}), [1, 2].reduce(function(a, b) { return this === undefined; })); try { [].reduce(function() {}); } catch (e) { print(e.name); } try { [, ,].reduceRight(function() {}); } catch (e) { print(e.name); }",
    "function boom() { throw new RangeError('inside'); } var names = ['forEach', 'map', 'filter', 'some', 'every', 'find', 'findIndex', 'findLast', 'sort', 'reduce', 'reduceRight']; var s = ''; \
     for (var i = 0; i < names.length; i++) { try { [1, 2][names[i]](boom); } catch (e) { s += e.message + (e instanceof RangeError) + ' '; } } print(s);",
    // Array: what the methods read, and in what order.
    "var log = ''; var o = {get length() { log += 'L'; return 2; }, get 0() { log += '0'; return 'a'; }, get 1() { log += '1'; return 'b'; }}; print(Array.prototype.join.call(o), log); log = ''; \
     Array.prototype.indexOf.call(o, 'zz'); print(log); log = ''; Array.prototype.slice.call(o); print(log); log = ''; Array.prototype.includes.call(o, 'b'); print(log); log = ''; Array.prototype.lastIndexOf.call(o, 'q'); print(log); \
     log = ''; Array.prototype.reverse.call(o); print(log); log = ''; Array.prototype.at.call(o, 1); print(log); log = ''; Array.prototype.concat.call(o); print(log === '');",
    "var o = {length: '2', 0: 'a', 1: 'b', 2: 'c'}; print(Array.prototype.join.call(o), Array.prototype.slice.call({length: -5, 0: 1}).length, Array.prototype.slice.call({length: NaN}).length, \
     Array.prototype.indexOf.call({length: 1.9, 0: 'x', 1: 'x'}, 'x', 1), Array.prototype.push.call({length: 'x'}, 1), Array.prototype.join.call({length: {valueOf() { return 1; }}, 0: 'v'}), Array.prototype.map.call('ab', function(c) { return c + c; }).join(''), \
     Array.prototype.filter.call({length: 3, 0: 1, 2: 3}, function() { return true; }).length, Array.prototype.every.call('aaa', function(c) { return c === 'a'; }), Array.prototype.reduce.call('abc', function(a, c) { return c + a; }));",
    "var log = []; var from = {valueOf() { log.push('from'); return 1; }}, to = {valueOf() { log.push('to'); return 2; }}; var a = [1, 2, 3]; print('' + a.slice(from, to), '' + a.fill(0, from, to), a.indexOf(0, from), a.includes(0, from), \
     a.lastIndexOf(0, from), '' + a.splice(from, to), a.at(from), log.join()); var gone = [1, 2, 3]; print(gone.indexOf(3, {valueOf() { gone.length = 0; return 0; }}), gone.length);",
    "var a = [1, 2, 3]; a.constructor = undefined; print(a.map(function(v) { return v; }).length, Array.isArray(a.slice()), Array.isArray(a.filter(function() {})), Array.isArray(a.concat()), Array.isArray(a.splice(0))); a = [1]; \
     a.constructor = 5; try { a.map(function() {}); } catch (e) { print(e.name); } a.constructor = null; try { a.slice(); } catch (e) { print(e.name); } a.constructor = 'str'; try { a.concat(); } catch (e) { print(e.name); } \
     var like = {length: 1, 0: 'x', constructor: 7}; print(Array.isArray(Array.prototype.map.call(like, function(v) { return v; })), Array.isArray(Array.prototype.slice.call(like)));",
    // Names, lengths and attributes of what is there.
    "var ms = ['at', 'concat', 'every', 'fill', 'filter', 'find', 'findIndex', 'findLast', 'findLastIndex', 'forEach', 'includes', 'indexOf', 'join', 'lastIndexOf', 'map', 'pop', 'push', 'reduce', 'reduceRight', 'reverse', 'shift', \
     'slice', 'some', 'sort', 'splice', 'toString', 'unshift']; var s = ''; for (var i = 0; i < ms.length; i++) { var f = Array.prototype[ms[i]]; var d = Object.getOwnPropertyDescriptor(Array.prototype, ms[i]); \
     s += f.name + f.length + (d.writable && !d.enumerable && d.configurable ? '' : '!') + (Object.getPrototypeOf(f) === Function.prototype ? '' : '?') + ' '; } print(s, Array.isArray.length, Array.of.length, Array.isArray.name, Array.of.name);",
    "var os = ['assign', 'create', 'defineProperties', 'defineProperty', 'entries', 'freeze', 'getOwnPropertyDescriptor', 'getOwnPropertyDescriptors', 'getOwnPropertyNames', 'getPrototypeOf', 'hasOwn', 'is', 'isExtensible', 'isFrozen', \
     'isSealed', 'keys', 'preventExtensions', 'seal', 'setPrototypeOf', 'values']; var s = ''; for (var i = 0; i < os.length; i++) s += Object[os[i]].name + Object[os[i]].length + ' '; \
     var ps = ['hasOwnProperty', 'isPrototypeOf', 'propertyIsEnumerable', 'toLocaleString', 'toString', 'valueOf']; for (var i = 0; i < ps.length; i++) s += Object.prototype[ps[i]].name + Object.prototype[ps[i]].length + ' '; \
     var fs = ['apply', 'bind', 'call', 'toString']; for (var i = 0; i < fs.length; i++) s += Function.prototype[fs[i]].name + Function.prototype[fs[i]].length + ' '; print(s, Error.prototype.toString.name, Error.prototype.toString.length);",
    "var d = Object.getOwnPropertyDescriptor(Array, 'prototype'); var c = Object.getOwnPropertyDescriptor(Array.prototype, 'constructor'); var g = Object.getOwnPropertyDescriptor(globalThis, 'Array'); \
     var l = Object.getOwnPropertyDescriptor(Array.prototype.push, 'length'), n = Object.getOwnPropertyDescriptor(Array.prototype.push, 'name'), m = Object.getOwnPropertyDescriptor(TypeError.prototype, 'message'); \
     print(d.writable, d.enumerable, d.configurable, c.writable, c.enumerable, c.configurable, g.writable, g.enumerable, g.configurable, l.writable, l.enumerable, l.configurable, n.writable, n.enumerable, n.configurable, \
     m.writable, m.enumerable, m.configurable, Object.keys(Array.prototype).length, Object.keys(Object).length, Object.keys(globalThis).indexOf('Object'), Object.keys(Error.prototype).length);",
    "var fs = [Array.prototype.push, Object.keys, Function.prototype.call, Array.isArray, Error.prototype.toString, Object.prototype.hasOwnProperty, Function.prototype]; var s = ''; \
     for (var i = 0; i < fs.length; i++) { try { new fs[i](); s += 'made '; } catch (e) { s += e.name + ' '; } s += ('prototype' in fs[i]) + ' ' + typeof fs[i] + ' '; } print(s);",
    // Assigning over what is not built yet does what assigning over the real one does.
    "var a = []; a.flat = 1; print(a.flat, a.hasOwnProperty('flat'), Object.keys(a), Array.prototype.hasOwnProperty('flat'), 'flat' in []);",
    "Map = 5; print(Map, globalThis.Map, Object.keys(globalThis).indexOf('Map'), delete globalThis.Map, 'Map' in globalThis);",
    "function Symbol() { return 'mine'; } var JSON = 3; print(Symbol(), JSON, typeof Symbol, globalThis.JSON);",
    "Array.prototype.flat = function() { return 'f'; }; Object.fromEntries = 1; print([].flat(), Object.keys(Array.prototype).length, 'flat' in [], Object.fromEntries, Object.keys(Object).length); \
     print('Set' in globalThis, 'trim' in Object('s'), Object.prototype.hasOwnProperty.call(Array.prototype, 'flatMap'), delete Array.prototype.flatMap, 'flatMap' in []);",
    // Used together.
    "function range(n) { var a = []; for (var i = 0; i < n; i++) a.push(i); return a; } var r = range(1000).filter(function(x) { return x % 7 === 0; }).map(function(x) { return x * x; }).reduce(function(a, b) { return a + b; }, 0); \
     print(r, range(5).reverse().join(''), range(10).slice(2, 5).concat(range(2)).indexOf(1), range(100).some(function(x) { return x > 98; }), range(20).filter(function(x) { return x & 1; }).join('').length);",
    "function Stack() { this.items = []; } Stack.prototype.push = function(x) { this.items.push(x); return this; }; Stack.prototype.pop = function() { return this.items.pop(); }; \
     Object.defineProperty(Stack.prototype, 'size', {get() { return this.items.length; }}); var s = new Stack().push(1).push(2).push(3); print(s.size, s.pop(), s.size, Object.keys(s), s.hasOwnProperty('size'), 'size' in s); \
     var q = []; for (var i = 0; i < 2000; i++) q.push({id: i}); var total = 0; while (q.length) { var item = i % 2 ? q.shift() : q.pop(); total += item.id; i++; } print(total, q.length);",
    "var words = ['pear', 'fig', 'apple', 'kiwi', 'fig']; var counts = {}; words.forEach(function(w) { counts[w] = (counts[w] || 0) + 1; }); var keys = Object.keys(counts).sort(); \
     print(keys.join(), keys.map(function(k) { return k + '=' + counts[k]; }).join('&'), Object.entries(counts).filter(function(e) { return e[1] > 1; })[0][0], Object.values(counts).reduce(function(a, b) { return a + b; }), \
     words.indexOf('fig'), words.lastIndexOf('fig'), words.slice().sort(function(a, b) { return a.length - b.length; }).join());",
    // What every function inherits and may not be asked: `caller` and `arguments` are one function that throws.
    "function t(label, f) { try { print(label, '' + f()); } catch (e) { print(label, 'threw', e instanceof TypeError); } } function sloppy() {} function strict() { 'use strict'; } \
     t('sloppy.caller', function() { return sloppy.caller; }); t('sloppy.arguments', function() { return sloppy.arguments; }); t('strict.caller', function() { return strict.caller; }); \
     t('strict.arguments', function() { return strict.arguments; }); t('bound.caller', function() { return sloppy.bind(null).caller; }); t('arrow.caller', function() { return (() => 1).caller; }); \
     t('set sloppy.caller', function() { sloppy.caller = 1; return sloppy.caller; }); t('set strict.arguments', function() { strict.arguments = 1; return 'no throw'; }); \
     t('native.caller', function() { return [].push.caller; }); t('proto.caller', function() { return Function.prototype.caller; }); \
     var d = Object.getOwnPropertyDescriptor(Function.prototype, 'caller'), a = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments'); \
     print(typeof d.get, d.get === d.set, d.enumerable, d.configurable, d.get === a.get, a.get === a.set, a.enumerable, a.configurable); \
     print(Object.isFrozen(d.get), Object.isExtensible(d.get), d.get.name === '', d.get.length, Object.getOwnPropertyNames(d.get).sort().join(), Object.getPrototypeOf(d.get) === Function.prototype); \
     var ld = Object.getOwnPropertyDescriptor(d.get, 'length'), nd = Object.getOwnPropertyDescriptor(d.get, 'name'); print(ld.writable, ld.configurable, ld.enumerable, nd.writable, nd.configurable, nd.value === ''); \
     print(sloppy.hasOwnProperty('caller'), strict.hasOwnProperty('caller'), sloppy.hasOwnProperty('arguments'), 'caller' in sloppy, 'arguments' in strict); \
     try { d.get(); } catch (e) { print(e instanceof TypeError, e.constructor === TypeError); } try { new d.get(); } catch (e) { print(e instanceof TypeError); } \
     try { d.get.call(1, 2); } catch (e) { print(e instanceof TypeError); }",
    // The names every built object owns are the fork's, whether built or only marked.
    "function names(label, o) { print(label + ': ' + Object.getOwnPropertyNames(o).sort().join()); } names('Object', Object); names('Object.prototype', Object.prototype); \
     names('Function.prototype', Function.prototype); names('Error', Error); names('Error.prototype', Error.prototype); names('TypeError', TypeError); names('TypeError.prototype', TypeError.prototype); \
     names('RangeError', RangeError); names('EvalError.prototype', EvalError.prototype); names('Array', Array); names('Array.prototype', Array.prototype); names('fn', function f(a, b) {}); \
     names('strict fn', function() { 'use strict'; }); names('arrow', () => 1); names('bound', (function() {}).bind(null)); names('error', new Error('m')); names('array', [1]); \
     names('method', {m() {}}.m); names('getter', Object.getOwnPropertyDescriptor({get g() { return 1; }}, 'g').get); names('native', [].push); names('object', {});",
    "print(Error.isError(new Error('a')), Error.isError(new TypeError), Error.isError(Object.create(Error.prototype)), Error.isError({}), Error.isError(), Error.isError(1), Error.isError('Error'), \
     Error.isError(Error), Error.isError(null), Error.isError.length, Error.isError.name, Error.hasOwnProperty('isError'), TypeError.hasOwnProperty('isError'), TypeError.isError(new Error)); \
     var d = Object.getOwnPropertyDescriptor(Error, 'isError'); print(d.writable, d.enumerable, d.configurable); function Sub() {} Sub.prototype = new Error; print(Error.isError(new Sub)); \
     try { new Error.isError(1); } catch (e) { print(e instanceof TypeError); }",
];

#[test]
fn builtins_answer_as_the_fork_does() {
    same(BUILTINS.iter().map(|p| (*p).to_owned()).collect());
}

/// The `arguments` object: what it is, when it shares its elements with the parameters, and what the name means.
const ARGUMENTS: &[&str] = &[
    // What it is.
    "function f(a, b) { return arguments.length + ':' + arguments[0] + ':' + arguments[1] + ':' + arguments[2]; } print(f(), f(1), f(1, 2), f(1, 2, 3), f.length);",
    "function f() { return arguments; } var a = f(1, 2); print(typeof a, Object.prototype.toString.call(a), '' + a, Object.getPrototypeOf(a) === Object.prototype, Array.isArray(a), a.constructor === Object);",
    "function f(x) { return arguments; } var a = f(7, 8); print(Object.getOwnPropertyNames(a), Object.keys(a)); ['0', '1', 'length', 'callee'].forEach(function (k) { var d = Object.getOwnPropertyDescriptor(a, k); print(k, d.value === f ? 'f' : d.value, d.writable, d.enumerable, d.configurable, 'get' in d); });",
    "function f(a) { return arguments.hasOwnProperty('0') + ':' + (1 in arguments) + ':' + ('length' in arguments) + ':' + arguments.propertyIsEnumerable('length') + ':' + arguments.propertyIsEnumerable('0') + ':' + arguments.propertyIsEnumerable('callee'); } print(f(1), f());",
    "function f(a) { return arguments.length + ':' + arguments[9] + ':' + arguments['3'] + ':' + a; } print(f(0, 1, 2, 3, 4, 5, 6, 7, 8, 9));",
    "function f() { function g() { return arguments.length; } return arguments.length + ':' + g(1, 2, 3); } print(f(1));",
    "var o = {m(a) { return arguments.length; }, get g() { return arguments.length; }, set s(v) { print(arguments.length, arguments[0]); }}; print(o.m(1, 2), o.g); o.s = 5; function C() { this.n = arguments.length; } print(new C(1, 2, 3).n);",
    "print((function (n) { return n < 2 ? 1 : n * arguments.callee(n - 1); })(5));",
    "function f() { return Array.prototype.slice.call(arguments, 1) + '|' + Array.prototype.join.call(arguments, '-') + '|' + Array.prototype.map.call(arguments, function (v) { return v * 2; }); } print(f(1, 2, 3));",
    "function f() { arguments.length = 1; var a = Array.prototype.slice.call(arguments); delete arguments.length; return a.length + ':' + arguments.length + ':' + arguments[1] + ':' + Object.getOwnPropertyNames(arguments); } print(f(4, 5));",
    "function f() { arguments[5] = 1; arguments.x = 2; return arguments.length + ':' + Object.keys(arguments) + ':' + Object.getOwnPropertyNames(arguments); } print(f(1));",
    // Strict code, and parameters that are not plain names: nothing is shared, and `callee` throws.
    "function f(a) { 'use strict'; a = 2; var x = arguments[0]; arguments[0] = 3; return x + ':' + a + ':' + arguments[0]; } print(f(1));",
    "function f() { 'use strict'; return arguments; } var a = f(1); var d = Object.getOwnPropertyDescriptor(a, 'callee'); var t = Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get; print(typeof d.get, d.get === d.set, d.get === t, d.enumerable, d.configurable, 'value' in d, Object.getOwnPropertyNames(a)); try { a.callee; } catch (e) { print(e.name); } try { a.callee = 1; } catch (e) { print(e.name); } print(delete a.callee, a.hasOwnProperty('callee')); try { Object.defineProperty(a, 'callee', {value: 1}); } catch (e) { print(e.name); }",
    "function f(a, b = 5) { a = 2; arguments[0] = 9; return a + ':' + arguments[0] + ':' + arguments.length + ':' + b; } print(f(1), f(1, 2));",
    "function g(a = 1) { var d = Object.getOwnPropertyDescriptor(arguments, 'callee'); return (d.get === Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get) + ':' + d.configurable; } print(g());",
    "'use strict'; function f(a) { arguments[0] = 2; return a; } print(f(1)); var g = function () { return arguments.length; }; print(g(1, 2));",
    // Sloppy code with plain parameters: an argument and its parameter are one variable, both ways.
    "function f(a, b) { a = 10; print(arguments[0], arguments[1], arguments.length); arguments[1] = 20; print(a, b); arguments[2] = 30; print(arguments[2], arguments.length); return arguments; } var r = f(1); print(r[0], r[1], r.length); f(1, 2, 3);",
    "function f(a) { a = 3; var d = Object.getOwnPropertyDescriptor(arguments, '0'); return d.value + ':' + d.writable + ':' + d.enumerable + ':' + d.configurable; } print(f(1));",
    "function f(a, b) { a = 'x'; return Object.values(arguments) + '|' + Object.assign({}, arguments)[0] + '|' + Object.entries(arguments)[0][1] + '|' + Array.prototype.slice.call(arguments); } print(f(1, 2));",
    "function f(a, a) { a = 5; var x = arguments[0] + ':' + arguments[1]; arguments[0] = 8; arguments[1] = 9; return x + ':' + a; } print(f(1, 2), f(1));",
    "function f(a) { return [arguments, function () { return a; }, function (v) { a = v; }]; } var t = f(1); t[0][0] = 2; print(t[1]()); t[2](3); print(t[0][0]); var u = f(7); print(u[0][0], t[0][0]);",
    "function f(a) { a++; ++arguments[0]; a += 1; arguments[0] *= 2; return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { var o = Object.create(arguments); o[0] = 5; return a + ':' + arguments[0] + ':' + o[0] + ':' + o.hasOwnProperty('0'); } print(f(1));",
    "function f(a, b) { var g = function (x) { x[0] = 'p'; x[1] = 'q'; }; g(arguments); return a + ':' + b; } print(f(1), f(1, 2));",
    "function f(a) { var a; return arguments[0] + ':' + a; } print(f(1)); function g(a) { var a = 2; return arguments[0]; } print(g(1)); function h(a) { function a() {} return typeof arguments[0]; } print(h(1));",
    // What ends the sharing.
    "function f(a) { delete arguments[0]; a = 2; var x = arguments[0]; arguments[0] = 5; return a + ':' + x + ':' + arguments[0] + ':' + ('0' in arguments); } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {value: 7}); var x = a; a = 8; return x + ':' + arguments[0]; } print(f(1));",
    "function f(a) { a = 5; Object.defineProperty(arguments, '0', {writable: false}); a = 6; var d = Object.getOwnPropertyDescriptor(arguments, '0'); arguments[0] = 7; return d.value + ':' + d.writable + ':' + a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {value: 9, writable: false}); var x = a; a = 1; return x + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {get: function () { return 'g'; }, configurable: true}); a = 3; return arguments[0] + ':' + a; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {enumerable: false}); a = 4; arguments[0] = arguments[0] + 1; return arguments[0] + ':' + a + ':' + Object.keys(arguments).length; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {configurable: false}); a = 4; print(delete arguments[0], arguments[0]); arguments[0] = 6; return a; } print(f(1));",
    "function f(a) { Object.freeze(arguments); a = 2; arguments[0] = 3; return arguments[0] + ':' + a + ':' + Object.isFrozen(arguments); } print(f(1));",
    "function f(a) { Object.seal(arguments); a = 2; var x = arguments[0]; arguments[0] = 3; return x + ':' + a + ':' + Object.isSealed(arguments) + ':' + Object.isFrozen(arguments); } print(f(1));",
    "function f(a) { Object.preventExtensions(arguments); arguments[1] = 1; a = 2; return arguments[0] + ':' + arguments[1] + ':' + Object.isExtensible(arguments); } print(f(1));",
    "function f() { var s = Object.isSealed(arguments); delete arguments.length; delete arguments.callee; Object.preventExtensions(arguments); return s + ':' + Object.isSealed(arguments) + ':' + Object.isFrozen(arguments) + ':' + Object.getOwnPropertyNames(arguments).length; } print(f());",
    "function f() { 'use strict'; delete arguments.length; Object.preventExtensions(arguments); var s = Object.isSealed(arguments); Object.freeze(arguments); return s + ':' + Object.isFrozen(arguments); } print(f());",
    // The name.
    "function f() { var g = () => arguments[0] + arguments.length; return g(9, 9, 9); } print(f(1, 2)); var h = function () { return (() => () => arguments.length)()(); }; print(h(1, 2, 3));",
    "function f() { var arguments; return typeof arguments + arguments.length; } print(f(1, 2)); function g() { var arguments = 5; return arguments; } print(g(1)); function h(arguments) { return arguments; } print(h(3));",
    "function f() { function arguments() {} return typeof arguments; } print(f()); function g() { try { arguments; } catch (e) { return e.name; } let arguments = 1; } print(g()); function h() { arguments = 1; return arguments; } print(h(5));",
    "function h(a = arguments.length) { function arguments() {} return a + ':' + typeof arguments; } print(h(1, 2), h()); function k(a = 1) { return arguments.length + ':' + typeof arguments; } print(k(5, 6));",
    "try { arguments; } catch (e) { print(e.name); } print(typeof arguments); var k = () => typeof arguments; print(k());",
    "function f() { return function () { return arguments[0]; }; } print(f(1)(2)); function g(a) { arguments[0] = 2; return function () { return a; }; } print(g(1)());",
    "function f(a) { 'use strict'; return () => { a = 5; return arguments[0]; }; } print(f(1)()); function g(a) { return () => { a = 5; return arguments[0]; }; } print(g(1)());",
    "function f() { var d = Object.getOwnPropertyDescriptors(arguments); return Object.keys(d) + ':' + d.length.value; } print(f(1));",
    // Through the library, and through other syntax.
    "print((function arguments() { return typeof arguments + arguments.length; })(1));",
    "var f = function g(a) { g = 1; arguments[0] = 2; return a + typeof g; }; print(f(1));",
    "function g(a, b) { return a + b; } function f() { return g.apply(null, arguments) + ':' + g.call.apply(g, arguments); } print(f(1, 2));",
    "function f() { var s = 0; for (var i = 0; i < arguments.length; i++) s += arguments[i]; return s; } print(f(1, 2, 3), f());",
    "function f(a) { Object.defineProperty(arguments, '0', {get: function () { return 9; }, configurable: true}); Object.defineProperty(arguments, '0', {value: 1, writable: true}); a = 5; arguments[0] = 6; return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {writable: false}); try { (function () { 'use strict'; })(); arguments[0] = 2; } catch (e) { return e.name; } return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Array.prototype.reverse.call(arguments); return a + ':' + arguments[0] + ':' + arguments[1]; } print(f(1, 2));",
    "function f(a, b) { Array.prototype.push.call(arguments, 9); return arguments.length + ':' + arguments[2] + ':' + b; } print(f(1, 2), f(1));",
    "function f(a) { Object.assign(arguments, {0: 'x', length: 5}); return a + ':' + arguments.length; } print(f(1));",
    "function f(a) { Object.defineProperties(arguments, {0: {value: 7}, 1: {value: 8, configurable: true}}); return a + ':' + arguments[1] + ':' + arguments.length; } print(f(1));",
    "var o = {get g() { return arguments.length + typeof arguments.callee; }}; print(o.g);",
    "function f(a) { arguments[0] = arguments; return a === arguments; } print(f(1));",
    "function C(a) { arguments[0] = 5; this.a = a; this.n = arguments.length; } var c = new C(1, 2); print(c.a, c.n);",
    "function f(a) { return [a, arguments[0]]; } print(f.call(null, 1), f.apply(null, [2]), f.bind(null, 3)());",
    "function f(a) { try { throw 1; } catch (arguments) { return typeof arguments + a; } } print(f(2));",
    "function f(a) { try { throw 1; } catch (e) { arguments[0] = e; } return a; } print(f(2));",
    "function f(a) { for (var i = 0; i < 3; i++) { arguments[0] += i; } return a; } print(f(10));",
    // Three deliberate breakages got past the programs above: an arrow function given an object of its own, a
    // definition that fails and changes the parameter all the same, and an element created by the library
    // (`Array.of` into the object) that does not reach the parameter.
    "var f = (a = 1) => { var arguments; return typeof arguments; }; print(f()); var g = (a = 1) => { var arguments = 5; return arguments; }; print(g()); function h() { return ((a = 1) => { var arguments; return typeof arguments; })(); } print(h(1, 2));",
    "function f(a) { Object.defineProperty(arguments, '0', {configurable: false}); try { Object.defineProperty(arguments, '0', {enumerable: false, value: 9}); } catch (e) { print(e.name); } return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { 'use strict'; Object.freeze(arguments); return Object.isFrozen(arguments); } function g(a) { Object.defineProperty(arguments, '0', {configurable: false}); try { Object.defineProperty(arguments, '0', {get: function () { return 3; }}); } catch (e) { print(e.name); } a = 7; return a + ':' + arguments[0]; } print(f(1), g(1));",
    "function f(a, b) { var args = arguments; Array.of.call(function () { return args; }, 9); return a + ':' + b + ':' + arguments[0] + ':' + arguments.length; } print(f(1, 2));",
    "function f(a) { var args = arguments; Object.defineProperty(args, '0', {configurable: false}); try { Array.of.call(function () { return args; }, 9, 8); } catch (e) { print(e.name); } return a + ':' + arguments[0] + ':' + arguments[1]; } print(f(1));",
];

#[test]
fn the_arguments_object_answers_as_the_fork_does() {
    same(ARGUMENTS.iter().map(|p| (*p).to_owned()).collect());
}

/// The fork is wrong here too (a `ReferenceError`, a `TypeError`, `undefined`), so the pin is what Chrome for Testing
/// 148.0.7778.216 printed: beside default expressions a body `var arguments` is a new variable that starts as the
/// arguments object.
#[test]
fn a_var_named_arguments_beside_a_default_answers_as_v8_does() {
    let got = on_script_thread(|| {
        let source = "function f(a = arguments.length) { var arguments = 7; return a + ':' + arguments; } print(f(), f(undefined, 1)); \
            function g(a = 1) { var arguments; return arguments.length; } print(g(5, 6)); \
            function m(a = 1) { var b = arguments; var arguments; return typeof b + typeof arguments + (b === arguments); } print(m());";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("0:7 2:7\n2\nobjectobjecttrue\n# ok\n"));
}

/// `for (key in object)`: the keys and their order, what a change during the loop does, what the key is given to,
/// and leaving early. The loop follows the language's own iterator, as the fork does.
const FOR_IN: &[&str] = &[
    // The keys, in order: indices, then names as added; then each prototype's that nothing nearer has.
    "var o = {b: 1, a: 2, 1: 'x', 0: 'y'}; var s = []; for (var k in o) s.push(k + ':' + typeof k); print(s);",
    "var o = {}; o[10] = 1; o[2] = 1; o.b = 1; o[-1] = 1; o['01'] = 1; o[4294967295] = 1; o[4294967294] = 1; var s = []; for (var k in o) s.push(k); print(s);",
    "var p = {a: 1, b: 2}; var o = Object.create(p); o.b = 3; o.c = 4; var s = []; for (var k in o) s.push(k + '=' + o[k]); print(s);",
    "var p = {a: 1, z: 1}; var o = Object.create(p); Object.defineProperty(o, 'a', {value: 1, enumerable: false}); var s = []; for (var k in o) s.push(k); print(s);",
    "var p = [5, 6]; var o = Object.create(p); o[1] = 'x'; var q = Object.create(o); q.w = 1; var r = []; for (var k in q) r.push(k); print(r);",
    "var a = [1, , 3]; a.x = 1; var s = []; for (var i in a) s.push(i); print(s); Array.prototype.zz = 1; Object.prototype.yy = 1; for (var i in [7]) s.push(i); delete Array.prototype.zz; delete Object.prototype.yy; print(s);",
    "var s = []; for (var k in 'ab') s.push(k); for (var k in 5) s.push(k); for (k in true) s.push(k); var w = Object('cd'); w.x = 1; w[5] = 1; for (var k in w) s.push(k); print(s);",
    "for (var k in null) print('x'); for (var k in undefined) print('y'); print(k); for (var k in {}) print('z'); print(k);",
    "function f() { var s = []; for (var k in arguments) s.push(k); return s; } print(f(7, 8)); function g() {} g.p = 1; for (var k in g) print(k); for (var k in new Error('x')) print(k); for (var k in Object.prototype) print(k); print('end');",
    "var z1 = 1; function z2() {} z3 = 2; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    "var o = {}; for (var i = 0; i < 300; i++) o['k' + i] = i; var n = 0; var c = 0; for (var k in o) { n += o[k]; c++; } print(n, c);",
    // What changes while the loop runs.
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); delete o.b; }",
    "var o = {a: 1}; var n = 0; for (var k in o) { o['x' + n++] = 1; print(k); } print(Object.keys(o));",
    "var o = {a: 1, b: 2}; for (var k in o) { print(k); if (k === 'a') { delete o.b; o.b = 3; } }",
    "var p = {x: 1}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); p.y = 2; delete p.x; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); Object.defineProperty(o, 'b', {enumerable: false}); } var q = {a: 1}; Object.defineProperty(q, 'b', {value: 2, enumerable: false, configurable: true}); for (var k in q) { print(k); Object.defineProperty(q, 'b', {enumerable: true}); }",
    "var a = {x: 1}; var b = {y: 2}; var o = Object.create(a); o.q = 1; for (var k in o) { print(k); Object.setPrototypeOf(o, b); }",
    "var p = {a: 1}; var o = Object.create(p); o.b = 1; for (var k in o) { print(k); o.a = 2; } var p2 = {a: 1}; var o2 = Object.create(p2); o2.b = 1; for (var k in o2) { print(k); Object.defineProperty(o2, 'a', {value: 1, enumerable: false}); }",
    "var a = [1, 2, 3]; var s = []; for (var i in a) { s.push(i); a.length = 1; } print(s); var b = [1]; for (var i in b) { s.push(i); b.push(9); if (s.length > 9) break; } print(s);",
    "for (var k in {a: 1, b: 2}) { print(k); k = 'z'; } print(k);",
    // What the key is given to.
    "var fs = []; for (var k in {a: 1, b: 2}) fs.push(function () { return k; }); print(fs[0](), fs[1]());",
    "var fs = []; for (let k in {a: 1, b: 2}) fs.push(function () { return k; }); print(fs[0](), fs[1]()); for (const k in {c: 1}) { print(k); } try { for (const k in {a: 1}) { k = 1; } } catch (e) { print(e.name); }",
    "var fs = []; for (let k in {a: 1, b: 2, c: 3}) { if (k === 'b') continue; fs.push(() => k); k += '!'; } print(fs.map(function (f) { return f(); }));",
    "try { for (let k in k) {} } catch (e) { print(e.name); } try { for (let k in {a: 1}) { (function () { return k; })(); let z = k; print(z); } } catch (e) { print(e.name); } var k = 'outer'; for (let k in {i: 1}) {} print(k);",
    "try { for (let q in (function () { return q; })()) {} } catch (e) { print(e.name); } try { for (const q in [q]) {} } catch (e) { print(e.name); }",
    "var t = {}; for (t.x in {a: 1, b: 2}) {} print(t.x); var arr = []; var i = 0; for (arr[i++] in {p: 1, q: 2}) {} print(arr, i);",
    "var log = []; function t() { log.push('target'); return {a: 1}; } var o = {}; for (o[(log.push('lhs'), 'k')] in t()) log.push('body'); print(log, o.k);",
    "var o = {set x(v) { print('set', v); }}; for (o.x in {a: 1, b: 2}) {} var n = null; try { for (n.x in {a: 1}) {} } catch (e) { print(e.name); } for (n.x in {}) {} print('untouched');",
    "for (g1 in {a: 1}) {} print(g1); const c = 1; try { for (c in {a: 1}) {} } catch (e) { print(e.name); }",
    "for (var k = 5 in {}) {} print(k); for (var j = (print('init'), 1) in {a: 1}) {} print(j);",
    "function f(o) { for (var k in o) { var inner = k; } return [k, inner]; } print(f({a: 1, b: 2}), f({}));",
    // Leaving early.
    "var s = ''; outer: for (var a in {x: 1, y: 2, z: 3}) { for (var b in {p: 1, q: 2}) { if (b === 'q') continue outer; if (a === 'z') break outer; s += a + b; } } print(s);",
    "function f(o) { for (var k in o) { try { return k; } finally { print('fin'); } } return 'none'; } print(f({a: 1}), f({}));",
    "var k; try { for (k in {a: 1, b: 2}) { throw k; } } catch (e) { print(e, k); } var n = 0; for (var k in {a: 1, b: 2, c: 3}) { try { if (k === 'b') continue; n++; } finally { n += 10; } } print(n);",
    "function f() { for (var k in {a: 1, b: 2}) { for (var j in {c: 1}) { if (k === 'b') return k + j; } } } print(f()); var s = []; for (var k in {a: 1, b: 2}) { switch (k) { case 'a': continue; default: s.push(k); } } print(s);",
    "var s = []; for (var k in {a: 1}) for (var j in {b: 1}) for (var i in 'xy') s.push(k + j + i); print(s); var d = 0; for (var k in {a: 1}) do { d++; if (d > 2) break; } while (true); print(d);",
    "'use strict'; var s = []; for (let k in {a: 1, b: 2}) { let v = k + '!'; s.push(() => v); } print(s[0](), s[1]()); for (var k in [1, 2]) s.push(k); print(s.length);",
    "var o = {a: 1, b: 2}; var g = {get a() { delete o.b; return 1; }}; for (var k in o) { g.a; print(k); }",
    "var p = {}; Object.defineProperty(p, 'h', {get: function () { return 1; }, enumerable: true}); var o = Object.create(p); for (var k in o) print(k, o[k]); var f = Object.freeze({a: 1}); for (var k in f) print(k);",
    // More of the same, found while building it.
    "var o = {a: {b: {c: 1}}}; function walk(x, d) { for (var k in x) { print(d + k); if (typeof x[k] === 'object') walk(x[k], d + ' '); } } walk(o, '');",
    "var r = []; for (var k in Object.create({p: 1}, {q: {value: 1, enumerable: true}, h: {value: 1}})) r.push(k); print(r);",
    "var o = Object.create(null); o.x = 1; o.y = 2; var r = []; for (var k in o) r.push(k); print(r);",
    "var a = []; a[5] = 1; a[1] = 1; a.length = 10; var r = []; for (var i in a) r.push(i); print(r);",
    "function f(a, b) { var r = []; for (var k in arguments) { r.push(k + '=' + arguments[k]); a = 'z'; } return r; } print(f(1, 2));",
    "var o = {a: 1, b: 2, c: 3}; var seen = []; for (var k in o) { seen.push(k); if (k === 'a') { delete o.c; o.c = 9; delete o.b; } } print(seen);",
    "var p = {b: 1}; var o = Object.create(p); o.a = 1; o.b = 2; for (var k in o) { print(k); delete o.b; }",
    "(function () { var o = {a: 1, b: 2}; var r = []; for (let k in o) { r.push(function () { return k; }); if (k === 'a') continue; break; } print(r.length, r[0](), r[1]()); })();",
];

#[test]
fn for_in_answers_as_the_fork_does() {
    same(FOR_IN.iter().map(|p| (*p).to_owned()).collect());
}

/// The `name` of a function made by a literal's method, accessor or property. Chrome for Testing 148.0.7778.216
/// answers all eight the same.
const FUNCTION_NAMES: &[&str] = &[
    "var o = { get x() { return 1; }, set x(v) {}, m() {}, ['c' + 1]() {}, get ['d' + 1]() { return 1; }, f: function () {}, g: function named() {}, a: () => 1, 5() {}, 'q r'() {} }; var d = Object.getOwnPropertyDescriptor(o, 'x'); print(d.get.name, '|', d.set.name, '|', o.m.name, '|', o.c1.name, '|', Object.getOwnPropertyDescriptor(o, 'd1').get.name, '|', o.f.name, '|', o.g.name, '|', o.a.name, '|', o[5].name, '|', o['q r'].name);",
    "var f = function () {}; var g = () => 1; let h = function () {}; const i = function inner() {}; var j; j = function () {}; var k = (function () {}); var l = [function () {}][0]; print(f.name, '|', g.name, '|', h.name, '|', i.name, '|', j.name, '|', k.name, '|', l.name === '');",
    "var o = {}; o.p = function () {}; o['q'] = function () {}; var a; a ||= function () {}; var b = null; b ??= () => 1; print(o.p.name === '', o.q.name === '', a.name, b.name);",
    "var k = 'key'; var o = { [k]: function () {}, [k + 2]: () => 1 }; print(o.key.name, o.key2.name);",
    "var s = 'k'; var o = { [s]() {}, get [s + 1]() { return 1; }, set [s + 1](v) {}, [s + 2]: function () {}, [s + 3]: () => 1, [s + 4]: function own() {}, [s + 5]: (function () {}), 1.5() {}, [7]: function () {}, ['']: function () {}, get ''() { return 1; } }; var d = Object.getOwnPropertyDescriptor(o, 'k1'); var e = Object.getOwnPropertyDescriptor(o, ''); print([o.k.name, d.get.name, d.set.name, o.k2.name, o.k3.name, o.k4.name, o.k5.name, o[1.5].name, o[7].name, e.get.name].join('|'));",
    "var o = { get a() { return 1; }, set b(v) {} }; var g = Object.getOwnPropertyDescriptor(o, 'a').get; var s = Object.getOwnPropertyDescriptor(o, 'b').set; var d = Object.getOwnPropertyDescriptor(g, 'name'); print(g.name, s.name, d.writable, d.enumerable, d.configurable, g.length, s.length, Object.getOwnPropertyNames(g).join(' '), typeof g.prototype);",
    "var n = 0; var o = { [(n++, 'a')]: function () { return n; }, [{toString: function () { n += 10; return 'b'; }}]: function () {} }; print(o.a.name, o.b.name, n, o.a());",
    "var f = function () {}; var o = { [1 + 1]: f, x: f }; print(f.name, o[2].name);",
    // A name given when the code runs can be configured and nothing else. (Found by a deliberate breakage.)
    "var k = 'a'; var o = { [k]: function () {}, [k + 'b']: () => 1, get [k + 'c']() { return 1; } }; var d = Object.getOwnPropertyDescriptor(o.a, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); for (var n in o.ab) print('listed', n); print(Object.keys(o.ab).length, Object.getOwnPropertyNames(o.ab).join()); o.ab.name = 'other'; print(o.ab.name); d = Object.getOwnPropertyDescriptor(Object.getOwnPropertyDescriptor(o, 'ac').get, 'name'); print(d.value, d.writable, d.enumerable, d.configurable);",
    "var k = 'm'; class A { static [k]() {} [k + 'n']() {} static [k + 'f'] = function () {}; } var d = Object.getOwnPropertyDescriptor(A.m, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(A.prototype.mn, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(A.mf, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); var B = { [k]: class {} }[k]; d = Object.getOwnPropertyDescriptor(B, 'name'); print(d.value, d.writable, d.enumerable, d.configurable, Object.keys(B).length);",
];

#[test]
fn a_function_in_a_literal_is_named_as_the_fork_names_it() {
    same(FUNCTION_NAMES.iter().map(|p| (*p).to_owned()).collect());
}

/// `new.target`: in a function called and constructed, in arrow functions inside it, in default parameters, through
/// a bound function and through native code that constructs. Chrome for Testing 148.0.7778.216 answers all of
/// these as the fork does.
const NEW_TARGET: &[&str] = &[
    "function F() { this.t = new.target; } var a = new F(); var b = {}; F.call(b); print(a.t === F, b.t, typeof a.t, a.t.name, a.t.prototype === Object.getPrototypeOf(a));",
    "function F() { return typeof new.target; } print(F(), F.call(1), F.apply(null, []), typeof new F());",
    "function F() { var arrow = () => new.target; return arrow(); } print(F(), new F() === F, (function () { return (() => (() => new.target)())(); })());",
    "function F() { this.inner = (function () { return new.target; })(); this.outer = new.target === F; } var o = new F(); print(o.inner, o.outer);",
    "function F(a = new.target, b = (() => new.target)()) { this.a = a; this.b = b; } var o = new F(); var p = {}; F.call(p); print(o.a === F, o.b === F, p.a, p.b);",
    "function F(a, b) { return [new.target === F, arguments.length, a, b, typeof arguments]; } print(new F(1, 2).join(), F(1).join());",
    "function F() { this.t = new.target; } var B = F.bind(null); var o = new B(); print(o.t === F, o.t === B, o instanceof F, o instanceof B); var BB = B.bind(1, 2); print(new BB().t === F);",
    "function F() { if (!new.target) return new F(); this.made = true; } print(F().made, new F().made, F() instanceof F);",
    "function F() { this.t = new.target; } var made = Array.of.call(F, 1, 2); print(made.t === F, made.length, made[0], made[1], made instanceof F);",
    "function Outer() { function Inner() { return new.target; } this.a = Inner(); this.b = new Inner() instanceof Inner; this.c = (() => new.target === Outer)(); } var o = new Outer(); print(o.a, o.b, o.c);",
    "var o = { m() { return new.target; }, get g() { return new.target; }, f: function () { return new.target; } }; print(o.m(), o.g, o.f(), new o.f() instanceof o.f); try { new o.m(); } catch (e) { print(e.name); }",
    "function F() { 'use strict'; var t = new.target; t = 5; return [t, new.target === F]; } print(new F().join(), F().join());",
    "function F() { var x = new.target; try { throw 1; } catch (e) { return (function () { return [x === F, new.target === undefined]; })(); } finally { x = null; } } print(new F().join(), F().join());",
    "function F() { this.n = 0; for (var i = 0; i < 3; i++) { if (new.target) this.n++; } var g = function () { return [].map.call([1, 2], () => new.target); }; this.inner = g(); } var o = new F(); print(o.n, o.inner.join('|') === '|');",
];

#[test]
fn new_target_answers_as_the_fork_does() {
    same(NEW_TARGET.iter().map(|p| (*p).to_owned()).collect());
}

/// Classes without `extends`: declarations and expressions, the constructor, methods, accessors and static members,
/// computed keys, the two bindings of the name, fields, static fields and static blocks, and what a class is named.
/// Chrome for Testing 148.0.7778.216 answers all of these as the fork does.
const CLASSES: &[&str] = &[
    "class A { constructor(x) { this.x = x; } get() { return this.x; } } var a = new A(3); print(typeof A, a.x, a.get(), a instanceof A, a.constructor === A, A.prototype.constructor === A, Object.getPrototypeOf(a) === A.prototype, Object.getPrototypeOf(A) === Function.prototype, A.name, A.length);",
    "class A { m() {} } try { A(); } catch (e) { print(e.name); } try { A.call({}); } catch (e) { print(e.name); } try { A.apply(new A(), []); } catch (e) { print(e.name); } try { new A.prototype.m(); } catch (e) { print(e.name); } var B = A.bind(null); try { B(); } catch (e) { print(e.name); } print(new B() instanceof A);",
    "class A { constructor(a, b) {} m(x) {} static s(x, y, z) {} get g() { return 1; } set g(v) {} } var names = Object.getOwnPropertyNames; print(names(A).join(), '|', names(A.prototype).join(), '|', Object.keys(A).length, Object.keys(A.prototype).length, '|', names(new A()).length); for (var k in new A()) print('seen', k);",
    "class A { m() {} static s() {} get g() { return 1; } } var d = Object.getOwnPropertyDescriptor; var p = d(A, 'prototype'); var m = d(A.prototype, 'm'); var c = d(A.prototype, 'constructor'); var s = d(A, 's'); var g = d(A.prototype, 'g'); print([p.writable, p.enumerable, p.configurable].join(), [m.writable, m.enumerable, m.configurable].join(), [c.writable, c.enumerable, c.configurable].join(), [s.writable, s.enumerable, s.configurable].join(), [typeof g.get, g.set, g.enumerable, g.configurable].join());",
    "class A { m() {} get g() { return 1; } set g(v) {} static s() {} static get t() { return 2; } } var d = Object.getOwnPropertyDescriptor; var g = d(A.prototype, 'g'); print(A.prototype.m.name, g.get.name, g.set.name, A.s.name, d(A, 't').get.name, A.prototype.m.length, g.set.length, typeof A.prototype.m.prototype, typeof A.s.prototype, Object.getOwnPropertyNames(A.prototype.m).join());",
    "class A { static make(x) { return new this(x); } static who() { return this === A; } constructor(x) { this.x = x; } } print(A.make(7).x, A.who(), typeof A.make, 'make' in A.prototype, (0, A.who)());",
    "class A { constructor() { this.v = 1; } get twice() { return this.v * 2; } set twice(x) { this.v = x / 2; } static get kind() { return 'k'; } static set kind(x) { A.last = x; } } var a = new A(); a.twice = 10; A.kind = 'z'; print(a.v, a.twice, A.kind, A.last);",
    "var log = []; var key = function (k) { log.push(k); return k; }; class A { [key('a')]() { return 1; } static [key('b')]() { return 2; } get [key('c')]() { return 3; } [key('d') + 1]() { return 4; } } var a = new A(); print(log.join(), a.a(), A.b(), a.c, a.d1(), a.a.name, A.b.name, Object.getOwnPropertyDescriptor(A.prototype, 'c').get.name, a.d1.name);",
    "var A = class { m() { return 1; } }; var B = class Named { who() { return Named; } }; var b = new B(); print(A.name, B.name, typeof Named, b.who() === B, new A().m(), (class {}).name === '', (class X {}).name);",
    "var B = class Named { set() { Named = 1; } get() { return typeof Named; } }; var b = new B(); try { b.set(); } catch (e) { print(e.name); } print(b.get(), B.name);",
    "class A { set() { A = 5; } } try { new A().set(); } catch (e) { print(e.name); } print(typeof A); A = 7; print(A);",
    "try { new A(); } catch (e) { print(e.name); } class A {} print(typeof A); { try { B; } catch (e) { print(e.name); } class B {} print(typeof B); } print(typeof B);",
    "function f() { try { return typeof C; } catch (e) { return e.name; } class C {} } print(f()); function g() { class C { m() { return 1; } } return new C().m(); } print(g(), typeof C);",
    "class A { m() { return this; } static s() { return this; } } var m = new A().m; var s = A.s; print(m(), s(), (function () { return typeof this; })());",
    "class A { a = 1; b = this.a + 1; c; ['d' + 1] = 4; 'e f' = 5; 6 = 6; } var a = new A(); print(Object.getOwnPropertyNames(a).join(), a.a, a.b, a.c, a.d1, a['e f'], a[6], 'a' in A.prototype, Object.keys(a).length);",
    "class A { x = 1; constructor(y = this.x) { this.order = Object.getOwnPropertyNames(this).join(); this.y = y; this.x = 2; } } var a = new A(); print(a.order, a.x, a.y, Object.getOwnPropertyNames(a).join());",
    "var n = 0; class A { id = ++n; f = () => this.id; g = function () { return this; }; } var a = new A(); var b = new A(); var f = a.f; var g = a.g; print(a.id, b.id, f(), b.f(), g(), a.f.name, a.g.name, a.f === b.f);",
    "var log = []; class A { [(log.push('k1'), 'p')] = log.push('v1'); static [(log.push('k2'), 'q')] = log.push('s'); [(log.push('k3'), 'r')] = log.push('v3'); } print(log.join()); new A(); new A(); print(log.join(), A.q);",
    "class A { static a = 1; static b = this.a + 1; static c = A.b + 1; static f = () => this; static n; } print(A.a, A.b, A.c, A.f() === A, A.n, Object.getOwnPropertyNames(A).join(), Object.keys(A).join());",
    "class A { static count = 0; static { this.count = 5; A.viaName = typeof A; var local = 1; this.local = typeof local; } static after = this.count + 1; static { this.last = A.after; } } print(A.count, A.viaName, A.local, A.after, A.last, typeof local);",
    "class A { set x(v) { print('setter ran'); } } class B { x = 1; } Object.setPrototypeOf(B.prototype, A.prototype); var b = new B(); print(b.x, Object.getOwnPropertyDescriptor(b, 'x').enumerable, Object.getOwnPropertyDescriptor(b, 'x').writable);",
    "class A { constructor() { return { other: 1 }; } } class B { constructor() { return 5; } } class C { constructor() { this.t = new.target === C; } } print(new A().other, new A() instanceof A, new B() instanceof B, new C().t);",
    "class A { m() { return 1; } m() { return 2; } get v() { return 1; } v() { return 3; } static s() { return 1; } static get s() { return 4; } } var a = new A(); print(a.m(), typeof a.v, a.v(), A.s, Object.getOwnPropertyNames(A.prototype).join());",
    "class A { static name = 'own'; } class B { static name() { return 1; } } class C { static length = 9; } class D { static get name() { return 'got'; } } print(A.name, typeof B.name, C.length, D.name, Object.getOwnPropertyNames(A).join(), Object.getOwnPropertyNames(B).join(), Object.getOwnPropertyDescriptor(A, 'name').writable, Object.getOwnPropertyDescriptor(A, 'name').enumerable);",
    "var o = { C: class {}, D: class Inner {}, ['E' + 1]: class {}, F: class { static name = 'mine'; } }; var x; x = class {}; var y = [class {}][0]; print(o.C.name, o.D.name, o.E1.name, o.F.name, x.name, y.name === '', Object.getOwnPropertyNames(y).join());",
    "class A { f = function () {}; a = () => 1; c = class {}; n = function named() {}; ['k' + 1] = function () {}; static s = function () {}; static ['t' + 1] = () => 1; } var a = new A(); print(a.f.name, a.a.name, a.c.name, a.n.name, a.k1.name, A.s.name, A.t1.name);",
    "var made = []; for (var i = 0; i < 3; i++) { made.push(class { static id = i; get() { return i; } }); } print(made[0].id, made[2].id, new made[1]().get(), made[0] === made[1], made[0].prototype === made[1].prototype);",
    "class A { constructor() { this.args = arguments.length; } m() { return arguments[1]; } static s(a, b = a + 1) { return [a, b, arguments.length].join(); } } print(new A(1, 2, 3).args, new A().m(1, 2), A.s(1), A.s(1, 5));",
    "class Counter { count = 0; inc() { this.count++; return this; } static from(n) { var c = new Counter(); c.count = n; return c; } get next() { return this.count + 1; } } var c = Counter.from(5).inc().inc(); print(c.count, c.next, new Counter().inc().count, c instanceof Counter);",
    "class A { 'quoted name'() { return 1; } 42() { return 2; } 1.5() { return 3; } static 'x y'() { return 4; } get 7() { return 5; } } var a = new A(); print(a['quoted name'](), a[42](), a[1.5](), A['x y'](), a[7], a[42].name, Object.getOwnPropertyNames(A.prototype).join());",
    "class A { static make() { return class B { tag() { return [typeof A, typeof B].join(); } }; } } var B = A.make(); print(new B().tag(), B.name, A.make() === B, typeof B.prototype.tag);",
    "class A { constructor() { this.self = () => this; this.t = () => new.target; } } var a = new A(); print(a.self() === a, a.t() === A);",
    "class A { m() { 'use strict'; x_undeclared = 1; } n() { return delete Object.prototype; } } try { new A().m(); } catch (e) { print(e.name); } try { print(new A().n()); } catch (e) { print(e.name); }",
    "class A { static ['proto' + 'type']() {} } print('not reached');",
    "class A { static ['proto' + 'type'] = 1; } print('not reached');",
    "class A { x = 1; static f(o) { return new A(); } } A.prototype.y = 2; var a = new A(); print(a.hasOwnProperty('x'), a.hasOwnProperty('y'), a.y, Object.prototype.toString.call(a), Object.prototype.toString.call(A), '' + (Object.getPrototypeOf(A.prototype) === Object.prototype));",
    "var C = class { static me = this; inner = class { static owner = 1; }; }; print(C.me === C, new C().inner.name, new C().inner === new C().inner);",
    "class A { x = this.y; y = 1; z = (() => this.y)(); } var a = new A(); print(a.x, a.y, a.z, Object.getOwnPropertyNames(a).join());",
    "class A { static x = 1; static { try { undefinedName; } catch (e) { this.caught = e.name; } } static y = (function () { return typeof this; })(); } print(A.x, A.caught, A.y);",
    "class A { constructor() { this.a = 1; } } var a1 = new A(); A.prototype.late = function () { return this.a; }; A.prototype.constructor = null; var a2 = new A(); print(a1.late(), a2.late(), a2.constructor, Object.getPrototypeOf(a2) === A.prototype); A.prototype = {}; print(Object.getPrototypeOf(new A()) === Object.getPrototypeOf(a1));",
    "switch (1) { case 0: class A {} case 1: try { print(typeof A); } catch (e) { print(e.name); } } var f = function () { return class {}; }; print(f().name === '', f() === f());",
    "class A { ['constructor']() { return 'method'; } } var a = new A(); print(typeof A.prototype.constructor, a.constructor(), A.prototype.constructor === A, Object.getOwnPropertyNames(A.prototype).join());",
    "var t = typeof class {}; var u = new (class { v = 8; })().v; var w = (class { static s = 3; }).s; print(t, u, w, new class { constructor(x) { this.x = x; } }(4).x);",
    // Nesting, closures, errors while a class is made, and members that share a name.
    "class Outer { inner = new (class Inner { v = 2; get twice() { return this.v * 2; } })(); static make() { return new Outer().inner.twice; } } print(Outer.make(), new Outer().inner.constructor.name);",
    "var fs = []; for (let i = 0; i < 3; i++) { class K { get() { return i; } static tag = 't' + i; } fs.push(K); } print(fs[0].tag, fs[2].tag, new fs[1]().get(), new fs[2]().get(), fs[0].name);",
    "class Node { constructor(v, next) { this.v = v; this.next = next; } static list(n) { return n === 0 ? null : new Node(n, Node.list(n - 1)); } sum() { return this.v + (this.next ? this.next.sum() : 0); } } print(Node.list(10).sum(), Node.list(3).next.next.v);",
    "var x = class x { static y = x; static z = typeof x; m() { return x; } }; var keep = x; x = 1; print(keep.y === keep, keep.z, new keep().m() === keep, x);",
    "var leak; var r; try { r = class A { static { leak = function () { return A; }; throw new RangeError('stop'); } }; } catch (e) { print(e.name); } print(typeof leak(), leak().name, typeof r);",
    "function F() { this.t = new.target === F; class A { x = new.target; static y = new.target; static { A.z = new.target; } m() { return new.target; } constructor() { this.own = new.target === A; } } var a = new A(); this.r = [a.x, A.y, A.z, a.m(), a.own].join(); } print(new F().t, new F().r);",
    "function f() { class A { [typeof this]() { return 1; } static t = typeof this; u = typeof this; } return Object.getOwnPropertyNames(A.prototype).join() + ' ' + A.t + ' ' + new A().u; } print(f(), f.call(5), f.call('s'));",
    "class A { m() { return 'proto'; } m = 'own'; static s() { return 1; } } var a = new A(); print(a.m, A.prototype.m(), a.hasOwnProperty('m'), delete a.m, a.m());",
    "class A { x = 1; constructor(a, b = a) { this.args = arguments.length; this.t = new.target === A; this.sum = a + b + this.x; } } var a = new A(5); print(a.args, a.t, a.sum, new A(1, 2, 3).args, Object.getOwnPropertyNames(a).join());",
    "function f(a = class { m() { return typeof a; } }) { return new a().m(); } print(f(), f(class { m() { return 'given'; } }));",
    "class A { static { var v = 1; let l = 2; function inner() { return v + l; } class B { static w = inner(); } A.r = B.w; A.arrow = () => this === A; } } print(A.r, A.arrow(), typeof v, typeof inner, typeof B);",
    "class A { a = 1; b = (function () { throw new RangeError('stop'); })(); c = 3; } try { new A(); } catch (e) { print(e.name); } class B { a = 1; constructor() { print(Object.getOwnPropertyNames(this).join()); throw new SyntaxError('ctor'); } } try { new B(); } catch (e) { print(e.name); }",
    "var log = []; var k = function (n) { log.push(n); return n; }; class A { static [k('s1')]() {} [k('f1')] = 1; static [k('sf')] = log.push('init'); [k('m')]() {} static { log.push('block'); } static [k('s2')] = 2; } print(log.join());",
    "'use strict'; class A {} try { A.prototype = {}; } catch (e) { print(e.name); } try { delete A.prototype; } catch (e) { print(e.name); } A.prototype.x = 1; print(new A().x, delete A.name, A.name === '', Object.getOwnPropertyNames(A).join());",
    "class A { static prototype() {} }",
    "class A { constructor() {} constructor() {} }",
    "class A { x = arguments; }",
    "class A { constructor = 1; }",
    "class A { get constructor() { return 1; } }",
    "class A { static { return 1; } }",
    "class A { 1 = 'one'; b = 'b'; 0 = 'zero'; a = 'a'; ['1'] = 'again'; } var a = new A(); print(Object.getOwnPropertyNames(a).join(), a[1], a[0]);",
    "class A { static x = 1; static x = 2; y = 1; y = 2; static get z() { return 1; } static z = 3; } print(A.x, new A().y, A.z, Object.getOwnPropertyDescriptor(A, 'z').writable);",
    "var o = { m() { return class { v = this; static s = this; }; } }; var C = o.m(); var c = new C(); print(c.v === c, C.s === C, typeof o.m);",
    "class A { get x() { return 1; } static get x() { return 2; } static set x(v) { A.set = v; } } var a = new A(); a.x = 5; A.x = 6; print(a.x, A.x, A.set);",
    "class A { f = () => this; static make() { return new this().f; } } var f = A.make(); print(f() instanceof A, f().f === f, typeof f.prototype, f.name);",
    "class A { x = 1; } class B { constructor() { return new A(); } y = 2; } var b = new B(); print(b.x, b.y, b instanceof A, b instanceof B);",
    "class Stack { items = []; push(v) { this.items.push(v); return this; } pop() { return this.items.pop(); } get size() { return this.items.length; } static of() { var s = new Stack(); for (var i = 0; i < arguments.length; i++) s.push(arguments[i]); return s; } } var s = Stack.of(1, 2, 3); print(s.size, s.pop(), s.size, new Stack().items === new Stack().items);",
    "function outer() { var count = 0; return class { inc() { return ++count; } static reset() { count = 0; } }; } var C1 = outer(); var C2 = outer(); new C1().inc(); new C1().inc(); print(new C1().inc(), new C2().inc(), (C1.reset(), new C1().inc()));",
    "'use strict'; var o = Object.freeze({}); try { class A { [(o.x = 1, 'k')]() {} } } catch (e) { print(e.name); } var n = 0; class B { [(n += 1, 'a' + n)]() { return n; } static [(n *= 10, 'b' + n)] = n; [n++] = n; } print(Object.getOwnPropertyNames(B.prototype).join(), B.b10, new B()[10], new B()[10], n);",
    "function f() { var o = Object.freeze({}); class A { m() { o.x = 1; } static s() { return delete o.nothing; } } try { new A().m(); } catch (e) { print(e.name); } print(A.s()); o.x = 2; print(o.x); } f();",
    // A constructor is strict code, and a function inside a member has its own `this`. (Deliberate breakages.)
    "class A { constructor() { try { undeclaredName = 1; } catch (e) { this.e = e.name; } this.t = (function () { return this; })(); } } var a = new A(); print(a.e, typeof undeclaredName, a.t);",
    "class A { x = (function () { return this; })(); y = (function () { return typeof this; }).call('s'); m() { return (function () { return this; })(); } static s = (function () { return this; })(); } var a = new A(); print(a.x, a.y, a.m(), A.s);",
];

#[test]
fn classes_answer_as_the_fork_does() {
    same(CLASSES.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork is wrong about a class, with the answers of Chrome for Testing 148.0.7778.216: a field that reads
/// a static field of its class (the fork prints nothing at all), a class's name used in its own computed key, a
/// binding whose class was never finished, and an anonymous class named after a computed key, whose static members
/// can read the name or replace it.
const CLASSES_AS_CHROME: &[(&str, &str)] = &[
    (
        "var seen = 0; class A { a = A.count++; b = seen++; static count = 10; who = () => A.name + this.a; } var x = new A(); var y = new A(); print(x.a, y.a, x.b, y.b, A.count, x.who(), y.who());",
        "10 11 0 1 12 A10 A11\n# ok\n",
    ),
    (
        "try { class A { [A.x]() {} } } catch (e) { print(e.name); } try { var B = class C { static [C]() {} }; } catch (e) { print(e.name); } try { class D { static x = D.y.z; } } catch (e) { print(e.name); }",
        "ReferenceError\nReferenceError\nTypeError\n# ok\n",
    ),
    (
        "var C = class { static name = (() => 'computed')(); }; var D = class { static n = this.name; }; var E = { k: class { static n = this.name; } }.k; var F = { ['x' + 1]: class { static n = this.name; } }.x1; print(C.name, D.n, E.n, F.n, F.name);",
        "computed D k x1 x1\n# ok\n",
    ),
    (
        "class A { ['a' + 'b'] = function () {}; ['c' + 'd'] = class {}; ['e' + 'f'] = class { static name = 'own'; }; static ['g' + 'h'] = class { static name = 'own'; }; static ['i' + 'j'] = () => 1; } var a = new A(); print(a.ab.name, a.cd.name, a.ef.name, A.gh.name, A.ij.name);",
        "ab cd own own ij\n# ok\n",
    ),
    (
        "'use strict'; var leak; try { class A { static [(leak = function () { return A; }, 'k')] = 1; static [(function () { throw new RangeError('stop'); })()] = 2; } } catch (e) { print(e.name); } try { leak(); } catch (e) { print(e.name); }",
        "RangeError\nReferenceError\n# ok\n",
    ),
];

#[test]
fn classes_answer_as_chrome_does_where_the_fork_is_wrong() {
    for (source, expected) in CLASSES_AS_CHROME {
        let got = on_script_thread(move || SgEngine::new().try_run(source).map(|o| o.render()));
        assert_eq!(got.as_deref(), Ok(*expected), "{source}");
    }
}

/// Classes that extend: `super(...)` and what `this` is before and after it, the constructor a class gets when it
/// writes none, what a constructor may return, `super.name` read, called and assigned, static members inherited,
/// fields, `extends null`, a parent that cannot be one, parents that are plain functions and built-in constructors,
/// and a parent replaced after the class was made. Chrome for Testing 148.0.7778.216 answers all of these as the
/// fork does.
const SUBCLASSES: &[&str] = &[
    "class A { constructor(x) { this.x = x; } who() { return 'A'; } } class B extends A { constructor(x, y) { super(x); this.y = y; } who() { return 'B<' + super.who() + '>'; } } var b = new B(1, 2); print(b.x, b.y, b.who(), b instanceof B, b instanceof A, Object.getPrototypeOf(B) === A, Object.getPrototypeOf(B.prototype) === A.prototype, b.constructor === B, B.name, B.length);",
    "class A { constructor() { this.args = arguments.length; this.target = new.target.name; this.last = arguments[arguments.length - 1]; } } class B extends A {} class C extends B {} var c = new C(1, 2, 3); print(c.args, c.target, c.last, new B().args, new B().last, B.length, C.name, Object.getOwnPropertyNames(c).join());",
    "class A {} class B extends A { constructor() { try { this.x = 1; } catch (e) { print(e.name); } super(); this.x = 2; } } print(new B().x); class C extends A { constructor() {} } try { new C(); } catch (e) { print(e.name); } class D extends A { constructor() { super(); try { super(); } catch (e) { print(e.name); } } } print(new D() instanceof D);",
    "var made = 0; class A { constructor() { made++; } } class B extends A { constructor() { super(); try { super(); } catch (e) { this.second = e.name; } } } var b = new B(); print(made, b.second);",
    "class A { static s() { return 'A.s'; } static who() { return this.name; } } class B extends A { static s() { return 'B.s>' + super.s(); } static t() { return super.who(); } } print(B.s(), B.who(), B.t(), B.hasOwnProperty('who'), Object.getOwnPropertyNames(B).join());",
    "class A { get v() { return this.base * 2; } set v(x) { this.base = x; } m() { return 'm'; } } class B extends A { constructor() { super(); this.base = 5; } get v() { return super.v + 1; } set v(x) { super.v = x * 10; } k(name) { return super[name](); } } var b = new B(); var first = b.v; b.v = 3; print(first, b.base, b.v, b.k('m'));",
    "class A { m() { return 'A.m'; } } class B extends A { m() { var f = () => super.m(); return f(); } n() { return [1].map(() => super.m() + this.tag).join(); } } var b = new B(); b.tag = '!'; print(b.m(), b.n());",
    "class N extends null {} print(Object.getPrototypeOf(N.prototype), Object.getPrototypeOf(N) === Function.prototype, typeof N); try { new N(); } catch (e) { print(e.name); } class M extends null { constructor() { return Object.create(M.prototype); } static s() { return typeof super.call; } m() { return 1; } } print(new M().m(), M.s(), new M() instanceof M);",
    "try { class A extends 5 {} } catch (e) { print(e.name); } try { class B extends (() => 1) {} } catch (e) { print(e.name); } try { class C extends {} {} } catch (e) { print(e.name); } function F() {} F.prototype = 5; try { class D extends F {} } catch (e) { print(e.name); } F.prototype = null; class E extends F {} print(Object.getPrototypeOf(E.prototype), Object.getPrototypeOf(E) === F); try { class G extends undefined {} } catch (e) { print(e.name); } var Bd = F.bind(); try { class H extends Bd {} } catch (e) { print(e.name); }",
    "var log = []; class A {} class B extends (log.push('h'), A) { [(log.push('k'), 'm')]() {} } print(log.join()); try { class C extends C {} } catch (e) { print(e.name); } try { var D = class E extends E {}; } catch (e) { print(e.name); }",
    "function F(a) { this.a = a; } F.prototype.m = function () { return this.a + 1; }; F.s = function () { return 's'; }; class G extends F { constructor(a) { super(a * 2); } m() { return super.m() * 10; } } var g = new G(2); print(g.a, g.m(), G.s(), g instanceof F, F.prototype.isPrototypeOf(g));",
    "class MyErr extends Error { constructor(m) { super(m); this.name = 'MyErr'; } } var e = new MyErr('bad'); print(e instanceof Error, e instanceof MyErr, e.message, '' + e, Object.prototype.toString.call(e), e.hasOwnProperty('message'), Object.getPrototypeOf(e) === MyErr.prototype); try { throw e; } catch (x) { print(x.name, x === e); } class T extends TypeError {} print(new T('t') instanceof TypeError, new T('t').name, '' + new T('t'));",
    "class L extends Array { sum() { var t = 0; for (var i = 0; i < this.length; i++) t += this[i]; return t; } } var l = new L(); l.push(1, 2, 3); print(l.length, l.sum(), Array.isArray(l), l instanceof L, l instanceof Array, new L(3).length, new L(1, 2).sum(), l.join('-')); l.length = 1; print(l.sum(), l[1]);",
    "class O extends Object { constructor() { super(); this.v = 1; } } var o = new O(); print(Object.getPrototypeOf(o) === O.prototype, o.v, o instanceof Object, o.hasOwnProperty('v'), typeof O.keys);",
    "class A { constructor() { this.a = 1; } } class B extends A { constructor() { var init = () => super(); var self = () => this; try { self(); } catch (e) { print(e.name); } init(); this.same = self() === this; var again = () => { try { super(); } catch (e) { return e.name; } }; this.again = again(); } } var b = new B(); print(b.a, b.same, b.again);",
    "class A {} class B extends A { constructor() { try { return; } finally { super(); } } } class C extends A { constructor() { try { super(); throw new RangeError('x'); } catch (e) { this.caught = e.name; } finally { this.fin = true; } } } var c = new C(); print(new B() instanceof B, c.caught, c.fin);",
    "class A { m() { return 'A'; } } class B extends A { m() { return 'B' + super.m(); } } class C extends B { m() { return 'C' + super.m(); } } var c = new C(); print(c.m()); class X { m() { return 'X'; } } Object.setPrototypeOf(B.prototype, X.prototype); print(c.m(), c instanceof A, c instanceof X); function Other() { this.other = true; } Object.setPrototypeOf(C, Other); print(new C().other, new C() instanceof C);",
    "class Shape { constructor() { if (new.target === Shape) throw new TypeError('abstract'); this.kind = new.target.name; } area() { return 0; } describe() { return this.kind + ':' + this.area(); } } class Sq extends Shape { constructor(s) { super(); this.s = s; } area() { return this.s * this.s; } } try { new Shape(); } catch (e) { print(e.name); } print(new Sq(3).describe());",
    "class A {} class B extends A { m() {} static s() {} } try { B(); } catch (e) { print(e.name); } print(Object.getOwnPropertyNames(B).join(), Object.getOwnPropertyNames(B.prototype).join(), typeof B.prototype.constructor, B.prototype.constructor === B, Object.getOwnPropertyDescriptor(B, 'prototype').writable);",
    "class A { constructor(v) { this.v = v; } } class B extends A { constructor(a = this) { super(1); } } try { new B(); } catch (e) { print(e.name); } class C extends A { constructor() { super(this.x); } } try { new C(); } catch (e) { print(e.name); } class D extends A { constructor() { super((() => typeof this)); } } try { new D().v(); print('ran'); } catch (e) { print(e.name); }",
    "var shared = { own: 0 }; class A { constructor() { return shared; } } class B extends A { f = 1; g = this === shared; } var b = new B(); print(b === shared, shared.f, shared.g, b instanceof B, Object.keys(shared).join());",
    "class A { set x(v) { print('setter'); } } class B extends A { x = 1; } var b = new B(); print(b.x, Object.getOwnPropertyNames(b).join());",
    "class N extends null { m() { try { return super.x; } catch (e) { return e.name; } } static make() { return Object.create(N.prototype); } } print(N.make().m());",
    "class A { static x = 1; static y = this.x + 1; static f() { return this.x; } } class B extends A { static z = super.y + this.x; static { B.w = super.f(); } } print(B.x, B.y, B.z, B.w, B.hasOwnProperty('x'), Object.keys(B).join()); B.x = 5; print(A.x, B.x, B.f(), A.f());",
    "class A { constructor() { this.log = ['A']; } } class B extends A { constructor() { super(); this.log.push('B'); } } class C extends B { c1 = this.log.push('field'); constructor() { super(); this.log.push('C'); } } print(new C().log.join());",
    "class A { get x() { return 'getter:' + this.tag; } } class B extends A { constructor() { super(); this.tag = 't'; } read() { return super.x; } write(v) { super.y = v; return this.hasOwnProperty('y') + ':' + this.y + ':' + A.prototype.hasOwnProperty('y'); } } var b = new B(); print(b.read(), b.write(7));",
    "var Base = class { hi() { return 'hi'; } }; var mix = function (S) { return class extends S { mixed() { return this.hi() + '+mix'; } }; }; class Final extends mix(mix(Base)) {} var f = new Final(); print(f.mixed(), Final.name, Object.getPrototypeOf(Final).name === '', f instanceof Base);",
    "class A { toString() { return 'A!'; } } class B extends A { toString() { return 'B(' + super.toString() + ')'; } valueOf() { return 42; } } var b = new B(); print('' + b, b + 1, [b].join());",
    "class A { constructor() { this.t = typeof this.m; } m() {} } class B extends A { m() {} constructor() { var r = super(); this.same = r === this; } } var b = new B(); print(b.t, b.same);",
    // `super(...)` from an arrow function that outlives the constructor, classes inside constructors, long chains.
    "var f; class A { constructor() { this.a = 1; } } class B extends A { constructor() { f = () => super(); throw new RangeError('early'); } } try { new B(); } catch (e) { print(e.name); } var made = f(); print(made.a, made instanceof B); try { f(); } catch (e) { print(e.name); }",
    "class A { constructor(x) { this.x = x; } } class B extends A { constructor(a, b = a * 2) { var n = arguments.length; var get = () => a + b; super(get()); this.n = n; this.t = new.target === B; this.get = get; a = 100; } } var b = new B(1); print(b.x, b.n, b.t, b.get());",
    "class Base2 { constructor() { this.kind = 'inner-base'; } } class A { constructor() { this.kind = 'outer-base'; } } class B extends A { constructor() { class Inner extends Base2 { constructor() { super(); this.i = 1; } } var x = new Inner(); super(); this.x = x; } } var b = new B(); print(b.kind, b.x.kind, b.x.i, b.x instanceof Base2, b instanceof A);",
    "class Outer { x = 1; make() { return class Inner extends Object { constructor() { super(); } }; } both() { return class extends Outer {}; } } var I = new Outer().make(); var J = new Outer().both(); print(Object.getOwnPropertyNames(new I()).join() === '', Object.getOwnPropertyNames(new J()).join());",
    "class A { m() { return typeof this; } } class B extends A { m() { return super.m(); } static s() { return super.toString === Function.prototype.toString; } } print(B.prototype.m.call(5), B.prototype.m.call('s'), B.prototype.m.call(undefined), B.s(), B.s.call(null));",
    "class A {} Object.defineProperty(A.prototype, 'ro', { value: 1, writable: false }); class B extends A { set() { super.ro = 2; } own() { super.fresh = 3; return Object.getOwnPropertyNames(this).join(); } } var b = new B(); try { b.set(); } catch (e) { print(e.name); } print(b.own(), b.fresh, A.prototype.fresh);",
    "var n = 0; class A { constructor(v) { if (v === 'bad') throw new RangeError('bad'); this.v = v; n++; } } class B extends A { constructor() { try { super('bad'); } catch (e) { this_is = e.name; } super('good'); } } var this_is; var b = new B(); print(this_is, b.v, n);",
    "class A { constructor() { this.a = 1; } } class B extends A { constructor() { return (() => { super(); this.b = 2; return this; })(); } } class C extends A { constructor(flag) { if (flag) super(); else { super(); this.other = true; } } } var b = new B(); print(b.a, b.b, b instanceof B, new C(true).other, new C(false).other);",
    "class A { constructor() { this.t = new.target.name; this.n = arguments.length; } } class B extends A {} class C extends B { constructor(a, b, c) { super(a, b, c, 4, 5); } } class D extends C {} var d = new D(1, 2, 3, 9, 9, 9, 9); print(d.t, d.n, new B(1, 2, 3, 4, 5, 6, 7, 8, 9, 10).n);",
    "class MyBool extends Boolean { flip() { return !this.valueOf(); } } var t = new MyBool(true); print(t.valueOf(), t.flip(), t instanceof Boolean, Object.prototype.toString.call(t), typeof t); class E1 extends Error { constructor(m) { super(m); this.name = 'E1'; } } class E2 extends E1 { constructor() { super('deep'); this.code = 7; } } var e = new E2(); print('' + e, e.code, e instanceof E1, e instanceof Error, e.hasOwnProperty('code'), e.hasOwnProperty('message'));",
    "class A {} class B extends A { constructor() { var t = 'unset'; try { t = this; } catch (e) { print(e.name); } var u = typeof t; super(); this.u = u; } } print(new B().u);",
    "class A { static create() { return new this(); } static who() { return this.name; } } class B extends A { extra = 1; } var b = B.create(); print(b instanceof B, b.extra, B.who(), A.create() instanceof B, Object.getPrototypeOf(B.create) === Function.prototype);",
    "class A { constructor() { this.c = this.constructor.name; } } class B extends A { constructor() { try { super.constructor; } catch (e) { print(e.name); } super(); this.sc = super.constructor === A; super.x = 1; this.own = this.hasOwnProperty('x'); } } var b = new B(); print(b.c, b.sc, b.own);",
    "var C = class { m() { return 0; } }; for (var i = 0; i < 60; i++) { C = class extends C { m() { return 1 + super.m(); } }; } var c = new C(); print(c.m(), c instanceof C); var D = class { constructor(n) { this.n = n; } }; for (var j = 0; j < 60; j++) { D = class extends D {}; } print(new D(7).n);",
    "var total = 0; class P { x = 1; constructor(k) { this.k = k; } } class Q extends P { y = this.x + this.k; constructor(k) { super(k); this.z = this.y * 2; } sum() { return this.x + this.y + this.z; } } for (var i = 0; i < 500; i++) { total += new Q(i).sum(); } print(total);",
    "class A { m() { return 'A'; } } class B extends A { m() { return { inner: () => super.m(), deep() { return 'own'; } }; } } var r = new B().m(); print(r.inner(), r.deep());",
    "function Legacy() { if (!(this instanceof Legacy)) return 'called'; this.l = 1; } Legacy.prototype.hello = function () { return 'hello'; }; class Modern extends Legacy { hello() { return super.hello() + '!'; } } var m = new Modern(); print(m.l, m.hello(), m instanceof Legacy, Legacy());",
    "class A { constructor() { return Object.create(null); } } class B extends A { v = 1; m() {} } var b = new B(); print(Object.getPrototypeOf(b), b.v, typeof b.m);",
    "class A { static x = 'ax'; static sm() { return 'A.sm'; } } class B extends A { static sm() { var f = () => super.sm() + '/' + super.x; return f(); } } class C extends B {} print(C.sm(), Object.getPrototypeOf(C) === B, C.x);",
    "'use strict'; class A {} class B extends A { constructor() { super(); } } var r = []; try { B(); } catch (e) { r.push(e.name); } try { B.call(new B()); } catch (e) { r.push(e.name); } r.push(typeof new B()); r.push(new B() instanceof A); print(r.join());",
    "class A { constructor() { this.v = 1; } } class B extends A { constructor() { var a = super(); var b = this; this.same = a === b; } } class C extends B { constructor() { var before = () => this; super(); this.ok = before() === this; } } var c = new C(); print(c.same, c.ok, c.v);",
    "class A { foo() { return 'foo'; } } class B extends A { ['comp' + 1]() { return super.foo(); } static ['s' + 1]() { return typeof super.foo; } get [(() => 'g')()]() { return super.foo() + '-g'; } } var b = new B(); print(b.comp1(), B.s1(), b.g);",
    // What a constructor returns is judged after its own `try` has ended.
    "var log = []; class C extends class {} { constructor() { try { return; } catch (e) { log.push('caught ' + e.name); super(); } finally { log.push('finally'); } } } try { new C(); print('made'); } catch (e) { print(e.name); } print(log.join());",
    "var log = []; class C extends class {} { constructor() { super(); try { return 'text'; } catch (e) { log.push('caught'); } finally { log.push('finally'); } } } try { new C(); } catch (e) { print(e.name); } print(log.join()); class D extends C { constructor() { try { super(); } catch (e) { log.push('outer ' + e.name); return {}; } } } print(typeof new D(), log.join());",
    // A parent must be a constructor even when it has a `prototype`; a function inside a constructor has its own `this`.
    "try { class A extends (() => 1) {} print('made'); } catch (e) { print(e.name); } try { class B extends ({ m() {} }).m {} print('made'); } catch (e) { print(e.name); } try { class C extends Math.max {} print('made'); } catch (e) { print(e.name); }",
    "var f = () => 1; f.prototype = {}; try { class A extends f {} print('made'); } catch (e) { print(e.name); } var m = { m() {} }.m; m.prototype = null; try { class B extends m {} print('made'); } catch (e) { print(e.name); }",
    "class P {} class C extends P { constructor() { super(); this.v = (function () { return this; }).call(7); var o = { m() { return this; } }; this.w = o.m() === o; this.u = (function () { return this; })(); } } var c = new C(); print(c.v, c.w, c.u);",
];

#[test]
fn subclasses_answer_as_the_fork_does() {
    same(SUBCLASSES.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork is wrong about a subclass, with the answers of Chrome for Testing 148.0.7778.216: a constructor
/// that returns a primitive (the fork lets it), `super.name` in a field's value (the fork reads `undefined`), and a
/// class whose parent was replaced by `null`.
const SUBCLASSES_AS_CHROME: &[(&str, &str)] = &[
    (
        "class A {} var o = { other: 1 }; class B extends A { constructor() { super(); return o; } } class C extends A { constructor() { super(); return undefined; } } class D extends A { constructor() { super(); return 5; } } class E extends A { constructor() { return o; } } print(new B() === o, new C() instanceof C, new E() === o); try { new D(); } catch (e) { print(e.name); }",
        "true true true\nTypeError\n# ok\n",
    ),
    (
        "class A { x = 1; constructor() { this.seen = Object.getOwnPropertyNames(this).join(); } } class B extends A { y = this.x + 1; z = super.m; constructor() { super(); this.after = Object.getOwnPropertyNames(this).join(); } } A.prototype.m = 'pm'; var b = new B(); print(b.seen, b.after, b.y, b.z);",
        "x x,seen,y,z 2 pm\n# ok\n",
    ),
    (
        "class A {} class B extends A {} Object.setPrototypeOf(B, {}); try { new B(); } catch (e) { print(e.name); } Object.setPrototypeOf(B, null); try { new B(); } catch (e) { print(e.name); }",
        "TypeError\nTypeError\n# ok\n",
    ),
    (
        "class A { get v() { return 'A:' + this.tag; } static get sv() { return 'static:' + this.name; } } class B extends A { tag = 'b'; f = () => super.v; g = super.v; static get sv() { return super.sv + '!'; } static h = super.sv; } var b = new B(); print(b.f(), b.g, B.sv, B.h);",
        "A:b A:b static:B! static:B\n# ok\n",
    ),
    // A primitive returned inside `try`: the TypeError is not the constructor's to catch. (The fork prints nothing.)
    (
        "class C extends class {} { constructor() { super(); try { return 0; } catch (e) { return; } } } try { new C(); print('made'); } catch (e) { print(e.name); }",
        "TypeError\n# ok\n",
    ),
    (
        "class C extends class {} { constructor() { try { return 0; } catch (e) { super(); } } } try { new C(); print('made'); } catch (e) { print(e.name); }",
        "TypeError\n# ok\n",
    ),
    (
        "class C extends class {} { constructor() { var f = () => super(); try { return 0; } catch (e) { f(); } } } try { new C(); print('made'); } catch (e) { print(e.name); }",
        "TypeError\n# ok\n",
    ),
];

#[test]
fn subclasses_answer_as_chrome_does_where_the_fork_is_wrong() {
    for (source, expected) in SUBCLASSES_AS_CHROME {
        let got = on_script_thread(move || SgEngine::new().try_run(source).map(|o| o.render()));
        assert_eq!(got.as_deref(), Ok(*expected), "{source}");
    }
}

/// A static field cannot be defined on a class that a static block froze. The fork defines nothing and goes on;
/// Chrome for Testing 148.0.7778.216 throws.
#[test]
fn a_static_field_on_a_frozen_class_throws() {
    let got = on_script_thread(|| {
        let source = "class A { static { Object.freeze(this); } static x = 1; } print('not reached');";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("# throw TypeError\n"));
}

/// Private names: fields, methods and accessors, on an object and on the class, `#x in o`, a name that is new
/// each time its class is made, and what a program can and cannot see of them.
const PRIVATE_NAMES: &[&str] = &[
    "class A { #x = 1; #y; get() { return this.#x; } set(v) { this.#x = v; return this; } y() { return this.#y; } } var a = new A(); print(a.get(), a.y(), a.set(5).get(), Object.keys(a).length, Object.getOwnPropertyNames(a).length, a.hasOwnProperty('#x'), '#x' in a, a['#x']);",
    "class A { #m() { return this === a ? 'self' : 'other'; } #n(p, q) { return p + q; } call() { return this.#m() + this.#n(1, 2); } same(o) { return this.#m === o.#m; } kind() { return typeof this.#m; } write() { try { this.#m = 1; } catch (e) { return e.name; } return 'written'; } } var a = new A(); print(a.call(), a.same(new A()), a.kind(), a.write());",
    "class A { #v = 1; get #g() { return this.#v; } set #g(x) { this.#v = x * 2; } get #ro() { return 'ro'; } set #wo(x) { this.#v = x; } run() { var out = [this.#g]; this.#g = 5; out.push(this.#g, this.#ro); try { this.#ro = 1; } catch (e) { out.push(e.name); } try { out.push(this.#wo); } catch (e) { out.push(e.name); } this.#wo = 9; out.push(this.#v); return out.join(); } } print(new A().run());",
    "class A { static #count = 0; static #bump() { return ++A.#count; } static get #twice() { return A.#count * 2; } static set #twice(v) { A.#count = v / 2; } static run() { var out = [A.#bump(), A.#bump(), A.#twice]; A.#twice = 20; out.push(A.#count, this.#count); return out.join(); } } print(A.run(), Object.getOwnPropertyNames(A).join());",
    "class A { #x = 1; static has(o) { return #x in o; } static read(o) { try { return o.#x; } catch (e) { return e.name; } } static write(o) { try { o.#x = 2; return 'written'; } catch (e) { return e.name; } } } print(A.has(new A()), A.has({}), A.has(A), A.read(new A()), A.read({}), A.write({}), A.read(Object.create(new A()))); try { A.has(1); } catch (e) { print(e.name); } try { A.read(null); } catch (e) { print(e.name); } try { A.read(1); } catch (e) { print(e.name); }",
    "function make() { return class { #x = 1; static has(o) { return #x in o; } static read(o) { return o.#x; } }; } var A = make(), B = make(); var a = new A(); print(A.has(a), B.has(a), A.read(a)); try { B.read(a); } catch (e) { print(e.name); } var list = []; for (var i = 0; i < 3; i++) list.push(class { #v = i; static v(o) { return o.#v; } static has(o) { return #v in o; } }); var o1 = new list[1](); print(list[1].v(o1), list[0].has(o1), list[2].has(o1), list[1].has(o1));",
    "class A { #x = 1; freeze() { Object.freeze(this); this.#x = 2; return this.#x; } bump() { this.#x += 10; this.#x++; ++this.#x; this.#x--; this.#x *= 2; return this.#x; } post() { return [this.#x++, this.#x--, this.#x].join(); } } var a = new A(); print(a.bump(), a.post(), a.freeze(), Object.isFrozen(a));",
    "class A { #x = null; #y = 0; #z = 5; run() { this.#x ??= 'set'; this.#y ||= 'or'; this.#z &&= 'and'; this.#x ??= 'again'; return [this.#x, this.#y, this.#z].join(); } } print(new A().run());",
    "function Base(o) { return o; } class A extends Base { #p = 5; static get(o) { return o.#p; } static has(o) { return #p in o; } } var plain = {}; new A(plain); print(A.get(plain), A.has(plain), Object.keys(plain).length); try { new A(plain); print('twice'); } catch (e) { print(e.name); } var arr = [1, 2]; new A(arr); print(A.get(arr), arr.length, Object.keys(arr).join()); var f = function () {}; new A(f); print(A.get(f));",
    "function Base(o) { return o; } class A extends Base { #m() { return 'm'; } static call(o) { return o.#m(); } } var plain = {}; new A(plain); print(A.call(plain)); try { new A(plain); print('twice'); } catch (e) { print(e.name); }",
    "class Outer { #x = 'outer'; static make() { return class Inner { #x = 'inner'; static read(o) { return o.#x; } static has(o) { return #x in o; } }; } static read(o) { return o.#x; } } var Inner = Outer.make(); var o = new Outer(), i = new Inner(); print(Outer.read(o), Inner.read(i), Inner.has(o)); try { Inner.read(o); } catch (e) { print(e.name); } try { Outer.read(i); } catch (e) { print(e.name); }",
    "class Outer { #x = 'outer'; #y = 'y'; inner() { var self = this; return class { #y = 'inner y'; read() { return self.#x + ' ' + this.#y; } other() { try { return self.#y; } catch (e) { return e.name; } } }; } } var I = new Outer().inner(); print(new I().read(), new I().other());",
    "class A { #x = 1; arrow() { return (() => this.#x)(); } nested() { var self = this; function f() { return self.#x; } return f(); } later() { var self = this; return function () { return self.#x += 1; }; } } var a = new A(); var later = a.later(); print(a.arrow(), a.nested(), later(), later());",
    "var log = []; class A { #a = (log.push('a'), 1); b = (log.push('b'), this.#a + 1); #c = (log.push('c'), this.b + this.#a); static #s = (log.push('s'), 's'); read() { return [this.#a, this.b, this.#c].join(); } } log.push('made'); print(new A().read(), log.join());",
    "class A { a = this.early(); #late = 1; early() { try { return this.#late; } catch (e) { return e.name; } } has() { return #late in this; } } var a = new A(); print(a.a, a.has());",
    "class P { constructor() { this.seen = this.peek(); } peek() { return 'parent'; } } class C extends P { #own = 'ready'; peek() { try { return this.#own; } catch (e) { return e.name; } } } var c = new C(); print(c.seen, c.peek());",
    "class P { #p = 'p'; readP() { return this.#p; } static hasP(o) { return #p in o; } } class C extends P { #c = 'c'; readC() { return this.#c + this.readP(); } static hasC(o) { return #c in o; } } var c = new C(), p = new P(); print(c.readC(), P.hasP(c), C.hasC(c), C.hasC(p), P.hasP(p));",
    "class P { greet() { return 'hello'; } static greet() { return 'static hello'; } } class C extends P { #m() { return super.greet() + ' m'; } static #s() { return super.greet() + ' s'; } get #g() { return super.greet() + ' g'; } run() { return this.#m() + ', ' + this.#g; } static run() { return C.#s(); } } print(new C().run(), C.run());",
    "class A { #m() {} get #g() { return 1; } set #g(v) {} static #s() {} #f = function () {}; #a = () => {}; #k = class {}; names() { var d = Object.getOwnPropertyDescriptor; return [this.#m.name, A.#s.name, this.#f.name, this.#a.name, this.#k.name].join(); } static s() { return A.#s.name; } } print(new A().names(), A.s());",
    "class A { static #m() { return 'static m'; } static #f = 'static f'; static call() { return this.#m(); } static field() { return this.#f; } } class B extends A {} print(A.call(), A.field()); try { B.call(); } catch (e) { print(e.name); } try { B.field(); } catch (e) { print(e.name); }",
    "var log = []; class A { #x = 1; static write(o) { try { o.#x = (log.push('value'), 2); } catch (e) { log.push(e.name); } } static call(o) { try { o.#m((log.push('argument'), 1)); } catch (e) { log.push(e.name); } } #m() {} static target() { try { (log.push('object'), null).#x; } catch (e) { log.push(e.name); } } } A.write({}); A.call({}); A.target(); print(log.join());",
    "class A { #x = 7; static read(o) { return o?.#x; } static deep(o) { return o?.a?.#x; } static call(o) { return o?.#m(); } #m() { return 'called'; } } var a = new A(); print(A.read(a), A.read(null), A.read(undefined), A.deep({ a: a }), A.deep({}), A.call(a), A.call(null)); try { A.read({}); } catch (e) { print(e.name); }",
    "class A { #m() { return this; } static pull(o) { return o.#m; } } var m = A.pull(new A()); print(m.call(5) === 5, typeof m, m.call('s'), (function () { 'use strict'; return m(); })());",
    "class A { #x = 1; static swap(a, b) { var t = a.#x; a.#x = b.#x; b.#x = t; } static of(v) { var a = new A(); a.#x = v; return a; } get x() { return this.#x; } } var p = A.of('p'), q = A.of('q'); A.swap(p, q); print(p.x, q.x, new A().x);",
    "class A { #x; constructor(x) { this.#x = x; } equals(o) { return #x in o && this.#x === o.#x; } } print(new A(1).equals(new A(1)), new A(1).equals(new A(2)), new A(1).equals({}));",
    "class A { static #x = 1; static m() { return class B { static read() { return A.#x; } static #x = 2; static own() { return B.#x; } }; } } var B = A.m(); print(B.own()); try { print(B.read()); } catch (e) { print(e.name); }",
    "class A { #a = 1; #b = 2; sum() { var t = 0; for (var i = 0; i < 100; i++) t += this.#a + this.#b; return t; } } print(new A().sum());",
    "class A { #v = 1; get value() { return this.#v; } set value(n) { this.#v = n; } } var a = new A(); a.value = 3; var o = Object.create(a); try { o.value; } catch (e) { print(e.name); } print(a.value, Object.getOwnPropertyNames(A.prototype).join());",
    // Written after the code, to break it.
    "class A { set #a(v) { this.kept = v; } get #a() { return 'got ' + this.kept; } static get #only() { return 'only'; } static bump() { try { A.#only += 1; } catch (e) { return e.name + ' ' + A.#only; } } run() { this.#a = 1; this.#a += '!'; return this.#a; } } print(new A().run(), A.bump());",
    "var x = 'variable'; class A { #x = 'private'; read() { var y = x; return [x, this.#x, y].join(); } static x() { return x; } } print(new A().read(), A.x());",
    "class A { static #secret() { return 'only static'; } static open() { return A.#secret(); } } print(A.open(), Object.getOwnPropertyNames(A).join(), new A() instanceof A);",
    "class P { constructor() { this.order = ['parent']; } } class C extends P { #m() { return 'method'; } #f = this.#m() + ' ready'; constructor() { super(); this.order.push(this.#f); } } class D extends P { #g = 'default'; #h() { return this.#g; } show() { return this.#h(); } } print(new C().order.join(), new D().show());",
    "class Node { #next = null; #value; constructor(v, next) { this.#value = v; this.#next = next || null; } static sum(n) { var t = 0; while (n) { t += n.#value; n = n.#next; } return t; } second() { return this.#next.#value; } deep() { return this.#next?.#next?.#value; } } var list = new Node(1, new Node(2, new Node(3))); print(Node.sum(list), list.second(), list.deep(), new Node(9).deep());",
    "class A { #f = function () { return this; }; #g = () => this; #o = { inner: 1 }; run() { return [this.#f() === this, this.#g() === this, this.#o?.inner, this.#o?.missing?.deep, (this.#f)() === this].join(); } } print(new A().run());",
    "class A { #x = 1; static test(o) { return [#x in o && o.#x, !(#x in o), #x in o ? 'yes' : 'no'].join(); } } print(A.test(new A()), A.test({}));",
    "class A { #count = 0; #m() {} get #g() { return 1; } run() { var out = []; this.#count++; this.#count--; out.push(this.#count); try { this.#m &&= 1; } catch (e) { out.push(e.name); } try { this.#g++; } catch (e) { out.push(e.name); } try { this.#m ||= 1; out.push('kept'); } catch (e) { out.push(e.name); } try { this.#g &&= 2; } catch (e) { out.push(e.name); } return out.join(); } } print(new A().run());",
    "class A { #x = 1; #y = 2; static copy(o) { return Object.assign({}, o); } static names(o) { var seen = []; for (var k in o) seen.push(k); return seen.join(); } visible = true; } var a = new A(); print(Object.keys(A.copy(a)).join(), A.names(a), Object.entries ? 'entries' : 'none');",
    "var classes = []; for (var i = 0; i < 3; i++) { classes.push(class { #id = i; static #made = 0; static make() { this.#made++; return new this(); } static made() { return this.#made; } id() { return this.#id; } static same(o) { return #id in o; } }); } var a = classes[0].make(), b = classes[2].make(); classes[2].make(); print(a.id(), b.id(), classes[0].made(), classes[2].made(), classes[1].made(), classes[0].same(b), classes[2].same(b));",
    "class A { #a = 1; #b = 2; #c = 3; #d = 4; #e = 5; #f = 6; #g = 7; #h = 8; sum() { return this.#a + this.#b * 10 + this.#c * 100 + this.#d * 1000 + this.#e * 10000 + this.#f * 100000 + this.#g * 1000000 + this.#h * 10000000; } swap() { var t = this.#a; this.#a = this.#h; this.#h = t; return this; } } print(new A().sum(), new A().swap().sum());",
    "class A { #v = 1; make() { return class B { #v = 2; outer(o) { try { return o.#v; } catch (e) { return e.name; } } }; } } var a = new A(); var B = a.make(); print(new B().outer(a), new B().outer(new B()));",
    "class A { #v = 1; make() { var self = this; return class B { #w = 2; both() { return self.#v + this.#w; } static has(o) { return [#v in o, #w in o].join(); } }; } } var a = new A(); var B = a.make(); print(new B().both(), B.has(a), B.has(new B()));",
    "class A { #x = 1; constructor(f = () => this.#x) { this.f = f; } method(g = (o) => #x in o) { return g(this); } } var a = new A(); print(a.f(), a.method());",
    "class A { static #a = 1; static #b = A.#a + 1; static #c = (() => A.#b + 1)(); static all() { return [A.#a, A.#b, A.#c].join(); } static { A.#a = 10; } } print(A.all());",
    "class A { static #early = A.probe(); static probe() { try { return A.#late; } catch (e) { return e.name; } } static #late = 'late'; static both() { return [A.#early, A.#late].join(); } } print(A.both());",
    "class A { #x = 1; static typ(o) { try { return typeof o.#x; } catch (e) { return e.name; } } static neg(o) { try { return -o.#x; } catch (e) { return e.name; } } static spreadless(o) { return [o.#x, o.#x + 1].length; } } print(A.typ(new A()), A.typ({}), A.neg(new A()), A.neg(undefined), A.spreadless(new A()));",
    "class A { #list = [1, 2, 3]; #obj = { a: { b: 2 } }; run() { this.#list[0] = 10; this.#list.push(4); this.#obj.a.b++; delete this.#obj.a; return [this.#list.join(), this.#list.length, 'a' in this.#obj, this.#list[1]++, this.#list[1]].join(' '); } } print(new A().run());",
    "class Counter { static #count = 0; static #names = []; #id; constructor(name) { this.#id = Counter.#count++; Counter.#names.push(name); } get id() { return this.#id; } static get names() { return Counter.#names.join(); } } var c1 = new Counter('a'), c2 = new Counter('b'); print(c1.id, c2.id, Counter.names);",
    "var made = 0; class A { #x = ++made; static f(o) { return o.#x; } } function Wrap() { return new A(); } var w = new Wrap(), v = new A(); print(A.f(w), A.f(v), w instanceof A, made);",
    "class A { #m() { return 1; } static check(o) { return #m in o; } } class B extends A { #m() { return 2; } static check(o) { return #m in o; } static call(o) { return o.#m(); } } var b = new B(), a = new A(); print(A.check(b), B.check(b), B.check(a), B.call(b)); try { B.call(a); } catch (e) { print(e.name); }",
    "var o = { toString() { return 'obj'; } }; class A { static #k = 'static'; #k2 = 'x'; static m() { return `${A.#k} ${o}`; } n() { return this.#k2 + this.#k2.length + this.#k2[0]; } } print(A.m(), new A().n());",
    "class A { #x = 1; get [('comp' + 'uted')]() { return this.#x; } static ['s' + 1]() { return new A().#x; } ['m' + 2]() { return (() => this.#x * 2)(); } } var a = new A(); print(a.computed, A.s1(), a.m2());",
];

#[test]
fn private_names_answer_as_the_fork_does() {
    same(PRIVATE_NAMES.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork is wrong about a private name, with the answers of Chrome for Testing 148.0.7778.216: an object
/// that cannot be extended still takes a private field (the fork throws), and a field that writes a private static
/// of its class (the fork gives no answer).
const PRIVATE_NAMES_AS_CHROME: &[(&str, &str)] = &[
    (
        "function Base(o) { return o; } class A extends Base { #p = 5; static has(o) { return #p in o; } } var fixed = Object.preventExtensions({}); try { new A(fixed); print('added', A.has(fixed)); } catch (e) { print(e.name, A.has(fixed)); } var frozen = Object.freeze({}); try { new A(frozen); print('added', A.has(frozen)); } catch (e) { print(e.name, A.has(frozen)); }",
        "added true\nadded true\n# ok\n",
    ),
    (
        "var A = class { static #made = 0; #id = ++A.#made; static count() { return A.#made; } id() { return this.#id; } }; var a = new A(), b = new A(); print(a.id(), b.id(), A.count());",
        "1 2 2\n# ok\n",
    ),
    // A frozen object takes private methods, fields and accessors too.
    (
        "function Base(o) { return o; } class A extends Base { #m() { return 'm'; } #f = 'f'; get #g() { return 'g'; } static read(o) { return o.#m() + o.#f + o.#g; } } var sealed = Object.freeze({ own: 1 }); new A(sealed); print(A.read(sealed), Object.isFrozen(sealed), Object.keys(sealed).join()); var s = function () {}; new A(s); print(A.read(s), s.length);",
        "mfg true own\nmfg 0\n# ok\n",
    ),
];

#[test]
fn private_names_answer_as_chrome_does_where_the_fork_is_wrong() {
    as_chrome(PRIVATE_NAMES_AS_CHROME);
}

/// Each program gives the answer written beside it, which is the pinned Chrome's.
fn as_chrome(programs: &'static [(&str, &str)]) {
    for (source, expected) in programs {
        let got = on_script_thread(move || SgEngine::new().try_run(source).map(|o| o.render()));
        assert_eq!(got.as_deref(), Ok(*expected), "{source}");
    }
}

/// Iterators and `for-of`: arrays, strings, arguments objects and a program's own iterables, and when a loop closes
/// what it was reading. Chrome for Testing 148.0.7778.216 gives the same answers.
const FOR_OF: &[&str] = &[
    "print('keys' in [] && typeof [].keys);",
    "var out = []; for (var v of [1, 2, 3]) out.push(v); for (let w of 'ab') out.push(w); for (const c of []) out.push('never'); print(out.join(), v, typeof w);",
    "var out = []; for (var v of [1, , 3]) out.push(v); var a = [1, 2]; for (var x of a) { if (a.length < 5) a.push(x * 10); out.push(x); } print(out.join(), a.length);",
    "var out = []; for (var ch of 'a\\ud83d\\ude00b\\ud83dc') out.push(ch.length); print(out.join()); function f() { var r = []; for (var a of arguments) r.push(a); return r.join('+'); } print(f(1, 'two', 3), f());",
    "var fns = []; for (let i of [1, 2, 3]) fns.push(function () { return i; }); for (const j of [4, 5]) fns.push(() => j); print(fns.map(function (f) { return f(); }).join()); var o = {}; for (o.x of [7, 8]) ; print(o.x); var arr = []; for (arr[arr.length] of 'xyz') ; print(arr.join());",
    "var log = []; var iterable = { [Symbol.iterator]() { log.push('iterator'); var n = 0; return { next() { log.push('next'); n++; return { done: n > 2, value: n }; }, return() { log.push('return'); return {}; } }; } }; for (var v of iterable) log.push('body ' + v); print(log.join());",
    "function make(log) { return { [Symbol.iterator]() { var n = 0; return { next() { n++; return { done: n > 5, value: n }; }, return(v) { log.push('return ' + arguments.length); return {}; } }; } }; } var log = []; for (var v of make(log)) { if (v === 2) break; } log.push(v); for (var w of make(log)) { if (w < 3) continue; log.push('past'); break; } function r() { for (var x of make(log)) return x * 100; } log.push(r()); try { for (var y of make(log)) throw new RangeError('body'); } catch (e) { log.push(e.name); } print(log.join());",
    "var throwing = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { throw new SyntaxError('from return'); } }; } }; try { for (var v of throwing) break; } catch (e) { print('break:', e.name); } try { for (var v of throwing) throw new RangeError('body'); } catch (e) { print('throw:', e.name); } function f() { for (var v of throwing) return 1; } try { f(); } catch (e) { print('return:', e.name); }",
    "var bad = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { return 1; } }; } }; try { for (var v of bad) break; } catch (e) { print('break:', e.name); } try { for (var v of bad) throw new RangeError('body'); } catch (e) { print('throw:', e.name); } var getter = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, get return() { throw new EvalError('getter'); } }; } }; try { for (var v of getter) break; } catch (e) { print(e.name); } try { for (var v of getter) throw new RangeError('b'); } catch (e) { print(e.name); }",
    "var nulls = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return: null }; } }; for (var v of nulls) break; print('null return is fine'); var notfn = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return: 5 }; } }; try { for (var v of notfn) break; } catch (e) { print(e.name); } try { for (var v of notfn) throw new RangeError('b'); } catch (e) { print(e.name); }",
    "var nclosed = 0; var failing = { [Symbol.iterator]() { var n = 0; return { next() { if (++n === 2) throw new RangeError('next'); return { done: false, value: n }; }, return() { nclosed++; return {}; } }; } }; try { for (var v of failing) ; } catch (e) { print(e.name, nclosed); } var donegetter = { [Symbol.iterator]() { return { next() { return { get done() { throw new EvalError('done'); } }; }, return() { nclosed++; return {}; } }; } }; try { for (var v of donegetter) ; } catch (e) { print(e.name, nclosed); } var valuegetter = { [Symbol.iterator]() { return { next() { return { done: false, get value() { throw new URIError('value'); } }; }, return() { nclosed++; return {}; } }; } }; try { for (var v of valuegetter) ; } catch (e) { print(e.name, nclosed); }",
    "function tryIt(v) { try { for (var x of v) ; return 'ok'; } catch (e) { return e.name; } } print(tryIt(undefined), tryIt(null), tryIt(1), tryIt({}), tryIt({ [Symbol.iterator]: 1 }), tryIt({ [Symbol.iterator]() { return 1; } }), tryIt({ [Symbol.iterator]() { return {}; } }), tryIt({ [Symbol.iterator]() { return { next: 1 }; } }), tryIt({ [Symbol.iterator]() { return { next() { return 1; } }; } }), tryIt({ [Symbol.iterator]: null }), tryIt(''), tryIt(true), tryIt(function () {}));",
    "var log = []; var obj = { get [Symbol.iterator]() { log.push('get iterator'); return function () { log.push('call ' + (this === obj)); return { get next() { log.push('get next'); return function () { log.push('next ' + arguments.length); return { get done() { log.push('get done'); return true; }, get value() { log.push('get value'); return 1; } }; }; } }; }; } }; for (var v of obj) ; print(log.join());",
    "var log = []; var once = { [Symbol.iterator]() { var n = 0; return { get next() { log.push('get next'); return function () { return { done: ++n > 3, value: n }; }; } }; } }; for (var v of once) log.push(v); print(log.join()); var truthy = { [Symbol.iterator]() { var n = 0; return { next() { n++; return { done: n > 2 ? 'yes' : 0, value: n }; } }; } }; var seen = []; for (var t of truthy) seen.push(t); print(seen.join());",
    "var it = [10, 20][Symbol.iterator](); var a = it.next(), b = it.next(), c = it.next(), d = it.next(); print(a.value, a.done, b.value, b.done, c.value, c.done, d.value, d.done, Object.keys(a).join(), it[Symbol.iterator]() === it, typeof it.next, Object.prototype.toString.call(it), it.hasOwnProperty('next'));",
    "var k = ['a', 'b'].keys(), e = ['a', 'b'].entries(), v = ['a', 'b'].values(); var out = []; for (var x of k) out.push(x); for (var y of e) out.push(y.join(':'), Array.isArray(y), y.length); for (var z of v) out.push(z); print(out.join(), Object.getPrototypeOf(k) === Object.getPrototypeOf(e), Array.prototype.values === Array.prototype[Symbol.iterator], Array.prototype.keys.name, Array.prototype.entries.length);",
    "var a = [1, 2, 3]; var it = a.values(); it.next(); a.length = 1; print(it.next().done, it.next().done); a.push(9, 9, 9); print(it.next().done); var grow = [1]; var g = grow.values(); g.next(); grow.push(2); print(g.next().value); var sparse = [, 'x']; sparse.__proto__ = null; var s = Array.prototype.keys.call({ length: 3 }); var ks = []; for (var q of s) ks.push(q); print(ks.join());",
    "var like = { length: 2, 0: 'zero', 1: 'one' }; var out = []; for (var v of Array.prototype.values.call(like)) out.push(v); for (var e of Array.prototype.entries.call('hi')) out.push(e.join('=')); print(out.join()); try { Array.prototype.values.call(null); } catch (e) { print(e.name); } var next = [].values().next; try { next.call({}); } catch (e) { print(e.name); } try { next.call([]); } catch (e) { print(e.name); }",
    "var SI = ''[Symbol.iterator]; var it = 'a\\ud83d\\ude00'[Symbol.iterator](); var r = [it.next(), it.next(), it.next()]; print(r[0].value, r[1].value.length, r[2].done, r[2].value, Object.prototype.toString.call(it), it[Symbol.iterator]() === it, SI.name, SI.length); try { SI.call(null); } catch (e) { print(e.name); } var n = SI.call(12); print(n.next().value, n.next().value, n.next().done);",
    "var AIP = Object.getPrototypeOf([][Symbol.iterator]()), IP = Object.getPrototypeOf(AIP), SIP = Object.getPrototypeOf(''[Symbol.iterator]()); print(Object.getOwnPropertyNames(AIP).join(), AIP[Symbol.toStringTag], SIP[Symbol.toStringTag], Object.getPrototypeOf(SIP) === IP, Object.getPrototypeOf(IP) === Object.prototype, IP[Symbol.iterator].name, IP[Symbol.iterator].length, IP[Symbol.iterator].call(5) === 5, AIP.next.name, AIP.next.length, SIP.next.length, AIP !== SIP);",
    "var d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf([].values()), Symbol.toStringTag); print(d.value, d.writable, d.enumerable, d.configurable); var u = Array.prototype[Symbol.unscopables]; print(Object.keys(u).join(), Object.getPrototypeOf(u), u.values, u.push); d = Object.getOwnPropertyDescriptor(Array.prototype, Symbol.unscopables); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(u, 'at'); print(d.writable, d.enumerable, d.configurable);",
    "var original = Array.prototype[Symbol.iterator]; var calls = 0; Array.prototype[Symbol.iterator] = function () { calls++; return original.call(this); }; for (var v of [1, 2]) ; print(calls); Array.prototype[Symbol.iterator] = original; var AIP = Object.getPrototypeOf([].values()); var realNext = AIP.next; AIP.next = function () { calls += 10; return realNext.call(this); }; for (var w of [1, 2]) ; print(calls); AIP.next = realNext; var a = [1, 2]; a[Symbol.iterator] = function () { return [9][Symbol.iterator](); }; for (var x of a) print(x);",
    "function f() { try { for (var v of [1, 2, 3]) { try { if (v === 2) return 'returned ' + v; } finally { log.push('inner ' + v); } } } finally { log.push('outer'); } } var log = []; print(f(), log.join()); var c = []; lab: { for (var x of 'ab') { try { break lab; } finally { c.push('f'); } } c.push('not here'); } print(c.join());",
    "var log = []; var src = { [Symbol.iterator]() { var n = 0; return { next() { return { done: ++n > 3, value: n }; }, return() { log.push('closed at ' + n); return {}; } }; } }; function g() { for (var v of src) { try { if (v === 2) break; } finally { log.push('finally ' + v); } } return 'after'; } log.push(g()); function h() { for (var v of src) { try { throw new RangeError('x'); } catch (e) { log.push('caught'); continue; } } return 'done'; } log.push(h()); print(log.join());",
    "var out = []; for (var v of [1, 2]) for (var w of [v, v * 2]) out.push(v * w); print(out.join()); var total = 0; for (var n of [1, 2, 3].map(function (x) { return x * x; })) total += n; print(total); var i = 0; for (var q of (i++, [5])) print(q, i); for (var z of [[1, 2], [3]]) print(z.length);",
    "'use strict'; var out = []; for (let v of [1, 2]) { let w = v * 2; out.push(function () { return v + w; }); } print(out[0](), out[1]()); try { for (const c of [1]) { c = 2; } } catch (e) { print(e.name); } try { for (let t of [t]) ; } catch (e) { print(e.name); } for (undeclared of []) ; print(typeof undeclared);",
    "var o = { get a() { return 1; } }; var hits = []; var p = { set target(v) { hits.push(v); } }; for (p.target of [1, 2]) ; for (p['target'] of 'z') ; print(hits.join()); var idx = 0, store = {}; for (store[idx++] of ['a', 'b']) ; print(store[0], store[1], idx); var closedBy = []; var close = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { closedBy.push('return'); return {}; } }; } }; var frozen = Object.freeze({ x: 0 }); try { (function () { 'use strict'; for (frozen.x of close) ; })(); } catch (e) { print(e.name, closedBy.join()); }",
    "var count = 0; var proto = { [Symbol.iterator]() { count++; return [1, 2][Symbol.iterator](); } }; var child = Object.create(proto); for (var v of child) ; class Coll { constructor() { this.items = ['x', 'y']; } [Symbol.iterator]() { return this.items[Symbol.iterator](); } static [Symbol.iterator]() { return ['static'][Symbol.iterator](); } } var seen = []; for (var s of new Coll()) seen.push(s); for (var t of Coll) seen.push(t); print(count, seen.join());",
    "var self = { n: 0, next() { return { done: ++this.n > 2, value: this.n }; }, [Symbol.iterator]() { return this; } }; var got = []; for (var v of self) got.push(v); for (var w of self) got.push('again'); print(got.join(), self.n); var arr = [1, 2, 3], it = arr[Symbol.iterator](); for (var a of it) { if (a === 1) break; } var rest = []; for (var b of it) rest.push(b); print(rest.join());",
    "var big = []; for (var i = 0; i < 2000; i++) big.push(i); var sum = 0; for (var v of big) sum += v; print(sum); var depth = 0; function nest(n) { for (var x of [n]) { if (x > 0) nest(x - 1); else depth = 'bottom'; } } nest(50); print(depth);",
    // Written after the code, to break it.
    "var log = []; function src(name) { return { [Symbol.iterator]() { var i = 0; return { next() { return { done: ++i > 2, value: i }; }, return() { log.push('close ' + name); return {}; } }; } }; } function f() { for (var a of src('outer')) { for (var b of src('inner')) { try { return 'value'; } finally { log.push('finally'); } } } } log.push(f()); function g() { for (var a of src('o2')) { try { for (var b of src('i2')) { throw new RangeError('deep'); } } catch (e) { log.push('caught ' + e.name); } } return 'end'; } log.push(g()); print(log.join());",
    "var log = []; var it = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { log.push('return called'); throw new SyntaxError('close failed'); } }; } }; function f() { try { for (var v of it) { return 'from body'; } } catch (e) { log.push('caught ' + e.name); return 'from catch'; } finally { log.push('finally'); } } log.push(f()); function g() { for (var v of it) { try { throw new RangeError('body'); } finally { log.push('inner finally'); } } } try { g(); } catch (e) { log.push(e.name); } print(log.join());",
    "var log = []; function src() { return { [Symbol.iterator]() { var i = 0; return { next() { log.push('next'); return { done: ++i > 2, value: i }; }, return() { log.push('return'); return {}; } }; } }; } for (var v of src()) { switch (v) { case 1: continue; case 2: break; } log.push('after switch ' + v); } lab: for (var w of src()) { switch (w) { case 1: break lab; } } print(log.join());",
    "var log = []; var obj = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { log.push('closed'); return {}; } }; } }; var target = { set x(v) { throw new RangeError('setter'); } }; try { for (target.x of obj) log.push('body'); } catch (e) { log.push(e.name); } try { for (const c of obj) { c = 1; } } catch (e) { log.push(e.name); } try { for (let l of obj) { undefinedName; } } catch (e) { log.push(e.name); } print(log.join());",
    "var log = []; var obj = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { log.push('closed'); return {}; } }; } }; try { for (var v of obj) { (function () { throw new EvalError('inner function'); })(); } } catch (e) { log.push(e.name); } function thrower() { for (var v of obj) { null.x; } } try { thrower(); } catch (e) { log.push(e.name); } try { for (var v of obj) { for (var w of null) ; } } catch (e) { log.push(e.name); } print(log.join());",
    "var log = []; var counted = { [Symbol.iterator]() { var i = 0; return { next() { return { done: ++i > 3, value: i }; }, return() { log.push('closed'); return {}; } }; } }; for (var v of counted) { } log.push('ran out: not closed'); for (var w of counted) { if (w === 3) break; } for (var x of counted) { if (x === 4) break; } print(log.join());",
    "var r = (function () { for (var v of [1, 2, 3]) { if (v === 2) return v; } return 'none'; })(); var s = (function () { for (var v of []) return 'in'; return 'out'; })(); var t = (function () { var n = 0; for (var v of [1, 2, 3]) { if (v === 2) continue; n += v; } return n; })(); var u = (function () { outer: for (var a of [1, 2]) { for (var b of [10, 20]) { if (b === 20) continue outer; if (a === 2) return a + b; } } })(); print(r, s, t, u);",
    "var fns = []; for (let i of [1, 2, 3]) { fns.push(() => i); i += 10; } print(fns.map(f => f()).join()); var gs = []; for (const o of [{ v: 1 }, { v: 2 }]) { gs.push(() => o.v); o.v *= 5; } print(gs.map(f => f()).join()); var x = 'outer'; for (let x of [x]) print(typeof x);",
    "var out = []; for (var v of [1, 2]) { var captured = v; out.push(() => captured); } print(out[0](), out[1]()); var i = 'before'; for (var i of 'z') ; print(i); function h() { for (var local of [1]) ; return local; } print(h()); for (v of [9]) ; print(v);",
    "var seen = []; var it = [1, 2, 3][Symbol.iterator](); it.return = function () { seen.push('custom return'); return {}; }; for (var v of it) { if (v === 2) break; } seen.push(it.next().value); print(seen.join()); var AIP = Object.getPrototypeOf([].values()); print('return' in AIP, typeof AIP.throw, Object.getOwnPropertyNames(Object.getPrototypeOf(''[Symbol.iterator]())).join());",
    "var a = [1, 2, 3]; var out = []; for (var v of a) { out.push(v); if (v === 1) a.splice(0, 1); } print(out.join()); var b = [1, 2, 3]; var o2 = []; for (var w of b) { o2.push(w); if (w === 1) b.unshift(0); if (o2.length > 5) break; } print(o2.join()); var c = [1, 2]; var o3 = []; for (var x of c) { o3.push(x); c = [9, 9, 9]; } print(o3.join());",
    "var e = [1, 2].entries(); var first = e.next().value; first[0] = 'changed'; var second = e.next().value; print(first.join(), second.join(), first !== second, e.next().done, Object.getOwnPropertyNames(second).join()); var k = [, 'x'].keys(); print(k.next().value, k.next().value, k.next().done); var vals = [, 'x'].values(); print(vals.next().value, 0 in [, 'x']);",
    "var proxyLike = { get length() { log.push('length'); return 2; }, get 0() { log.push('0'); return 'a'; }, get 1() { log.push('1'); return 'b'; } }; var log = []; var it = Array.prototype.values.call(proxyLike); log.push('made'); it.next(); it.next(); it.next(); it.next(); print(log.join()); var neg = Array.prototype.keys.call({ length: -5 }); print(neg.next().done); var frac = Array.prototype.keys.call({ length: 1.9 }); print(frac.next().value, frac.next().done);",
    "var s = 'x\\ud800y\\udc00\\ud83d\\ude00'; var parts = []; var lens = []; for (var c of s) lens.push(c.length); print(lens.join()); var st = 'abc'[Symbol.iterator](); st.next(); var rest = []; for (var r of st) rest.push(r); print(rest.join(), st.next().done);",
    "var f = function () { var out = []; for (var a of arguments) out.push(a); return out; }; print(f(1, 2).join(), f().length); function g(a, b) { arguments[0] = 'changed'; b = 'param'; var out = []; for (var v of arguments) out.push(v); return out.join(); } print(g(1, 2)); function strict() { 'use strict'; var it = arguments[Symbol.iterator](); return [it.next().value, Object.prototype.toString.call(it)].join(); } print(strict('s')); function del() { delete arguments[Symbol.iterator]; try { for (var v of arguments) ; } catch (e) { return e.name; } } print(del(1));",
    "function tryIt(v) { try { for (var x of v) ; return 'ok'; } catch (e) { return e.name + ':' + (e instanceof TypeError); } } print(tryIt(0), tryIt(NaN), tryIt(Symbol()), tryIt({ length: 1, 0: 'a' }), tryIt(Object.create([1])), tryIt(Object(1)), tryIt({ [Symbol.iterator]: () => ({ next: () => ({ done: true }) }) }), tryIt({ [Symbol.iterator]: () => ({ next: () => null }) }), tryIt({ [Symbol.iterator]: () => ({ next: () => ({}) , n: 0 }).constructor }));",
    "var log = []; var tricky = { [Symbol.iterator]() { var i = 0; return { next() { i++; return i === 1 ? { value: 'v' } : i === 2 ? { done: 0, value: undefined } : i === 3 ? { done: null } : { done: 1, value: 'ignored' }; } }; } }; for (var v of tricky) log.push(typeof v); print(log.join()); var fnResult = { [Symbol.iterator]() { var n = 0; return { next() { var r = function () {}; r.done = n++ > 0; r.value = 'fn'; return r; } }; } }; for (var w of fnResult) log.push(w); print(log.join());",
    "var order = []; var o = { get [Symbol.iterator]() { order.push('getter'); return function () { order.push('called'); return { next() { return { done: true }; } }; }; } }; function side() { order.push('expression'); return o; } for (var v of side()) ; for (var w of (order.push('comma'), [])) ; print(order.join()); var count = 0; var again = { [Symbol.iterator]() { count++; return { next() { return { done: true }; } }; } }; for (var a of again) ; for (var b of again) ; print(count);",
    "var out = []; label: for (var v of [1, 2, 3]) { if (v === 2) continue label; out.push(v); } inner: { for (var w of [1, 2]) { if (w === 1) break inner; } out.push('unreached'); } a: b: for (var z of [7]) { continue a; } print(out.join()); for (var q of [1]) { for (var r of [2]) { for (var s of [3]) { out.push(q + r + s); } } } print(out.join());",
    "function deep() { var total = 0; for (var a of [1, 2]) for (var b of [1, 2]) for (var c of [1, 2]) for (var d of [1, 2]) for (var e of [1, 2]) total += a * b * c * d * e; return total; } print(deep()); var temps = 0; for (var x of [1, 2, 3]) { var t1 = x + 1, t2 = t1 * 2, t3 = [t1, t2].map(function (n) { return n + x; }); temps += t3[0] + t3[1] + (x > 1 ? temps : 0); } print(temps);",
    "class Range { constructor(a, b) { this.a = a; this.b = b; } [Symbol.iterator]() { var i = this.a, b = this.b; return { next: () => i < b ? { done: false, value: i++ } : { done: true, value: undefined } }; } } var sum = 0; for (var n of new Range(0, 5)) sum += n; class Doubled extends Range { [Symbol.iterator]() { var inner = super[Symbol.iterator](); return { next() { var r = inner.next(); return r.done ? r : { done: false, value: r.value * 2 }; } }; } } var d = []; for (var m of new Doubled(1, 4)) d.push(m); print(sum, d.join());",
    "var holder = { list: [1, 2, 3], total() { var t = 0; for (var v of this.list) t += v; return t; }, arrow() { var t = []; for (const v of this.list) t.push(() => this.list.length + v); return t.map(f => f()).join(); } }; print(holder.total(), holder.arrow());",
    "var it = [1, 2, 3].values(); var copy = Object.create(it); try { copy.next(); } catch (e) { print(e.name); } var mixed = [][Symbol.iterator].call('ab'); print(mixed.next().value, Object.prototype.toString.call(mixed)); var strNext = ''[Symbol.iterator]().next; try { strNext.call([].values()); } catch (e) { print(e.name); } try { [].values().next.call(''[Symbol.iterator]()); } catch (e) { print(e.name); } try { strNext.call('str'); } catch (e) { print(e.name); }",
];

#[test]
fn for_of_answers_as_the_fork_does() {
    same(FOR_OF.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork is wrong about `for-of`, with the answers of Chrome for Testing 148.0.7778.216: a `break` to a
/// label outside two loops closes both iterators (the fork leaves the outer one open).
const FOR_OF_AS_CHROME: &[(&str, &str)] = &[
    (
        "var log = []; function it(name) { return { [Symbol.iterator]() { var n = 0; return { next() { return { done: ++n > 2, value: name + n }; }, return() { log.push('close ' + name); return {}; } }; } }; } outer: for (var a of it('a')) { for (var b of it('b')) { log.push(a + b); if (a === 'a1') continue outer; break outer; } } print(log.join());",
        "a1b1,close b,a2b1,close b,close a\n# ok\n",
    ),
    // Three loops deep: every iterator between the jump and its label is closed, innermost first.
    (
        "var log = []; function src(name, n) { return { [Symbol.iterator]() { var i = 0; return { next() { return { done: ++i > n, value: name + i }; }, return() { log.push('close ' + name); return {}; } }; } }; } a: for (var x of src('x', 3)) { b: for (var y of src('y', 3)) { for (var z of src('z', 3)) { if (y === 'y1') continue b; if (x === 'x1') continue a; break a; } } } print(log.join());",
        "close z,close z,close y,close z,close z,close y,close x\n# ok\n",
    ),
];

#[test]
fn for_of_answers_as_chrome_does_where_the_fork_is_wrong() {
    as_chrome(FOR_OF_AS_CHROME);
}

/// Rest parameters, and spread in array literals, calls, `new`, `super(...)` and object literals. Chrome for Testing
/// 148.0.7778.216 gives the same answers.
const REST_AND_SPREAD: &[&str] = &[
    "function f(a, ...rest) { return a + '|' + rest.join() + '|' + rest.length + '|' + Array.isArray(rest); } print(f(), f(1), f(1, 2), f(1, 2, 3, 4), f.length, (function (...all) {}).length, ((a, b, ...c) => c.length)(1, 2, 3, 4, 5));",
    "function g(...args) { args.push('own'); return [args.length, arguments.length, args !== arguments, Object.getPrototypeOf(args) === Array.prototype, args.hasOwnProperty('callee')].join(); } print(g(1, 2)); var arrow = (...r) => r.reverse().join(''); print(arrow('a', 'b', 'c')); var o = { m(x, ...y) { return this === o && y.length; } }; print(o.m(1, 2, 3)); class C { constructor(...a) { this.a = a; } static s(...a) { return a.length; } } print(new C(1, 2).a.join(), C.s(), C.length);",
    "function h(a, b = a, ...rest) { arguments[0] = 'changed'; return [a, b, rest.length, arguments.length, arguments[0]].join(); } print(h(1), h(1, 2, 3, 4)); var strictRest = (function () { 'use strict'; return function (...r) { return typeof r + r.length + (this === undefined); }; })(); print(strictRest()); function shadow(...arguments) { return arguments.length + ':' + Array.isArray(arguments); } print(shadow(1, 2, 3)); function inner(...outer) { return (() => outer.length)(); } print(inner(1, 2));",
    "var a = [1, 2], b = [...a, 3, ...a]; print(b.join(), b.length, [...a] !== a, [...[]].length, [...'hey'].join('-'), [0, ...[, 1]].length, 1 in [...[, , 'x']], [...[, 'y']][0]);",
    "function args() { return arguments.length + ':' + Array.prototype.join.call(arguments); } var list = [1, 2, 3]; print(args(...list), args(0, ...list), args(...list, 4), args(...list, ...list), args(...[]), args(...'ab'), args(...[, 1]));",
    "var o = { name: 'o', m() { return this.name + arguments.length; } }; var list = [1, 2]; print(o.m(...list), o['m'](...list, 3), (o.m)(...list), (0, o.m).call({ name: 'c' }, ...list)); function Ctor(a, b) { this.sum = a + b; this.n = arguments.length; } var made = new Ctor(...[1, 2, 3]); print(made.sum, made.n, made instanceof Ctor, new Ctor(...[], 5, ...[6]).sum, new (class { constructor(...a) { this.a = a; } })(...'xy').a.join());",
    "class P { constructor(...a) { this.got = a; } } class Q extends P { constructor(...a) { super(...a, 'extra'); } } class R extends P { constructor(a) { super(...a); } } print(new Q(1, 2).got.join(), new R('ab').got.join(), new R([]).got.length); class S extends P {} print(new S(7, 8).got.join()); class T extends Array { constructor(...items) { super(...items); } } var t = new T(1, 2, 3); print(t.length, t instanceof T);",
    "var log = []; function it(name, n) { return { [Symbol.iterator]() { log.push('open ' + name); var i = 0; return { next() { return { done: ++i > n, value: name + i }; }, return() { log.push('close ' + name); return {}; } }; } }; } var r = [...it('a', 2), 'mid', ...it('b', 1)]; log.push(r.join()); function count() { return arguments.length; } log.push(count(...it('c', 3))); print(log.join('; '));",
    "var log = []; function bad(n) { return { [Symbol.iterator]() { var i = 0; return { next() { if (++i > n) throw new RangeError('next'); return { done: false, value: i }; }, return() { log.push('closed'); return {}; } }; } }; } try { [...bad(2)]; } catch (e) { log.push(e.name); } try { Math.max(...bad(1)); } catch (e) { log.push(e.name); } function tryIt(v) { try { return [...v].length; } catch (e) { return e.name; } } print(log.join(), tryIt(undefined), tryIt(null), tryIt(5), tryIt({}), tryIt(''), tryIt({ length: 2 }), tryIt([[]]));",
    "var order = []; function v(n) { order.push(n); return n; } function take() { return arguments.length; } take(v(1), ...[v(2), v(3)], v(4)); var arr = [v(5), ...(order.push('spread'), [v(6)]), v(7)]; print(order.join()); var obj = { f() { order.push('called'); } }; var cleared = []; try { obj.missing(...(cleared.push('args evaluated'), [])); } catch (e) { cleared.push(e.name); } print(cleared.join()); try { undefinedFn(...[1]); } catch (e) { print(e.name); } try { new (function () {}.bind())(...[1]); print('bound ok'); } catch (e) { print(e.name); }",
    "print(Math.max(...[1, 5, 3]), Math.min(...[]), [].concat(...[[1], [2, [3]]]).length, Array.of(...'abc').join(), [1, 2, 3].indexOf(...[2]), Array(...[3]).length, Array(...[1, 2]).length, new Array(...[4]).length); var parts = [...[1, 2].entries()]; print(parts.length, parts[1].join(), [...[5, 6].keys()].join(), [...'a\\ud83d\\ude00'].length);",
    "var a = [1, 2, 3]; var orig = Array.prototype[Symbol.iterator]; var calls = 0; Array.prototype[Symbol.iterator] = function () { calls++; return orig.call(this); }; var c = [...a]; (function () {})(...a); print(calls, c.join()); Array.prototype[Symbol.iterator] = orig; var own = [1, 2]; own[Symbol.iterator] = function () { return ['own'][Symbol.iterator](); }; print([...own].join(), Math.max(...[1, 2].map(function (x) { return x * 3; })));",
    "function f() { return [...arguments]; } print(f(1, 2).join(), Array.isArray(f()), f(...f(...f(1, 2, 3))).length); function big(n) { var a = []; for (var i = 0; i < n; i++) a.push(i); return a; } function count() { return arguments.length; } print(count(...big(1000)), [...big(3000)].length, [...big(10), ...big(10)][15]); var nested = [[1, 2], [3]]; print([...nested[0], ...nested[1]].join(), [...[...[...[1]]]].join());",
    "var o = { a: 1, b: 2 }, s = Symbol('s'); var c = { ...o, c: 3, [s]: 'sym' }; var d = { z: 0, ...c, a: 'over', ...null, ...undefined, ...5, ...'hi', ...[9] }; print(Object.keys(c).join(), Object.keys(d).join(), d.a, d[s], d[0], d[1], d.z, c !== o);",
    "var log = []; var src = { get a() { log.push('get a'); return 1; }, b: 2 }; Object.defineProperty(src, 'hidden', { value: 'h', enumerable: false }); var proto = { inherited: 1 }; var child = Object.create(proto); child.own = 'o'; var out = { ...src, ...child }; var d = Object.getOwnPropertyDescriptor(out, 'a'); print(log.join(), d.value, d.writable, d.enumerable, d.configurable, 'get' in d, Object.keys(out).join(), out.hidden, out.inherited);",
    "var target = { set x(v) { throw new RangeError('setter must not run'); } }; var withSetter = Object.create(target); var copy = { ...{ x: 1 } }; var o = { __proto__: target, ...{ x: 2 } }; print(copy.x, o.x, Object.getOwnPropertyNames(o).join()); var frozen = Object.freeze({ k: 1 }); var thawed = { ...frozen }; thawed.k = 2; print(thawed.k, Object.isFrozen(thawed)); var order = { b: 1, 2: 'two', a: 2, 1: 'one' }; print(Object.keys({ ...order }).join()); var p = { ...{ __proto__: null } }; print(Object.getPrototypeOf(p) === Object.prototype, Object.getPrototypeOf({ ...Object.create(null) }) === Object.prototype);",
    "var o = { ...{ get g() { return 'value'; } }, ...{ f() { return 'method'; } } }; print(o.g, o.f.name, typeof Object.getOwnPropertyDescriptor(o, 'g').get); var arr = { ...[1, 2] }; print(Object.keys(arr).join(), arr.length); var thrower = { get t() { throw new EvalError('getter'); } }; try { ({ before: 1, ...thrower }); } catch (e) { print(e.name); } var ord = []; var res = { a: (ord.push('a'), 1), ...(ord.push('spread'), {}), b: (ord.push('b'), 2) }; print(ord.join());",
    "function lens(...r) { return r.length; } var sparse = [1, , 3]; print(lens(...sparse), [...sparse][1], 1 in [...sparse], lens(...'\\ud83d\\ude00'), lens(...new Array(3))); var late = [1]; function grow() { late.push(2); return 9; } print([...late, grow(), ...late].join()); var same = [1, 2]; same.push(...same); print(same.join()); var self = [0]; self.push(...self, ...self); print(self.length);",
    "function d(a = 1, ...r) { return a + r.length; } print(d(undefined, 2, 3), d.length, (function (a, b = 2, ...c) {}).length); var f2 = function (...args) { return function () { return args.length + arguments.length; }; }; print(f2(1, 2)(3)); var obj = { get [['k'].join()]() { return 1; }, set v(val) { this.stored = [...val]; } }; obj.v = 'ab'; print(obj.stored.join()); class A { static m(...r) { return r; } m(...r) { return r.length; } } print(A.m(...'xyz').join(), new A().m(...[1, 2]));",
    // Written after the code, to break it.
    "function f(a, b, ...r) { return r.length + ':' + (r[0] === undefined) + ':' + (0 in r); } print(f(), f(1), f(1, 2), f(1, 2, undefined), f(...[, , ,]), [1, 2].map((...r) => r.length).join(), [3].map(function (...r) { return Array.isArray(r[2]); }).join());",
    "function both(x, ...r) { r[0] = 'r-changed'; arguments[1] = 'a-changed'; return [r[0], arguments[1], arguments.length, r.length, x].join(); } print(both(1, 2, 3)); function reassign(...r) { r = 'gone'; return arguments.length + r; } print(reassign(1, 2)); function named(...named) { return typeof named; } print(named()); function outer() { return ((...r) => arguments.length + r.length)(1, 2, 3); } print(outer('only'));",
    "function N(...r) { this.t = new.target === N; this.r = r; } var n = new N(1, 2); print(n.t, n.r.join(), N(3) === undefined, new N().r.length); class B { constructor(...r) { this.r = r; } } class D extends B { x = this.r.length; constructor(a, ...r) { super(a, ...r); this.own = r.length; } } var d = new D(1, 2, 3); print(d.r.join(), d.x, d.own, new (class extends B {})(...[9, 8]).r.join());",
    "var calls = []; function Rec(...r) { calls.push(r.length); } var bound = Rec.bind(null, 'pre'); bound(1, 2); new bound(...[1]); Rec.call(null, ...[1, 2, 3, 4]); Rec.apply(null, [1, 2]); [5].forEach(Rec); print(calls.join()); var fresh = (function (...r) { return r; }); print(fresh(1) !== fresh(1), fresh().length, Object.getOwnPropertyNames(fresh(1, 2)).join());",
    "function count() { return arguments.length; } function big(n) { var a = []; for (var i = 0; i < n; i++) a.push(i); return a; } var b = big(5000); print(count(...b), count(...b, ...b), ((...r) => r.length)(...b), Math.max(...b), [...b, ...b].length); function wide(...r) { return r[r.length - 1]; } print(wide(...big(20000)));",
    "var log = []; var src = { [Symbol.iterator]() { var i = 0; return { next() { log.push('n' + i); return { done: ++i > 2, value: i }; }, return() { log.push('return'); return {}; } }; } }; function boom() { throw new RangeError('later'); } try { [...src, boom()]; } catch (e) { log.push(e.name); } try { (function () {})(...src, boom()); } catch (e) { log.push(e.name); } try { null(...src); } catch (e) { log.push(e.name); } print(log.join());",
    "try { new (() => 1)(...[]); } catch (e) { print(e.name); } try { new 5(...[]); } catch (e) { print(e.name); } class K { constructor() {} } try { K(...[]); } catch (e) { print(e.name); } try { ({}).nope(...[]); } catch (e) { print(e.name); } try { undefinedThing(...[undefinedOther]); } catch (e) { print(e.name); } class Twice extends K { constructor() { super(...[]); try { super(...[]); } catch (e) { print(e.name); } } } new Twice(); class Arrowed extends K { constructor() { var s = (...a) => super(...a); s(1); this.ok = true; } } print(new Arrowed().ok);",
    "var o = { v: 'this', m(...r) { return this.v + r.length; } }; var k = 'm'; print(o[k](...[1]), (o.m)(...[1, 2]), o.m.call(...[{ v: 'call' }, 1, 2, 3]), o.m.bind({ v: 'bound' })(...[1]), [o][0].m(...'ab')); var getter = { get f() { return function (...r) { return this === getter && r.length; }; } }; print(getter.f(...[1, 2])); print(...['a', 'b'], ...[], ...'cd');",
    "var s = Symbol('s'); var src = { a: 1, [s]: 2, get g() { return 'got'; } }; var out = { get a() { return 'accessor'; }, set a(v) {}, ...src, get g() { return 'later getter'; } }; var da = Object.getOwnPropertyDescriptor(out, 'a'), dg = Object.getOwnPropertyDescriptor(out, 'g'); print(da.value, da.writable, typeof da.get, typeof dg.get, out.g, out[s], Object.getOwnPropertySymbols(out).length);",
    "var log = []; var tricky = { get a() { log.push('a'); delete this.b; this.added = 1; return 1; }, b: 2, c: 3 }; var copy = { ...tricky }; print(Object.keys(copy).join(), log.join()); function fn() {} fn.prop = 'p'; var args = (function () { return arguments; })('x', 'y'); print(Object.keys({ ...fn }).join(), Object.keys({ ...args }).join(), Object.keys({ ...Object('ab') }).join(), Object.keys({ ...true, ...1, ...Symbol() }).length);",
    "var o = { ...{ ['__proto__']: 'own value' } }; print(Object.getOwnPropertyNames(o).join(), Object.getPrototypeOf(o) === Object.prototype, o.__proto__ === 'own value'); var nested = { inner: { v: 1 } }; var shallow = { ...nested }; shallow.inner.v = 2; print(nested.inner.v); var n = { ...{ a: 1 }, ...{ a: 2, b: 1 }, ...{ b: 2 } }; print(n.a, n.b, Object.keys(n).join()); var e = { ...[], ...'', ...{} }; print(Object.keys(e).length, Object.getOwnPropertySymbols({ ...[1, 2] }).length);",
    "var arr = [1, 2, 3]; Object.defineProperty(arr, 1, { get() { return 'getter'; } }); print([...arr].join(), Object.getOwnPropertyDescriptor([...arr], 1).writable); var proto = [, 'from proto']; var holes = [, ,]; Object.setPrototypeOf(holes, proto); print([...holes].join('|'), [...holes].hasOwnProperty(1)); var d = Object.getOwnPropertyDescriptor([...'a'], 0); print(d.writable, d.enumerable, d.configurable, [...[1]].length, Object.keys([...[, ,]]).join());",
    "function f() { return [...arguments].length; } function g() { return f(...arguments); } function h() { return g(...arguments, 'extra'); } print(h(1, 2), h()); function swap(a, b) { [a, b][0]; return ((x, y) => y + x)(...[a, b]); } print(swap('1', '2')); var o = { n: 0, inc(...by) { for (var b of by) this.n += b; return this; } }; print(o.inc(1, 2).inc(...[3]).inc().n);",
    "function fib(...r) { return r.length < 2 ? r : fib(...r.slice(1)).concat(r[0]); } print(fib(1, 2, 3, 4).join()); function depth(n, ...acc) { return n === 0 ? acc.length : depth(n - 1, ...acc, n); } print(depth(100)); var curry = (f, ...a) => (...b) => f(...a, ...b); print(curry((x, y, z) => x + y + z, 1, 2)(3), curry(Math.max)(), curry(print, 'p')('q'));",
    "class V { static of(...items) { return new this(...items); } constructor(...items) { this.items = items; } get [Symbol.toStringTag]() { return 'V' + this.items.length; } } class W extends V { constructor(...items) { super(...items.reverse()); } } print(Object.prototype.toString.call(V.of(1, 2)), W.of(1, 2, 3).items.join(), V.of.length, W.length, V.of().items.length);",
    "var it = [1, 2, 3][Symbol.iterator](); it.next(); print([...it].join(), [...it].length); var st = 'abc'[Symbol.iterator](); print([...st, ...st].join()); var shared = [1, 2].values(); function pair() { return arguments.length; } print(pair(...shared, ...shared)); var ks = [...['a', 'b'].entries()].map(function (e) { return e.join(''); }); print(ks.join());",
];

#[test]
fn rest_and_spread_answer_as_the_fork_does() {
    same(REST_AND_SPREAD.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork and Chrome for Testing 148.0.7778.216 differ, and sg answers as Chrome does: spread and a rest
/// parameter define the elements of their array, so a setter on `Array.prototype` does not run.
const REST_AND_SPREAD_AS_CHROME: &[(&str, &str)] = &[(
    "var Arr = Array.prototype; var realPush = Arr.push; Arr.push = function () { throw new EvalError('push must not be used'); }; var setter = false; Object.defineProperty(Arr, 0, { set(v) { setter = true; }, configurable: true }); var made = [...'xy', 1]; function f(...r) { return r; } var rest = f('a'); delete Arr[0]; Arr.push = realPush; print(made.join(), rest.join(), setter);",
    "x,y,1 a false\n# ok\n",
)];

#[test]
fn rest_and_spread_answer_as_chrome_does() {
    as_chrome(REST_AND_SPREAD_AS_CHROME);
}

/// Destructuring: array and object patterns in declarations, assignments, parameters, loop heads and `catch`.
/// Chrome for Testing 148.0.7778.216 gives the same answers.
const DESTRUCTURING: &[&str] = &[
    "var [a, b] = [1, 2]; var [c, , d = 'dflt', ...rest] = [3, 4, undefined, 6, 7]; print(a, b, c, d, rest.join(), Array.isArray(rest)); var [e, f] = 'hi'; var [g = 1, h = g + 1] = []; var [[i, j], [k]] = [[1, 2], [3]]; print(e, f, g, h, i, j, k); var [] = []; var [m, n] = [1]; print(m, n, typeof n);",
    "let [x, y = x * 2] = [5]; const { p, q: [q1, q2] } = { p: 'P', q: [1, 2] }; print(x, y, p, q1, q2); { let [x] = ['inner']; print(x); } try { let [t1 = t2, t2] = []; } catch (e) { print(e.name); } try { const [k1] = [1]; k1 = 2; } catch (e) { print(e.name); } try { let { z1 } = null; } catch (e) { print(e.name); } try { var { z2 } = undefined; } catch (e) { print(e.name); } try { var [z3] = {}; } catch (e) { print(e.name); } try { var [z4] = null; } catch (e) { print(e.name); }",
    "var a, b, o = {}, arr = []; [a, b] = [1, 2]; print(a, b); [a, b] = [b, a]; print(a, b); [o.x, o['y'], arr[0]] = [7, 8, 9]; print(o.x, o.y, arr[0]); ({ a, b: o.z, c: arr[1] = 'dflt' } = { a: 'A', b: 'B' }); print(a, o.z, arr[1]); var result = [a, b] = [10, 20, 30]; print(result.length, a, b); var r2 = ({ a } = { a: 1, extra: 2 }); print(Object.keys(r2).join()); [a, ...b] = 'xyz'; print(a, b.join()); ({ a, ...b } = { a: 1, m: 2, n: 3 }); print(Object.keys(b).join());",
    "function f1([a, b], { c, d = 'D' }, ...[e, f]) { return [a, b, c, d, e, f].join(); } print(f1([1, 2], { c: 3 }, 5, 6), f1.length); function f2({ a, b } = { a: 'da', b: 'db' }, [c] = ['dc']) { return a + b + c; } print(f2(), f2({ a: 1, b: 2 }, [3]), f2.length); var f3 = ({ x }, [y]) => x + y; print(f3({ x: 1 }, [2])); function f4({ a }) { return arguments.length + ':' + arguments[0].a + ':' + a; } print(f4({ a: 'arg' })); try { f4(); } catch (e) { print(e.name); } var o = { m({ k }) { return k; }, set s([v]) { this.v = v; } }; o.s = ['set']; print(o.m({ k: 'meth' }), o.v);",
    "var out = []; for (var [k, v] of [[1, 'a'], [2, 'b']]) out.push(k + v); for (let { id, tags: [t1] } of [{ id: 'i', tags: ['T'] }]) out.push(id + t1); for (const [a, b = 'B'] of ['x', 'yz']) out.push(a + b); var o = {}; for ([o.k, o.v] of [[1, 2]]) out.push(o.k + o.v); for ({ length: o.len } of ['four']) out.push(o.len); for (var [c] in { key: 1 }) out.push(c); for (let [c1, c2] in { ab: 1 }) out.push(c2 + c1); var fs = []; for (let [n] of [[1], [2]]) fs.push(() => n); out.push(fs[0]() + fs[1]()); print(out.join());",
    "try { throw { code: 7, info: ['i'] }; } catch ({ code, info: [first], missing = 'm' }) { print(code, first, missing); } try { throw [1, 2]; } catch ([a, b]) { print(a + b); } try { try { throw null; } catch ({ x }) { print('no'); } } catch (e) { print(e.name); } try { throw new RangeError('msg'); } catch ({ name, message, constructor: { name: cn } }) { print(name, message, cn); }",
    "var log = []; function it() { return { [Symbol.iterator]() { return { next() { log.push('next'); return { done: false, value: 1 }; }, return() { log.push('return'); return {}; } }; } }; } function boom() { throw new RangeError('default'); } try { var [a = boom()] = [undefined]; } catch (e) { log.push(e.name); } try { var [x, y = boom()] = { [Symbol.iterator]() { return { next() { log.push('n'); return { done: false, value: undefined }; }, return() { log.push('closed'); return {}; } }; } }; } catch (e) { log.push(e.name); } try { var o = { set p(v) { throw new EvalError('setter'); } }; [o.p] = it(); } catch (e) { log.push(e.name); } try { var [{ q }] = it(); log.push('ok ' + q); } catch (e) { log.push(e.name); } print(log.join(' '));",
    "var log = []; var thrower = { [Symbol.iterator]() { return { next() { throw new RangeError('next throws'); }, return() { log.push('return must not run'); return {}; } }; } }; try { var [a] = thrower; } catch (e) { log.push(e.name); } var badReturn = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { return 5; } }; } }; try { var [b] = badReturn; } catch (e) { log.push(e.name); } var throwReturn = { [Symbol.iterator]() { return { next() { return { done: false, value: 1 }; }, return() { throw new EvalError('return throws'); } }; } }; try { var [c] = throwReturn; } catch (e) { log.push(e.name); } try { var [d = (function () { throw new SyntaxError('inner'); })()] = { [Symbol.iterator]() { return { next() { return { done: false }; }, return() { throw new EvalError('masked'); } }; } }; } catch (e) { log.push(e.name); } print(log.join());",
    "var order = []; function v(n, val) { order.push(n); return val; } var o = {}; [v(1, o).a, v(2, o)[v(3, 'b')]] = v(4, [v(5, 'x'), v(6, 'y')]); print(order.join(), o.a, o.b); order = []; ({ [v(1, 'k')]: v(2, o).c, [v(3, 'l')]: v(4, o).d = v(5, 'dflt') } = v(6, { k: 'K' })); print(order.join(), o.c, o.d); order = []; var src = { get a() { order.push('get a'); return undefined; }, get b() { order.push('get b'); return 1; } }; var { a = v('default a'), b = v('default b') } = src; print(order.join());",
    "var f = ([a, b] = [1, 2], { c } = { c: a + b }) => [a, b, c].join(); print(f(), f([5, 6]), f(undefined, { c: 'given' })); function g({ a = 1, b = a + 1 } = {}, [c = b + 1] = []) { return [a, b, c].join(); } print(g(), g({ a: 10 }), g({ b: 5 }, [0])); function h2([x, y] = [3, 4], z = x + y) { return z + arguments.length; } print(h2(), h2([1, 1]), h2.length, g.length);",
    "var { a = function () {}, b = () => {}, c = class {}, d = function named() {} } = {}; print(a.name, b.name, c.name, d.name); var [e = function () {}, f = () => {}] = []; print(e.name, f.name); var g, h; [g = function () {}] = []; ({ h = () => {} } = {}); print(g.name, h.name); var o = {}; [o.fn = function () {}] = []; print(o.fn.name === ''); var { k: renamed = function () {} } = {}; print(renamed.name);",
    "var s = Symbol('s'); var src = { a: 1, b: 2, [s]: 'sym', get g() { return 'getter'; } }; Object.defineProperty(src, 'hidden', { value: 'h', enumerable: false }); var { a, ...rest } = src; var d = Object.getOwnPropertyDescriptor(rest, 'g'); print(Object.keys(rest).join(), rest[s], d.value, d.writable, 'hidden' in rest, Object.getPrototypeOf(rest) === Object.prototype); var { ...copy } = 'ab'; var { 0: z, ...tail } = [1, 2, 3]; var { [s]: sv, ...noSym } = src; print(Object.keys(copy).join(), Object.keys(tail).join(), sv, Object.getOwnPropertySymbols(noSym).length); var proto = { inherited: 1 }; var { ...own } = Object.create(proto); print('inherited' in own);",
    "function swap(arr, i, j) { [arr[i], arr[j]] = [arr[j], arr[i]]; return arr; } print(swap([1, 2, 3], 0, 2).join()); var a = 1, b = 2, c = 3; [a, b, c] = [c, a, b]; print(a, b, c); var fib = [0, 1]; for (var i = 0; i < 5; i++) fib = [fib[1], fib[0] + fib[1]]; print(fib.join()); var x; var res = [x = 5] = []; print(x, res.length); var deep = { l1: { l2: { l3: ['deep'] } } }; var { l1: { l2: { l3: [dv] } } } = deep; print(dv); var [[[n1]], [[n2 = 'two']]] = [[[1]], [[]]]; print(n1, n2);",
    "var a = 'outer'; function sh({ a }) { return a; } print(sh({ a: 'param' }), a); function tdz({ a = b, b } = {}) { return a; } try { tdz(); } catch (e) { print(e.name); } function self({ a = a } = {}) { return a; } try { self(); } catch (e) { print(e.name); } print(self({ a: 'given' })); var captured = (function ({ v }, [w]) { return function () { return v + w; }; })({ v: 1 }, [2]); print(captured()); function cls({ x }) { x = x + 1; return () => x; } print(cls({ x: 1 })());",
    "class P { constructor({ a, b = 2 }, [c]) { this.sum = a + b + c; } static make([...items]) { return items.length; } get [Symbol.toStringTag]() { return 'P'; } } print(new P({ a: 1 }, [3]).sum, P.make('abcd'), P.length); class Q extends P { constructor(...[first, ...others]) { super({ a: first }, others); } } print(new Q(1, 10).sum); var gen = { ['m'+'1']([a], { b }) { return a + b; } }; print(gen.m1([1], { b: 2 }));",
    "var { a, a: again, a: { length } } = { a: 'str' }; print(a, again, length); var [x, x2 = x] = [1]; print(x, x2); var { 'quoted-key': qk, 1.5: num, valid_id: vi = 'dv' } = { 'quoted-key': 1, 1.5: 2 }; print(qk, num, vi); var count = 0; var counting = { get k() { return ++count; } }; var { k: k1, k: k2 } = counting; print(k1, k2); var nul = { n: null, u: undefined, z: 0, e: '', f: false }; var { n = 'd', u = 'd', z = 'd', e = 'd', f = 'd' } = nul; print(n, u, z, e === '', f);",
    // Written after the code, to break it.
    "var a = { a: 1, b: 2 }; var b; ({ a, b } = a); print(a, b); var x = [1, 2]; [x, x] = x; print(x); var o = { o: 'self' }; ({ o } = o); print(o); var arr = [[1, 2]]; [arr] = arr; print(arr.join()); function f(p) { [p, p] = [p + 1, p + 2]; return p; } print(f(1)); function g(q) { var { q: r, q } = { q }; return r + ':' + q; } print(g('v'));",
    "function f({ a, b }, c) { arguments[0] = 'changed'; c = 'c2'; return [a, b, typeof arguments[0], arguments[1], arguments.length].join(); } print(f({ a: 1, b: 2 }, 'c1')); function g([a], a2 = a) { return arguments.length + ':' + a + a2; } print(g(['x'])); function h({ length }, ...rest) { return length + rest.length; } print(h('abc', 1, 2)); function k(a, { b } = { b: a }) { a = 'new'; return b; } print(k('old'));",
    "function mk({ a, b = () => a }) { a = a + '!'; return b; } print(mk({ a: 'x' })()); function mk2([v]) { return [() => v, (n) => { v = n; }]; } var pair = mk2(['init']); pair[1]('set'); print(pair[0]()); var fs = []; for (var [i, j] of [[1, 2], [3, 4]]) fs.push(() => i + j); print(fs[0](), fs[1]()); var gs = []; for (let { n } of [{ n: 1 }, { n: 2 }]) gs.push(() => n++); print(gs[0](), gs[0](), gs[1]());",
    "'use strict'; var log = []; try { [undeclared1] = [1]; } catch (e) { log.push(e.name); } try { ({ undeclared2 } = { undeclared2: 1 }); } catch (e) { log.push(e.name); } const c = 1; try { [c] = [2]; } catch (e) { log.push(e.name); } try { ({ c } = { c: 3 }); } catch (e) { log.push(e.name); } var frozen = Object.freeze({ p: 1 }); try { [frozen.p] = [2]; } catch (e) { log.push(e.name); } try { ({ a: frozen.q } = { a: 1 }); } catch (e) { log.push(e.name); } print(log.join(), c, frozen.p);",
    "[sloppy1, sloppy2 = 'd'] = ['s']; ({ sloppy3, ...sloppy4 } = { sloppy3: 3, k: 1 }); print(sloppy1, sloppy2, sloppy3, Object.keys(sloppy4).join(), typeof globalThis.sloppy1); var [gv1, { gv2 }] = [1, { gv2: 2 }]; print(Object.getOwnPropertyDescriptor(globalThis, 'gv2').configurable, gv1 + gv2); let [gl1] = ['lexical']; print(gl1, 'gl1' in globalThis);",
    "var log = []; function it(name, n) { return { [Symbol.iterator]() { var i = 0; return { next() { log.push(name + ' next'); return { done: ++i > n, value: [i] }; }, return() { log.push(name + ' return'); return {}; } }; } }; } try { for (var [[v]] of it('outer', 3)) { log.push('body'); } } catch (e) { log.push(e.name); } try { for (var { x: { y } } of it('o2', 3)) { log.push('body'); } } catch (e) { log.push(e.name); } print(log.join('; '));",
    "var log = []; function it(name) { return { [Symbol.iterator]() { return { next() { log.push(name + ' next'); return { done: false, value: undefined }; }, return() { log.push(name + ' return'); return {}; } }; } }; } function boom() { throw new RangeError('boom'); } try { var [[a = boom()]] = [it('inner')]; } catch (e) { log.push(e.name); } try { var [[b] = it('dflt'), c = boom()] = it('outer'); } catch (e) { log.push(e.name); } try { [boom().y] = it('target'); } catch (e) { log.push(e.name); } print(log.join('; '));",
    "var log = []; var o = { get a() { log.push('a'); return { get b() { log.push('b'); return [1]; } }; }, get c() { log.push('c'); return undefined; } }; var { a: { b: [first] }, c = (log.push('default c'), 'dc'), ['d' + (log.push('key d'), '')]: d = (log.push('default d'), 'dd') } = o; print(log.join(), first, c, d); var keyLog = []; var badKey = { toString() { keyLog.push('toString'); throw new EvalError('key'); } }; try { var { [badKey]: v } = (keyLog.push('rhs'), {}); } catch (e) { keyLog.push(e.name); } print(keyLog.join());",
    "var s = Symbol('k'); var src = { [s]: 'sym', 5: 'five', '6': 'six', k: 'kay' }; var { [s]: sv, 5: five, [6]: six, ['k']: kay, ...rest } = src; print(sv, five, six, kay, Object.keys(rest).length, Object.getOwnPropertySymbols(rest).length); var { 1: one, ...others } = ['a', 'b', 'c']; print(one, Object.keys(others).join(), Array.isArray(others), others.length); var log = []; var getters = { get p() { log.push('p'); return 1; }, get q() { log.push('q'); return 2; }, get r() { log.push('r'); return 3; } }; var { q, ...pr } = getters; print(log.join(), Object.keys(pr).join(), Object.getOwnPropertyDescriptor(pr, 'p').get);",
    "var [a, b, c] = [1, , 3]; var [d = 'dd', e = 'de'] = [, null]; var [f, g] = new Array(2); print(a, b, c, d, e, f, g); Array.prototype[1] = 'proto'; var [h, i] = [0, ,]; delete Array.prototype[1]; print(h, i); var count = 0; var [l1 = ++count, l2 = ++count, l3 = ++count] = [undefined, 'given']; print(l1, l2, l3, count); var [...all] = [1, , 3]; print(all.length, 1 in all, all[1]);",
    "function big(n) { var a = []; for (var i = 0; i < n; i++) a.push(i); return a; } var [first, second, ...tail] = big(3000); print(first, second, tail.length, tail[2997]); var wide = {}; for (var i = 0; i < 300; i++) wide['k' + i] = i; var { k0, k299, ...most } = wide; print(k0, k299, Object.keys(most).length); function deep(n, [head, ...tl]) { return n === 0 ? head : deep(n - 1, tl); } print(deep(50, big(60)));",
    "var r1 = ([a, b] = [1, 2]) === undefined; var src = [3, 4]; var same = ([a, b] = src) === src; var o = {}; var viaComma = ([o.x] = [5], o.x); print(r1, same, viaComma, a, b); var chained; var c1, c2; chained = [c1] = [c2] = ['chain']; print(chained.join(), c1, c2); function ret() { var x, y; return [x, y] = [1, 2]; } print(ret().join()); var cond = true ? [a] = [9] : 0; print(cond.join(), a); print(typeof ({ a } = { a: 1 }), [[a]] = [[7]], a);",
    "var out = []; label: for (var [k, [v]] of [['a', [1]], ['b', [2]], ['c', [3]]]) { if (k === 'b') continue label; for (var { z } of [{ z: k + v }]) { out.push(z); if (v === 3) break label; } } print(out.join()); var obj = { p: 1, q: 2 }; var ks = []; for (var [c0, ...cs] in { abc: 1, de: 2 }) ks.push(c0 + cs.length); print(ks.join()); var t = {}; for ([t.a, t.b] of [[1, 2], [3, 4]]) ; print(t.a, t.b); for ({ length: t.n, [0]: t.z } of ['xy']) ; print(t.n, t.z);",
    "try { throw [1, [2, 3]]; } catch ([a, [b, c], d = a + b + c]) { print(a, b, c, d); } try { throw { e: 1 }; } catch ({ e, f = () => e }) { e = 2; print(f()); } var outer = 'o'; try { throw {}; } catch ({ outer = 'inner' }) { print(outer); } print(outer); try { try { throw {}; } catch ({ a = b, b }) {} } catch (err) { print(err.name); } try { throw 'str'; } catch ({ length, 0: ch }) { print(length, ch); }",
    "class A { #p = 1; set([a, { b }]) { [this.#p, this.q] = [a, b]; return this; } get() { return this.#p + this.q; } static from({ x, y }) { return new A().set([x, { b: y }]); } } print(A.from({ x: 'X', y: 'Y' }).get()); var o = { m([a] = ['dm']) { return a; }, get g() { var { v } = this; return v; }, v: 'this.v', ['c']: ({ z }) => z }; print(o.m(), o.g, o.c({ z: 'arrow' })); var bound = function ({ a }, [b]) { return this.t + a + b; }.bind({ t: 'T' }, { a: 'A' }); print(bound(['B']), bound.length);",
    "var fnames = (function ({ a = function () {}, b = class {} }, [c = () => {}]) { return [a.name, b.name, c.name].join(); })({}, []); print(fnames); try { throw {}; } catch ({ h = function () {} }) { print(h.name); } for (var { n = () => {} } of [{}]) print(n.name); var q; [q = class { static name = 'own' }] = []; print(q.name); var { r: { s = function () {} } = {} } = {}; print(s.name);",
    "function f(a, { b }, c) { return 1; } function g({ a }) { 'no directive'; return a; } print(f.length, g.length, ((a, [b], ...c) => 0).length, (function ([a] = [], b) {}).length, g({ a: 1 })); function t1({ a } = null) {} try { t1(); } catch (e) { print(e.name); } function t2([a]) {} try { t2(5); } catch (e) { print(e.name); } function t3({ a: { b } }) {} try { t3({}); } catch (e) { print(e.name); } try { new (class { constructor([x]) {} })(); } catch (e) { print(e.name); } try { var { u } = void 0; } catch (e) { print(e.name); }",
    "var p = { __proto__: { inherited: 'I' }, own: 'O' }; var { inherited, own, missing = 'M', toString: ts } = p; print(inherited, own, missing, typeof ts); var { length, 0: z, [1]: o2 } = 'hé'; print(length, z, o2); var { constructor: { name } } = []; print(name); var { x: { y: { z: zz = 'deep default' } = {} } = {} } = {}; print(zz); var [{ a: [, second] = [0, 'ds'] } = {}] = [{}]; print(second);",
];

#[test]
fn destructuring_answers_as_the_fork_does() {
    same(DESTRUCTURING.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork and Chrome for Testing 148.0.7778.216 differ, and sg answers as Chrome does. The fork leaves a
/// property that was matched by a nested pattern in the object a rest property collects, and asks an iterator that
/// has said it is done for one more value when an elision is followed by a rest element.
const DESTRUCTURING_AS_CHROME: &[(&str, &str)] = &[
    (
        "var { a, b: renamed, c = 'dc', d: { e }, ...others } = { a: 1, b: 2, d: { e: 5 }, x: 9, y: 8 }; print(a, renamed, c, e, Object.keys(others).join(), others.x); var { length } = 'abc'; var { 0: first, [1 + 1]: third } = ['p', 'q', 'r']; print(length, first, third); var {} = {}; var { valueOf } = true; print(typeof valueOf); var key = 'dyn'; var { [key]: v1 = 'none', [key + '2']: v2 = 'none' } = { dyn: 'D' }; print(v1, v2);",
        "1 2 dc 5 x,y 9\n3 p r\nfunction\nD none\n# ok\n",
    ),
    (
        "var log = []; function it(n) { return { [Symbol.iterator]() { var i = 0; return { next() { log.push('next'); return { done: ++i > n, value: i }; }, return() { log.push('return'); return {}; } }; } }; } var [a] = it(3); log.push('|'); var [b, c] = it(2); log.push('|'); var [d, e, f] = it(2); log.push('|'); var [] = it(2); log.push('|'); var [...g] = it(2); log.push('|'); var [h, , ...j] = it(1); print(log.join(' '), a, b, c, d, e, f, g.join(), h, j.length);",
        "next return | next next return | next next next | return | next next next | next next 1 1 2 1 2 undefined 1,2 1 0\n# ok\n",
    ),
];

#[test]
fn destructuring_answers_as_chrome_does() {
    as_chrome(DESTRUCTURING_AS_CHROME);
}

/// `String`, its own functions and its prototype's, but for those that need a regular expression, a locale or
/// normalisation. Chrome for Testing 148.0.7778.216 gives the same answers, but for the order of own names, where
/// sg keeps the fork's.
const STRING: &[&str] = &[
    "print(typeof String, String.length, String.name, String(), String(1), String(null), String(undefined), String(true), String([1, [2, 3]]), String({}), String(Symbol('d')), String(-0), String(1e21), String(0.1 + 0.2)); var w = new String('abc'); print(typeof w, w.length, w[1], w + '', w == 'abc', w === 'abc', Object.prototype.toString.call(w), Object.keys(w).join(), new String().length); try { new String(Symbol()); } catch (e) { print(e.name); }",
    "print(Object.getOwnPropertyNames(String).join()); print(Object.getOwnPropertyNames(String.prototype).join()); var d = Object.getOwnPropertyDescriptor(String, 'prototype'); print(d.writable, d.enumerable, d.configurable, String.prototype.constructor === String, Object.getPrototypeOf(String.prototype) === Object.prototype, String.prototype.length, String.prototype + '' === '', Object.prototype.toString.call(String.prototype));",
    "print(String.fromCharCode(72, 105), String.fromCharCode().length, String.fromCharCode(0x10041, -1).charCodeAt(1), String.fromCharCode('66', 67.9, null).length, String.fromCharCode.length, String.fromCodePoint(72, 0x1F600).length, String.fromCodePoint.length); try { String.fromCodePoint(-1); } catch (e) { print(e.name); } try { String.fromCodePoint(1.5); } catch (e) { print(e.name); } try { String.fromCodePoint(0x110000); } catch (e) { print(e.name); } print(String.raw({ raw: ['a', 'b', 'c'] }, 1, 2, 3), String.raw({ raw: 'xyz' }, '-', '+'), String.raw({ raw: [] }), String.raw.length);",
    "var s = 'hello'; print(s.charAt(1), s.charAt(9) === '', s.charAt(-1) === '', s.charAt(), s.charCodeAt(0), s.charCodeAt(9), s.codePointAt(0), s.codePointAt(9), s.at(0), s.at(-1), s.at(9), s.at(-9), 'a\\ud83d\\ude00'.codePointAt(1), 'a\\ud83d\\ude00'.codePointAt(2), 'a\\ud83d\\ude00'.at(-1).length, s.charAt(1.9), s.charAt('1'), s.charAt(NaN), s.charAt(Infinity) === '');",
    "var s = 'abcabc'; print(s.indexOf('c'), s.indexOf('c', 3), s.indexOf('c', -5), s.indexOf(''), s.indexOf('', 99), s.indexOf('x'), s.lastIndexOf('c'), s.lastIndexOf('c', 4), s.lastIndexOf('c', -1), s.lastIndexOf(''), s.lastIndexOf('a', NaN), s.includes('bca'), s.includes('bca', 2), s.startsWith('abc'), s.startsWith('abc', 3), s.startsWith(''), s.endsWith('abc'), s.endsWith('abc', 3), s.endsWith('abc', 2), 'undefined'.indexOf(), 'null'.includes(null), 's1'.indexOf(1));",
    "var s = 'abcdef'; print(s.slice(1, 3), s.slice(-2), s.slice(2, -1), s.slice(4, 2) === '', s.slice(), s.slice(NaN, 2), s.substring(1, 3), s.substring(3, 1), s.substring(-5, 2), s.substring(2), s.substring(NaN, Infinity), s.substr(1, 2), s.substr(-3), s.substr(-3, 2), s.substr(2, -1) === '', s.substr(9) === '', s.slice(undefined, undefined), s.substring(2, undefined), s.substr(1, undefined));",
    "print('ab'.concat('cd', 1, null, undefined, [2, 3]), ''.concat(), 'x'.repeat(3), 'ab'.repeat(0) === '', ''.repeat(5) === '', 'ab'.repeat(2.9), 'a'.padStart(3), 'a'.padStart(3, 'xy'), 'a'.padEnd(4, 'xy'), 'abc'.padStart(2), 'a'.padEnd(3, ''), 'a'.padStart(5, 'ab') + '|', '5'.padStart(3, 0), 'a'.padEnd(3, undefined) + '|'); try { 'a'.repeat(-1); } catch (e) { print(e.name); } try { 'a'.repeat(Infinity); } catch (e) { print(e.name); } try { 'a'.repeat(2 ** 31); } catch (e) { print(e.name); }",
    "print('[' + '  a b \\t\\n'.trim() + ']', '[' + '  a '.trimStart() + ']', '[' + '  a '.trimEnd() + ']', '\\u00a0\\ufeff\\u2028x\\u3000\\u1680'.trim().length, '\\u200bx'.trim().length, ''.trim() === '', String.prototype.trimLeft === String.prototype.trimStart, String.prototype.trimRight === String.prototype.trimEnd, String.prototype.trimLeft.name, String.prototype.trimRight.name);",
    "print('Hello Wörld ΑΒΓ'.toLowerCase(), 'Hello wörld straße ǆ'.toUpperCase(), 'İ'.toLowerCase().length, 'ΟΔΟΣ'.toLowerCase(), 'Σ'.toLowerCase(), 'ΑΣ ΑΣΑ'.toLowerCase(), 'ŉ'.toUpperCase().length, 'ﬁ'.toUpperCase(), '\\ud801\\udc00'.toLowerCase() === '\\ud801\\udc28', 'a\\ud800b'.toUpperCase().charCodeAt(1), ''.toUpperCase() === '', 'ǅ'.toLowerCase(), 'ǅ'.toUpperCase());",
    "print('a,b,,c'.split(',').join('|'), 'a,b,c'.split(',', 2).join('|'), 'abc'.split('').join('|'), 'abc'.split().length, ''.split('').length, ''.split(',').length, ''.split().length, 'abc'.split('abc').length, 'a1b1c'.split(1).join('|'), 'abc'.split(undefined, 0).length, 'a b'.split(' ', -1).length, 'a b c'.split(' ', 4294967297).length, 'aXXbXXc'.split('XX').join('|'), 'abc'.split('', 2).join('|'), '\\ud83d\\ude00'.split('').length, 'x'.split('x').length, Array.isArray('a'.split('a')));",
    r#"print('a-b-c'.replace('-', '+'), 'a-b-c'.replaceAll('-', '+'), 'abc'.replace('b', '[$&]'), 'abc'.replace('b', '[$`]'), 'abc'.replace('b', "[$']"), 'abc'.replace('b', '[$$]'), 'abc'.replace('b', '[$1]'), 'abc'.replace('b', '[$<n>]'), 'abc'.replace('x', 'y'), 'abc'.replace('', '_'), 'abc'.replaceAll('', '_'), 'aaa'.replaceAll('aa', 'b'), 'abc'.replace('b', function (m, i, s) { return '(' + m + i + s + arguments.length + ')'; }), 'a.b.c'.replaceAll('.', function (m, i) { return i; }), 'x'.replace('x', undefined), 'x'.replace(undefined, 'u'), 'undefined'.replace(undefined, 'u'), 'aXbXc'.replaceAll('X', '$&$&'));"#,
    "var custom = { [Symbol.replace](str, rep) { return 'custom:' + str + ':' + rep; }, [Symbol.split](str, limit) { return ['split', str, limit]; } }; print('s'.replace(custom, 'r'), 's'.replaceAll(custom, 'r'), 's'.split(custom, 3).join()); var nonCallable = { [Symbol.replace]: 5 }; try { 's'.replace(nonCallable, 'r'); } catch (e) { print(e.name); } var plain = { toString() { return 'b'; }, [Symbol.replace]: undefined }; print('abc'.replace(plain, 'X')); var order = []; 'abc'.replace({ toString() { order.push('search'); return 'b'; } }, { toString() { order.push('replace'); return 'r'; } }); print(order.join());",
    "print('a\\ud800b'.isWellFormed(), 'ab'.isWellFormed(), '\\ud83d\\ude00'.isWellFormed(), '\\udc00\\ud800'.isWellFormed(), 'a\\ud800b'.toWellFormed().charCodeAt(1), '\\ud83d\\ude00'.toWellFormed().length, ''.isWellFormed(), 'abc'.toString(), 'abc'.valueOf(), new String('w').toString(), new String('w').valueOf(), typeof new String('w').valueOf()); try { String.prototype.toString.call(1); } catch (e) { print(e.name); } try { String.prototype.valueOf.call({}); } catch (e) { print(e.name); }",
    "var log = []; try { String.prototype.trim.call(null); } catch (e) { log.push(e.name); } try { String.prototype.at.call(undefined, 0); } catch (e) { log.push(e.name); } try { ''.concat(Symbol()); } catch (e) { log.push(e.name); } try { 'a'.indexOf(Symbol()); } catch (e) { log.push(e.name); } print(log.join(), String.prototype.slice.call(12345, 1, 3), String.prototype.toUpperCase.call(true), String.prototype.concat.call([1, 2], 3), String.prototype.charAt.call({ toString() { return 'obj'; } }, 1), String.prototype.padStart.call(7, 3, '0'), String.prototype.split.call(123, 2).join('|'), String.prototype.repeat.call(null === 0, 2));",
    r#"print('abc'.anchor('n"x'), 'a'.big(), 'a'.blink(), 'a'.bold(), 'a'.fixed(), 'a'.fontcolor('red'), 'a'.fontsize(3), 'a'.italics(), 'a'.link('u"rl'), 'a'.small(), 'a'.strike(), 'a'.sub(), 'a'.sup(), ''.anchor.length, ''.big.length, ''.link(), ''.fontcolor(undefined)); try { String.prototype.bold.call(null); } catch (e) { print(e.name); }"#,
    "var fns = ['at', 'charAt', 'charCodeAt', 'codePointAt', 'concat', 'endsWith', 'includes', 'indexOf', 'isWellFormed', 'lastIndexOf', 'padEnd', 'padStart', 'repeat', 'replace', 'replaceAll', 'slice', 'split', 'startsWith', 'substr', 'substring', 'toLowerCase', 'toString', 'toUpperCase', 'toWellFormed', 'trim', 'trimEnd', 'trimStart', 'valueOf']; var out = []; for (var n of fns) { var f = String.prototype[n]; var d = Object.getOwnPropertyDescriptor(String.prototype, n); out.push(n + f.length + (f.name === n ? '' : '!' + f.name) + (d.writable && !d.enumerable && d.configurable ? '' : '!attrs') + ('prototype' in f ? '!proto' : '')); } print(out.join()); try { new String.prototype.trim(); } catch (e) { print(e.name); }",
    "var order = []; function arg(n, v) { return { valueOf() { order.push(n); return v; }, toString() { order.push(n + 's'); return String(v); } }; } 'abcdef'.slice(arg('a', 1), arg('b', 3)); 'abc'.padStart(arg('len', 5), arg('fill', 'x')); 'abc'.indexOf(arg('search', 'b'), arg('pos', 0)); 'abc'.substring(arg('s', 0), arg('e', 1)); 'a'.padStart(arg('short', 0), arg('unused', 'x')); print(order.join()); var thisOrder = []; try { String.prototype.indexOf.call(undefined, { toString() { thisOrder.push('arg'); return ''; } }); } catch (e) { thisOrder.push(e.name); } print(thisOrder.join());",
    "class MyStr extends String { shout() { return this.toUpperCase() + '!'; } } var m = new MyStr('sub'); print(m.shout(), m.length, m instanceof String, m instanceof MyStr, Object.prototype.toString.call(m), m[0], typeof m.valueOf(), Object.getPrototypeOf(m) === MyStr.prototype); var viaReflectLike = String.call({ not: 'used' }, 5); print(typeof viaReflectLike, viaReflectLike); var iter = 'a\\ud83d\\ude00b'[Symbol.iterator](); var parts = []; for (var ch of 'a\\ud83d\\ude00b') parts.push(ch.length); print(parts.join(), [...new String('xy')].join('|'), String.prototype[Symbol.iterator].name);",
    "var big = 'ab'.repeat(500); print(big.length, big.indexOf('ba', 900), big.lastIndexOf('ab'), big.slice(-3), big.split('b').length, big.replaceAll('a', '').length, big.toUpperCase().charAt(999), big.padEnd(1005, 'xyz').slice(-5), big.concat(big).length, big.trim().length, big.substring(998), big.at(-1), big.endsWith('abab'), big.includes('aa'));",
    // Written after the code, to break it.
    "var w = new String('héllo'); w.extra = 1; w[9] = 'nine'; var d = Object.getOwnPropertyDescriptor(w, 0); var dl = Object.getOwnPropertyDescriptor(w, 'length'); print(Object.keys(w).join(), w.length, 5 in w, 4 in w, delete w[9], Object.getOwnPropertyNames(w).join(), d.value, d.writable, d.enumerable, d.configurable, dl.value, dl.writable, dl.enumerable, dl.configurable); w.length = 2; w[0] = 'X'; print(w.length, w[0], Object.isFrozen(w), w.valueOf());",
    "var calls = []; var o = { toString() { calls.push('toString'); return 'OBJ'; }, valueOf() { calls.push('valueOf'); return 1; } }; print(String(o), '' + o, `${o}`, 'x'.concat(o), calls.join()); var sym = Symbol('q'); print(String(sym), Object(sym).toString(), String(Object('s')), String(new String(5)), String(String));",
    "print('abc'.indexOf('c', 2.9), 'abc'.indexOf('a', -Infinity), 'abc'.indexOf('', Infinity), 'abc'.lastIndexOf('', -Infinity), 'abc'.lastIndexOf('c', 1.9), 'abc'.lastIndexOf('abcd'), 'aaa'.lastIndexOf('aa'), 'aaa'.indexOf('aa', 1), 'abc'.includes('', 99), 'abc'.startsWith('', 99), 'abc'.endsWith('', -5), 'abc'.endsWith('a', 1), 'abc'.startsWith('c', 2), 'abc'.startsWith('bc', 1.9), ''.indexOf(''), ''.lastIndexOf(''), ''.includes(''), 'abc'.indexOf('abcd'), 'ab'.startsWith('abc'), 'ab'.endsWith('abc'));",
    "var log = []; var re = { [Symbol.match]: true, toString() { return 'a'; } }; for (var m of ['includes', 'startsWith', 'endsWith']) { try { 'a'[m](re); log.push('ok'); } catch (e) { log.push(e.name); } } re[Symbol.match] = 0; print(log.join(), 'a'.includes(re), 'a'.indexOf(re)); var g = { [Symbol.match]: true, flags: 'i', toString() { return 'b'; } }; try { 'abc'.replaceAll(g, 'x'); } catch (e) { print(e.name); } g.flags = 'gi'; print('abc'.replaceAll(g, 'x'), 'abc'.replace(g, 'y')); g.flags = undefined; try { 'abc'.replaceAll(g, 'x'); } catch (e) { print(e.name); }",
    "print('a'.padStart(2 ** 31 > 0 ? 3 : 0, '12345'), 'abc'.padEnd(6, '12'), 'abc'.padStart(-1), 'abc'.padStart(NaN), 'abc'.padEnd(3.9, 'x'), 'abc'.padEnd(4.9, 'x'), 'abc'.padStart('5', 0), 'x'.padEnd(3, 'ab').length, '\\ud83d\\ude00'.padStart(3, '\\ud83d\\ude00').length); try { 'a'.padStart(2 ** 30); } catch (e) { print(e.name); } try { 'a'.padEnd(Infinity, 'b'); } catch (e) { print(e.name); } print('ok'.padEnd(Infinity, ''), 'ab'.repeat('2'), 'ab'.repeat(), 'ab'.repeat(null) === '', 'ab'.repeat(0.9) === '', 'ab'.repeat(-0.9) === ''); try { 'ab'.repeat(2 ** 29); } catch (e) { print(e.name); } print(''.repeat(2 ** 31 - 1) === '');",
    "print('a\\ud83d\\ude00b'.slice(1, 2).length, 'a\\ud83d\\ude00b'.substring(2, 3).charCodeAt(0), 'abc'.slice(-Infinity, Infinity), 'abc'.slice(Infinity) === '', 'abc'.slice('1', '2'), 'abc'.slice(null, 1), 'abc'.slice(true), 'abc'.substring(Infinity, -Infinity), 'abc'.substring('a', 'b') === '', 'abc'.substr(-Infinity, 1), 'abc'.substr(1, Infinity), 'abc'.substr(Infinity) === '', 'abc'.substr(NaN, NaN) === '', 'abc'.substr(), 'abc'.substr(-1, 5), 'abc'.at(-0), 'abc'.at(2.9), 'abc'.at(-0.9), 'abc'.at(NaN), 'abc'.at(Infinity), 'abc'.codePointAt(-0), 'abc'.charCodeAt(-0.5));",
    "print('a b  c'.split(' ').length, 'abc'.split('b', 1).join(), 'abc'.split('', 0).length, 'abc'.split('c').join('|') + '|', 'abc'.split('a').join('|'), 'aaa'.split('aa').join('|'), 'abab'.split('ab').length, 'abc'.split(null).length, 'anullb'.split(null).join('|'), 'aundefinedb'.split(undefined).length, 'a,b'.split(',', undefined).length, 'a,b'.split(',', null).length, 'a,b'.split(',', '1').length, 'a,b,c'.split(',', 2 ** 32 + 1).length, 'a,b,c'.split(',', -1).length, 'a,b,c'.split(',', 1.9).length, 'x'.split(['x']).length, 'x1,2y'.split([1, 2]).join('|'));",
    "var order = []; var sep = { toString() { order.push('sep'); return ','; } }; var lim = { valueOf() { order.push('limit'); return 2; } }; print('a,b,c'.split(sep, lim).join('|'), order.join()); order = []; var search = { toString() { order.push('search'); return 'b'; } }; var fn = function () { order.push('fn'); return { toString() { order.push('result'); return 'R'; } }; }; print('abcb'.replaceAll(search, fn), order.join()); order = []; try { 'abc'.replace('b', function () { throw new RangeError('in fn'); }); } catch (e) { order.push(e.name); } try { 'abc'.replace('b', { toString() { throw new EvalError('tpl'); } }); } catch (e) { order.push(e.name); } try { 'abc'.replace('zzz', { toString() { throw new EvalError('tpl even when no match'); } }); } catch (e) { order.push(e.name); } print(order.join());",
    r#"print('abc'.replace('b', '$'), 'abc'.replace('b', '$$$'), 'abc'.replace('b', '$0'), 'abc'.replace('b', '$00'), 'abc'.replace('b', '$10'), 'abc'.replace('b', '$&$&'), 'abc'.replace('b', "$'$`"), 'abc'.replace('b', '$<'), 'abc'.replace('b', '$<x>y'), 'abc'.replace('b', '\\$&'), 'abc'.replace('c', "$'|"), 'abc'.replace('a', '$`|'), 'aaa'.replaceAll('a', '$`'), 'aaa'.replaceAll('a', "$'"), 'abc'.replaceAll('', '$&-'), 'ab'.replaceAll('', function (m, i) { return i; }), 'xyz'.replace('y', function () { return '$&'; }), 'xyz'.replace('y', () => undefined), 'xyz'.replace('y', () => null));"#,
    r#"print('ǆ'.toUpperCase(), 'ß'.toUpperCase(), 'ß'.toLowerCase(), 'İstanbul'.toLowerCase().length, 'I'.toLowerCase(), 'ı'.toUpperCase(), 'ΣΑΣ'.toLowerCase(), 'Α Σ'.toLowerCase(), 'ΑΣ.'.toLowerCase(), 'ΑΣ1'.toLowerCase(), "ΑΣ'Α".toLowerCase(), 'ᾈ'.toLowerCase(), 'ᾀ'.toUpperCase(), 'ﬃ'.toUpperCase(), 'Ω'.toLowerCase(), 'ω'.toUpperCase(), 'Ａ'.toLowerCase(), '\u0345'.toUpperCase(), 'i̇'.toUpperCase().length, 'ա'.toUpperCase(), 'և'.toUpperCase(), 'ǰ'.toUpperCase().length, 'ⓐ'.toUpperCase(), 'ↄ'.toUpperCase(), 'ꭰ'.toUpperCase(), 'Ꭰ'.toLowerCase());"#,
    "print('\\u180e'.trim().length, '\\u0085'.trim().length, '\\u200b\\u200c'.trim().length, '\\ufeffx\\ufeff'.trim(), '\\u2028\\u2029x'.trimStart(), 'x\\u202f\\u205f'.trimEnd().length, ' \\t\\n\\v\\f\\r x'.trimStart(), '\\x1c\\x1d\\x1e\\x1f'.trim().length, ' '.trimStart() === '', ' '.trimEnd() === '', '   '.trim().length, ' a b '.trim().length, 'ab'.trim() === 'ab');",
    "print(String.fromCharCode(0xD83D, 0xDE00) === '\\ud83d\\ude00', String.fromCharCode(65536 + 65) === 'A', String.fromCharCode(NaN).charCodeAt(0), String.fromCharCode(Infinity).charCodeAt(0), String.fromCharCode(-1).charCodeAt(0), String.fromCharCode(3.99).charCodeAt(0), String.fromCodePoint().length, String.fromCodePoint(0x10FFFF).length, String.fromCodePoint('65', [66], null).length, String.fromCodePoint(0xD800).length); var errs = []; for (var bad of [NaN, Infinity, -0.5, '1.5', undefined, {}, 0x110000, 'a']) { try { String.fromCodePoint(bad); errs.push('ok'); } catch (e) { errs.push(e.name); } } print(errs.join()); try { String.fromCharCode(Symbol()); } catch (e) { print(e.name); } var seq = []; try { String.fromCodePoint({ valueOf() { seq.push(1); return 65; } }, { valueOf() { seq.push(2); return -1; } }, { valueOf() { seq.push(3); return 66; } }); } catch (e) { seq.push(e.name); } print(seq.join());",
    "print(String.raw({ raw: ['a', 'b'] }), String.raw({ raw: ['a', 'b'] }, 1, 2, 3), String.raw({ raw: { length: 3, 0: 'x', 1: 'y', 2: 'z' } }, '-'), String.raw({ raw: { length: -1 } }) === '', String.raw({ raw: 'ab' }, { toString() { return '|'; } }), String.raw({ raw: [1, null, undefined] }, true, false), String.raw({ raw: { length: '2', 0: 'p', 1: 'q' } }, 0)); for (var bad of [undefined, null, {}, { raw: null }]) { try { String.raw(bad); print('ok'); } catch (e) { print(e.name); } } print(String.raw({ raw: [] }, 1) === '', String.raw({ raw: 5 }) === '');",
    "var p = String.prototype; var saved = p.toString; p.toString = function () { return 'patched'; }; print('' + new String('real'), `${new String('real')}`, String(new String('real')), new String('real').concat('!'), 'prim' + ''); p.toString = saved; p.valueOf = function () { return 'pv'; }; print(new String('r') + '', new String('r') == 'r', new String('r') == 'pv'); delete p.valueOf; p.shout = function () { 'use strict'; return typeof this; }; p.loud = function () { return typeof this; }; print('s'.shout(), 's'.loud(), 'valueOf' in p); ",
    "var s = 'x'; s.prop = 1; print(s.prop, s.length, typeof Object(s), Object(s) == s, Object(s) === s, 'abc'[1], 'abc'[5], 'abc'['length'], 'abc'.hasOwnProperty(1), 'abc'.hasOwnProperty(3), 'abc'.hasOwnProperty('length'), Object.getOwnPropertyNames('ab').join(), Object.keys('ab').join(), Object.entries('ab').join('|'), 0 in Object('a'), 1 in Object('a')); (function () { 'use strict'; try { 'abc'[0] = 'z'; } catch (e) { print(e.name); } try { 'abc'.length = 1; } catch (e) { print(e.name); } try { 'abc'.newProp = 1; } catch (e) { print(e.name); } })();",
    r#"var names = ['anchor', 'big', 'blink', 'bold', 'fixed', 'fontcolor', 'fontsize', 'italics', 'link', 'small', 'strike', 'sub', 'sup']; var out = []; for (var n of names) out.push(String.prototype[n].call(1, 'v') + String.prototype[n].length); print(out.join(' ')); var o = []; 'x'.anchor({ toString() { o.push('attr'); return 'A'; } }); try { String.prototype.link.call(undefined, { toString() { o.push('never'); return ''; } }); } catch (e) { o.push(e.name); } print(o.join(), 'a'.fontsize('"\'<>&'), 'a'.anchor(null), 'a'.link());"#,
    "var big = 'abc'.repeat(400); print(big.length, big.split('c').length, big.split('').length, big.replaceAll('b', 'BB').length, big.replaceAll('', '-').length, big.toUpperCase().slice(0, 3), big.lastIndexOf('a'), big.indexOf('ca', 1190), [...big.slice(0, 5)].join('|'), big.padStart(1210, 'xy').slice(0, 11), big.replace('c', (m, i, s) => s.length), big.concat(big, big).length, big.includes('cba'), big.endsWith('abc', 1197), big.at(-1200));",
    "class S2 extends String { constructor(v) { super(v); this.tag = 't'; } } var s2 = new S2('abc'); print(s2.tag, s2.length, s2.slice(1), Object.keys(s2).join(), s2.constructor === S2, String(s2), s2 + 'd', [...s2].length, s2.toString === String.prototype.toString);",
    // These stood among what is not built, until it was.
    "print('abc'.toUpperCase());",
    "print(typeof 'abc'.split);",
    "print('abc'.constructor === Object);",
    "print('' + Object('s'));",
    "'use strict'; try { 'str'.trim = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var s = 'str'; s.trim = 1; print('kept going');",
];

#[test]
fn string_answers_as_the_fork_does() {
    same(STRING.iter().map(|p| (*p).to_owned()).collect());
}

/// Symbols: as values, as keys, and the ones the language itself looks up (`toPrimitive`, `hasInstance`,
/// `toStringTag`, `species`, `isConcatSpreadable`). Chrome for Testing 148.0.7778.216 gives the same answers.
const SYMBOLS: &[&str] = &[
    "print(typeof Symbol === 'function');",
    "var a = [1]; a.constructor = {}; print(a.map(function(v) { return v; }).length);",
    "var s = Symbol('a'); print(typeof s, s.toString(), s.description, Symbol().description, Symbol().toString(), Symbol('').description === '', Symbol(undefined).description, Symbol(null).toString());",
    "var s = Symbol('k'), o = {}; o[s] = 1; print(o[s], Object.keys(o).length, Object.getOwnPropertySymbols(o).length, Object.getOwnPropertySymbols(o)[0] === s, s in o, Object.getOwnPropertyNames(o).length, o.hasOwnProperty(s), o.propertyIsEnumerable(s));",
    "print(Symbol('a') === Symbol('a'), Symbol.for('a') === Symbol.for('a'), Symbol.keyFor(Symbol.for('q')), Symbol.keyFor(Symbol('q')), Symbol.for('a').description, Symbol.for(1) === Symbol.for('1'), Symbol.for().description, Symbol.keyFor(Symbol.iterator));",
    "try { new Symbol(); } catch (e) { print(e.name); } try { Symbol() + ''; } catch (e) { print(e.name); } try { +Symbol(); } catch (e) { print(e.name); } try { `${Symbol()}`; } catch (e) { print(e.name); } try { Symbol(Symbol()); } catch (e) { print(e.name); } try { Symbol.keyFor('x'); } catch (e) { print(e.name); }",
    "print(Symbol.iterator.toString(), Symbol.iterator.description, typeof Symbol.iterator, Symbol.toPrimitive.toString(), Symbol.hasInstance.description, Symbol.toStringTag.toString(), Symbol.asyncIterator.toString(), Symbol.species.toString(), Symbol.unscopables.toString(), Symbol.isConcatSpreadable.toString(), Symbol.match.toString(), Symbol.matchAll.toString(), Symbol.replace.toString(), Symbol.search.toString(), Symbol.split.toString());",
    "print(Symbol.length, Symbol.name, Symbol.prototype.constructor === Symbol, Object.getOwnPropertySymbols(Symbol.prototype).length); var d = Object.getOwnPropertyDescriptor(Symbol, 'iterator'); print(d.writable, d.enumerable, d.configurable, d.value === Symbol.iterator);",
    "var o = { [Symbol.toPrimitive](hint) { return hint === 'number' ? 42 : hint === 'string' ? 'str' : 'def'; } }; print(+o, `${o}`, o + '', o * 2, o == 'def', [o] + '', o < 43, ({})[o]);",
    "var bad = { [Symbol.toPrimitive]() { return {}; } }; try { +bad; } catch (e) { print(e.name); } var not = { [Symbol.toPrimitive]: 1 }; try { not + ''; } catch (e) { print(e.name); } var none = { [Symbol.toPrimitive]: undefined, valueOf() { return 7; } }; print(none + 1); var nul = { [Symbol.toPrimitive]: null, toString() { return 's'; } }; print(`${nul}`);",
    "class Even { static [Symbol.hasInstance](n) { return n % 2 === 0; } } print(2 instanceof Even, 3 instanceof Even); var o = { [Symbol.hasInstance]: function (v) { return v === 1; } }; print(1 instanceof o, 2 instanceof o); var p = { [Symbol.hasInstance]: undefined }; try { 1 instanceof p; } catch (e) { print(e.name); }",
    "var h = Function.prototype[Symbol.hasInstance]; print(h.call(Array, []), h.call(Array, {}), h.call({}, []), h.name, h.length); var d = Object.getOwnPropertyDescriptor(Function.prototype, Symbol.hasInstance); print(d.writable, d.enumerable, d.configurable); function F() {} Object.defineProperty(F, Symbol.hasInstance, { value: function () { return 'yes'; } }); print({} instanceof F);",
    "var o = { [Symbol.toStringTag]: 'Mine' }; print(Object.prototype.toString.call(o), Object.prototype.toString.call(Symbol()), Symbol.prototype[Symbol.toStringTag], Math[Symbol.toStringTag], Object.prototype.toString.call(Object(Symbol())));",
    "var s = Symbol('desc'), e = Symbol(), o = { [s]() {}, [e]() {}, get [Symbol.iterator]() { return 1; }, [Symbol.for('r')]: function () {}, arrow: 0, [Symbol('a')]: () => 1, [Symbol('c')]: class {} }; var k = Object.getOwnPropertySymbols(o); print(o[s].name, o[e].name === '', Object.getOwnPropertyDescriptor(o, Symbol.iterator).get.name, o[k[3]].name, o[k[4]].name, o[k[5]].name, k.length);",
    "var s = Symbol('m'); class C { [s]() {} static [s]() {} get [Symbol.toStringTag]() { return 'CC'; } static set [s](v) {} } print(C.prototype[s].name, Object.getOwnPropertyDescriptor(C, s).set.name, Object.prototype.toString.call(new C()), Object.getOwnPropertySymbols(C.prototype).length, Object.keys(C.prototype).length);",
    "var s = Symbol('w'), w = Object(s); print(typeof w, w == s, w === s, w.valueOf() === s, w.toString(), w.description, w instanceof Symbol, s instanceof Symbol, Object.getPrototypeOf(s) === Symbol.prototype); var o = {}; o[w] = 5; print(o[s], Object.getOwnPropertySymbols(o)[0] === s);",
    "var a = Symbol('a'), b = Symbol('b'), src = { x: 1, [a]: 2 }; Object.defineProperty(src, b, { value: 3, enumerable: false }); var out = Object.assign({}, src); print(out.x, out[a], out[b], Object.getOwnPropertySymbols(out).length); var d = Object.getOwnPropertyDescriptor(src, a); print(d.value, d.writable, d.enumerable, d.configurable, delete src[a], a in src, delete src[b], b in src);",
    "var s = Symbol('s'), o = { a: 1, [s]: 2, b: 3 }; var seen = []; for (var k in o) seen.push(k); print(seen.join(), Object.keys(o).join(), Object.values(o).join(), Object.entries(o).length, Object.getOwnPropertyNames(o).join(), Object.getOwnPropertySymbols(o).length);",
    "var s = Symbol('f'); class A { [s] = 1; static [s] = 2; } print(new A()[s], A[s], Object.getOwnPropertySymbols(new A()).length); var o = Object.create(null, { [s]: { value: 9, enumerable: true } }); print(o[s]); var q = Object.defineProperties({}, { [s]: { get() { return 'got'; } } }); print(q[s]);",
    "var s = Symbol('x'); try { Symbol.prototype.toString.call(1); } catch (e) { print(e.name); } try { Symbol.prototype.valueOf.call({}); } catch (e) { print(e.name); } try { Object.getOwnPropertyDescriptor(Symbol.prototype, 'description').get.call('s'); } catch (e) { print(e.name); } print(Symbol.prototype.valueOf.call(Object(s)) === s, Symbol.prototype[Symbol.toPrimitive].call(s) === s, Symbol.prototype[Symbol.toPrimitive].name, Symbol.prototype[Symbol.toPrimitive].length);",
    "var d = Object.getOwnPropertyDescriptor(Symbol.prototype, Symbol.toPrimitive); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(Symbol.prototype, Symbol.toStringTag); print(d.value, d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(Symbol.prototype, 'description'); print(typeof d.get, d.set, d.enumerable, d.configurable, d.get.name);",
    "var s = Symbol('e'), t = Symbol('e'); print(s == s, s != t, s == Object(s), !s, s ? 1 : 2, Boolean(s), s && 1, [s].indexOf(s), [t, s].includes(s), Object.is(s, s), Object.is(s, t), s === s, s == 1, s == 'e', s == null);",
    "class MyA extends Array {} var m = new MyA(1, 2, 3).map(function (x) { return x; }); print(m instanceof MyA, m.length); class Plain extends Array { static get [Symbol.species]() { return Array; } } var p = new Plain(1, 2, 3); print(p.filter(Boolean) instanceof Plain, p.slice(0) instanceof Plain, p.concat([]) instanceof Plain, p.splice(0, 1) instanceof Plain, Array[Symbol.species] === Array, typeof Object.getOwnPropertyDescriptor(Array, Symbol.species).get, Object.getOwnPropertyDescriptor(Array, Symbol.species).get.name);",
    "var o = { length: 2, 0: 'a', 1: 'b', [Symbol.isConcatSpreadable]: true }; print([1].concat(o).join()); var a = [1, 2]; a[Symbol.isConcatSpreadable] = false; print([0].concat(a).length, [0].concat(a)[1] === a); class U extends Array { static get [Symbol.species]() { return undefined; } } print(new U(1, 2).map(function (x) { return x * 2; }) instanceof U); class N extends Array { static get [Symbol.species]() { return null; } } print(new N(3, 4).slice(1).join()); class Bad extends Array { static get [Symbol.species]() { return 1; } } try { new Bad(1, 2).map(function (x) { return x; }); } catch (e) { print(e.name); }",
    "var s = Symbol('t'); try { s < 1; } catch (e) { print(e.name); } try { [s].join(); } catch (e) { print(e.name); } try { new Error(s); } catch (e) { print(e.name); } try { '' + Object(s); } catch (e) { print(e.name); } try { s.x.y; } catch (e) { print(e.name); } s.foo = 1; print(s.foo, s.toString === Symbol.prototype.toString); try { (function () { 'use strict'; s.foo = 1; })(); } catch (e) { print(e.name); }",
    "var s = Symbol('bound'); var o = { [s]() { return this; } }; var b = o[s].bind(1); print(b.name); var x = Symbol('1'), y = Symbol('1'), z = Symbol('1'), t = {}; t[y] = 'y'; t[x] = 'x'; t.n = 'n'; t[z] = 'z'; t[0] = 'zero'; print(Object.getOwnPropertySymbols(t).map(function (k) { return t[k]; }).join(), Object.getOwnPropertyNames(t).join());",
    "var s = Symbol('frozen'), o = Object.freeze({ [s]: 1 }); o[s] = 2; print(o[s], Object.isFrozen(o), Object.getOwnPropertyDescriptor(o, s).writable); var sealed = Object.seal({ [s]: 1 }); print(delete sealed[s], sealed[s]); var q = Object.preventExtensions({}); q[s] = 1; print(q[s], Object.getOwnPropertySymbols([]).length, Object.getOwnPropertySymbols(function () {}).length);",
    "var s = Symbol('acc'), log = []; var o = { get [s]() { log.push('get'); return 1; }, set [s](v) { log.push('set ' + v); } }; o[s]; o[s] = 5; o[s]++; print(log.join(), s in o); var proto = { [s]: 'inherited' }; var child = Object.create(proto); print(child[s], child.hasOwnProperty(s), s in child); child[s] = 'own'; print(child[s], proto[s]);",
    "print(typeof Symbol(), typeof Object(Symbol()), typeof Symbol, typeof Symbol.for, Symbol() instanceof Object, Object(Symbol()) instanceof Object, Symbol.for.length, Symbol.keyFor.length, Symbol.for.name, Symbol.prototype.toString.length, Symbol.prototype.valueOf.name);",
    "var s = Symbol({ toString() { return 'from object'; } }); print(s.description, Symbol(12).toString(), Symbol(true).description, Symbol('a b').toString().length); try { Symbol({ toString() { throw new RangeError('no'); } }); } catch (e) { print(e.name); } var d = Symbol('d'); print(Object(d).description, Symbol.prototype.description);",
    "var reg = Symbol.for('shared'); var o = {}; o[reg] = 1; o[Symbol.for('shared')] = 2; print(o[reg], Object.getOwnPropertySymbols(o).length, Symbol.keyFor(reg), Symbol.for('').description === '', Symbol.keyFor(Symbol.for('')) === '', Symbol.for('__proto__') === Symbol.for('__proto__'), Symbol.keyFor(Symbol.for('constructor')), Symbol.keyFor(Symbol.for('0')));",
    // Written after the code, to break it. `print` describes a symbol, as `String` does.
    "function f() { return arguments; } var a = f(1, 2); print(Object.getOwnPropertySymbols(a).length, Object.getOwnPropertySymbols(a)[0] === Symbol.iterator, typeof a[Symbol.iterator], Object.getOwnPropertyDescriptor(a, Symbol.iterator).enumerable, a[Symbol.iterator] === Array.prototype.values, a[Symbol.iterator] === Array.prototype[Symbol.iterator]);",
    "var s = Symbol('via'), o = { [s]: 'found' }; var k = { [Symbol.toPrimitive](h) { print(h); return s; } }; print(o[k], k in o, o.hasOwnProperty(k), Object.getOwnPropertyDescriptor(o, k).value); var d = {}; Object.defineProperty(d, k, { value: 1 }); print(Object.getOwnPropertySymbols(d)[0] === s);",
    "var log = []; var o = { [Symbol.toPrimitive](h) { log.push(h); return 1; } }; +o; -o; o + 1; o < 1; o == 1; `${o}`; [1, 2][o]; o * 1; Math.abs(o); o in {}; ({})[o]; o++; print(log.join());",
    "var proto = { [Symbol.toPrimitive]() { return this.v; } }; var c = Object.create(proto); c.v = 'child'; print(c + '!'); var thrower = { get [Symbol.toPrimitive]() { throw new RangeError('g'); } }; try { thrower + 1; } catch (e) { print(e.name); } var f = { [Symbol.toPrimitive]: function () { return Symbol('r'); } }; try { f + 1; } catch (e) { print(e.name); } print(typeof ({})[f]);",
    "try { 1 instanceof {}; } catch (e) { print(e.name); } try { ({}) instanceof 1; } catch (e) { print(e.name); } var order = []; var t = { get [Symbol.hasInstance]() { order.push('get'); return function () { order.push('call'); return 0; }; } }; print(1 instanceof t, order.join()); var objs = { [Symbol.hasInstance]() { return {}; } }, empty = { [Symbol.hasInstance]() { return ''; } }; print(1 instanceof objs, 1 instanceof empty);",
    "function F() {} var b = F.bind(null); print(new F() instanceof b, Object[Symbol.hasInstance]({}), Function.prototype[Symbol.hasInstance].call(b, new F()), (() => 1)[Symbol.hasInstance] === Function.prototype[Symbol.hasInstance]); try { ({}) instanceof (() => 1); } catch (e) { print(e.name); } F[Symbol.hasInstance] = function () { return true; }; print(1 instanceof F);",
    "var calls = []; function Rec(n) { calls.push(arguments.length + ':' + n); return []; } var a = [1, 2, 3]; a.constructor = { [Symbol.species]: Rec }; a.map(function (x) { return x; }); a.filter(Boolean); a.slice(1); a.splice(0, 1); a.concat([9]); print(calls.join());",
    "var a = [1]; a.constructor = null; try { a.map(function (x) { return x; }); } catch (e) { print(e.name); } a.constructor = 5; try { a.slice(); } catch (e) { print(e.name); } a.constructor = undefined; print(a.map(function (x) { return x + 1; }).join()); a.constructor = { [Symbol.species]: function () { return { length: 0 }; } }; var r = a.map(function (x) { return x * 3; }); print(Array.isArray(r), r[0], r.length);",
    "var t = { get [Symbol.isConcatSpreadable]() { throw new SyntaxError('s'); } }; try { [].concat(t); } catch (e) { print(e.name); } var w = Object('ab'); print([].concat(w).length); w[Symbol.isConcatSpreadable] = true; print([].concat(w).join()); var falsy = [1, 2]; falsy[Symbol.isConcatSpreadable] = 0; print([].concat(falsy).length); var f = function (a, b) {}; f[Symbol.isConcatSpreadable] = true; f[0] = 'x'; print([].concat(f).length, [].concat(f)[0]);",
    "var s = Symbol('st'); class A { static [s] = () => {}; static plain = class {}; [s] = function () {}; } print(A[s].name, new A()[s].name); var o = {}; o[s] = function () {}; print(o[s].name === ''); var e = { [Symbol('')]() {} }; print(e[Object.getOwnPropertySymbols(e)[0]].name, { [Symbol.for('reg')]: () => 1 }[Symbol.for('reg')].name);",
    "print(Object.getOwnPropertySymbols('abc').length, Object.getOwnPropertySymbols(1).length); try { Object.getOwnPropertySymbols(undefined); } catch (e) { print(e.name); } var s = Symbol('d'), o = { a: 1, [s]: 2 }; var ds = Object.getOwnPropertyDescriptors(o); print(Object.getOwnPropertySymbols(ds).length, ds[s].value, Object.keys(ds).join());",
    "var log = [], s1 = Symbol('1'), s2 = Symbol('2'); var src = { get [s2]() { log.push('s2'); return 0; }, get b() { log.push('b'); return 0; }, get [s1]() { log.push('s1'); return 0; }, get a() { log.push('a'); return 0; }, get 1() { log.push('1'); return 0; } }; Object.assign({}, src); print(log.join());",
    "var o = { S: Symbol }; print(typeof o.S(), typeof Symbol.call(null, 'x'), Symbol.call({}, 'y').description); class Sub extends Symbol {} try { new Sub(); } catch (e) { print(e.name); } print(Sub.prototype instanceof Symbol, Object.getPrototypeOf(Sub) === Symbol);",
    "print(Symbol.iterator in Array.prototype, typeof Array.prototype[Symbol.iterator], Array.prototype[Symbol.iterator].name, Array.prototype[Symbol.iterator].length, Array.prototype[Symbol.iterator] === Array.prototype.values, Object.getOwnPropertyDescriptor(Array.prototype, Symbol.iterator).enumerable, Object.getOwnPropertySymbols(Array.prototype).length);",
    "var s = Symbol('q'); print(s == { valueOf() { return s; } }, Symbol() == Object(Symbol()), Object(s) == Object(s), s == { [Symbol.toPrimitive]() { return s; } }); switch (s) { case Symbol('q'): print('other'); break; case s: print('same'); break; } print([s, 1, s].lastIndexOf(s), [NaN, s].includes(Symbol('q')));",
    "var s = Symbol('g'); globalThis[s] = 1; print(globalThis[s], this[s], Object.getOwnPropertySymbols(globalThis).indexOf(s) >= 0, delete globalThis[s], s in globalThis); Object.defineProperty(globalThis, s, { get() { return 'got'; }, configurable: true }); print(globalThis[s]);",
    "print(Object.prototype.toString.call({ [Symbol.toStringTag]: 1 }), Object.prototype.toString.call(Object.assign(function () {}, { [Symbol.toStringTag]: 'F' })), Object.prototype.toString.call(Object.assign([], { [Symbol.toStringTag]: '' }))); try { Object.prototype.toString.call({ get [Symbol.toStringTag]() { throw new EvalError('t'); } }); } catch (e) { print(e.name); } delete Symbol.prototype[Symbol.toStringTag]; print(Object.prototype.toString.call(Symbol()), Object.prototype.toString.call(Object(Symbol())));",
    "Symbol.iterator = 1; print(typeof Symbol.iterator, delete Symbol.iterator); try { (function () { 'use strict'; Symbol.iterator = 1; })(); } catch (e) { print(e.name); } try { (function () { 'use strict'; delete Symbol.iterator; })(); } catch (e) { print(e.name); } Symbol.custom = 1; print(Symbol.custom, delete Symbol.custom, Symbol.prototype.constructor === Symbol);",
    "try { throw Symbol('t'); } catch (e) { print(typeof e, e.description, e.toString()); } var s = Symbol('w'), w = Object(s); print(Symbol.prototype.toString.call(w), w.description, Object.getOwnPropertyNames(w).length, Object.keys(w).length); Object.setPrototypeOf(w, null); print(Symbol.prototype.valueOf.call(w) === s, typeof w.toString);",
    "var s = Symbol('same'); var o = { [s]: 1, [s]: 2 }; print(o[s], Object.getOwnPropertySymbols(o).length); var p = { [s]: 1, get [s]() { return 'getter'; } }; print(p[s]); class K { static [s]() { return 'm'; } static get [s]() { return 'g'; } } print(K[s]); var q = { [s]: 1 }; delete q[s]; q[s] = 3; print(q[s], Object.getOwnPropertyDescriptor(q, s).enumerable);",
    "var s = Symbol('len'), a = [1, 2, 3]; a[s] = 'x'; a.length = 0; print(a[s], a.length, Object.getOwnPropertySymbols(a).length); var f = function () {}; f[s] = 1; print(Object.getOwnPropertySymbols(f).length, f.length); var args = (function () { return arguments; })(1); args[s] = 2; print(Object.getOwnPropertySymbols(args).length);",
    "var s = Symbol(); print(s.toString(), s.description, Object(s).toString(), ({ [s]() {} })[s].name === '', Symbol('').toString(), Symbol(' ').toString().length, Symbol('Symbol(x)').toString(), Symbol(0).description === '0', Symbol(-0).description, Symbol([1, 2]).description, Symbol(function () {}.name).description === '');",
    "var s = Symbol('u'); print(s);",
    "print(Symbol(), Symbol('a b'), Object(Symbol('w')), [1, 'x'], Symbol.iterator, { toString() { return Symbol('no'); } }, Symbol.for('k'));",
];

#[test]
fn symbols_answer_as_the_fork_does() {
    same(SYMBOLS.iter().map(|p| (*p).to_owned()).collect());
}

/// The order an object's properties come in: every built-in object's own names, the global object's (the built-in
/// globals, then `print`, then the program's functions and its `var`s as written), and what `for-in` and
/// `Object.keys` make of a built-in property turned enumerable. The order is the fork's; Chrome keeps a function's
/// `length` and `name` first where the fork has them last.
const NAMES: &[&str] = &[
    "print(Object.getOwnPropertyNames(Object).join(' '));",
    "print(Object.getOwnPropertyNames(Object.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Function).join(' '));",
    "print(Object.getOwnPropertyNames(Function.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Array).join(' '));",
    "print(Object.getOwnPropertyNames(Array.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Error).join(' '));",
    "print(Object.getOwnPropertyNames(Error.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(TypeError).join(' '));",
    "print(Object.getOwnPropertyNames(TypeError.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(RangeError.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Math).join(' '));",
    "print(Object.getOwnPropertyNames(Boolean).join(' '));",
    "print(Object.getOwnPropertyNames(Boolean.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Object.getPrototypeOf('')).join(' '));",
    "print(Object.getOwnPropertyNames(Object.getPrototypeOf(0)).join(' '));",
    "print(Object.getOwnPropertyNames((function(){return arguments})(1,2)).join(' '));",
    "print(Object.getOwnPropertyNames((function(a){})).join(' '));",
    "print(Object.getOwnPropertyNames((function(a){'use strict'})).join(' '));",
    "print(Object.getOwnPropertyNames((() => 1)).join(' '));",
    "print(Object.getOwnPropertyNames([1,2]).join(' '));",
    "print(Object.getOwnPropertyNames(new Error('x')).join(' '));",
    "print(Object.getOwnPropertyNames(Object.keys).join(' '));",
    "print(Object.getOwnPropertyNames(Math.max).join(' '));",
    "print(Object.getOwnPropertyNames(Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get).join(' '));",
    "print(Object.getOwnPropertyNames(Function.prototype.bind.call(function f(a, b) {}, 1)).join(' '));",
    "print(Object.getOwnPropertyNames(Object('ab')).join(' '));",
    "print(Object.getOwnPropertyNames(Object(1)).join(' '));",
    "print(Object.getOwnPropertyNames(Object(true)).join(' '));",
    "var r = []; for (var k in globalThis) r.push(k); print(r.join(' ')); print(Object.keys(globalThis).join(' ')); var d = Object.getOwnPropertyDescriptor(globalThis, 'print'); print(d.writable, d.enumerable, d.configurable, typeof d.value);",
    "var names = ['URIError', 'Boolean', 'TypeError', 'Array', 'Error', 'Math', 'Object', 'globalThis', 'EvalError', 'Function', 'RangeError', 'SyntaxError', 'ReferenceError']; for (var i = 0; i < names.length; i++) Object.defineProperty(globalThis, names[i], {enumerable: true}); var r = []; for (var k in globalThis) r.push(k); print(r.join(' ')); print(Object.keys(globalThis).join(' '));",
    "var A = Array; delete globalThis.Array; delete globalThis.Math; globalThis.Array = A; Object.defineProperty(globalThis, 'Object', {enumerable: true}); var x = 1; Math = 2; print(Object.keys(globalThis).join(' '));",
    "var seen = []; Object.defineProperty(Array.prototype, 'toString', {enumerable: true}); Object.defineProperty(Array.prototype, 'unshift', {enumerable: true}); Object.defineProperty(Array.prototype, 'at', {enumerable: true}); Object.defineProperty(Object.prototype, 'isPrototypeOf', {enumerable: true}); Object.defineProperty(Object.prototype, 'toString', {enumerable: true}); Object.defineProperty(Object.prototype, 'constructor', {enumerable: true}); Object.defineProperty(Object.prototype, 'hasOwnProperty', {enumerable: true}); for (var k in []) seen.push(k); print(seen.join(' ')); Object.defineProperty(Function.prototype, 'name', {enumerable: true}); Object.defineProperty(Function.prototype, 'call', {enumerable: true}); Object.defineProperty(Object, 'keys', {enumerable: true}); Object.defineProperty(Object, 'name', {enumerable: true}); Object.defineProperty(Object, 'assign', {enumerable: true}); seen = []; for (var k in Object) seen.push(k); print(seen.join(' '));",
    "var b = 1; function g() {} var a; function e() {} var g; if (a) { var z; } for (var i = 0, j; i < 1; i++) { var y; } try { var t; } catch (x) { var c; } function e() { return 2; } var a, b; print(Object.keys(globalThis).join(' '));",
    "c2 = 1; var c1; this.c0 = 2; var c3 = 3; function c4() {} print(Object.keys(globalThis).join(' ')); delete globalThis.c2; c2 = 1; print(Object.keys(globalThis).join(' '));",
];

#[test]
fn names_come_in_the_order_the_fork_gives_them() {
    same(NAMES.iter().map(|p| (*p).to_owned()).collect());
}

/// `Math` and `Boolean`. The numbers are the fork's: where a function is approximated (`sin`, `pow`, `atan2`, ...)
/// Chrome for Testing 148.0.7778.216 gives a different last digit for 32 of the values here, and it lists the names
/// of `Math` and of `Boolean.prototype` in another order.
const MATH_AND_BOOLEAN: &[&str] = &[
    // Math: one argument.
    "var fs = ['abs', 'acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'cbrt', 'ceil', 'clz32', 'cos', 'cosh', 'exp', 'expm1']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 67108865, -67108865, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['floor', 'fround', 'log', 'log1p', 'log10', 'log2', 'round', 'sign', 'sin', 'sinh', 'sqrt', 'tan', 'tanh', 'trunc']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, -0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 4503599627370497, -4503599627370497, 9007199254740991, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789, 16777217, 3.4e38, 3.5e38, 1e-46]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    // Math: two arguments and more.
    "var fs = ['atan2', 'pow', 'imul', 'max', 'min', 'hypot']; var vs = [0, -0, 1, -1, 2, -2, 0.5, 3, 1e308, 5e-324, 4294967295, 2147483647, -2147483648, 65537, Infinity, -Infinity, NaN]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { for (var k = 0; k < vs.length; k++) { var v = Math[fs[i]](vs[j], vs[k]); r.push(1 / v === -Infinity ? '-0' : v); } } print(fs[i], r.join(' ')); }",
    "print(Math.max(), Math.min(), Math.hypot(), Math.hypot(3), Math.hypot(-3), Math.hypot(3, 4, 12), Math.hypot(NaN, Infinity), Math.hypot(Infinity, NaN), Math.hypot(1e200, 1e200), Math.hypot(1, 1, 1, 1), Math.max(1, 3, 2), Math.min(1, -3, 2), Math.max(1, NaN, 3), Math.min(NaN), 1 / Math.max(-0, 0), 1 / Math.max(0, -0), 1 / Math.min(0, -0), 1 / Math.min(-0, -0), Math.pow(2, 0.5), Math.pow(-8, 1 / 3), Math.pow(2, -1074), Math.pow(10, 308), Math.pow(10, 309), Math.pow(-2, 3), Math.pow(NaN, 0), Math.pow(1, NaN), Math.pow(-1, Infinity), Math.pow(0, -1), 1 / Math.pow(-0, 3), Math.pow(-0, -3), Math.imul(0xffffffff, 5), Math.imul(2, 2147483648.5), Math.clz32(-1), Math.clz32(0.9), Math.clz32(4294967297));",
    // What is given: every argument becomes a number, in order, before anything is worked out.
    "var log = []; function v(n, x) { return {valueOf: function () { log.push(n); return x; }}; } print(Math.max(v('a', 1), v('b', NaN), v('c', 3)), Math.min(v('d', NaN), v('e', 2)), Math.hypot(v('f', Infinity), v('g', NaN)), Math.atan2(v('h', 1), v('i', 1)), Math.pow(v('j', 2), v('k', 3)), Math.imul(v('l', 2), v('m', 3)), log.join(''));",
    "print(Math.abs('  -12  '), Math.abs(null), Math.abs(undefined), Math.abs(), Math.abs([]), Math.abs([-5]), Math.abs([1, 2]), Math.abs('x'), Math.round(true), Math.floor('0x1f'), Math.ceil({}), Math.sqrt('4', 9), Math.max('3', [4], null), Math.abs({toString: function () { return '-7'; }}));",
    "try { Math.abs({valueOf: function () { throw new RangeError('x'); }}); } catch (e) { print(e.name); } try { Math.max(1, {valueOf: function () { throw 5; }}, {valueOf: function () { print('not reached'); }}); } catch (e) { print(e); } try { Math.abs(Object.create(null)); } catch (e) { print(e.name); }",
    // Math: what it is.
    "print(Object.getOwnPropertyNames(Math).join(' ')); print(Object.prototype.toString.call(Math), '' + Math, typeof Math, Object.getPrototypeOf(Math) === Object.prototype, Object.isExtensible(Math), Object.keys(Math).length);",
    "var names = ['E', 'LN10', 'LN2', 'LOG10E', 'LOG2E', 'PI', 'SQRT1_2', 'SQRT2']; for (var i = 0; i < names.length; i++) { var d = Object.getOwnPropertyDescriptor(Math, names[i]); print(names[i], d.value, d.writable, d.enumerable, d.configurable); } Math.PI = 3; print(Math.PI, delete Math.PI);",
    "var names = ['abs', 'acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'atan2', 'cbrt', 'ceil', 'clz32', 'cos', 'cosh', 'exp', 'expm1', 'floor', 'fround', 'hypot', 'imul', 'log', 'log1p', 'log10', 'log2', 'max', 'min', 'pow', 'round', 'sign', 'sin', 'sinh', 'sqrt', 'tan', 'tanh', 'trunc']; var r = []; for (var i = 0; i < names.length; i++) { var f = Math[names[i]]; var d = Object.getOwnPropertyDescriptor(Math, names[i]); r.push(f.name + f.length + (d.writable ? 'w' : '') + (d.enumerable ? 'e' : '') + (d.configurable ? 'c' : '') + typeof f.prototype + (Object.getPrototypeOf(f) === Function.prototype)); } print(r.join(' '));",
    "var d = Object.getOwnPropertyDescriptor(globalThis, 'Math'); print(d.writable, d.enumerable, d.configurable, d.value === Math); try { new Math.abs(1); } catch (e) { print(e.name); } try { Math(); } catch (e) { print(e.name); } try { new Math(); } catch (e) { print(e.name); } var abs = Math.abs; print(abs(-3), abs.call(null, -4), Math.abs.apply(5, [-6]));",
    "Math.abs = function () { return 'mine'; }; print(Math.abs(-1)); Math.extra = 1; print(Math.extra, delete Math.floor, typeof Math.floor, Object.getOwnPropertyNames(Math).indexOf('floor'));",
    // Boolean.
    "print(Boolean(), Boolean(0), Boolean(-0), Boolean(NaN), Boolean(''), Boolean(null), Boolean(undefined), Boolean(false), Boolean(1), Boolean('0'), Boolean('false'), Boolean({}), Boolean([]), Boolean(function () {}), Boolean(Infinity), Boolean(new Boolean(false)));",
    "var b = new Boolean(0); var t = new Boolean('x'); print(typeof b, b.valueOf(), t.valueOf(), b.toString(), '' + t, b + 1, t + 1, b ? 'truthy' : 'falsy', b == false, b === false, Object.prototype.toString.call(b), b instanceof Boolean, Object.getPrototypeOf(b) === Boolean.prototype, b.constructor === Boolean);",
    "print(true.toString(), false.toString(), true.valueOf(), (false).constructor === Boolean, Object(true) instanceof Boolean, typeof Object(false), Object(true).valueOf(), true.hasOwnProperty('x'), Object.getOwnPropertyNames(new Boolean(true)).length);",
    "print(Object.getOwnPropertyNames(Boolean).join(' '), '|', Object.getOwnPropertyNames(Boolean.prototype).join(' '), Boolean.length, Boolean.name, typeof Boolean, Object.getPrototypeOf(Boolean) === Function.prototype, Boolean.prototype.constructor === Boolean, Object.prototype.toString.call(Boolean.prototype), Boolean.prototype.valueOf(), Boolean.prototype.toString(), Object.getPrototypeOf(Boolean.prototype) === Object.prototype);",
    "var d = Object.getOwnPropertyDescriptor(Boolean, 'prototype'); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(Boolean.prototype, 'valueOf'); print(d.writable, d.enumerable, d.configurable, Boolean.prototype.valueOf.length, Boolean.prototype.toString.length, Boolean.prototype.toString.name); d = Object.getOwnPropertyDescriptor(globalThis, 'Boolean'); print(d.writable, d.enumerable, d.configurable);",
    "var bad = [1, 'true', {}, null, undefined, Object.create(Boolean.prototype), [true]]; var r = []; for (var i = 0; i < bad.length; i++) { try { Boolean.prototype.valueOf.call(bad[i]); r.push('ok'); } catch (e) { r.push(e.name); } try { Boolean.prototype.toString.call(bad[i]); r.push('ok'); } catch (e) { r.push(e.name); } } print(r.join(' '), Boolean.prototype.valueOf.call(new Boolean(true)), Boolean.prototype.toString.call(false));",
    "function F() {} F.prototype = Boolean.prototype; var o = new F(); try { o.valueOf(); } catch (e) { print(e.name); } print(Boolean.call(5, 0), Boolean.apply(null, ['x']), typeof Boolean.call({}, 1)); var w = new Boolean(true); w.x = 1; w.valueOf = function () { return false; }; print(w.x, w == false, !!w, Object.keys(w));",
    "Boolean.prototype.yes = function () { return this.valueOf() ? 'yes' : 'no'; }; print(true.yes(), false.yes(), typeof (function () { return this; }).call(true), (function () { 'use strict'; return typeof this; }).call(true)); delete Boolean.prototype.yes;",
    // Math: the newer ones.
    "var vs = [0, -0, 1, -1, 1.5, 0.1, 1.0009765625, 1.00048828125, 1.000732421875, 1.00146484375, 65504, 65519.99, 65520, 65536, -65520, 1e-8, 5.960464477539063e-8, 2.9802322387695312e-8, 2.980232238769532e-8, 8.940696716308594e-8, 6.103515625e-5, 6.097555160522461e-5, 1e300, 5e-324, Infinity, -Infinity, NaN, 3.141592653589793, -1.1, 1337.1337]; var r = []; for (var i = 0; i < vs.length; i++) { var v = Math.f16round(vs[i]); r.push(1 / v === -Infinity ? '-0' : v); } print(r.join(' '), Math.f16round.length, Math.f16round.name, Math.f16round(), Math.f16round('1.5'));",
    "var x = Math.random(), y = Math.random(), n = 0; for (var i = 0; i < 2000; i++) { var z = Math.random(); if (!(z >= 0 && z < 1)) n++; } print(typeof x, x >= 0 && x < 1, x !== y, n, Math.random.length, Math.random.name);",
    // Half-precision numbers too small to be normal, which all round by one step.
    "var p = Math.pow; var lo = p(2, -15); print(Math.f16round(lo + p(2, -25) + p(2, -27)) === lo + p(2, -24), Math.f16round(lo + p(2, -25)) === lo, Math.f16round(lo + 3 * p(2, -25)) === lo + p(2, -23), Math.f16round(p(2, -14) - p(2, -26)) === p(2, -14), Math.f16round(lo * 1.3) / p(2, -24), Math.f16round(p(2, -16) * 1.7) / p(2, -24), Math.f16round(p(2, -14) * 1.0003) / p(2, -24));",
];

#[test]
fn math_and_boolean_answer_as_the_fork_does() {
    same(MATH_AND_BOOLEAN.iter().map(|p| (*p).to_owned()).collect());
}

/// The fork makes a global here. Chrome for Testing 148.0.7778.216 throws, as strict code must for a name that does
/// not exist.
#[test]
fn for_in_into_a_name_that_does_not_exist_throws_in_strict_code() {
    let got = on_script_thread(|| {
        let source = "(function () { 'use strict'; try { for (g2 in {a: 1}) {} } catch (e) { print(e.name); } })(); print(typeof g2);";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("ReferenceError\nundefined\n# ok\n"));
}

/// What the library does not have yet. Each of these runs in the fork; here each one must stop as unsupported and
/// never print an answer, because any answer would be the wrong one.
const NOT_BUILT: &[&str] = &[
    "print(typeof Map);",
    // The fork's list has the entry points of its own shell in it, which are not the program's business.
    "print(Object.getOwnPropertyNames(globalThis).length);",
    "print(typeof Object.getOwnPropertyDescriptors(globalThis));",
    "var s = new Set();",
    "print(Math.sumPrecise([1, 2]));",
    "print(JSON.stringify({}));",
    "print(parseInt('12'));",
    "if (typeof Promise !== 'undefined') print('has promises'); else print('none');",
    "print([1, [2]].flat().length);",
    "print(typeof [].flatMap);",
    "print('flat' in [] && typeof [].flat);",
    "print(Object.fromEntries([['a', 1]]).a);",
    "print(Array.from('ab').length);",
    "print((5).toFixed(2));",
    "print((255).toString(16));",
    "print('sumPrecise' in Math && typeof Math.sumPrecise);",
    "print(Object(1) + 1);",
    "print(Object.getOwnPropertyDescriptor(globalThis, 'JSON').writable);",
    "print(typeof Object.getOwnPropertyDescriptors(Array.prototype).flat.value);",
    "Object.defineProperty(Array.prototype, 'flat', {value: 1}); print([].flat);",
    "Object.defineProperties(globalThis, {Map: {value: 1}}); print(Map);",
    "'use strict'; Object.freeze(Array.prototype); try { Array.prototype.flat = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var f = new Function('return 1'); print(f());",
    "print((function() { return 1; }).toString().length > 0);",
    "var o = {valueOf: Number.prototype.valueOf};",
    "var e = new Error('m'); print(typeof e.stack);",
    "print('stack' in Error.prototype, typeof Object.getOwnPropertyDescriptor(Error.prototype, 'stack'));",
    "print(typeof console);",
    "print(typeof TypedArray);",
    "print('a'.localeCompare('b'));",
    "print(typeof 'abc'.match);",
    "print('abc'.normalize === undefined);",
    "'use strict'; try { 'str'.search = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var s = 'str'; s.matchAll = 1; print('kept going');",
];

#[test]
fn what_the_library_lacks_stops_the_program_instead_of_answering() {
    let bad = on_script_thread(|| {
        let mut bad = Vec::new();
        for source in NOT_BUILT {
            let fork = BoaEngine::new().expect("engine").run(source).render();
            if !fork.ends_with("# ok\n") {
                bad.push(format!("the fork does not run this, so it is not a fair example:\n{source}\n{fork}"));
            }
            for stress in [0, 1] {
                if let Ok(outcome) = SgEngine::with_stress(stress).try_run(source) {
                    bad.push(format!("--- stress {stress}: answered\n{source}\n--- boa\n{fork}--- sg\n{}", outcome.render()));
                }
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{} answered; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
}

/// The fork is wrong here (it throws a `ReferenceError`), so V8's answer is the pin: a body `var` named as a parameter
/// is a new binding that starts with the parameter's value when there are default expressions.
/// How deep a program may nest before the parser runs out of stack is the build's, not the language's: an
/// unoptimised parser gives up many levels before the fork does. Past that point there is no answer to give.
#[test]
fn a_program_nested_deeper_than_this_build_reads_is_not_answered() {
    let bad = on_script_thread(|| {
        let mut bad = Vec::new();
        for depth in [8, 40, 100, 400] {
            let source = format!("{}print('in');{}", "(function() {".repeat(depth), "})();".repeat(depth));
            let fork = BoaEngine::new().expect("engine").run(&source).render();
            match SgEngine::new().try_run(&source) {
                Ok(outcome) if outcome.render() != fork => bad.push(format!("depth {depth}: the fork says {fork:?}, and here {:?}\n", outcome.render())),
                Ok(_) | Err(_) => {}
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{}", bad.concat());
}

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
