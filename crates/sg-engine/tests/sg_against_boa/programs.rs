//! Written programs of the language itself.
use super::*;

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
fn written_programs_answer_as_chrome_does() {
    as_chrome("PROGRAMS", PROGRAMS.iter().map(|p| (*p).to_owned()).collect());
}

/// Numbers as text. Where two shortest decimals are equally near a number, Chrome writes the one whose last digit is
/// even.
const NUMBER_TEXT: &[&str] = &[
    "print(1639358935785925.25, -228328238980056.125, 1127111348760087.25, 18734232626290.0625, 1234567890123456.75);",
    "print(-2014963079974199.25, 1234629799683152.25, -1337863139463211.25, 1609356490002165.25, -1319435589210328.75);",
    "print(2067538989246298.75, -1667822000409487.75, 1259002766641702.75, -158153356152233.125, 154693540829716.125);",
    "print(-202967167523532.125, 178223355041483.125, -258712893904278.375, 169742178719115.375, -193619869816135.375);",
    "print(168162453975555.375, -35056407655903.0625, 33974540563183.0625, -30315825587248.0625, 26333731981229.0625);",
    "print(-12245590827889704, 10481765655059452, -14416008656547504, 17926422655092512, -3710315463367.03125);",
    "print(4173546188064.03125, -2521060654392.03125, 2922373585128.03125);",
    "print(Math.pow(2, -25), -Math.pow(2, -25), 2.98023223876953125e-8, Math.pow(2, -26), Math.pow(2, -24), Math.pow(2, 49) + 0.25, Math.pow(2, 51) - 0.25);",
    "var a = [1639358935785925.25, -228328238980056.125, 1127111348760087.25, 18734232626290.0625, 1234567890123456.75, -2014963079974199.25, 1234629799683152.25, -1337863139463211.25, 1609356490002165.25, -1319435589210328.75]; print(a.join(' '), `${a[0]}`, a[1] + '', [a[2]] + '');",
    "print(0.1 + 0.2, 1e21, 1e-7, 123456789012345680000, 5e-324, 1.7976931348623157e308, 4.35, 0.000001, 9007199254740993, 2.5, 0.5, 1.5, -1.25, 2e-323, 1.5e-323, 4.4501477170144023e-308);",
];

#[test]
fn numbers_are_written_as_chrome_writes_them() {
    as_chrome("NUMBER_TEXT", NUMBER_TEXT.iter().map(|p| (*p).to_owned()).collect());
}

/// The longest string there can be. One program, run without a collection at every allocation: it has to hold a
/// string of half that length to ask.
const STRING_LIMIT: &[&str] = &[
    "var s = 'a'; for (var i = 0; i < 28; i++) s += s; print(s.length); try { var t = s + s; print(t.length); } catch (e) { print(e instanceof RangeError, e.message); } try { print([s, s].join('').length); } catch (e) { print(e instanceof RangeError, e.message); }",
];

/// Ignored in the ordinary run: the process peaks above 3 GB (3.24 GB measured on macOS, 2.6 GB on Linux). The full run on aftermath asks for it by name
/// (`cargo test -p sg-engine --test sg_against_boa -- --ignored a_string_longer`); the check itself has a test in
/// `sg-vm` (`a_string_fits_up_to_the_longest_and_no_further`).
#[test]
#[ignore = "holds a string of 2^28 units"]
fn a_string_longer_than_chromes_longest_is_a_range_error() {
    as_chrome_unmoved("STRING_LIMIT", STRING_LIMIT.iter().map(|p| (*p).to_owned()).collect());
}

/// `~` turns its operand into a number once.
const BIT_NOT: &[&str] = &[
    "var n = 0; var o = { valueOf() { n++; return 5; } }; print(~o, n); var m = 0; var p = { [Symbol.toPrimitive]() { m++; return '7'; } }; print(~p, m, ~'3', ~null, ~undefined, ~2.9, ~-0, ~4294967296.5, ~true); try { ~Symbol(); } catch (e) { print(e.name); }",
];

#[test]
fn bitwise_not_converts_its_operand_once() {
    as_chrome("BIT_NOT", BIT_NOT.iter().map(|p| (*p).to_owned()).collect());
}
