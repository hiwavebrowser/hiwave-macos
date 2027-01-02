//! `o.a = o.b = o.c = value`, of any length: a bundler writes a module's exports so before it sets them, hundreds in
//! one run. The object is read before the value and before any write, and the writes go from the last name to the first.
use super::*;

fn run(object: &str, links: usize) -> String {
    (0..links).map(|i| format!("{object}.n{i} = ")).collect()
}

fn programs() -> Vec<String> {
    let mut out = Vec::new();
    for links in [2, 100, 300, 1_000] {
        let all = run("exports", links);
        let show = format!("print(Object.keys(e).length, Object.keys(e)[0], e.n0, e.n{}, Object.values(e).every(v => v === e.n0));", links - 1);
        out.push(format!("var e = {{}}; (function (module, exports) {{ {all}void 0; }})(0, e); {show}"));
        out.push(format!("var e = {{}}; (function (exports) {{ 'use strict'; var x = {all}7; print(x, (() => exports === e)()); }})(e); {show}"));
        out.push(format!("var e = {{}}; (function (exports) {{ for (const n of [1, 2]) {{ let exports = e; {all}n; }} }})(); {show}"));
        out.push(format!("function F() {{ {}'made'; }} var e = new F(); {show}", run("this", links)));
    }
    // The order, short and long: every object and key from left to right, the value, the writes from right to left. A
    // key becomes a property name when its property is written.
    let seen = "var log = []; var make = n => new Proxy({}, { get(t, k) { log.push('get ' + n + '.' + String(k)); return t[k]; }, set(t, k, v) { log.push(n + '.' + String(k) + '=' + v); return true; } }); var key = n => ({ toString() { log.push('key ' + n); return n; } }); var say = (n, v) => { log.push('say ' + n); return v; };";
    for links in [3, 130, 300] {
        let long = run("o", links);
        for body in [
            format!("{long}1;"),
            format!("{long}(o = make('second'), 5); o.c = o.d = 6;"),
            format!("var get = () => o; {long}(() => {{ o = make('second'); return 5; }})(); get().c = o.d = 6;"),
            format!("{long}o = 3; log.push(typeof o);"),
            format!("o[key('k')] = {long}o[say('q', 'r')] = say('value', 2);"),
            format!("var x, p = make('p'); x = {long}p.b = [x] = p[key('m')] = x = [3]; log.push(String(x));"),
            format!("log.push({long}[1, 2]); log.push(({long}8) + 1);"),
            format!("o.sum += {long}1; o.t ||= {long}0; o.u ??= {long}2;"),
            format!("o[(o = make('moved'), 'z')] = {long}4;"),
            format!("{long}(() => 0); {long}class {{}};"),
        ] {
            out.push(format!("{seen} (function (o) {{ {body} }})(make('first')); print(log.length, log.slice(0, 8).join(' | '), '...', log.slice(-8).join(' | '));"));
        }
        let keyed: String = (0..links).map(|i| format!("o[key('k{i}')] = ")).collect();
        out.push(format!("{seen} (function (o) {{ {keyed}7; }})(make('o')); print(log.length, log.slice(0, 4).join(), log.slice(-4).join());"));
        let calls: String = (0..links).map(|i| format!("say('o{i}', o)[say('k{i}', 'p{i}')] = ")).collect();
        out.push(format!("{seen} (function (o) {{ {calls}say('value', 7); }})({{}}); print(log.length, log.slice(0, 4).join(), log.slice(-4).join());"));
        // Setters and getters that change the variable, and ones that throw half way.
        out.push(format!("var log = []; (function (o) {{ var keep = () => o; var first = o; Object.defineProperty(o, 'n1', {{ set(v) {{ log.push('n1 ' + v); o = {{}}; }} }}); {long}1; print(log.join(), Object.keys(first).length, Object.keys(o).length, 'n0' in first); }})({{}});"));
        out.push(format!("(function (o) {{ Object.defineProperty(o, 'n1', {{ set(v) {{ throw new RangeError('n1 ' + v); }} }}); try {{ {long}1; }} catch (e) {{ print(e.name, e.name === 'RangeError' && e.message); }} print(Object.keys(o).length, 'n0' in o, 'n2' in o); }})({{}});"));
        out.push(format!("(function (o) {{ var n = 0; var at = {{ get o() {{ if (++n === 2) throw new RangeError('read ' + n); return o; }} }}; try {{ at.o.x = at.o.y = {long}print('value'); }} catch (e) {{ print(e.name, e.name === 'RangeError' && e.message); }} print(n, Object.keys(o).length); }})({{}});"));
        out.push(format!("(function (o) {{ 'use strict'; try {{ {long}1; }} catch (e) {{ print(e.name, e.name === 'RangeError' && e.message); }} }})(Object.freeze({{}}));"));
        out.push(format!("(function (o) {{ try {{ {long}print('value'); }} catch (e) {{ print(e.name, e.name === 'RangeError' && e.message); }} }})(null);"));
        let private: String = (0..links).map(|i| format!("this.#p{} = super.s{i} = ", i % 7)).collect();
        out.push(format!("class A {{}} class B extends A {{ #p0; #p1; #p2; #p3; #p4; #p5; #p6; m() {{ {private}5; return this.#p0 + this.#p6 * 10; }} }} var b = new B(); print(b.m(), Object.keys(b).length);"));
        out.push(format!("function* g(o) {{ {long}yield 1; }} var o = {{}}; var i = g(o); i.next(); i.next(9); print(Object.keys(o).length, o.n0); async function f(o) {{ {long}await 4; print(o.n1); }} f({{}});"));
    }
    // What goes wrong goes wrong as it did link by link.
    for body in [
        "var o; o.a = o.b = o.c = f();",
        "var o = null; o.a = o.b = 1;",
        "o.a = o.b = f(); let o = {};",
        "let o = Object.freeze({}); o.a = o.b = f();",
        "const o = { set b(v) { throw new RangeError('b ' + v); }, set c(v) { print('c', v); } }; o.a = o.b = o.c = f();",
        "missing.a = missing.b = f();",
    ] {
        for strict in ["", "'use strict'; "] {
            out.push(format!("function f() {{ print('f'); return 9; }} (function () {{ {strict}try {{ {body} print('end', JSON.stringify(o)); }} catch (e) {{ print(e.name, e.name === 'RangeError' && e.message); }} }})();"));
        }
    }
    out.push("var w = { a: 0 }; (function (o) { with (w) { o.a = o.b = 1; } w.o = { x: 1 }; with (w) { o.a = o.b = 2; } print(JSON.stringify(o), JSON.stringify(w)); })({});".to_owned());
    out.push("(function (o) { eval('var o = { inner: 1 }'); o.a = o.b = 1; print(JSON.stringify(o)); })({});".to_owned());
    out.push("class A {} class B extends A { constructor() { try { this.a = this.b = super(); } catch (e) { print(e.name); } try { super(); } catch (e) { print(e.name); } this.a = this.b = 2; } } print(JSON.stringify(new B()));".to_owned());
    out
}

#[test]
fn a_run_of_assignments_to_one_object_is_as_long_as_it_likes() {
    as_chrome("ASSIGN_RUNS", programs());
}
