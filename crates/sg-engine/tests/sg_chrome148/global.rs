//! The functions of the global object: `parseInt`, `parseFloat`, `isNaN`, `isFinite` and the URI functions.
use super::number::with_help;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// `parseInt`, `parseFloat`, `isNaN` and `isFinite`.
const GLOBAL: &[&str] = &[
    "var fs = ['parseFloat', 'parseInt', 'isFinite', 'isNaN', 'decodeURI', 'decodeURIComponent', 'encodeURI', 'encodeURIComponent', 'escape', 'unescape']; for (var i = 0; i < fs.length; i++) { var f = globalThis[fs[i]], d = Object.getOwnPropertyDescriptor(globalThis, fs[i]); print(fs[i], f.name, f.length, typeof f, typeof f.prototype, d.writable, d.enumerable, d.configurable, Object.getPrototypeOf(f) === Function.prototype, Object.getOwnPropertyNames(f).join(' ')); K(function () { return new f('1'); }); }",
    // parseInt: signs, white space, prefixes, what ends the digits.
    r#"var ss = ['12', '-12', '+12', ' 12', '\t\n\u000b\f\r\u00a0\ufeff\u2028\u202912', '\u180e12', '\u008512', '12 ', '12px', '12.9', '.5', '-.5', '', ' ', '-', '+', '--1', '+-1', '- 1', '0', '-0', '+0', '-0x0', '00012', '010', '0x1f', '0X1F', '-0x1f', '+0x1f', '0x', '0xg', '0x 1', ' 0x1', '0b11', '0o17', '1e3', '1e21', '1_000', '1,000', '1n', 'Infinity', 'NaN', 'null', 'x', '\u0661', '\uff11', '1\u0000', '\u00001', '9007199254740993', '-9007199254740993', '99999999999999999999', '123456789012345678901234567890', '2147483648', '4294967296', '12\ud800', '\ud83d12']; for (var i = 0; i < ss.length; i++) print(i, Z(parseInt(ss[i])), Z(parseInt(ss[i], 10)), Z(parseInt(ss[i], 16)), Z(parseInt(ss[i], 0)), Z(parseInt(ss[i], 36)));"#,
    // The radix: how it is converted, and which are none.
    "var rs = [undefined, null, 0, -0, 1, 2, 3, 8, 10, 16, 35, 36, 37, -1, -16, NaN, Infinity, -Infinity, 2.9, 36.9, 37.1, 0.9, 1.9, 4294967296, 4294967298, 4294967312, -4294967280, 4294967297, 1e300, '16', '0x10', ' 8 ', 'x', '', true, false, [16], {}, [2, 3]]; for (var i = 0; i < rs.length; i++) N(i, parseInt('11', rs[i]), parseInt('0x11', rs[i]), parseInt('zz', rs[i]), parseInt('-19', rs[i]));",
    // Every digit in every radix.
    "var ds = '0123456789abcdefghijklmnopqrstuvwxyz', us = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ'; for (var b = 2; b <= 36; b++) { var r = []; for (var i = 0; i < 36; i++) { var x = parseInt(ds[i], b), y = parseInt(us[i] + ds[i] + '!', b); r.push(x === x ? x : '-', y === y ? y : '-'); } print(b, r.join(' ')); } N(parseInt('0x10', 16), parseInt('0x10', 15), parseInt('0x10', 17), parseInt('0x10', 34), parseInt('0b1', 2), parseInt('0b1', 12), parseInt('0o7', 8), parseInt('0o7', 25), parseInt('/', 36), parseInt(':', 36), parseInt('@', 36), parseInt('[', 36), parseInt('`', 36), parseInt('{', 36));",
    // Conversions and their order.
    "N(parseInt(), parseInt(undefined), parseInt(null), parseInt(null, 36), parseInt(undefined, 36), parseInt(true, 36), parseInt(12.9), parseInt(-12.9), parseInt(-0), parseInt(-0.5), parseInt(0.5), parseInt(1e21), parseInt(1e20), parseInt(1e-7), parseInt(0.000001), parseInt(123456789012345680000), parseInt(NaN), parseInt(Infinity), parseInt(Infinity, 36), parseInt([5, 6]), parseInt({}), parseInt([]), parseInt(new Number(7)), parseInt(17, 8), parseInt(255, 16), parseInt(-255, 16), parseInt(2147483648, 10), parseInt(4294967295.5), parseInt(1.5e300)); var s = {toString: function () { log.push('s'); return '11'; }, valueOf: function () { log.push('no'); return 5; }}; N(parseInt(s, V('r', 2)), log.join('')); E(function () { return parseInt(Symbol('q'), V('never', 2)); }); E(function () { return parseInt('1', Symbol()); }); E(function () { return parseInt('', {valueOf: function () { throw new RangeError('radix'); }}); }); E(function () { return parseInt({toString: function () { throw new RangeError('text'); }}, {valueOf: function () { throw new RangeError('radix'); }}); }); E(function () { return parseInt(Object.create(null)); }); print(log.join(' ')); print(parseInt.call(null, '7'), parseInt.apply(undefined, ['7', 8]), typeof parseInt('x'));",
    // Long digits: ten and the powers of two are exact, rounded to even; the rest near enough that Chrome's digits are what is asked.
    "N(parseInt('9007199254740993', 10), parseInt('9007199254740995', 10), parseInt('90071992547409930000000000000000000000000001', 10), parseInt('90071992547409930000000000000000000000000000', 10), parseInt('20000000000001', 16), parseInt('20000000000003', 16), parseInt('200000000000010', 16), parseInt('2000000000000100000000000000000001', 16), parseInt('2000000000000100000000000000000000', 16), parseInt('100000000000000000000000000000000000000000000000000001', 2), parseInt('100000000000000000000000000000000000000000000000000011', 2), parseInt('400000000000000001', 8), parseInt('400000000000000003', 8), parseInt('100000000000000000000000001', 4), parseInt('100000000000000000000000003', 4), parseInt('20000000001', 32), parseInt('zzzzzzzzzzzzzzzzzzzz', 36), parseInt('-zzzzzzzzzzz', 36)); var z = ''; for (var i = 0; i < 350; i++) z += '0'; N(parseInt('1' + z), parseInt('-1' + z), parseInt('1' + z, 2), parseInt('1' + z, 16), parseInt('1' + z, 7), parseInt(z + '7'), parseInt('0x' + z + '7'), parseInt(z, 3), parseInt('-' + z), parseInt('1' + z + z + z, 2)); var n = ''; for (i = 0; i < 308; i++) n += '9'; N(parseInt(n), parseInt(n + '9'), parseInt('1' + n), parseInt('2' + n));",
    // The same value in every radix, 25 digits long.
    "for (var b = 2; b <= 36; b++) { var ds = '0123456789abcdefghijklmnopqrstuvwxyz', t = '', u = ''; for (var i = 0; i < 25; i++) t += ds[(i * 7 + 1) % b]; for (i = 0; i < 60; i++) u += ds[b - 1]; N(b, parseInt(t, b), parseInt(u, b), parseInt('1' + u, b)); }",
    // parseFloat's prefixes.
    r#"var ss = ['1.5', '-1.5', '+1.5', ' 1.5', '\ufeff\u20281.5', '\u180e1', '1.5 ', '1.5px', '1.5.5', '.5', '-.5', '+.5', '5.', '5.e1', '.', '-.', '.e1', '', ' ', '-', '+', '--1', '+-1', '- 1', '0', '-0', '-0.0', '+0', '-.0e5', '00.5', '1e3', '1E3', '1e+3', '1e-3', '1e', '1e+', '1e-', '1ex', '1e+x', '1e1.5', '1 e3', 'e3', '1_000.5', '1.5_5', '1e1_0', '1,5', '1n', '0x10', '-0x10', '0b1', '0o1', 'Infinity', '-Infinity', '+Infinity', 'Infinityx', ' Infinity ', 'Infinit', 'infinity', 'INFINITY', 'inf', 'NaN', 'nan', '- Infinity', '--Infinity', '1e1000', '-1e1000', '1e-1000', '-1e-1000', '1e999999999999', '1e-999999999999', '0e999999999999', '5e-324', '2e-324', '3e-324', '2.4703282292062327e-324', '2.4703282292062328e-324', '1.7976931348623157e308', '1.7976931348623159e308', '9007199254740993', '0.1', '.1e1', '123456789012345678901234567890.5', '\u0661', '1\u0000', '\u00001', '1.0000000000000001110223024625156540424', '1.0000000000000001110223024625156540423', '1.5\udc00', '\ud83d1']; for (var i = 0; i < ss.length; i++) print(i, Z(parseFloat(ss[i])));"#,
    "N(parseFloat(), parseFloat(null), parseFloat(undefined), parseFloat(true), parseFloat(-0), parseFloat(1e21), parseFloat(1e-7), parseFloat([1.5, 2]), parseFloat({}), parseFloat(new Number(2.5)), parseFloat(NaN), parseFloat(-Infinity), parseFloat('3.14', '1'), parseFloat(1.7976931348623157e308), parseFloat(5e-324), parseFloat(0.1), parseFloat(-1.5), 1 / parseFloat(-0), parseFloat({toString: function () { return '4.5x'; }, valueOf: function () { return 1; }})); E(function () { return parseFloat(Symbol()); }); E(function () { return parseFloat({toString: function () { throw new RangeError('text'); }}); }); E(function () { return parseFloat(Object.create(null)); }); var z = ''; for (var i = 0; i < 400; i++) z += '0'; N(parseFloat('1' + z + 'e-400x'), parseFloat('0.' + z + '1e401'), parseFloat('9007199254740993.' + z + '1'), parseFloat('9007199254740993.' + z + 'x1'), parseFloat('1' + z), parseFloat('-' + z), parseFloat('1e' + z + '5'), parseFloat('1e-' + z + '5'));",
    // isNaN and isFinite convert.
    "var vs = [0, -0, 1, NaN, Infinity, -Infinity, undefined, null, '', ' ', '1', 'x', '0x1f', 'Infinity', '1e1000', true, {}, [], [1], [1, 2], new Number(NaN), 1e300], a = [], b = []; for (var i = 0; i < vs.length; i++) { a.push(isNaN(vs[i]) ? 1 : 0); b.push(isFinite(vs[i]) ? 1 : 0); } print(a.join(''), b.join(''), isNaN(), isFinite(), isNaN(V('a', NaN), V('no', 1)), isFinite(V('b', '5')), log.join('')); E(function () { return isNaN(Symbol()); }); E(function () { return isFinite(Symbol()); }); E(function () { return isNaN({valueOf: function () { throw new RangeError('mine'); }}); }); E(function () { return isFinite(Object.create(null)); }); print(isNaN.call(1, 'q'), isFinite.apply(null, [3]));",
];

#[test]
fn numbers_are_read_from_text_as_chrome_reads_them() {
    as_chrome("GLOBAL", with_help(GLOBAL));
}

/// The one list whose engines build the library with a collection at every allocation, on both stores. The others begin
/// to collect with the program, so this test fails if an engine here did not, or if a program was left out.
#[test]
fn the_library_is_built_while_the_heap_moves() {
    static BUILT: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let equal = |want: &str, got: &str| want == got;
    against_recorded_at("GLOBAL", "GLOBAL", with_help(GLOBAL), equal, &[1], |stress| {
        let engine = SgEngine::with_stress(stress);
        BUILT[0].fetch_add(usize::from(engine.store().collections() > 1000), Ordering::Relaxed);
        engine
    });
    against_recorded_at("GLOBAL", "GLOBAL", with_help(GLOBAL), equal, &[1], |stress| {
        let engine = SgEngine::over(HeapStore::with_seed(REGISTERS, stress, 1));
        BUILT[1].fetch_add(usize::from(collections_of_browsers(engine.store()) > 1000), Ordering::Relaxed);
        engine
    });
    if std::env::var("SG_CORPUS_DIR").is_err() {
        assert!(!GLOBAL.is_empty());
        assert_eq!(BUILT.each_ref().map(|built| built.load(Ordering::Relaxed)), [GLOBAL.len(); 2], "libraries built under collections");
    }
}

/// Prints every object that can be reached from the global object, with its prototype and its own properties. Five
/// properties stand for what this engine has not built; asking for one would stop the program.
const WALK: &str = r#"
var seen = new Map(), queue = [], id = function (v, path) {
  if (v === null || (typeof v !== 'object' && typeof v !== 'function')) return typeof v === 'symbol' ? v.toString() : Object.is(v, -0) ? '-0' : typeof v + ' ' + String(v);
  if (!seen.has(v)) { seen.set(v, '#' + seen.size + ' ' + path); queue.push(v); }
  return seen.get(v);
};
var notBuilt = new Map([['WebAssembly', globalThis], ['eval', globalThis], ['v8BreakIterator', Intl], ['context', console], ['memory', console]]);
id(globalThis, 'globalThis');
for (var at = 0; at < queue.length; at++) {
  var o = queue[at], path = seen.get(o), line = [typeof o, Object.prototype.toString.call(o), Object.isExtensible(o), 'proto ' + id(Object.getPrototypeOf(o), path + '.__proto__')];
  Reflect.ownKeys(o).forEach(function (k) {
    if (notBuilt.has(k) && notBuilt.get(k) === o) { line.push(String(k) + ' not built'); return; }
    var d = Object.getOwnPropertyDescriptor(o, k), p = path.replace(/^#\d+ /, '') + '.' + String(k);
    line.push(String(k) + ' ' + (d.writable ? 'w' : '-') + (d.enumerable ? 'e' : '-') + (d.configurable ? 'c' : '-') + ' ' + ('value' in d ? id(d.value, p) : id(d.get, p + ' get') + ', ' + id(d.set, p + ' set')));
  });
  print(path + ': ' + line.join(' | '));
}
print(queue.length + ' objects');
"#;

/// The library that was built with a collection at every allocation is the one that was built without, object for
/// object: a value that was not moved along while it was built would show as another one here.
#[test]
fn the_library_is_the_same_when_the_heap_moved_while_it_was_built() {
    let [still, moved] = on_script_thread(|| {
        [0, 1].map(|stress| {
            let engine = SgEngine::over(HeapStore::with_seed(REGISTERS, stress, 1));
            assert_eq!(collections_of_browsers(engine.store()) > 1000, stress == 1);
            engine.store().hold_stress(); // the walk itself needs none
            engine.with_global_names().try_run(WALK).expect("the walk runs").render()
        })
    });
    let objects = |walk: &str| walk.lines().rev().find_map(|line| line.strip_suffix(" objects")?.parse::<usize>().ok());
    assert!(objects(&still) > Some(500), "the walk found {:?}:\n{still}", objects(&still));
    for (still, moved) in still.lines().zip(moved.lines()) {
        assert_eq!(still, moved);
    }
    assert_eq!(still.lines().count(), moved.lines().count());
}

/// The URI functions, `escape` and `unescape`.
const GLOBAL_URI: &[&str] = &[
    // Every character to 255 in the four that write, one at a time.
    r#"var hex = '0123456789abcdef', cs = []; for (var i = 0; i < 256; i++) cs.push(unescape('%' + hex[i >> 4] + hex[i & 15])); var fs = [encodeURI, encodeURIComponent, escape]; for (var k = 0; k < 3; k++) { var r = []; for (i = 0; i < 256; i++) r.push(fs[k](cs[i])); print(r.join(' ')); print(fs[k](cs.join(''))); } var all = cs.join(''); print(all.length, unescape(escape(all)) === all, decodeURIComponent(encodeURIComponent(all)) === all, decodeURI(encodeURI(all)) === all, cs[0] === '\u0000', cs[255] === '\u00ff');"#,
    // Each length of UTF-8, at its edges.
    r#"var ss = ['\u007f', '\u0080', '\u07ff', '\u0800', '\ud7ff', '\ue000', '\ufffd', '\ufffe', '\uffff', '\ud800\udc00', '\ud83d\ude00', '\udbff\udfff', 'a\u00e9\u65e5\ud83d\ude00z']; for (var i = 0; i < ss.length; i++) print(encodeURI(ss[i]), encodeURIComponent(ss[i]), escape(ss[i]), decodeURIComponent(encodeURIComponent(ss[i])) === ss[i], decodeURI(encodeURI(ss[i])) === ss[i], unescape(escape(ss[i])) === ss[i]);"#,
    // Surrogates without their other half.
    r#"var ss = ['\ud800', '\udbff', '\udc00', '\udfff', 'a\ud800', '\ud800a', '\udc00a', '\ud800\ud800', '\ud800\ud800\udc00', '\udc00\ud800', '\ud800\udc00\udc00', '\ud800\ue000', '\ud800\udbff', '\ud83d\ude00\ud83d']; for (var i = 0; i < ss.length; i++) { E(function () { return encodeURI(ss[i]); }); E(function () { return encodeURIComponent(ss[i]); }); E(function () { return escape(ss[i]); }); E(function () { return decodeURI(ss[i]) === ss[i]; }); E(function () { return decodeURIComponent(ss[i]) === ss[i]; }); E(function () { return unescape(ss[i]) === ss[i]; }); }"#,
    // Reserved characters: decodeURI leaves their escapes as they were written.
    "var rs = ';/?:@&=+$,#', hex = '0123456789abcdef', up = '0123456789ABCDEF', a = [], b = [], c = []; for (var i = 32; i < 128; i++) { a.push(decodeURI('%' + hex[i >> 4] + hex[i & 15])); b.push(decodeURI('%' + up[i >> 4] + up[i & 15])); c.push(decodeURIComponent('%' + hex[i >> 4] + up[i & 15])); } print(a.join(' ')); print(b.join(' ')); print(c.join(' ')); print(encodeURI(rs), encodeURIComponent(rs), decodeURI(encodeURIComponent(rs)), decodeURIComponent(encodeURIComponent(rs)), encodeURI(encodeURI('a b%')), decodeURI('%2525%2f%2F'), decodeURIComponent('%2525%2f%2F'), decodeURI('%23%24%26%2b%2c%2F%3a%3B%3d%3F%40'));",
    // Malformed escapes.
    r#"var ss = ['%', '%%', 'a%', '%a', '%1', '%zz', '%1z', '%z1', '%u0041', '% 41', '%-1', '%+1', '%80', '%bf', '%c0%80', '%c0%af', '%c1%bf', '%c2', '%c2%', '%c2%8', '%c2a', '%c2%41', '%c2%c2', '%c2x80', '%e0%80%80', '%e0%9f%bf', '%e0%a0', '%e0%a0%80', '%e0%a0%41', '%ed%9f%bf', '%ed%a0%80', '%ed%bf%bf', '%ee%80%80', '%ef%bf%bf', '%f0%80%80%80', '%f0%8f%bf%bf', '%f0%90%80', '%f0%90%80%80', '%f0%90%80%c0', '%f4%8f%bf%bf', '%f4%90%80%80', '%f5%80%80%80', '%f8%88%80%80%80', '%fc%84%80%80%80%80', '%fe', '%ff', '%e2%82%ac', '%E2%82%AC', '%e2%82%ac%', 'ok%20then%2', '%\u0661\u0661', '%4\uff11', '%c3%28', '%00', '%7f']; for (var i = 0; i < ss.length; i++) { var a, b, u; try { a = decodeURI(ss[i]); a = 'ok ' + escape(a); } catch (e) { a = e.name + ': ' + e.message; } try { b = decodeURIComponent(ss[i]); b = 'ok ' + escape(b); } catch (e) { b = e.name + ': ' + e.message; } u = escape(unescape(ss[i])); print(i, a, '|', b, '|', u); } try { decodeURI('%'); } catch (e) { print(e instanceof URIError, e.name, Object.getOwnPropertyNames(e).join(' ')); }"#,
    // Every first byte, with as many good followers as it could want.
    "var hex = '0123456789abcdef', r = []; for (var i = 128; i < 256; i++) { var t = '%' + hex[i >> 4] + hex[i & 15], s = ''; for (var k = 0; k < 4; k++) { try { decodeURIComponent(t); s += 'y'; } catch (e) { s += 'n'; } t += '%90'; } r.push(s); } print(r.join(' ')); r = []; for (i = 0; i < 256; i++) { var h = '%' + hex[i >> 4] + hex[i & 15], s = ''; var ts = ['%c3' + h, '%e0' + h + '%80', '%e1%80' + h, '%ed' + h + '%80', '%f0' + h + '%80%80', '%f1%80' + h + '%80', '%f4' + h + '%80%80']; for (k = 0; k < ts.length; k++) { try { decodeURI(ts[k]); s += 'y'; } catch (e) { s += 'n'; } } r.push(s); } print(r.join(' '));",
    // escape and unescape: which characters stay, the two forms, and forms that are neither.
    r#"var ss = ['%41', '%4', '%', '%u', '%u0041', '%U0041', '%u004', '%u00g1', '%u 041', '%u0041%41', '%%41', '%u%41', '%%u0041', '%zz', '%4g', '%ud83d%ude00', '%e9', '%E9', '%uFFFF', '%u0000', '%00', '+', '%2b', '%25%34%31', '%2541', '\u0661', '%u0041%', '%u0041%u', 'a%u12', '%u12345', '%410', '%u+041', '%-1', '\u65e5%41']; for (var i = 0; i < ss.length; i++) { var u = unescape(ss[i]); print(i, u.length, escape(u), encodeURIComponent(u === '\ud83d\ude00' ? 'pair' : u)); } print(escape('\u00ff\u0100\u0000\u000f\u0010'), escape('@*_+-./'), escape('~!\'()'), unescape('%ud800') === '\ud800', unescape('%udc00%ud800') === '\udc00\ud800');"#,
    // Conversions.
    "var fs = [decodeURI, decodeURIComponent, encodeURI, encodeURIComponent, escape, unescape]; for (var i = 0; i < fs.length; i++) { var f = fs[i]; print(f(), f(undefined), f(null), f(-0), f(1.5), f(true), f([1, 2]), f({}), f(''), f('') === '', f('a', '%'), f({toString: function () { log.push(i); return 'x y'; }, valueOf: function () { log.push('no'); return 1; }}), f.call(null, 'q')); E(function () { return f(Symbol('s')); }); E(function () { return f({toString: function () { throw new RangeError('mine'); }}); }); E(function () { return f(Object.create(null)); }); } print(log.join(''));",
    // Long texts, with a character to change now and then.
    r#"var s = '', h = 0; for (var i = 0; i < 3000; i++) s += i % 97 === 0 ? '\u00e9' : i % 89 === 0 ? ' ' : i % 301 === 0 ? '\ud83d\ude00' : 'a'; var fs = [encodeURI, encodeURIComponent, escape], gs = [decodeURI, decodeURIComponent, unescape]; for (i = 0; i < 3; i++) { var t = fs[i](s); print(s.length, t.length, gs[i](t) === s, t); } var p = ''; for (i = 0; i < 2000; i++) p += 'abc'; print(encodeURIComponent(p) === p, decodeURIComponent(p) === p, escape(p) === p, unescape(p) === p, encodeURI(p).length);"#,
];

#[test]
fn the_uri_functions_answer_as_chrome_does() {
    as_chrome("GLOBAL_URI", with_help(GLOBAL_URI));
}
