//! Math and Boolean.
use super::*;

/// `Math` and `Boolean`: what they are, how arguments are taken, and the functions whose answers are exact.
const MATH_AND_BOOLEAN: &[&str] = &[
    // Math: no argument, one, and more than two. (The tables of every function are in `MATH_EXACT` and `MATH_DIGITS`.)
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
fn math_and_boolean_answer_as_chrome_does() {
    as_chrome("MATH_AND_BOOLEAN", MATH_AND_BOOLEAN.iter().map(|p| (*p).to_owned()).collect());
}

/// The functions of `Math` whose answer is exact, over a table of numbers: one digit off, or a zero of the wrong
/// sign, is an error.
const MATH_EXACT: &[&str] = &[
    "var fs = ['abs', 'ceil', 'clz32']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 67108865, -67108865, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['floor', 'fround', 'round', 'sign', 'sqrt', 'trunc']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, -0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 4503599627370497, -4503599627370497, 9007199254740991, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789, 16777217, 3.4e38, 3.5e38, 1e-46]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['imul', 'max', 'min']; var vs = [0, -0, 1, -1, 2, -2, 0.5, 3, 1e308, 5e-324, 4294967295, 2147483647, -2147483648, 65537, Infinity, -Infinity, NaN]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { for (var k = 0; k < vs.length; k++) { var v = Math[fs[i]](vs[j], vs[k]); r.push(1 / v === -Infinity ? '-0' : v); } } print(fs[i], r.join(' ')); }",
];

#[test]
fn the_exact_functions_of_math_answer_as_chrome_does() {
    as_chrome("MATH_EXACT", MATH_EXACT.iter().map(|p| (*p).to_owned()).collect());
}

/// The functions of `Math` the language asks only an approximation of, over a table of numbers. V8 has its own code
/// for them and the engine takes the same steps (`sg-builtins`' `fdlibm` and `glibc`), so every digit is Chrome's, on
/// every platform.
const MATH_DIGITS: &[&str] = &[
    "var fs = ['acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'cbrt', 'cos', 'cosh', 'exp', 'expm1']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 67108865, -67108865, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['log', 'log1p', 'log10', 'log2', 'sin', 'sinh', 'tan']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, -0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 4503599627370497, -4503599627370497, 9007199254740991, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789, 16777217, 3.4e38, 3.5e38, 1e-46]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['atan2', 'hypot']; var vs = [0, -0, 1, -1, 2, -2, 0.5, 3, 1e308, 5e-324, 4294967295, 2147483647, -2147483648, 65537, Infinity, -Infinity, NaN]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { for (var k = 0; k < vs.length; k++) { var v = Math[fs[i]](vs[j], vs[k]); r.push(1 / v === -Infinity ? '-0' : v); } } print(fs[i], r.join(' ')); }",
];

#[test]
fn the_approximated_functions_of_math_have_chromes_digits() {
    as_chrome("MATH_DIGITS", MATH_DIGITS.iter().map(|p| (*p).to_owned()).collect());
}

/// `tanh` and `pow`, which V8 takes from the platform's library, as this engine does: Chrome's last digits are that
/// platform's. Chrome's answers are recorded for each platform apart, in `MATH_PLATFORM.<platform>.txt`, and a
/// platform compares exactly with its own. One that has no record yet compares with another's to within a few
/// units in the last place, and says so.
const MATH_PLATFORM: &[&str] = &[
    "var fs = ['tanh']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, -0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 4503599627370497, -4503599627370497, 9007199254740991, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789, 16777217, 3.4e38, 3.5e38, 1e-46]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['pow']; var vs = [0, -0, 1, -1, 2, -2, 0.5, 3, 1e308, 5e-324, 4294967295, 2147483647, -2147483648, 65537, Infinity, -Infinity, NaN]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { for (var k = 0; k < vs.length; k++) { var v = Math[fs[i]](vs[j], vs[k]); r.push(1 / v === -Infinity ? '-0' : v); } } print(fs[i], r.join(' ')); }",
];

/// The platforms Chrome's `tanh` and `pow` are recorded for, as `record.py` names them.
const PLATFORM: &str = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    "linux-x86_64"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "macos-aarch64"
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    "windows-x86_64"
} else {
    "other"
};

#[test]
fn tanh_and_pow_have_the_digits_chrome_has_on_this_platform() {
    let programs: Vec<String> = MATH_PLATFORM.iter().map(|p| (*p).to_owned()).collect();
    let own = format!("MATH_PLATFORM.{PLATFORM}");
    if std::env::var("SG_CORPUS_DIR").is_ok() || std::path::Path::new(&recorded_path(&own)).exists() {
        against_recorded("MATH_PLATFORM", &own, programs, |want, got| want == got);
    } else {
        eprintln!("no record of Chrome's tanh and pow on {PLATFORM}: compared with Linux x86_64's, to the last digits");
        against_recorded("MATH_PLATFORM", "MATH_PLATFORM.linux-x86_64", programs, near);
    }
}

/// `sin` and `cos` at arguments where a platform's own library gives other last digits than V8's code does: the
/// engine computes them by the same steps as V8 (`sg-builtins`' `glibc`), so every digit is Chrome's on every
/// platform, and an engine that called the platform's functions instead fails here.
const MATH_SIN_COS: &[&str] = &[
    "var xs = [9.95829482055046e+18, 4073932431.827158, 4.909334896154573e+244, 4.6467417468485984e+30, -0.17515847878530622, 0.21366978529840708, -18.722941633313894, 922.7725472301245, 30.95334582030773, -590.7689612358809, -657.605554908514]; var r = []; for (var i = 0; i < xs.length; i++) r.push(Math.sin(xs[i])); print(r.join(' '));",
    "var xs = [-6.706166108111805e+156, -8.01523039336288e+106, -1.6199889565120178e+302, 0.30301278037950397, -0.3537727831862867, 2.240519723854959, -8.076714519411325, 1.9797967188060284, 1.0487149562686682, 604.6045329421759]; var r = []; for (var i = 0; i < xs.length; i++) r.push(Math.cos(xs[i])); print(r.join(' '));",
];

#[test]
fn sin_and_cos_have_chromes_digits_through_the_engine() {
    as_chrome("MATH_SIN_COS", MATH_SIN_COS.iter().map(|p| (*p).to_owned()).collect());
}
