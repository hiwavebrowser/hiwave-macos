//! The in-tree engine against what Chrome for Testing 148.0.7778.216 printed for the same programs, recorded in
//! `tests/chrome148/` by `tools/sg/oracle/record.py`: written programs, then generated ones. The Boa fork is still
//! the measure of what must stop, and of generated programs nobody recorded.
//! Run by `cargo test -p sg-engine --test sg_against_boa`.
use sg_engine::{BoaEngine, Engine, SgEngine};

fn on_script_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    rustkit_js::spawn_script_thread("sg-against-boa", f).expect("thread").join().expect("engine panicked")
}

/// Every engine's answer must be the fork's, with the heap moving never and at every allocation. Only the generated
/// programs of a seed nobody recorded go this way: a place where both engines are wrong passes it.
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

/// The line that starts a recorded answer: the FNV-1a hash of the program it answers.
const CASE: &str = "==== sg-case ";

fn fnv64(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// What Chrome for Testing 148.0.7778.216 printed for each program of `list`, from `tests/chrome148/<list>.txt`, which
/// `tools/sg/oracle/record.py` writes. An entry is for one source: a program that changed has to be recorded again.
fn recorded(list: &str) -> Vec<(u64, String)> {
    let path = format!("{}/tests/chrome148/{list}.txt", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}; run tools/sg/oracle/record.py"));
    let mut cases: Vec<(u64, String)> = Vec::new();
    for line in text.split_inclusive('\n') {
        match line.strip_prefix(CASE) {
            Some(hash) => cases.push((u64::from_str_radix(hash.trim_end(), 16).expect("a hash"), String::new())),
            None => cases.last_mut().expect("a case line first").1.push_str(line),
        }
    }
    cases
}

/// The engine's answer must be Chrome's, with the heap moving never and at every allocation. With `SG_CORPUS_DIR`
/// set the programs are written there instead, for the recorder.
fn as_chrome(list: &str, programs: Vec<String>) {
    against_chrome(list, programs, |want, got| want == got);
}

/// Whether `got` is `want` but for the last digits of its numbers: the same words, and where two differ both are
/// finite numbers of one sign (a zero and a negative zero are not) within a few units in the last place of each
/// other. An infinity or a NaN agrees only with its own text.
fn near(want: &str, got: &str) -> bool {
    let (want, got): (Vec<&str>, Vec<&str>) = (want.split([' ', '\n']).collect(), got.split([' ', '\n']).collect());
    want.len() == got.len()
        && want.iter().zip(&got).all(|(a, b)| {
            a == b
                || matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(x), Ok(y))
                    if x.is_finite() && y.is_finite() && x.is_sign_negative() == y.is_sign_negative() && (x - y).abs() <= 4.0 * f64::EPSILON * x.abs().max(y.abs()))
        })
}

#[test]
fn near_takes_last_digits_and_nothing_else() {
    assert!(near("sin 0.5984721441039564 x", "sin 0.5984721441039565 x"));
    assert!(near("Infinity -Infinity NaN -0 0", "Infinity -Infinity NaN -0 0"));
    for (want, got) in [
        ("Infinity", "1.5"),
        ("1.5", "Infinity"),
        ("-Infinity", "-1e300"),
        ("-1e300", "-Infinity"),
        ("Infinity", "-Infinity"),
        ("0", "-0"),
        ("-0", "0"),
        ("NaN", "1"),
        ("1", "NaN"),
        ("NaN", "Infinity"),
        ("1", "1.0000001"),
        ("1", "-1"),
        ("1 2", "1"),
        ("a", "1"),
    ] {
        assert!(!near(want, got), "{want} against {got}");
    }
}

/// As [`as_chrome`], with `agree` to say whether an answer is as good as the recorded one.
fn against_chrome(list: &str, programs: Vec<String>, agree: fn(&str, &str) -> bool) {
    if let Ok(dir) = std::env::var("SG_CORPUS_DIR") {
        let json = serde_json::to_string(&programs).expect("json");
        std::fs::write(format!("{dir}/{list}.json"), json).expect("the corpus directory");
        return;
    }
    let cases = recorded(list);
    assert_eq!(cases.len(), programs.len(), "{list}: programs were added or removed; run tools/sg/oracle/record.py {list}");
    let name = list.to_owned();
    let bad = on_script_thread(move || {
        let mut bad = Vec::new();
        for (source, (hash, want)) in programs.into_iter().zip(cases) {
            if fnv64(&source) != hash {
                bad.push(format!("--- changed since it was recorded; run tools/sg/oracle/record.py {name}\n{source}\n"));
                continue;
            }
            for stress in [0, 1] {
                let got = SgEngine::with_stress(stress).try_run(&source).map(|o| o.render());
                if !got.as_deref().is_ok_and(|got| agree(&want, got)) {
                    bad.push(format!("--- stress {stress}\n{source}\n--- chrome\n{want}--- sg\n{got:?}\n"));
                }
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{list}: {} differ; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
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
fn written_programs_answer_as_chrome_does() {
    as_chrome("PROGRAMS", PROGRAMS.iter().map(|p| (*p).to_owned()).collect());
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
fn objects_answer_as_chrome_does() {
    as_chrome("OBJECTS", OBJECTS.iter().map(|p| (*p).to_owned()).collect());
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
     new Error('m', {get cause() { return 'got'; }}).cause);",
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
    // The names every built object owns, whether built or only marked.
    "function names(label, o) { print(label + ': ' + Object.getOwnPropertyNames(o).sort().join()); } names('Object', Object); names('Object.prototype', Object.prototype); \
     names('Function.prototype', Function.prototype); names('Error.prototype', Error.prototype); names('TypeError', TypeError); names('TypeError.prototype', TypeError.prototype); \
     names('RangeError', RangeError); names('EvalError.prototype', EvalError.prototype); names('Array', Array); names('Array.prototype', Array.prototype); names('fn', function f(a, b) {}); \
     names('strict fn', function() { 'use strict'; }); names('arrow', () => 1); names('bound', (function() {}).bind(null)); names('array', [1]); \
     names('method', {m() {}}.m); names('getter', Object.getOwnPropertyDescriptor({get g() { return 1; }}, 'g').get); names('native', [].push); names('object', {});",
    "print(Error.isError(new Error('a')), Error.isError(new TypeError), Error.isError(Object.create(Error.prototype)), Error.isError({}), Error.isError(), Error.isError(1), Error.isError('Error'), \
     Error.isError(Error), Error.isError(null), Error.isError.length, Error.isError.name, Error.hasOwnProperty('isError'), TypeError.hasOwnProperty('isError'), TypeError.isError(new Error)); \
     var d = Object.getOwnPropertyDescriptor(Error, 'isError'); print(d.writable, d.enumerable, d.configurable); function Sub() {} Sub.prototype = new Error; print(Error.isError(new Sub)); \
     try { new Error.isError(1); } catch (e) { print(e instanceof TypeError); }",
];

#[test]
fn builtins_answer_as_chrome_does() {
    as_chrome("BUILTINS", BUILTINS.iter().map(|p| (*p).to_owned()).collect());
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
    "function f(a, b = 5) { a = 2; arguments[0] = 9; return a + ':' + arguments[0] + ':' + arguments.length + ':' + b; } print(f(1), f(1, 2));",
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
    "function f() { var d = Object.getOwnPropertyDescriptors(arguments); return Object.keys(d) + ':' + d.length.value; } print(f(1));",
];

#[test]
fn the_arguments_object_answers_as_chrome_does() {
    as_chrome("ARGUMENTS", ARGUMENTS.iter().map(|p| (*p).to_owned()).collect());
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
/// and leaving early. Where the language leaves the loop open, it goes as V8's does.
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
    // The object, or one it inherits from, changes while the loop runs. The language leaves most of this open;
    // V8 lists the keys before the first turn and gives each one that is still there, anywhere, at its turn.
    "var p = {x: 1}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); p.y = 2; delete p.x; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); Object.defineProperty(o, 'b', {enumerable: false}); }",
    "var q = {a: 1}; Object.defineProperty(q, 'b', {value: 2, enumerable: false, configurable: true}); for (var k in q) { print(k); Object.defineProperty(q, 'b', {enumerable: true}); }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); delete o.b; o.b = 9; o.d = 4; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); delete o.c; } for (var k in o) print(k);",
    "var p = {b: 1, z: 2}; var o = Object.create(p); o.a = 1; o.b = 2; for (var k in o) { print(k); delete o.b; }",
    "var p = {b: 1, z: 2}; var o = Object.create(p); o.a = 1; Object.defineProperty(o, 'z', {value: 1, enumerable: false, configurable: true}); for (var k in o) { print(k); delete o.z; }",
    "var p = {m: 1}; var q = {n: 2}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); Object.setPrototypeOf(o, q); }",
    "var p = {m: 1}; var q = {m: 2, n: 3}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); Object.setPrototypeOf(o, q); }",
    "var a = [1, 2, 3]; for (var k in a) { print(k); a.length = 1; } var b = [1, 2, 3]; for (var k in b) { print(k); b.push(9); if (b.length > 8) break; }",
    "var a = [1, 2, 3]; a.x = 1; for (var k in a) { print(k, typeof k); delete a[1]; a[5] = 1; }",
    "var o = {b: 1, 2: 1, a: 1, 1: 1}; var p = {c: 1, 0: 1, b: 2}; Object.setPrototypeOf(o, p); for (var k in o) print(k);",
    "var o = {a: 1}; var n = 0; for (var k in o) { o['k' + n] = 1; n++; if (n > 5) break; } print(n, Object.keys(o).length);",
    "var o = {a: 1, b: 2}; for (var k in o) { print(k); o = {z: 1}; } print(Object.keys(o));",
    "var p = {x: 1}; var o = Object.create(p); o.a = 1; o.b = 2; for (var k in o) { print(k); delete o.b; p.b = 3; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); if (k === 'a') { delete o.b; Object.prototype.b = 1; } } delete Object.prototype.b;",
    "var o = {a: 1}; Object.prototype.zz = 1; for (var k in o) print(k); for (var k in []) print(k); for (var k in function () {}) print(k); delete Object.prototype.zz; for (var k in o) print(k);",
    "function f(a, b) { for (var k in arguments) { print(k); delete arguments[1]; } } f(1, 2, 3); var e = new Error('x'); e.q = 1; for (var k in e) print(k);",
    "var o = {a: 1, b: 2, c: 3}; var seen = []; for (var k in o) { seen.push(k); for (var j in o) { seen.push(j); if (j === 'b') delete o.c; } } print(seen);",
    "var o = {}; Object.defineProperty(o, 'g', {get: function () { print('get'); return 1; }, enumerable: true, configurable: true}); o.h = 2; for (var k in o) { print(k); } var c = Object.create(o); c.h = 3; for (var k in c) print(k);",
    "var o = {a: 1, b: 2}; Object.freeze(o); for (var k in o) print(k); var p = Object.create(o, {c: {value: 1, enumerable: true}, d: {value: 2, enumerable: false}}); for (var k in p) print(k); print(Object.keys(p));",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); Object.defineProperty(o, 'c', {get: function () { return 1; }, enumerable: false, configurable: true}); }",
    "var o = {5: 1, a: 1, 3: 1}; for (var k in o) { print(k); o[4] = 1; o[7] = 1; delete o[5]; }",
];

#[test]
fn for_in_answers_as_chrome_does() {
    as_chrome("FOR_IN", FOR_IN.iter().map(|p| (*p).to_owned()).collect());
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
fn a_function_in_a_literal_is_named_as_chrome_names_it() {
    as_chrome("FUNCTION_NAMES", FUNCTION_NAMES.iter().map(|p| (*p).to_owned()).collect());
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
fn new_target_answers_as_chrome_does() {
    as_chrome("NEW_TARGET", NEW_TARGET.iter().map(|p| (*p).to_owned()).collect());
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
fn classes_answer_as_chrome_does() {
    as_chrome("CLASSES", CLASSES.iter().map(|p| (*p).to_owned()).collect());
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

/// What the first review of this code found, and what stood next to it. The fork answers some of these as Chrome
/// does and some not, so the expected text of every one is what Chrome for Testing 148.0.7778.216 printed: a later
/// parameter used from a function inside an earlier default, the order `sort` asks its comparator in (V8's merge
/// sort, to 2,000 elements), `join` of an array inside itself, `new.target` through a bound function, the text of
/// functions in native code, the accessors behind `caller` and `arguments`, and `delete` of a global `var` in a
/// program that runs as an indirect `eval`.
const REVIEWED_AS_CHROME: &[(&str, &str)] = &[
    (
        "function f(a = (() => b)(), b = 1) { return a; } try { print(f()); } catch (e) { print(e.name); }",
        "ReferenceError\n# ok\n",
    ),
    (
        "function f(a = (() => { b = 5; })(), b = 1) { return b; } try { print(f()); } catch (e) { print(e.name); }",
        "ReferenceError\n# ok\n",
    ),
    (
        "function f(a = () => b, b = 1) { return a(); } print(f(), f(undefined, 7)); function g(a = () => { b = 9; }, b = 1) { a(); return b; } print(g()); function h(a = b, b = 1) { return a; } try { h(); } catch (e) { print(e.name); } print(h(3)); function k(a = a) { return a; } try { k(); } catch (e) { print(e.name); } print(k(4));",
        "1 7\n9\nReferenceError\n3\nReferenceError\n4\n# ok\n",
    ),
    (
        "function f(a, b = () => a, c = b()) { a = 'changed'; return [b(), c, arguments.length, arguments[0]].join(); } print(f('x'), f('x', undefined, 'given')); function g(a = 1, b = a + 1, c = a + b) { var a; return [a, b, c].join(); } print(g(), g(5), g(5, 1), g.length); function h(x, y = (x = 'set by default', 2)) { return x + y; } print(h('orig'), h('orig', 3));",
        "changed,x,1,x changed,given,3,x\n1,2,3 5,6,11 5,1,6 0\nset by default2 orig3\n# ok\n",
    ),
    (
        "print([2, 1, 3].sort((a, b) => a > b).join());",
        "2,1,3\n# ok\n",
    ),
    (
        "var a = [1]; a.push(a); a.push(2); print('' + a); var b = [1, [2, 3]]; b[1].push(b); print(b.join('-')); var c = []; c[0] = c; print('[' + c.join() + ']', '[' + c.toString() + ']');",
        "1,,2\n1-2,3,\n[] []\n# ok\n",
    ),
    (
        "function F() { this.nt = new.target; } var b = F.bind(); b.prototype = F.prototype; class X extends b {} var x = new X; print(x instanceof X, x.nt === X, new b().nt === F, Object.getPrototypeOf(new b()) === F.prototype);",
        "true true true true\n# ok\n",
    ),
    (
        "print((function foo() {}).bind().toString());",
        "function () { [native code] }\n# ok\n",
    ),
    (
        "var x = 1; print(delete this.x, typeof x, 'x' in this);",
        "true undefined false\n# ok\n",
    ),
    (
        "var seed = 1; function rnd(n) { seed = seed * 16807 % 2147483647; return seed % n; } function make(n, shape) { var a = []; for (var i = 0; i < n; i++) a.push(shape === 0 ? rnd(n) : shape === 1 ? i : shape === 2 ? n - i : shape === 3 ? i % 7 : shape === 4 ? (i % 2 ? n - i : i) : rnd(4)); return a; } function run(n, shape, kind) { var a = make(n, shape), h = 0, calls = 0; a.sort(function (x, y) { calls++; h = (h * 31 + x * 7 + y) % 1000003; return kind === 0 ? x - y : kind === 1 ? x > y : kind === 2 ? x < y : kind === 3 ? -1 : kind === 4 ? 1 : kind === 5 ? rnd(3) - 1 : kind === 6 ? NaN : y - x; }); var r = 0; for (var i = 0; i < a.length; i++) r = (r * 131 + a[i]) % 1000003; return calls * 7 + h * 3 + r; } var sizes = [0, 1, 2, 3, 4, 5, 7, 8, 9, 10, 16, 31, 32, 33, 63, 64, 65, 66, 100, 127, 128, 129, 130, 200, 255, 256, 257, 300]; for (var s = 0; s < sizes.length; s++) { var line = []; for (var kind = 0; kind < 8; kind++) { var t = 0; for (var shape = 0; shape < 6; shape++) t = (t * 17 + run(sizes[s], shape, kind)) % 1000000007; line.push(t); } print(sizes[s], line.join(' ')); }",
        "0 0 0 0 0 0 0 0 0\n1 4914 4915 4913 4915 4914 4914 4915 4916\n2 234688152 235326998 45066450 239906542 45066294 246184594 45066294 246224352\n3 290617533 965555557 352773348 127227799 578390306 933034530 609610669 265028328\n4 362978854 393569852 983761733 741692651 289782886 394967178 78130778 327344924\n5 202032796 745946272 375029757 103095696 488049767 263287565 184431976 892394625\n7 711426576 713149050 973161378 394310332 889081594 823513133 965695168 234875830\n8 539418449 775814989 838591434 631894527 457805603 864121119 20426695 485440311\n9 342308129 675987215 179196115 163978276 7779428 258787078 550543299 312424436\n10 201779043 375516323 228107286 617848654 87831855 80520592 441181206 874129246\n16 415442749 178630695 803283489 151177217 482188000 906718840 487254533 352398800\n31 338264974 294134964 732533698 408008222 826667331 693577702 103299722 465199118\n32 170104150 295435868 561978231 657123550 633879324 242032519 108059948 1327006\n33 721489481 672731704 925525940 173833959 808768872 107081201 73029715 831036404\n63 146116056 610995452 900588171 568933702 337931726 25654645 484829979 553188145\n64 68300379 774321275 304985939 153802726 488398716 27748568 583663569 262396545\n65 292275540 233110727 795502562 108111224 813120737 193734919 772889108 704765735\n66 164626265 95918847 68095368 639818557 246189056 245393226 389813586 82866294\n100 342293930 958128934 666898072 777450378 867196722 748663387 343656806 290847486\n127 572174402 818029307 537942727 673022324 551135636 767475802 755872685 688773366\n128 171481487 292533213 645763275 994700058 128426874 426933856 269001260 300698762\n129 691944699 327548028 466135618 544842637 246191392 33056640 490119854 867295797\n130 379113688 277073460 735158410 468224916 986309015 825699176 374451079 580386853\n200 77507186 874466599 910926898 151635858 617649761 858814187 422106568 455578506\n255 854324796 459441751 883605812 582990084 442264624 47959307 351339487 880015995\n256 89716256 201324395 937509049 51427098 534009326 739656454 458727346 778264227\n257 977776554 110501845 260048623 832708179 165292528 188771359 21649837 570862580\n300 618379610 10126588 278342780 834435468 293708258 65675545 100121390 886027232\n# ok\n",
    ),
    (
        "var seed = 7; function rnd(n) { seed = seed * 16807 % 2147483647; return seed % n; } function run(n, kind) { var a = []; for (var i = 0; i < n; i++) a.push(kind === 2 ? (rnd(10) < 8 ? i : rnd(n)) : rnd(n)); var h = 0, calls = 0; a.sort(function (x, y) { calls++; h = (h * 31 + x * 7 + y) % 1000003; return kind === 0 ? x - y : kind === 1 ? x > y : kind === 2 ? x - y : rnd(3) - 1; }); var r = 0; for (var i = 0; i < a.length; i++) r = (r * 131 + a[i]) % 1000003; return calls + ':' + h + ':' + r; } var sizes = [500, 1000, 1024, 2000]; for (var s = 0; s < sizes.length; s++) print(sizes[s], run(sizes[s], 0), run(sizes[s], 1), run(sizes[s], 2), run(sizes[s], 3));",
        "500 3774:305486:600334 499:485251:910877 3086:860674:514159 3290:692353:222140\n1000 8626:38953:668441 999:504518:261492 6772:750676:168416 7186:872757:793736\n1024 8914:131044:896044 1023:686621:290263 6669:307525:149042 6907:872813:120160\n2000 19279:892996:772363 1999:861024:556792 14363:222459:696752 15346:334546:286185\n# ok\n",
    ),
    (
        "var log = []; function o(name) { return { toString: function () { log.push(name); return name; } }; } var a = [o('d'), undefined, o('b'), , o('a'), 3, 'c', null, 10, 9, o('b')]; a.sort(); print(a.length, a.map(function (x) { return '' + x; }).join(), 3 in a, 9 in a, 10 in a, a[9], log.join(''));",
        "11 10,3,9,a,b,b,c,d,null,undefined, true true false undefined bdababdbdababbbdbabbd\n# ok\n",
    ),
    (
        "var people = []; for (var i = 0; i < 70; i++) people.push({ k: i * 7 % 5, i: i }); people.sort(function (p, q) { return p.k - q.k; }); print(people.map(function (p) { return p.k + '.' + p.i; }).join(' '));",
        "0.0 0.5 0.10 0.15 0.20 0.25 0.30 0.35 0.40 0.45 0.50 0.55 0.60 0.65 1.3 1.8 1.13 1.18 1.23 1.28 1.33 1.38 1.43 1.48 1.53 1.58 1.63 1.68 2.1 2.6 2.11 2.16 2.21 2.26 2.31 2.36 2.41 2.46 2.51 2.56 2.61 2.66 3.4 3.9 3.14 3.19 3.24 3.29 3.34 3.39 3.44 3.49 3.54 3.59 3.64 3.69 4.2 4.7 4.12 4.17 4.22 4.27 4.32 4.37 4.42 4.47 4.52 4.57 4.62 4.67\n# ok\n",
    ),
    (
        "var a = [5, 3, 8, 1, 9, 2, 7]; var n = 0; try { a.sort(function (x, y) { if (++n === 4) throw new RangeError('stop'); return x - y; }); } catch (e) { print(e.name, a.join(), n); } var b = [5, 3, 8, 1, 9, 2, 7]; b.sort(function (x, y) { b.length = 2; b[10] = 'x'; return x - y; }); print(b.length, b.join()); var c = [3, 1, 2]; print(c.sort(function () { return { valueOf: function () { return -1; } }; }).join(), c.sort(function () { return '1'; }).join(), c.sort(function () { return undefined; }).join(), c.sort(function () { return null; }).join(), [3, 1, 2].sort(function (x, y) { return x < y ? -Infinity : Infinity; }).join()); var like = { length: 4, 0: 'c', 1: 'a', 3: 'b' }; Array.prototype.sort.call(like); print(Object.keys(like).join(), like[0], like[1], like[2], 3 in like);",
        "RangeError 5,3,8,1,9,2,7 4\n11 1,2,3,5,7,8,9,,,,x\n2,1,3 2,1,3 2,1,3 2,1,3 1,2,3\n0,1,2,length a b c false\n# ok\n",
    ),
    (
        "function f() { 'use strict'; return arguments; } var a = f(1); var d = Object.getOwnPropertyDescriptor(a, 'callee'); var t = Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get; print(typeof d.get, d.get === d.set, d.get === t, d.enumerable, d.configurable, 'value' in d, Object.getOwnPropertyNames(a)); try { a.callee; } catch (e) { print(e.name); } print(delete a.callee, a.hasOwnProperty('callee')); try { Object.defineProperty(a, 'callee', {value: 1}); } catch (e) { print(e.name); }",
        "function true false false false false 0,length,callee\nTypeError\nfalse true\nTypeError\n# ok\n",
    ),
    (
        "function g(a = 1) { var d = Object.getOwnPropertyDescriptor(arguments, 'callee'); return (d.get === Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get) + ':' + d.configurable; } print(g());",
        "false:false\n# ok\n",
    ),
    (
        "var d = Object.getOwnPropertyDescriptor(Function.prototype, 'caller'), a = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments'); print(typeof d.get, typeof d.set, d.get === d.set, d.enumerable, d.configurable, d.get === a.get, d.set === a.set, a.get === a.set, a.enumerable, a.configurable, d.get.name, d.set.name, a.get.name, a.set.name, d.get.length, d.set.length, a.get.length, a.set.length, Object.isFrozen(d.get), Object.isExtensible(d.get), Object.getOwnPropertyNames(d.get).join(), Object.getPrototypeOf(d.get) === Function.prototype, 'prototype' in d.get, '' + d.get, '' + a.set); function f() { 'use strict'; return Object.getOwnPropertyDescriptor(arguments, 'callee'); } var c = f(); print(Object.isFrozen(c.get), c.get.name === '', c.get.length, Object.getOwnPropertyNames(c.get).join(), '' + c.get); try { c.get(); } catch (e) { print(e.name); } try { new c.get(); } catch (e) { print(e.name); }",
        "function function false false true false false false false true get caller set caller get arguments set arguments 0 1 0 1 false true length,name true false function get caller() { [native code] } function set arguments() { [native code] }\ntrue true 0 length,name function () { [native code] }\nTypeError\nTypeError\n# ok\n",
    ),
    (
        "print('' + Math.max, (function foo() {}).bind().toString(), Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get.toString(), Function.prototype.toString(), (function () {}).bind().bind().toString(), '' + Object, '' + [].push); var m = Math.min; Object.defineProperty(m, 'name', { value: 'renamed' }); print('' + m, m.name); delete m.name; print('' + m, m.name === '', '' + Error, '' + TypeError, Function.prototype.toString.call(Object.prototype.hasOwnProperty));",
        "function max() { [native code] } function () { [native code] } function get __proto__() { [native code] } function () { [native code] } function () { [native code] } function Object() { [native code] } function push() { [native code] }\nfunction min() { [native code] } renamed\nfunction min() { [native code] } true function Error() { [native code] } function TypeError() { [native code] } function hasOwnProperty() { [native code] }\n# ok\n",
    ),
    (
        "function L(a) { var log = []; a.sort(function (x, y) { log.push(x + '' + y); return x - y; }); return a.join('') + ':' + log.join(','); } print(L([1, 2, 3]), L([3, 2, 1]), L([2, 1, 3]), L([2, 3, 1]), L([1, 3, 2]), L([3, 1, 2]), L([1, 2]), L([2, 1]), L([1, 2, 3, 4]), L([4, 3, 2, 1]), L([2, 4, 1, 3]), L([3, 1, 4, 2, 5]), L([5, 1, 4, 2, 3]));",
        "123:21,32 123:23,13,12 123:12,32 123:32,13,12 123:31,23,21 123:13,23,21 12:21 12:12 1234:21,32,42,43 1234:34,24,23,13,12 1234:42,14,12,32,34 12345:13,43,23,21,53,54 12345:15,45,41,24,21,34,32\n# ok\n",
    ),
    (
        "function C(n, down) { var a = [], c = 0; for (var i = 0; i < n; i++) a.push(down ? n - i : i); a.sort(function (x, y) { c++; return x - y; }); return c; } var up = [], dn = []; for (var n = 2; n <= 140; n++) { up.push(C(n, false)); dn.push(C(n, true)); } print(up.join(' ')); print(dn.join(' '));",
        "1 2 4 6 8 10 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119 120 121 122 123 124 125 126 127 128 129 130 131 132 133 134 135 136 137 138 139\n1 3 5 8 11 14 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119 120 121 122 123 124 125 126 127 128 129 130 131 132 133 134 135 136 137 138 139\n# ok\n",
    ),
];

#[test]
fn what_the_review_found_answers_as_chrome_does() {
    for (source, expected) in REVIEWED_AS_CHROME {
        for stress in [0, 1] {
            let got = on_script_thread(move || SgEngine::with_stress(stress).try_run(source).map(|o| o.render()));
            assert_eq!(got.as_deref(), Ok(*expected), "stress {stress}: {source}");
        }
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
fn subclasses_answer_as_chrome_does() {
    as_chrome("SUBCLASSES", SUBCLASSES.iter().map(|p| (*p).to_owned()).collect());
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
fn private_names_answer_as_chrome_does() {
    as_chrome("PRIVATE_NAMES", PRIVATE_NAMES.iter().map(|p| (*p).to_owned()).collect());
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
    for (source, expected) in PRIVATE_NAMES_AS_CHROME {
        let got = on_script_thread(move || SgEngine::new().try_run(source).map(|o| o.render()));
        assert_eq!(got.as_deref(), Ok(*expected), "{source}");
    }
}

/// A program that lists the names of the global object, which in Chrome is a window with hundreds of its own. `S_`
/// is every global of the language and `print`, and `F_` keeps those of a list and the program's own names, which
/// are all shorter than three letters.
macro_rules! listing {
    ($program:literal) => {
        concat!(
            "var S_ = ['Object', 'Function', 'Array', 'Number', 'parseFloat', 'parseInt', 'Infinity', 'NaN', 'undefined', 'Boolean', 'String', 'Symbol', 'Date', 'Promise', 'RegExp', 'Error', 'AggregateError', 'EvalError', 'RangeError', 'ReferenceError', 'SyntaxError', 'TypeError', 'URIError', 'globalThis', 'JSON', 'Math', 'Intl', 'ArrayBuffer', 'Atomics', 'Uint8Array', 'Int8Array', 'Uint16Array', 'Int16Array', 'Uint32Array', 'Int32Array', 'BigUint64Array', 'BigInt64Array', 'Uint8ClampedArray', 'Float32Array', 'Float64Array', 'DataView', 'Map', 'BigInt', 'Set', 'Iterator', 'WeakMap', 'WeakSet', 'Proxy', 'Reflect', 'FinalizationRegistry', 'WeakRef', 'decodeURI', 'decodeURIComponent', 'encodeURI', 'encodeURIComponent', 'escape', 'unescape', 'eval', 'isFinite', 'isNaN', 'console', 'Temporal', 'SuppressedError', 'DisposableStack', 'AsyncDisposableStack', 'Float16Array', 'WebAssembly', 'print']; function F_(a) { var r = []; for (var n = 0; n < a.length; n++) if (a[n].length < 3 || S_.indexOf(a[n]) >= 0) r.push(a[n]); return r; } ",
            $program
        )
    };
}

/// The order an object's properties come in: every built-in object's own names, the global object's (the built-in
/// globals, then `print`, then the program's functions and `var`s as written), and what `for-in` and `Object.keys`
/// make of a built-in property turned enumerable. The order is V8's: a function's `length` and `name` come first,
/// and a prototype's `constructor` before its methods.
const NAMES: &[&str] = &[
    "print(Object.getOwnPropertyNames(Object).join(' '));",
    "print(Object.getOwnPropertyNames(Object.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Function).join(' '));",
    "print(Object.getOwnPropertyNames(Function.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Array).join(' '));",
    "print(Object.getOwnPropertyNames(Array.prototype).join(' '));",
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
    "print(Object.getOwnPropertyNames(Object.keys).join(' '));",
    "print(Object.getOwnPropertyNames(Math.max).join(' '));",
    "print(Object.getOwnPropertyNames(Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get).join(' '));",
    "print(Object.getOwnPropertyNames(Function.prototype.bind.call(function f(a, b) {}, 1)).join(' '));",
    "print(Object.getOwnPropertyNames(Object('ab')).join(' '));",
    "print(Object.getOwnPropertyNames(Object(1)).join(' '));",
    "print(Object.getOwnPropertyNames(Object(true)).join(' '));",
    listing!("var r = []; for (var k in globalThis) r.push(k); print(F_(r).join(' ')); print(F_(Object.keys(globalThis)).join(' ')); var d = Object.getOwnPropertyDescriptor(globalThis, 'print'); print(d.writable, d.enumerable, d.configurable, typeof d.value);"),
    listing!("var nm = ['URIError', 'Boolean', 'TypeError', 'Array', 'Error', 'Math', 'Object', 'globalThis', 'EvalError', 'Function', 'RangeError', 'SyntaxError', 'ReferenceError']; for (var i = 0; i < nm.length; i++) Object.defineProperty(globalThis, nm[i], {enumerable: true}); var r = []; for (var k in globalThis) r.push(k); print(F_(r).join(' ')); print(F_(Object.keys(globalThis)).join(' '));"),
    listing!("var A = Array; delete globalThis.Array; delete globalThis.Math; globalThis.Array = A; Object.defineProperty(globalThis, 'Object', {enumerable: true}); var x = 1; Math = 2; print(F_(Object.keys(globalThis)).join(' '));"),
    "var seen = []; Object.defineProperty(Array.prototype, 'toString', {enumerable: true}); Object.defineProperty(Array.prototype, 'unshift', {enumerable: true}); Object.defineProperty(Array.prototype, 'at', {enumerable: true}); Object.defineProperty(Object.prototype, 'isPrototypeOf', {enumerable: true}); Object.defineProperty(Object.prototype, 'toString', {enumerable: true}); Object.defineProperty(Object.prototype, 'constructor', {enumerable: true}); Object.defineProperty(Object.prototype, 'hasOwnProperty', {enumerable: true}); for (var k in []) seen.push(k); print(seen.join(' ')); Object.defineProperty(Function.prototype, 'name', {enumerable: true}); Object.defineProperty(Function.prototype, 'call', {enumerable: true}); Object.defineProperty(Object, 'keys', {enumerable: true}); Object.defineProperty(Object, 'name', {enumerable: true}); Object.defineProperty(Object, 'assign', {enumerable: true}); seen = []; for (var k in Object) seen.push(k); print(seen.join(' '));",
    listing!("var b = 1; function g() {} var a; function e() {} var g; if (a) { var z; } for (var i = 0, j; i < 1; i++) { var y; } try { var t; } catch (x) { var c; } function e() { return 2; } var a, b; print(F_(Object.keys(globalThis)).join(' '));"),
    listing!("c2 = 1; var c1; this.c0 = 2; var c3 = 3; function c4() {} print(F_(Object.keys(globalThis)).join(' ')); delete globalThis.c2; c2 = 1; print(F_(Object.keys(globalThis)).join(' '));"),
    // The built-in objects whole, and every kind of function and of array.
    "print(Object.getOwnPropertyNames(Object)); print(Object.getOwnPropertyNames(Object.prototype)); print(Object.getOwnPropertyNames(Function)); print(Object.getOwnPropertyNames(Function.prototype)); print(Object.getOwnPropertyNames(Array)); print(Object.getOwnPropertyNames(Array.prototype)); print(Object.getOwnPropertyNames(Math)); print(Object.getOwnPropertyNames(Boolean), Object.getOwnPropertyNames(Boolean.prototype));",
    "var es = [Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError]; for (var i = 0; i < es.length; i++) print(Object.getOwnPropertyNames(es[i]), Object.getOwnPropertyNames(es[i].prototype));",
    "print(Object.getOwnPropertyNames(function () {})); print(Object.getOwnPropertyNames(function f(a, b) { 'use strict'; })); print(Object.getOwnPropertyNames(() => 1)); print(Object.getOwnPropertyNames(class { static x = 1; static m() {} })); print(Object.getOwnPropertyNames(function () {}.bind(null))); print(Object.getOwnPropertyNames({m() {}}.m)); print(Object.getOwnPropertyNames([1, 2])); print(Object.getOwnPropertyNames((function () { return arguments; })(1, 2))); print(Object.getOwnPropertyNames((function () { 'use strict'; return arguments; })(1)));",
];

#[test]
fn names_come_in_the_order_chrome_gives_them() {
    as_chrome("NAMES", NAMES.iter().map(|p| (*p).to_owned()).collect());
}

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
/// for them where this engine calls the platform's: the last digits differ, here and there, and differently on each
/// platform. A known difference from Chrome until the engine has the same code; until then the answers must be
/// Chrome's to within a few units in the last place, with the sign of every zero.
const MATH_DIGITS: &[&str] = &[
    "var fs = ['acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'cbrt', 'cos', 'cosh', 'exp', 'expm1']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 67108865, -67108865, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['log', 'log1p', 'log10', 'log2', 'sin', 'sinh', 'tan', 'tanh']; var vs = [0, -0, 1, -1, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, -0.49999999999999994, 2, 10, 100, 1e21, -1e21, 1e-7, 1e300, 5e-324, 4294967296, 2147483648, -2147483649, 4503599627370497, -4503599627370497, 9007199254740991, 1e10, Infinity, -Infinity, NaN, 3.141592653589793, 0.1, 0.7, 123456.789, -123456.789, 16777217, 3.4e38, 3.5e38, 1e-46]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { var v = Math[fs[i]](vs[j]); r.push(1 / v === -Infinity ? '-0' : v); } print(fs[i], r.join(' ')); }",
    "var fs = ['atan2', 'pow', 'hypot']; var vs = [0, -0, 1, -1, 2, -2, 0.5, 3, 1e308, 5e-324, 4294967295, 2147483647, -2147483648, 65537, Infinity, -Infinity, NaN]; for (var i = 0; i < fs.length; i++) { var r = []; for (var j = 0; j < vs.length; j++) { for (var k = 0; k < vs.length; k++) { var v = Math[fs[i]](vs[j], vs[k]); r.push(1 / v === -Infinity ? '-0' : v); } } print(fs[i], r.join(' ')); }",
];

#[test]
fn mathematics_is_near_chromes_to_the_last_digits() {
    against_chrome("MATH_DIGITS", MATH_DIGITS.iter().map(|p| (*p).to_owned()).collect(), near);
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

/// An error's `stack`, which in V8 every error has as its first own name: a getter and a setter, the same two for
/// every error, that keep what was assigned on the nearest error. What V8 puts there to begin with is the text of
/// the calls under way, which this engine does not record, so only reading that stops.
const ERRORS: &[&str] = &[
    "var d = Object.getOwnPropertyDescriptor(new Error('a'), 'stack'); var t = Object.getOwnPropertyDescriptor(new TypeError('b'), 'stack'); print(d.get === t.get, d.set === t.set, d.get === d.set); print('[' + d.get.name + ']', d.get.length, '[' + d.set.name + ']', d.set.length, 'prototype' in d.get, Object.getOwnPropertyNames(d.get), Object.getOwnPropertyNames(d.set)); print(Object.getPrototypeOf(d.get) === Function.prototype, d.enumerable, d.configurable, 'value' in d, 'writable' in d); try { new d.get(); } catch (e) { print(e.name); }",
    "var e = new Error('a'); var d = Object.getOwnPropertyDescriptor(e, 'stack'); print(delete e.stack, e.stack); d.set.call(e, 3); print(d.get.call(e), e.stack, Object.getOwnPropertyNames(e));",
    "var e = new Error('a'); var d = Object.getOwnPropertyDescriptor(e, 'stack'); var c = Object.create(e); d.set.call(c, 4); print(e.stack, c.stack, Object.getOwnPropertyNames(c)); var c2 = Object.create(Object.create(e)); print(c2.stack); c2.stack = 8; print(e.stack, Object.getOwnPropertyNames(c2));",
    "var e = new Error('a'); e.stack = undefined; print(e.stack, typeof e.stack); e.stack = null; print(e.stack); e.stack = {x: 1}; print(e.stack.x); var f = new Error('b'); f.stack = 'mine'; print(f.stack, '' + f, Object.prototype.toString.call(f));",
    "var a = new Error('x'); var b = Object.create(a); var c = new Error('y'); Object.setPrototypeOf(c, a); a.stack = 'A'; print(b.stack); c.stack = 'C'; print(a.stack, c.stack);",
    "try { null.x; } catch (e) { var d = Object.getOwnPropertyDescriptor(e, 'stack'); print(typeof d.get, d.get === Object.getOwnPropertyDescriptor(new Error, 'stack').get); e.stack = 1; print(e.stack, Object.getOwnPropertyNames(e)); }",
    "class E extends Error {} var e = new E('m'); print(Object.getOwnPropertyNames(e), Error.isError(e)); e.stack = 2; print(e.stack); class F extends Error { constructor() { super('a'); this.x = 1; } } print(Object.getOwnPropertyNames(new F));",
    "var e = new Error('a'); var s = Object.getOwnPropertyDescriptor(e, 'stack'); Object.defineProperty(e, 'stack', {value: 1, writable: true, enumerable: true, configurable: true}); print(Object.keys(e), e.stack); s.set.call(e, 9); print(e.stack, s.get.call(e));",
    "function F() { Error.call(this, 'm'); } var f = new F(); print(Object.getOwnPropertyNames(f)); var g = Error.call({}, 'm'); print(Object.getOwnPropertyNames(g), g instanceof Error); var h = Error.apply(null, ['q']); print(h.message);",
    "var e = new Error('a', {cause: 0}); print(Object.getOwnPropertyNames(e)); var f = new Error(undefined, {cause: 0}); print(Object.getOwnPropertyNames(f)); var g = new Error('m', {}); print(Object.getOwnPropertyNames(g)); var m = Object.getOwnPropertyDescriptor(e, 'message'); print(m.value, m.writable, m.enumerable, m.configurable);",
    "var d = Object.getOwnPropertyDescriptor(new Error('a'), 'stack'); var o = {}; print(d.get.call(o), d.set.call(o, 1), Object.getOwnPropertyNames(o), o.stack); print(d.get.call(5), d.get.call('s'), d.set.call(5, 1), d.get.call(undefined), d.set.call(null, 1), d.get());",
    "var e = new Error('m'); Object.freeze(e); print(Object.isFrozen(e), Object.isSealed(e)); e.stack = 5; print(e.stack); var f = new Error('q'); Object.defineProperty(f, 'stack', {value: 1}); var fd = Object.getOwnPropertyDescriptor(f, 'stack'); print(f.stack, fd.value, fd.writable, fd.enumerable, fd.configurable); var g = new Error(); Object.defineProperty(g, 'stack', {get: function () { return 9; }}); print(g.stack);",
    "var e = new Error('m'); print(Object.keys(e), e.propertyIsEnumerable('stack'), e.hasOwnProperty('stack'), Object.hasOwn(e, 'stack'), 'stack' in e); for (var k in e) print(k); var c = Object.assign({}, e); print(Object.getOwnPropertyNames(c)); var s = Object.getOwnPropertyDescriptors(e); print(Object.keys(s));",
    "print('stack' in Error.prototype, 'stack' in Object.create(Error.prototype), Object.create(Error.prototype).stack, Error.prototype.stack, Object.getOwnPropertyNames(Error.prototype), Object.getOwnPropertyNames(TypeError.prototype), Object.getOwnPropertyNames(Error));",
    "var e = new RangeError('r'); print(Object.getOwnPropertyNames(e)); try { [].length = -1; } catch (x) { print(x.name, Object.getOwnPropertyNames(x)); } try { undefinedName; } catch (x) { print(x.name, Object.getOwnPropertyNames(x)); } try { (void 0)(); } catch (x) { print(x.name, Object.getOwnPropertyNames(x), Object.keys(x)); }",
    "print('stack' in Error.prototype, typeof Object.getOwnPropertyDescriptor(Error.prototype, 'stack'));",
    "print(typeof TypedArray);",
    "print(new Error('x').hasOwnProperty('stack'));",
    "print(Object.hasOwn(new RangeError('x'), 'stack'));",
    "print(Object.getOwnPropertyNames(new Error('x')).join());",
    "print(Object.getOwnPropertyDescriptor(new TypeError('x'), 'stack'));",
    "try { null.x; } catch (e) { print(typeof Object.getOwnPropertyDescriptors(e)); }",
];

#[test]
fn errors_answer_as_chrome_does() {
    as_chrome("ERRORS", ERRORS.iter().map(|p| (*p).to_owned()).collect());
}

/// Symbols: the values, the `Symbol` function and its registry, symbols as property keys, and the well-known ones the
/// engine consults (`toStringTag`, `hasInstance`, `toPrimitive`).
const SYMBOLS: &[&str] = &[
    "var s = Symbol('a'); print(typeof s, typeof Symbol(), typeof Symbol, s === s, s === Symbol('a'), s == s, s != Symbol('a'));",
    "print(Symbol('a').toString(), Symbol().toString(), Symbol('').toString(), Symbol(undefined).toString(), Symbol(null).toString(), Symbol(12).toString());",
    "print(Symbol('a').description, Symbol().description, Symbol('').description === '', Symbol(undefined).description, Symbol({toString: function () { return 'obj'; }}).description);",
    "print(Symbol.length, Symbol.name, Object.getOwnPropertyNames(Symbol).join(' '));",
    "print(Object.getOwnPropertyNames(Symbol.prototype).join(' '), Object.getOwnPropertySymbols(Symbol.prototype).length, Symbol.prototype[Symbol.toStringTag]);",
    "var d = Object.getOwnPropertyDescriptor(Symbol, 'iterator'); print(typeof d.value, d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(Symbol.prototype, 'description'); print(typeof d.get, d.set, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(Symbol.prototype, Symbol.toStringTag); print(d.value, d.writable, d.enumerable, d.configurable);",
    "var names = ['asyncIterator', 'hasInstance', 'isConcatSpreadable', 'iterator', 'match', 'matchAll', 'replace', 'search', 'species', 'split', 'toPrimitive', 'toStringTag', 'unscopables']; for (var i = 0; i < names.length; i++) print(names[i], typeof Symbol[names[i]], Symbol[names[i]].toString(), Symbol[names[i]].description);",
    "try { new Symbol(); } catch (e) { print(e instanceof TypeError, e.message); } try { new Symbol('a'); } catch (e) { print(e instanceof TypeError); }",
    "var s = Symbol('a'); try { print(s + ''); } catch (e) { print(e instanceof TypeError, e.message); } try { print('' + s); } catch (e) { print(e instanceof TypeError); } try { print(+s); } catch (e) { print(e instanceof TypeError, e.message); } try { print(s * 2); } catch (e) { print(e instanceof TypeError); } try { print(s < 1); } catch (e) { print(e instanceof TypeError); }",
    "var s = Symbol('a'); print(!s, !!s, s ? 1 : 2, s && 3, s || 4, s === Object(s), s == Object(s), Object(s) == s, typeof Object(s), Object(s) instanceof Symbol, s instanceof Symbol);",
    "var s = Symbol('k'); var o = {}; o[s] = 1; print(o[s], s in o, Object.keys(o).length, Object.getOwnPropertyNames(o).length, Object.getOwnPropertySymbols(o).length, Object.getOwnPropertySymbols(o)[0] === s, o.hasOwnProperty(s), o.propertyIsEnumerable(s)); print(delete o[s], s in o, o[s]);",
    "var a = Symbol('a'), b = Symbol('b'); var o = {x: 1, [b]: 2, y: 3, [a]: 4, 1: 5}; var syms = Object.getOwnPropertySymbols(o); print(syms.length, syms[0] === b, syms[1] === a, Object.keys(o).join(' ')); var n = 0; for (var k in o) n++; print(n);",
    "var s = Symbol('m'), t = Symbol(), u = Symbol(''); var f = {[s]: function () {}, [t]: () => 1, [u]: class {}}; print('[' + f[s].name + ']', '[' + f[t].name + ']', '[' + f[u].name + ']'); var o = {[s]() {}, [t]() {}}; print(o[s].name, '<' + o[t].name + '>'); var d = Object.getOwnPropertyDescriptor({get [s]() { return 1; }}, s); print(d.get.name);",
    "var s = Symbol('c'); class A { [s]() { return 1; } static [s]() { return 2; } get [Symbol.toStringTag]() { return 'AA'; } } print(new A()[s](), A[s](), A.prototype[s].name, Object.prototype.toString.call(new A()), Object.getOwnPropertySymbols(A.prototype).length, Object.getOwnPropertySymbols(A).length);",
    "var s = Symbol('d'); var o = {}; Object.defineProperty(o, s, {value: 1, enumerable: false}); var d = Object.getOwnPropertyDescriptor(o, s); print(d.value, d.writable, d.enumerable, d.configurable, Object.getOwnPropertySymbols(o).length, o.propertyIsEnumerable(s)); Object.defineProperty(o, s, {get: function () { return 7; }, configurable: true});",
    "var s = Symbol('d'); var o = {}; Object.defineProperty(o, s, {get: function () { return 7; }, set: function (v) { this.v = v; }, configurable: true}); o[s] = 9; print(o[s], o.v, typeof Object.getOwnPropertyDescriptor(o, s).get);",
    "var a = Symbol('a'), b = Symbol('b'); var src = {x: 1, [a]: 2}; Object.defineProperty(src, b, {value: 3, enumerable: false}); var to = Object.assign({}, src); print(to.x, to[a], to[b], Object.getOwnPropertySymbols(to).length);",
    "var a = Symbol('a'); var o = Object.freeze({[a]: 1}); print(Object.isFrozen(o), delete o[a], o[a]); o[a] = 2; print(o[a]); var p = Object.create({[a]: 'up'}); print(p[a], a in p, p.hasOwnProperty(a));",
    "print(Symbol.for('x') === Symbol.for('x'), Symbol.for('x') === Symbol('x'), Symbol.for('x').toString(), Symbol.keyFor(Symbol.for('x')), Symbol.keyFor(Symbol('x')), Symbol.keyFor(Symbol.iterator), Symbol.for().description, Symbol.for(1) === Symbol.for('1'));",
    "try { Symbol.keyFor('x'); } catch (e) { print(e instanceof TypeError, e.message); } try { Symbol.for(Symbol('a')); } catch (e) { print(e instanceof TypeError); } try { Symbol(Symbol('a')); } catch (e) { print(e instanceof TypeError); }",
    "var s = Symbol('w'); var w = Object(s); print(w.toString(), w.valueOf() === s, w.description, Object.prototype.toString.call(s), Object.prototype.toString.call(w), typeof w.valueOf(), w[Symbol.toPrimitive]('number') === s);",
    "try { Symbol.prototype.toString.call({}); } catch (e) { print(e instanceof TypeError, e.message); } try { Symbol.prototype.valueOf.call(1); } catch (e) { print(e instanceof TypeError); } try { Object.getOwnPropertyDescriptor(Symbol.prototype, 'description').get.call('x'); } catch (e) { print(e instanceof TypeError); } print(Symbol.prototype.toString.name, Symbol.prototype.valueOf.length, Symbol.prototype[Symbol.toPrimitive].name, Symbol.prototype[Symbol.toPrimitive].length);",
    "var s = Symbol('p'); s.x = 1; print(s.x, s.toString === Symbol.prototype.toString, s.constructor === Symbol); (function () { 'use strict'; try { s.x = 1; } catch (e) { print(e instanceof TypeError); } })();",
    "var o = {[Symbol.toStringTag]: 'Tag'}; print(Object.prototype.toString.call(o), Object.prototype.toString.call({[Symbol.toStringTag]: 1}), Object.prototype.toString.call(Symbol.prototype), Object.prototype.toString.call(Math), Math[Symbol.toStringTag]);",
    "function F() {} Object.defineProperty(F, Symbol.hasInstance, {value: function (v) { return v === 1; }}); print(1 instanceof F, 2 instanceof F, ({}) instanceof F); print(typeof Function.prototype[Symbol.hasInstance], Function.prototype[Symbol.hasInstance].name, Function.prototype[Symbol.hasInstance].call(F, new F())); var d = Object.getOwnPropertyDescriptor(Function.prototype, Symbol.hasInstance); print(d.writable, d.enumerable, d.configurable);",
    "var o = {[Symbol.toPrimitive]: function (hint) { return hint === 'number' ? 7 : hint; }}; print(+o, o + '', o * 2, o == 'default', o < 8); var bad = {[Symbol.toPrimitive]: function () { return {}; }}; try { +bad; } catch (e) { print(e instanceof TypeError, e.message); } var not = {[Symbol.toPrimitive]: 1}; try { +not; } catch (e) { print(e instanceof TypeError); } var und = {[Symbol.toPrimitive]: undefined, valueOf: function () { return 3; }}; print(+und);",
    "var s = Symbol('e'); var e = new Error('m'); e[s] = 1; print(e[s], Object.getOwnPropertySymbols(e).length); var a = [1, 2]; a[s] = 3; print(a.length, a[s], Object.getOwnPropertySymbols(a).length);",
    "var s = Symbol('same'); var o = {}; o[s] = 1; o[Symbol('same')] = 2; o['Symbol(same)'] = 3; print(Object.getOwnPropertySymbols(o).length, Object.keys(o).join(), o[s]); print([s].indexOf(s), [s].includes(s), [Symbol('same')].indexOf(s));",
    "var s = Symbol('sw'); switch (s) { case Symbol('sw'): print('no'); break; case s: print('yes'); break; } var m = {}; m[s] = 'v'; var k = s; print(m[k], typeof k, k.description.length); print(Object.is(s, s), Object.is(s, Symbol('sw')));",
    "print(Object.getOwnPropertySymbols(Symbol).length, Object.getOwnPropertySymbols(Function.prototype).length, Object.getOwnPropertySymbols(Array.prototype).length, Object.getOwnPropertySymbols(Math).length, Object.getOwnPropertySymbols(Object.prototype).length, Object.getOwnPropertySymbols(Error.prototype).length, Object.getOwnPropertySymbols(globalThis).length, Object.getOwnPropertySymbols(Array).length, Object.getOwnPropertySymbols(''.__proto__).length, Object.getOwnPropertySymbols(Boolean.prototype).length);",
    // Every place a well-known symbol can be seen from: concat, instanceof through bound functions, arguments,
    // Object.prototype.toString, ToPrimitive, and symbols where a string or a number is wanted.
    "var o = {length: 2, 0: 'a', 1: 'b'}; o[Symbol.isConcatSpreadable] = true; var a = [1, 2]; a[Symbol.isConcatSpreadable] = false; var r = [0].concat(o, a, [3]); print(r.length, r[1], r[2], Array.isArray(r[3]), r[3].length, r[4]);",
    "var log = []; var o = {length: 1, 0: 'x', get [Symbol.isConcatSpreadable]() { log.push('read'); return 1; }}; print([].concat(o).join(), log.join()); var f = function () {}; f[Symbol.isConcatSpreadable] = true; f[0] = 'f'; print([].concat(f).length); print([].concat('ab', 1).length); var t = []; t[Symbol.isConcatSpreadable] = undefined; print([].concat(t).length); t[Symbol.isConcatSpreadable] = null; print([].concat(t).length); t[Symbol.isConcatSpreadable] = 0; print([].concat(t).length); var q = {length: 1, 0: 'q'}; q[Symbol.isConcatSpreadable] = true; print(Array.prototype.concat.call(q, 1).join());",
    "var o = {get [Symbol.isConcatSpreadable]() { throw new RangeError('x'); }}; try { [].concat(o); } catch (e) { print(e instanceof RangeError); } var h = {length: 3, 1: 'm'}; h[Symbol.isConcatSpreadable] = true; var r = [].concat(h); print(r.length, 0 in r, 1 in r, r[1]);",
    "class E { static [Symbol.hasInstance](v) { return v === 1; } } var b = E.bind(); print(1 instanceof b, ({}) instanceof b, 1 instanceof b.bind().bind(), Function.prototype[Symbol.hasInstance].call(b, 1), Function.prototype[Symbol.hasInstance].call(b, 2));",
    "function F() {} var b = F.bind(); var log = []; Object.defineProperty(F, Symbol.hasInstance, {get: function () { log.push('get'); return undefined; }}); print(new F() instanceof b, ({}) instanceof b, log.join());",
    "var f = function () {}; var b = f.bind(); f.prototype = 1; try { ({}) instanceof b; } catch (e) { print(e instanceof TypeError); } print(1 instanceof b); function G() {} var c = G.bind(); Object.defineProperty(c, Symbol.hasInstance, {value: null}); print(new G() instanceof c, new G() instanceof c.bind(1).bind(2));",
    "var o = {}; o[Symbol.hasInstance] = 5; try { 1 instanceof o; } catch (e) { print(e instanceof TypeError); } var p = {}; p[Symbol.hasInstance] = function () { return 'yes'; }; print(1 instanceof p); try { 1 instanceof {}; } catch (e) { print(e instanceof TypeError); } print(Function.prototype[Symbol.hasInstance].call({}, 1), Function.prototype[Symbol.hasInstance].call(1, 1));",
    "(function () { print(Object.getOwnPropertySymbols(arguments).length, arguments.hasOwnProperty(Symbol.iterator), Symbol.iterator in arguments, Object.getOwnPropertyNames(arguments).join()); })(1); (function () { 'use strict'; print(Object.getOwnPropertySymbols(arguments).length, Object.getOwnPropertySymbols(arguments)[0] === Symbol.iterator); })();",
    "var log = []; var o = {toString: function () { log.push('called'); return 'x'; }}; try { Symbol.keyFor(o); } catch (e) { print(e instanceof TypeError, log.length); } try { Symbol.keyFor('a'); } catch (e) { print(e instanceof TypeError); } try { Symbol.keyFor(); } catch (e) { print(e instanceof TypeError); } try { Symbol.keyFor(Object(Symbol.for('w'))); } catch (e) { print(e instanceof TypeError); }",
    "var t = Object.prototype.toString; var o = {}; o[Symbol.toStringTag] = 'X'; var f = function () {}; f[Symbol.toStringTag] = 'F'; var n = {}; n[Symbol.toStringTag] = 5; var a = []; a[Symbol.toStringTag] = 'A'; print(t.call(o), t.call(f), t.call(n), t.call(a), t.call(Symbol()), t.call(Object(Symbol())), t.call(Math), t.call(Symbol.prototype));",
    "var t = Object.prototype.toString; Object.defineProperty(Boolean.prototype, Symbol.toStringTag, {get: function () { return typeof this; }, configurable: true}); print(t.call(true), t.call(Object(false))); (function () { var d = arguments; d[Symbol.toStringTag] = 'Args'; print(t.call(d), t.call(new Error('x')), t.call(null), t.call(undefined)); })();",
    "var log = []; var o = {}; o[Symbol.toPrimitive] = function (hint) { log.push(hint); return 7; }; var k = {}; k[o] = 1; print(+o, o + '', `${o}`, o == 7, o < 8, o * 2, Object.keys(k).join(), log.join());",
    "var o = {valueOf: function () { return 1; }}; o[Symbol.toPrimitive] = undefined; print(o + 1); o[Symbol.toPrimitive] = null; print(o + 1); o[Symbol.toPrimitive] = 5; try { o + 1; } catch (e) { print(e instanceof TypeError); } o[Symbol.toPrimitive] = function () { return {}; }; try { o + 1; } catch (e) { print(e instanceof TypeError); } o[Symbol.toPrimitive] = function () { return Symbol.iterator; }; var z = {}; z[o] = 3; print(z[Symbol.iterator]);",
    "var s = Symbol('w'); var w = Object(s); print(typeof w, w == s, w === s, w instanceof Symbol, s instanceof Symbol, w.valueOf() === s, w[Symbol.toPrimitive]('default') === s, w.description, Object.getPrototypeOf(w) === Symbol.prototype); var o = {}; o[w] = 4; print(o[s]);",
    "var s = Symbol('c'); var tests = [function () { return s + ''; }, function () { return +s; }, function () { return `${s}`; }, function () { return s * 2; }, function () { return [s].join(); }, function () { return s < 1; }, function () { return new Error(s); }, function () { return '' + Object(s); }]; var r = []; for (var i = 0; i < tests.length; i++) { try { tests[i](); r.push('ok'); } catch (e) { r.push(e instanceof TypeError); } } print(r.join(' '), !s, s ? 1 : 2, s == Object(s), [s].indexOf(s), [s].includes(s));",
    "var a = Symbol('a'), b = Symbol('b'); var o = {}; o[b] = 1; o.x = 2; o[a] = 3; o[1] = 4; Object.defineProperty(o, Symbol('h'), {value: 5, enumerable: false}); var syms = Object.getOwnPropertySymbols(o); var r = []; for (var i = 0; i < syms.length; i++) r.push(syms[i].toString()); var seen = []; for (var k in o) seen.push(k); print(r.join(), Object.keys(o).join(), Object.getOwnPropertyNames(o).join(), seen.join(), a in o, delete o[a], a in o, Object.prototype.hasOwnProperty.call(o, b), Object.prototype.propertyIsEnumerable.call(o, syms[2]));",
    "var a = Symbol('a'); var src = {}; src[a] = 1; Object.defineProperty(src, Symbol('hidden'), {value: 2}); var dst = Object.assign({}, src); print(Object.getOwnPropertySymbols(dst).length, dst[a]); var f = Object.freeze(src); var d = Object.getOwnPropertyDescriptor(f, a); print(d.writable, d.configurable, Object.isFrozen(f)); var props = {}; props[a] = {value: 9, enumerable: true}; var made = Object.create(null, props); print(made[a], Object.getOwnPropertySymbols(made).length);",
    "var s = Symbol('n'), e = Symbol(); var o = {[s]: function () {}, [e]: function () {}, [Symbol.iterator]: () => 1}; var acc = {get [s]() { return 1; }, set [s](v) {}}; var d = Object.getOwnPropertyDescriptor(acc, s); class C { static [s]() {} [e]() {} } var later = {}; later[s] = function () {}; print(o[s].name, o[e].name === '', o[Symbol.iterator].name, d.get.name, d.set.name, C[s].name, C.prototype[e].name === '', later[s].name === '', o[s].bind().name);",
    "var d = Object.getOwnPropertyDescriptor(Symbol, 'hasInstance'); print(d.writable, d.enumerable, d.configurable, Symbol.iterator.toString(), Symbol.hasInstance.description, Symbol.keyFor(Symbol.iterator), Symbol.for('Symbol.iterator') === Symbol.iterator); var h = Object.getOwnPropertyDescriptor(Function.prototype, Symbol.hasInstance); print(typeof h.value, h.writable, h.enumerable, h.configurable, h.value.name, h.value.length);",
    "function F() {} var b = F; for (var i = 0; i < 100; i++) b = b.bind(); print(new F() instanceof b, ({}) instanceof b);",
    "(function () { var it = arguments[Symbol.iterator]; var d = Object.getOwnPropertyDescriptor(arguments, Symbol.iterator); print(typeof it, it.name, it.length, d.writable, d.enumerable, d.configurable, d.value === it); (function () { print(arguments[Symbol.iterator] === it); })(); })();",
    "(function () { 'use strict'; Object.seal(arguments); print(Object.isSealed(arguments), Object.isFrozen(arguments)); Object.freeze(arguments); print(Object.isFrozen(arguments), Object.getOwnPropertyDescriptor(arguments, Symbol.iterator).writable); })(); (function () { delete arguments.length; delete arguments.callee; Object.preventExtensions(arguments); print(Object.isSealed(arguments), delete arguments[Symbol.iterator], Object.isSealed(arguments), Object.isFrozen(arguments)); })();",
];

#[test]
fn symbols_answer_as_chrome_does() {
    as_chrome("SYMBOLS", SYMBOLS.iter().map(|p| (*p).to_owned()).collect());
}

/// Iteration: the array iterators, `for`-`of` with the closing of an iterator left early, spread in calls and array
/// literals, rest parameters and the destructuring of arrays. Where V8's message quotes the program's own text
/// (`v is not iterable`) only the kind of the error is asked: this engine words those in its own way.
const ITERATION: &[&str] = &[
    "var it = [1, 2][Symbol.iterator](); var a = it.next(), b = it.next(), c = it.next(), d = it.next(); print(a.value, a.done, b.value, b.done, c.value, c.done, d.value, d.done, Object.keys(a).join());",
    "print(Array.prototype[Symbol.iterator] === Array.prototype.values, Array.prototype.values.name, Array.prototype.values.length, Array.prototype.keys.name, Array.prototype.keys.length, Array.prototype.entries.name, Array.prototype.entries.length);",
    "var d = Object.getOwnPropertyDescriptor(Array.prototype, Symbol.iterator); print(typeof d.value, d.writable, d.enumerable, d.configurable); print(Object.getOwnPropertyNames(Array.prototype).join(' '));",
    "var k = ['a', 'b'].keys(), e = ['a', 'b'].entries(); print(k.next().value, k.next().value, k.next().done); var x = e.next().value; print(Array.isArray(x), x.length, x[0], x[1], e.next().value.join(), e.next().done);",
    "var AIP = Object.getPrototypeOf([][Symbol.iterator]()); var IP = Object.getPrototypeOf(AIP); print(Object.getOwnPropertyNames(AIP).join(), AIP[Symbol.toStringTag], Object.prototype.toString.call([].values()), typeof AIP.next, AIP.next.name, AIP.next.length, Object.getPrototypeOf(IP) === Object.prototype, IP[Symbol.iterator].name, IP[Symbol.iterator].length);",
    "var IP = Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())); var it = [].values(); print(it[Symbol.iterator]() === it, IP[Symbol.iterator].call(5), Object.getOwnPropertySymbols(Object.getPrototypeOf(it)).length, [].keys().__proto__ === [].entries().__proto__);",
    "var d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf([].values()), 'next'); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf([].values()), Symbol.toStringTag); print(d.value, d.writable, d.enumerable, d.configurable);",
    "var a = [1, 2, 3]; var it = a.values(); print(it.next().value); a.push(4); a[1] = 'changed'; print(it.next().value, it.next().value, it.next().value, it.next().done); a.push(5); print(it.next().done, it.next().value);",
    "var a = [1, , 3]; var seen = []; for (var v of a) seen.push(v); print(seen.join('|'), seen.length); var n = 0; for (var v of a.keys()) n += v; print(n); for (var e of a.entries()) print(e[0], e[1]);",
    "try { [].values().next.call({}); } catch (e) { print(e instanceof TypeError); } try { [].values().next.call(5); } catch (e) { print(e instanceof TypeError); } var like = {length: 2, 0: 'x', 1: 'y'}; var it = Array.prototype.values.call(like); print(it.next().value, it.next().value, it.next().done); try { Array.prototype.values.call(null); } catch (e) { print(e instanceof TypeError); }",
    "var out = []; for (var x of [1, 2, 3]) { if (x === 2) continue; out.push(x); } print(out.join(), x); for (let y of [4, 5]) out.push(function () { return y; }); print(out[2](), out[3]()); for (const z of [6]) print(z);",
    "var out = ''; outer: for (var a of [1, 2, 3]) { for (var b of [10, 20]) { if (b === 20) continue outer; if (a === 3) break outer; out += a + ':' + b + ' '; } } print(out);",
    "function f() { var s = 0; for (var x of arguments) s += x; return s; } print(f(1, 2, 3), f()); function g() { 'use strict'; var r = []; for (var x of arguments) r.push(x); return r.join(); } print(g('a', 'b'));",
    "var o = {}; for (o.p of [1, 2]) ; print(o.p); var arr = []; for (arr[arr.length] of [7, 8, 9]) ; print(arr.join()); var i = 0; var t = {}; for (t['k' + i++] of ['a', 'b']) ; print(Object.keys(t).join(), i);",
    "var log = []; var iterable = {[Symbol.iterator]: function () { log.push('iter'); var n = 0; return {next: function () { log.push('next'); return n < 2 ? {value: n++, done: false} : {value: 'end', done: true}; }, return: function () { log.push('return'); return {}; }}; }}; for (var v of iterable) log.push('v' + v); print(log.join(' '));",
    "var log = []; function make() { var n = 0; return {[Symbol.iterator]: function () { return {next: function () { return {value: n++, done: false}; }, return: function () { log.push('return'); return {}; }}; }}; } for (var v of make()) { if (v === 1) break; } print(log.join()); (function () { for (var v of make()) { if (v === 2) return; } })(); print(log.join()); try { for (var v of make()) { throw new Error('boom'); } } catch (e) { print(e.message, log.join()); } log = []; var n = 0; lab: for (var v of make()) { if (n++ > 1) break; for (var w of make()) { continue lab; } } print(log.join());",
    "var log = []; var it = {[Symbol.iterator]: function () { return {next: function () { return {value: 1, done: false}; }, return: function () { log.push('return'); throw new Error('from return'); }}; }}; try { for (var v of it) { break; } } catch (e) { print('break:', e.message); } try { for (var v of it) { throw new Error('from body'); } } catch (e) { print('throw:', e.message); } print(log.length);",
    "var it = {[Symbol.iterator]: function () { return {next: function () { return {value: 1, done: false}; }, return: function () { return 5; }}; }}; try { for (var v of it) { break; } } catch (e) { print(e instanceof TypeError); } try { for (var v of it) { throw new RangeError('body wins'); } } catch (e) { print(e instanceof RangeError, e.message); }",
    "function t(v) { try { for (var x of v) { } print('ok'); } catch (e) { print(e instanceof TypeError); } } t(undefined); t(null); t(5); t({}); t({[Symbol.iterator]: 1}); t({[Symbol.iterator]: function () { return 1; }}); t({[Symbol.iterator]: function () { return {}; }}); t({[Symbol.iterator]: function () { return {next: function () { return 1; }}; }}); t(true); t(function () {});",
    "var gets = []; var res = {get done() { gets.push('done'); return false; }, get value() { gets.push('value'); return 1; }}; var c = 0; var it = {[Symbol.iterator]: function () { return {get next() { gets.push('get next'); return function () { return c++ < 2 ? res : {done: 1}; }; }}; }}; for (var v of it) gets.push('body'); print(gets.join(' '));",
    "var it = {[Symbol.iterator]: function () { var n = 0; return {next: function () { n++; return {done: n > 3 ? 'yes' : 0, value: n}; }}; }}; var out = []; for (var v of it) out.push(v); print(out.join()); var it2 = {[Symbol.iterator]: function () { return {next: function () { return {done: true, get value() { throw new Error('value is not read'); }}; }}; }}; for (var v of it2) ; print('ok');",
    "var saved = Array.prototype[Symbol.iterator]; var calls = 0; Array.prototype[Symbol.iterator] = function () { calls++; return saved.call(this); }; var s = 0; for (var v of [1, 2]) s += v; print(s, calls); Array.prototype[Symbol.iterator] = saved; var AIP = Object.getPrototypeOf([].values()); var next = AIP.next; AIP.next = function () { calls++; return next.call(this); }; for (var v of [1, 2]) s += v; print(s, calls); AIP.next = next;",
    "function f() { return arguments.length + ':' + Array.prototype.join.call(arguments); } var a = [1, 2]; print(f(...a), f(0, ...a, 3), f(...a, ...a), f(...[]), f(...[], 1)); print([...a, 9, ...a].join(), [...[]].length, [...[1, , 3]].length, 1 in [...[1, , 3]], [0, ...a.keys()].join());",
    "function C(a, b) { this.a = a; this.b = b; this.n = arguments.length; } var c = new C(...[1, 2, 3]); print(c.a, c.b, c.n); var o = {m: function () { return this === o ? arguments.length : -1; }}; print(o.m(...[1, 2]), o['m'](...[], ...[1])); print(Math.max(...[3, 9, 4]), Math.max(...[]));",
    "var log = []; var it = {[Symbol.iterator]: function () { var n = 0; return {next: function () { log.push('n'); return {done: n++ >= 2, value: n}; }, return: function () { log.push('return'); return {}; }}; }}; print([...it].join(), log.join('')); function f() { return arguments.length; } print(f(...it, ...it)); try { f(...5); } catch (e) { print(e instanceof TypeError); } try { [...undefined]; } catch (e) { print(e instanceof TypeError); } try { f(...{}); } catch (e) { print(e instanceof TypeError); }",
    "var order = []; function v(x) { order.push(x); return x; } function f() { return arguments.length; } var it = {[Symbol.iterator]: function () { order.push('iter'); return [7][Symbol.iterator](); }}; f(v(1), ...(order.push('spread'), it), v(2)); print(order.join(' ')); var big = []; for (var i = 0; i < 300; i++) big.push(i); print(f(...big), [...big].length, f(...big, ...big));",
    "class A { constructor(...args) { this.args = args; } } class B extends A { constructor() { super(...arguments); } } class D extends A { } print(new B(1, 2).args.join(), new D(3, 4, 5).args.length, new A().args.length); function r(a, ...rest) { return a + '|' + rest.join() + '|' + rest.length + '|' + Array.isArray(rest); } print(r(1), r(1, 2), r(1, 2, 3), r.length, ((...x) => x.length)(1, 2));",
    "(function () { arguments[Symbol.iterator](); print('called'); })();",
    "(function () { print(arguments[Symbol.iterator] === Array.prototype.values); })();",
    "(function () { var it = arguments[Symbol.iterator](); print(typeof it.next, it.next().value, it.next().value, it.next().done, arguments[Symbol.iterator] === Array.prototype.values, arguments[Symbol.iterator] === [][Symbol.iterator], Array.prototype.values.name); })(7, 8);",
    "var log = []; var s = Symbol('s'); var src = {a: 1, get b() { log.push('get b'); return 2; }, [s]: 3, 7: 'seven'}; Object.defineProperty(src, 'hidden', {value: 4, enumerable: false}); var o = {z: 0, ...src, a: 'later'}; print(Object.keys(o).join(), o.a, o.b, o[s], o[7], 'hidden' in o, log.join()); var d = Object.getOwnPropertyDescriptor(o, 'b'); print(typeof d.get, d.value, d.writable, d.enumerable, d.configurable);",
    "var o = {...null, ...undefined, ...5, ...true, ...'hi', ...[8, 9]}; print(Object.keys(o).join(), o[0], o[1], o.length);",
    "var src = {['__proto__']: 1, x: 2}; var o = {...src}; print(Object.getPrototypeOf(o) === Object.prototype, Object.prototype.hasOwnProperty.call(o, '__proto__'), o.__proto__, o.x); var p = {__proto__: {inherited: 1}, own: 2}; var q = {...p}; print(Object.keys(q).join(), 'inherited' in q);",
    "class C { #p = 1; v = 2; static has(o) { return #p in o; } } var c = new C(); var o = {...c}; print(Object.keys(o).join(), C.has(c), C.has(o), o instanceof C);",
    "var order = []; var src = {get a() { order.push('a'); return 1; }, get b() { order.push('b'); throw new Error('stop'); }, get c() { order.push('c'); return 3; }}; try { var o = {before: 0, ...src}; } catch (e) { print(e.message, order.join(), typeof o); }",
    "print('toArray' in [].keys(), 'map' in [].values(), 'constructor' in [].entries(), 'nope' in [].keys());",
];

#[test]
fn iteration_answers_as_chrome_does() {
    as_chrome("ITERATION", ITERATION.iter().map(|p| (*p).to_owned()).collect());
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
    "var a = [1639358935785925.25, -228328238980056.125, 1127111348760087.25, 18734232626290.0625, 1234567890123456.75, -2014963079974199.25, 1234629799683152.25, -1337863139463211.25, 1609356490002165.25, -1319435589210328.75]; print(a.join(' '), `${a[0]}`, a[1] + '', [a[2]] + '');",
    "print(0.1 + 0.2, 1e21, 1e-7, 123456789012345680000, 5e-324, 1.7976931348623157e308, 4.35, 0.000001, 9007199254740993, 2.5, 0.5, 1.5, -1.25, 2e-323, 1.5e-323, 4.4501477170144023e-308);",
];

#[test]
fn numbers_are_written_as_chrome_writes_them() {
    as_chrome("NUMBER_TEXT", NUMBER_TEXT.iter().map(|p| (*p).to_owned()).collect());
}

/// A program's `var`s and functions come onto the global object one at a time, in the order written; one that
/// cannot be declared leaves the earlier ones there.
const GLOBAL_ORDER: &[&str] = &[
    "var z1 = 1; function z2() {} z3 = 2; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    "function zb() {} var za = 1; function zd() {} var zc; zf = 3; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    "var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k + ':' + typeof globalThis[k]); print(s); var zb; function za() {} var zc; function zc() { return 1; } var zb = 2; function zc() { return 2; } var t = []; for (var k in globalThis) if (k[0] === 'z') t.push(k); print(t, zc());",
    "var zq; function NaN() {} var zr;",
    "function zq() {} var undefined; function zr() {} print(typeof zq, typeof zr, typeof undefined); var NaN; var Infinity; print(NaN, Infinity);",
    "Object.defineProperty(globalThis, 'zn', {value: 1, writable: false, enumerable: false, configurable: false}); function zs() {} function zn() {} var zt;",
    "zm = 1; var zk; function zm() {} var zj; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k + ':' + typeof globalThis[k]); print(s); var d = Object.getOwnPropertyDescriptor(globalThis, 'zk'); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(globalThis, 'zm'); print(d.value, d.writable, d.enumerable, d.configurable);",
    "var za = 1; if (true) { var zc = 2; } for (var zd = 0; zd < 1; zd++) { var ze; } try { var zg; } catch (e) { var zh; } finally { var zi; } function zf() { var zz; } switch (1) { case 1: var zj; } l: { var zk; } for (var zl in {}) { var zm; } while (false) { var zn; } do { var zo; } while (false); var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    // A function with the name of a global of the language keeps that global's place, built yet or not.
    listing!("var za = 1; function Map() {} var zb; function Math() {} Object.defineProperty(globalThis, 'Map', {enumerable: true}); Object.defineProperty(globalThis, 'Math', {enumerable: true}); print(F_(Object.keys(globalThis)).join(' ')); print(typeof Map, typeof Math);"),
];

#[test]
fn a_programs_globals_come_in_the_order_chrome_gives_them() {
    as_chrome("GLOBAL_ORDER", GLOBAL_ORDER.iter().map(|p| (*p).to_owned()).collect());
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
    "print(Object.fromEntries([['a', 1]]).a);",
    "print(Array.from('ab').length);",
    "print((5).toFixed(2));",
    "print((255).toString(16));",
    "print('abc'.toUpperCase());",
    "print(typeof 'abc'.split);",
    "print('abc'.constructor === Object);",
    "print('sumPrecise' in Math && typeof Math.sumPrecise);",
    "print(Object(1) + 1);",
    "print('' + Object('s'));",
    "print(Object.getOwnPropertyDescriptor(globalThis, 'JSON').writable);",
    "print(typeof Object.getOwnPropertyDescriptors(Array.prototype).flat.value);",
    "Object.defineProperty(Array.prototype, 'flat', {value: 1}); print([].flat);",
    "Object.defineProperties(globalThis, {Map: {value: 1}}); print(Map);",
    "'use strict'; Object.freeze(Array.prototype); try { Array.prototype.flat = 1; print('assigned'); } catch (e) { print('threw'); }",
    "'use strict'; try { 'str'.trim = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var s = 'str'; s.trim = 1; print('kept going');",
    "var f = new Function('return 1'); print(f());",
    "print((function() { return 1; }).toString().length > 0);",
    "var a = [1]; a.constructor = {}; print(a.map(function(v) { return v; }).length);",
    "var o = {valueOf: Number.prototype.valueOf};",
    "var e = new Error('m'); print(typeof e.stack);",
    "print(typeof console);",
    // Found by review: each of these answered, and not as Chrome does.
    "var o = {a: 1}; print(delete o?.a, 'a' in o);",
    "var n = null; print(delete n?.a.b);",
    "try { print((function () { return arguments.length; }).apply(null, new Array(70000))); } catch (e) { print(e.name); }",
    "function sloppy() {} try { print(sloppy.caller); } catch (e) { print('threw'); }",
    "function strict() { 'use strict'; } try { strict.arguments = 1; print('assigned'); } catch (e) { print('threw'); }",
    "print(typeof Error.captureStackTrace);",
    "print(Error.stackTraceLimit);",
    "function f() { 'use strict'; return arguments; } var a = f(1); try { a.callee = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var a = [1]; a.constructor = {}; a.constructor[Symbol.species] = function () { return {length: 0}; }; print(a.map(function (x) { return x; }).length);",
    // Sealing and freezing change every property, the ones that are not there yet too.
    "Object.freeze(Array.prototype); var a = []; a.flat = 1; print(a.flat);",
    "print(Object.isFrozen(Object.seal(String.prototype)));",
    // `%IteratorPrototype%` has its helpers, a `constructor` and a tag in Chrome; none is built.
    "print(typeof [].values().map);",
    "var IP = Object.getPrototypeOf(Object.getPrototypeOf([].values())); print(typeof IP.constructor);",
    "var IP = Object.getPrototypeOf(Object.getPrototypeOf([].values())); print(Object.prototype.toString.call(Object.create(IP)));",
    "var IP = Object.getPrototypeOf(Object.getPrototypeOf([].values())); try { IP.constructor = 1; print('assigned'); } catch (e) { print(e.name); }",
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
    as_chrome("LARGE", vec![spill, far, slots]);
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
fn generated_programs_answer_as_chrome_does() {
    let count = std::env::var("SG_GENERATE").ok().and_then(|n| n.parse().ok()).unwrap_or(300);
    let seed = std::env::var("SG_SEED").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    let programs: Vec<String> = (seed..seed + count).map(Gen::program).collect();
    // The recorded answers are for the seeds every run uses; another seed has only the fork to go by.
    if (seed, count) == (1, 300) {
        as_chrome("GENERATED", programs);
    } else {
        same(programs);
    }
}
