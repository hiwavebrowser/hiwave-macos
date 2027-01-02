//! Function names and `new.target`.
use super::*;
use sg_vm::{Args, Halt, Local, Scope};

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

/// Defines `S`, which says what Chrome's messages call an object whose `constructor` is `f`. The test gives its
/// engines a `shown` that answers from `Scope::made_name`; Chrome has none and reads a message of its own.
const SHOWN: &str = "var S = typeof shown === 'function' ? shown : function (f) { var o = {}; Object.defineProperty(o, 'constructor', {value: f}); try { Date.prototype.toString.call(o); } catch (e) { return e.message.slice(63); } }; ";

/// The name a function was made with, for functions of every kind; `name` is printed where it is another.
const MADE_NAMES: &[&str] = &[
    "function decl() {} print(S(decl), S(function ne() {}), S(function () {}), S(() => 0)); var va = function () {}; var aa = () => 0; let la = function () {}; const pa = (function () {}); var other = function own() {}; print(S(va), S(aa), S(la), S(pa), S(other)); var asg; asg = function () {}; print(S(asg)); asg = () => 0; print(S(asg)); var lo; lo ??= function () {}; print(S(lo)); lo = null; lo ||= () => 0; print(S(lo)); (function (q = function () {}, r = () => 0, s = class {}, t = (function () {}), u = function own() {}, v = q) { print(S(q), S(r), S(s), S(t), S(u), S(v)); print(q.name, r.name, s.name, t.name, u.name, v.name); })(); for (var w = function () {}; ;) { print(S(w)); break; }",
    "var o = {p: function () {}, a: () => 0, m() {}, get g() { return 1; }, set g(v) {}, 'x y'() {}, 'q r': function () {}, '': function () {}, C: class {}, n: function own() {}, i: {b: function () {}}}; print(S(o.p), S(o.a), S(o.m), S(o['x y']), S(o['q r']), S(o['']), S(o.C), S(o.n), S(o.i.b)); var d = Object.getOwnPropertyDescriptor(o, 'g'); print(S(d.get), S(d.set)); print(S(Object.getPrototypeOf({__proto__: function () {}})));",
    "var s = Symbol('s'); var o = {['c' + 1]: function () {}, ['d' + 1]() {}, ['e' + 1]: () => 0, get ['g' + 1]() { return 1; }, [s]: function () {}, ['h']: class {}, ['own']: function own() {}, ['C']: class D {}}; print(S(o.c1), S(o.d1), S(o.e1), S(o[s]), S(o.h), S(o.own), S(o.C)); print(o.c1.name, o.d1.name, o.e1.name, o[s].name, o.h.name); print(S(Object.getOwnPropertyDescriptor(o, 'g1').get));",
    "var z = {}; z.w = function () {}; z['u'] = () => 0; z.k = class {}; print(S(z.w), S(z.u), S(z.k), S((0, function () {})), S([function () {}][0]), S((function () { return function () {}; })())); function Ob() { this.f = function () {}; } Ob.prototype.m = function () {}; print(S(new Ob().f), S(Ob.prototype.m));",
    "class K {} class KC { constructor() {} } class KU extends K {} print(S(K), S(KC), S(KU), S(class {}), S(class Q {}), S(class { constructor() {} })); var KE = class {}; let KD = class { constructor() {} }; const KN = class In {}; var KX; KX = class extends K {}; print(S(KE), S(KD), S(KN), S(KX)); class KS { static name() {} } class KT { static name = 'zz'; } var KV = class { static name() {} }; print(S(KS), S(KT), S(KV), KT.name);",
    "class H { static m() {} im() {} static get g() { return 1; } #p() {} get #q() { return 1; } static ['x' + 1]() {} static 'q w'() {} gp() { return this.#p; } } print(S(H.m), S(H.prototype.im), S(Object.getOwnPropertyDescriptor(H, 'g').get), S(new H().gp()), S(H.x1), S(H['q w']));",
    "class H { static f = function () {}; static a = () => 0; static C = class {}; static D = class { constructor() {} static name = 'n'; }; static p = (function () {}); static n = function own() {}; static E = class G {}; static 'q w' = () => 0; static ['y' + 1] = function () {}; static ['Z'] = class {}; f = function () {}; a = () => 0; C = class {}; ['i' + 1] = () => 0; } var h = new H(); print(S(H.f), S(H.a), S(H.C), S(H.D), S(H.p), S(H.n), S(H.E), S(H['q w']), S(H.y1), S(H.Z)); print(S(h.f), S(h.a), S(h.C), S(h.i1)); print(H.f.name, H.a.name, H.C.name, H.D.name, H.p.name, H.n.name, H['q w'].name, H.y1.name, H.Z.name, h.f.name, h.i1.name); print(Object.getOwnPropertyNames(H.f).join(), Object.getOwnPropertyNames(H.C).join(), Object.getOwnPropertyNames(H.y1).join());",
    "class H { static #f = function () {}; static #a = () => 0; static #C = class {}; #g = function () {}; #b = () => 0; #D = class {}; static s() { return [H.#f, H.#a, H.#C]; } i() { return [this.#g, this.#b, this.#D]; } } var l = H.s(), m = new H().i(); for (var i = 0; i < 3; i++) print(S(l[i]), S(m[i]), l[i].name, m[i].name);",
    "function decl() {} class K {} var arrow = () => 0; print(S(decl.bind()), S((function () {}).bind()), S(decl.bind().bind(1, 2)), S(K.bind()), S(Math.max.bind()), S(arrow.bind()), S((() => 0).bind()), S(Function.prototype.bind())); var o = {['c' + 1]() {}, get g() { return 1; }}; print(S(o.c1.bind()), o.c1.bind().name, S(Object.getOwnPropertyDescriptor(o, 'g').get.bind()));",
    "print(S(Object), S(Array), S(TypeError), S(Function), S(Math.max), S(Object.prototype.toString), S(Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get), S(Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').set), S(Array.prototype[Symbol.iterator]), S(Function.prototype[Symbol.hasInstance]), S(Function.prototype));",
    "function N(l, f, v) { Object.defineProperty(f, 'name', v); print(l, S(f)); } function ren() {} N('renamed', ren, {value: 'changed'}); print(S(ren.bind()), ren.bind().name); N('anonymous given one', (function () { return function () {}; })(), {value: 'given'}); function num() {} N('a number', num, {value: 5}); print(S(num.bind())); function em() {} N('empty', em, {value: ''}); function ge() {} N('getter', ge, {get: function () { print('ran'); return 'g'; }}); function del() {} delete del.name; print(S(del)); var b = ren.bind(); N('bound renamed', b, {value: 'zz'}); print(S(b.bind()), b.bind().name); N('library', Math.min, {value: 'most'});",
    "function F() {} var f = F; for (var i = 0; i < 40; i++) f = f.bind(); print(S(f));",
    "print(S(undefined), S(null), S(5), S('x'), S({}), S([]), S(Symbol('q')), S({name: 'n'}));",
];

/// The value of a key that is a number: `5` gives a function its name and `[5]` does not, and the parser gives both as
/// one, so an engine must stop. Its `name` is no question.
const NUMBER_KEYS: &[&str] = &[
    "print(S({5: function () {}}[5]));",
    "print(S({1.5: () => 0}[1.5]));",
    "print(S({[5]() {}}[5]));",
    "print(S({5: class {}}[5]));",
    "print(S(Object.getOwnPropertyDescriptor({get 5() { return 1; }}, '5').get));",
    "class K { static 5() {} } print(S(K[5]));",
    "class K { static 5 = () => 0; } print(S(K[5]));",
    "class K { 5 = class {}; } print(S(new K()[5].bind()));",
];

/// `S` for an engine: Chrome shows an object by its constructor's name, or as any other when that has none.
fn shown<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(name) = cx.made_name(args.get(0))? else { return cx.string("[object Object]") };
    let mut text: Vec<u16> = "#<".encode_utf16().collect();
    text.extend(cx.units(name));
    text.push(u16::from(b'>'));
    cx.string_units(&text)
}

fn engine_with_shown(stress: u32) -> SgEngine {
    let mut engine = SgEngine::with_stress(stress);
    WithShown.prepare(&mut engine);
    engine
}

#[derive(Clone)]
struct WithShown;

impl Prepared for WithShown {
    fn prepare<S: Store>(&self, engine: &mut SgEngine<S>) {
        engine.add_function("shown", 1, shown);
    }
}

#[test]
fn a_function_is_shown_by_the_name_it_was_made_with() {
    as_chrome_prepared("MADE_NAMES", MADE_NAMES.iter().map(|p| format!("{SHOWN}{p}")).collect(), WithShown);
}

#[test]
fn a_function_that_may_have_a_number_for_its_name_is_not_shown() {
    let answers = on_script_thread(|| {
        let run = |p: &&str| engine_with_shown(0).try_run(&format!("{SHOWN}{p}")).map(|o| o.render());
        NUMBER_KEYS.iter().map(run).collect::<Vec<_>>()
    });
    for (program, answer) in NUMBER_KEYS.iter().zip(answers) {
        assert_eq!(answer, Err("the name of a function whose key is a number".to_owned()), "{program}");
    }
}

#[test]
fn function_source_matches_chrome() {
    as_chrome("FUNCTION_SOURCE", vec![include_str!("../chrome148/FUNCTION_SOURCE.js").to_owned()]);
}

#[test]
fn annex_b_block_and_switch_functions_match_chrome() {
    let cases = [
        // Sloppy block function hoisting in function and global scopes, including non-executed branches.
        ("(function () { var a = typeof f; { var b = f(); function f() { return 1; } } print(a, b, f()); })();", "undefined 1 1\n# ok\n"),
        ("(function () { var a = typeof f; if (false) { function f() { return 1; } } print(a, typeof f); })();", "undefined undefined\n# ok\n"),
        ("var a = typeof gf; { var b = gf(); function gf() { return 7; } } print(a, b, gf());", "undefined 7 7\n# ok\n"),
        ("if (true) function ifTrue() { return 11; } else function ifFalse() { return 22; } print(ifTrue(), typeof ifFalse);", "11 undefined\n# ok\n"),
        // Nested block shadowing, duplicate declarations, and block-local reassignment before declaration.
        ("(function () { { function f() { return 1; } { function f() { return 2; } } } print(f()); })();", "1\n# ok\n"),
        ("(function () { { var before = f(); f = 42; function f() { return 1; } } print(before, f); })();", "1 42\n# ok\n"),
        ("(function () { { function f() { return 1; } } { function f() { return 2; } } print(f()); })();", "2\n# ok\n"),
        // Skipped when shadowed by parameter, `arguments`, `let`/`const`, `for (let)`, or destructuring `catch`.
        ("(function (f) { var a = f; { function f() { return 9; } } print(a, f); })(123);", "123 123\n# ok\n"),
        ("(function (f = 5) { var a = f; { function f() { return 9; } } print(a, f); })();", "5 5\n# ok\n"),
        ("(function () { var a = arguments.length; { var b = arguments(); function arguments() { return 3; } } print(a, arguments.length, b); })(1, 2);", "2 2 3\n# ok\n"),
        ("(function () { let f = 10; { function f() { return 2; } } print(f); })();", "10\n# ok\n"),
        ("(function () { try { throw 'err'; } catch (f) { { function f() { return 4; } } print(f); } print(f()); })();", "err\n4\n# ok\n"),
        ("(function () { try { throw {f: 'err'}; } catch ({f}) { { function f() { return 4; } } print(f); } print(typeof f); })();", "err\nundefined\n# ok\n"),
        ("(function () { var o = { f: 'with' }; with (o) { { function f() { return 8; } } } print(o.f, f()); })();", "with 8\n# ok\n"),
        // Switch function and generator declarations (both strict and sloppy).
        ("print((function (x) { 'use strict'; switch (x) { case 1: function f() { return 1; } return f(); case 2: function* g() { yield 2; } return g().next().value; } })(1), (function (x) { 'use strict'; switch (x) { case 1: function f() { return 1; } return f(); case 2: function* g() { yield 2; } return g().next().value; } })(2));", "1 2\n# ok\n"),
        ("(function (x) { var a = typeof f; switch (x) { case 1: function f() { return 1; } break; case 2: function f() { return 2; } break; } print(a, typeof f, typeof f === 'function' ? f() : -1); })(1);", "undefined function 2\n# ok\n"),
        ("(function (x) { var a = typeof f; switch (x) { case 1: function f() { return 1; } break; } print(a, typeof f); })(2);", "undefined undefined\n# ok\n"),
        // Labelled function declarations in sloppy mode.
        ("a: b: function lf() { return 99; } print(lf());", "99\n# ok\n"),
        ("(function () { { a: function bf() { return 77; } print(bf()); } print(typeof bf); })();", "77\nundefined\n# ok\n"),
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

#[test]
fn dynamic_function_constructors_match_spec() {
    let cases = [
        // Normal Function: params, body, name, length, typeof anonymous, toString, subclassing.
        (
            "var f = new Function('a', 'b = 2', 'return [a + b, typeof anonymous].join();'); print(f(10), f.name, f.length, f.toString().replace(/\\n/g, '\\\\n'));",
            "12,undefined anonymous 1 function anonymous(a,b = 2\\n) {\\nreturn [a + b, typeof anonymous].join();\\n}\n# ok\n",
        ),
        (
            "class Sub extends Function {} var s = new Sub('x', 'return x * 3;'); print(s(7), s instanceof Sub, s instanceof Function, Object.getPrototypeOf(s) === Sub.prototype);",
            "21 true true true\n# ok\n",
        ),
        // Parameter/body injection and strict-mode non-simple parameter rejections.
        (
            "var errs = []; for (var pair of [['a) { } (function (b', ''], ['', '}); ({'], ['/*', '*/'], ['a = 1', \"'use strict';\"]]) { try { Function(pair[0], pair[1]); errs.push('ok'); } catch (e) { errs.push(e.name); } } print(errs.join());",
            "SyntaxError,SyntaxError,SyntaxError,SyntaxError\n# ok\n",
        ),
        // GeneratorFunction, AsyncFunction, and AsyncGeneratorFunction constructors.
        (
            "var GF = Object.getPrototypeOf(function* () {}).constructor; var g = new GF('x', 'yield x; yield x + 1;'); print([...g(5)].join(), g.name, g.length);",
            "5,6 anonymous 1\n# ok\n",
        ),
        (
            "var AF = Object.getPrototypeOf(async function () {}).constructor; var af = new AF('a', 'return (await Promise.resolve(a)) * 2;'); af(21).then(v => print(v, af.name, af.length));",
            "42 anonymous 1\n# ok\n",
        ),
        (
            "var AGF = Object.getPrototypeOf(async function* () {}).constructor; var agf = new AGF('a', 'yield await Promise.resolve(a); yield a + 1;'); (async () => { var out = []; for await (var v of agf(9)) out.push(v); print(out.join(), agf.name, agf.length); })();",
            "9,10 anonymous 1\n# ok\n",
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

#[test]
fn caller_and_arguments_match_v8() {
    let cases = [
        // Sloppy idle, active, direct caller, strict caller, native callback caller, and setter no-op.
        (
            "function f(a, b) { return [f.caller, f.arguments && f.arguments.length, f.arguments && f.arguments[0], f.arguments && f.arguments[1]]; } function outer() { return f(10, 20); } function strictOuter() { 'use strict'; return f(30, 40); } print(f.caller, f.arguments); f.caller = 1; f.arguments = 2; var r1 = outer(); print(r1[0] === outer, r1[1], r1[2], r1[3]); var r2 = strictOuter(); print(r2[0], r2[1], r2[2]); var r3 = [7].map(f)[0]; print(r3[0], r3[1], r3[2]);",
            "null null\ntrue 2 10 20\nnull 2 30\nnull 3 7\n# ok\n",
        ),
        // Non-sloppy functions and non-functions throw TypeError on both get and set.
        (
            "function strictFn() { 'use strict'; } var items = [strictFn, () => 1, ({ m() {} }).m, async function () {}, function* () {}, class C {}, (function () {}).bind(), Math.max, Function.prototype]; var dc = Object.getOwnPropertyDescriptor(Function.prototype, 'caller'); var da = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments'); var ok = true; for (var fn of items) { for (var g of [dc.get, dc.set, da.get, da.set]) { try { g.call(fn, 1); ok = false; } catch (e) { if (e.name !== 'TypeError') ok = false; } } } try { dc.get.call({}); ok = false; } catch (e) { if (e.name !== 'TypeError') ok = false; } print(ok);",
            "true\n# ok\n",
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
