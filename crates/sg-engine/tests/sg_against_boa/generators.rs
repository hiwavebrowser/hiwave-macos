//! Generator functions: `function*` declarations and expressions, `yield`, and `next`, `return` and `throw`.

use super::{as_chrome, must_stop};

/// Recorded in Chrome 148. `show` prints a result of `next` as `value/done`.
const GENERATORS: &[&str] = &[
    // The plain course: values out, values in, the end, and after the end.
    "function show(r) { return String(r.value) + '/' + r.done; } function* g(a) { var x = yield a; var y = yield x * 2; return x + y; }
     var it = g(1); print(show(it.next('ignored')), show(it.next(5)), show(it.next(7)), show(it.next()), show(it.next(9)));",
    "function show(r) { return String(r.value) + '/' + r.done; } function* g() { yield; yield undefined; yield null; }
     var it = g(), r = it.next(); print(show(r), Object.keys(r).join(), Object.getOwnPropertyNames(r).join(), JSON.stringify(Object.getOwnPropertyDescriptor(r, 'value')), Object.getPrototypeOf(r) === Object.prototype, show(it.next()), show(it.next()), show(it.next()));",
    // Nothing of the body runs before the first `next`; the parameters are bound at the call.
    "var log = []; function* g(a = log.push('default'), b) { log.push('body ' + a + ' ' + b); yield 1; log.push('after'); }
     var it = g(undefined, 2); log.push('made'); it.next(); log.push('first'); it.next(); print(log.join());",
    "function* g(a) { a.x; yield 1; } try { g(null); print('made'); var it = g(null); it.next(); } catch (e) { print(e.name); }
     function* h(a = (() => { throw new RangeError('at the call'); })()) { yield 1; } try { h(); } catch (e) { print(e.name, e.message); }",
    // What the function can still ask for after a yield.
    "function show(r) { return String(r.value) + '/' + r.done; } function* g(a, b) { yield this.k; yield arguments.length; yield arguments[1]; a = 9; yield arguments[0]; yield typeof new.target; return this.k + b; }
     var o = { k: 'key', g: g }; var it = o.g(1, 2, 3); print(show(it.next()), show(it.next()), show(it.next()), show(it.next()), show(it.next()), show(it.next()));",
    "function show(r) { return String(r.value) + '/' + r.done; } function* g() { 'use strict'; yield this; yield arguments.length; } var it = g(); print(show(it.next()), show(it.next()), show(it.next()));",
    "var fs = []; function* g() { for (let i = 0; i < 3; i++) { fs.push(() => i); yield i; } { let b = 'block'; yield b; fs.push(() => b); } const c = yield 'c'; fs.push(() => c); }
     var it = g(), out = []; for (var r = it.next(); !r.done; r = it.next('sent')) out.push(r.value); print(out.join(), fs.map(f => f()).join());",
    "function* counter() { var n = 0; while (true) { var step = yield n; n += step === undefined ? 1 : step; } } var a = counter(), b = counter();
     print(a.next().value, a.next().value, a.next(10).value, b.next().value, a.next().value, b.next(5).value, a === b, a.next === b.next);",
    // A yield where half-built values are waiting.
    "function show(r) { return String(r.value) + '/' + r.done; } function f(a, b, c) { return [a, b, c].join('-'); } function* g() { return f(yield 1, yield 2, 'c') + [yield 3, 'x', yield 4].join('+') + (1 + (yield 5)) + `${yield 6}!` + { k: yield 7 }.k; }
     var it = g(); it.next(); print(show(it.next('a')), show(it.next('b')), show(it.next('p')), show(it.next('q')), show(it.next(10)), show(it.next('t')), show(it.next('o')));",
    "function show(r) { return String(r.value) + '/' + r.done; } function* g() { var o = { n: 0 }; o.n += yield 'first'; o[yield 'key'] = yield 'value'; return JSON.stringify(o) + (yield 'last' ? 'T' : 'F'); }
     var it = g(); print(show(it.next()), show(it.next(5)), show(it.next('k')), show(it.next('v')), show(it.next(0)));",
    // return() and throw() at a yield, and try, catch and finally around it.
    "function show(r) { return String(r.value) + '/' + r.done; } var log = []; function* g() { try { yield 1; yield 2; } finally { log.push('finally'); } }
     var it = g(); print(show(it.next()), show(it.return('r')), show(it.next()), show(it.return('again')), log.join());",
    "function show(r) { return String(r.value) + '/' + r.done; } var log = []; function* g() { try { yield 1; } finally { log.push('f1'); yield 'in finally'; log.push('f2'); } }
     var it = g(); print(show(it.next()), show(it.return('r')), show(it.next()), show(it.next()), log.join());",
    "function show(r) { return String(r.value) + '/' + r.done; } function* g() { try { yield 1; } finally { return 'from finally'; } } var it = g(); it.next(); print(show(it.return('r')), show(it.next()));
     function* h() { try { yield 1; } finally { throw new RangeError('f'); } } var jt = h(); jt.next(); try { jt.return(1); } catch (e) { print(e.name, show(jt.next())); }",
    "function show(r) { return String(r.value) + '/' + r.done; } function* g() { while (true) { try { yield 'ready'; } catch (e) { yield 'caught ' + e; } } }
     var it = g(); print(show(it.next()), show(it.throw('a')), show(it.next()), show(it.throw(new Error('b'))), show(it.return(7)), show(it.next()));",
    "function show(r) { return String(r.value) + '/' + r.done; } function* g() { yield 1; yield 2; } var it = g(); it.next(); try { it.throw(new TypeError('out')); } catch (e) { print(e.name, e.message); } print(show(it.next()), show(it.return(3)));
     try { it.throw('late'); } catch (e) { print(e); }",
    "function show(r) { return String(r.value) + '/' + r.done; } var log = []; function* g() { try { try { yield 1; } finally { log.push('inner'); } } catch (e) { log.push('caught ' + e); yield 'c'; } finally { log.push('outer'); } return 'end'; }
     var it = g(); it.next(); print(show(it.throw('t')), show(it.next()), show(it.next()), log.join());
     var jt = g(); jt.next(); print(show(jt.return('r')), log.join());",
    "function show(r) { return String(r.value) + '/' + r.done; } function* g() { for (var i = 0; i < 3; i++) { try { if (i == 1) continue; yield i; } finally { yield 'f' + i; } } label: { try { break label; } finally { yield 'broke'; } } return 'done'; }
     var it = g(), out = []; for (var r = it.next(); ; r = it.next()) { out.push(show(r)); if (r.done) break; } print(out.join(' '));",
    // Before the start, and a generator that ended by throwing.
    "function show(r) { return String(r.value) + '/' + r.done; } var ran = false; function* g() { ran = true; try { yield 1; } finally { ran = 'finally'; } }
     var a = g(); print(show(a.return(5)), ran, show(a.next())); var b = g(); try { b.throw(new RangeError('early')); } catch (e) { print(e.name, ran, show(b.next())); }
     function* t() { throw new Error('inside'); } var c = t(); try { c.next(); } catch (e) { print(e.message, show(c.next()), show(c.return(1))); }",
    // A generator cannot be entered while it runs.
    "var it; function* g() { try { it.next(); } catch (e) { yield e.name + ': ' + e.message; } try { it.return(1); } catch (e) { yield e.name + ': ' + e.message; } try { it.throw(1); } catch (e) { yield e.name + ': ' + e.message; } }
     it = g(); print(it.next().value); print(it.next().value); print(it.next().value);",
    // What the functions and objects are.
    "function* g() {} var G = Object.getPrototypeOf(g), P = G.prototype, it = g();
     print(typeof g, g.name, g.length, Object.getOwnPropertyNames(g).sort().join(), Object.getPrototypeOf(g.prototype) === P, Object.getOwnPropertyNames(g.prototype).length, g.prototype.constructor === undefined, JSON.stringify(Object.getOwnPropertyDescriptor(g, 'prototype')));
     print(Object.getPrototypeOf(it) === g.prototype, it instanceof g, Object.getOwnPropertyNames(it).length, String(it), Object.prototype.toString.call(g), typeof it.next, it[Symbol.iterator]() === it);
     print(Object.getOwnPropertyNames(P).sort().join(), P[Symbol.toStringTag], G[Symbol.toStringTag], P.constructor === G, G.constructor.name, G.constructor.length, Object.getPrototypeOf(G) === Function.prototype, P.next.name, P.next.length, P.return.length, P.throw.length);
     print(JSON.stringify(Object.getOwnPropertyDescriptor(P, 'next')), JSON.stringify(Object.getOwnPropertyDescriptor(P, Symbol.toStringTag)), JSON.stringify(Object.getOwnPropertyDescriptor(G, 'prototype')), JSON.stringify(Object.getOwnPropertyDescriptor(P, 'constructor')));",
    "function* g() { yield 1; } var e = function* named(a, b) { yield named.name; }; var anon = function* () {};
     print(e.name, e.length, e(1).next().value, anon.name, typeof anon, (function* () { yield 'iife'; })().next().value);
     try { new g(); } catch (x) { print(x.name, x instanceof TypeError); } try { new e(); } catch (x) { print(x.name); } try { Reflect.construct(g, []); } catch (x) { print(x.name); }
     g.prototype = null; var it = g(); print(Object.getPrototypeOf(it) === Object.getPrototypeOf(Object.getPrototypeOf(function* () {}).prototype) || Object.getPrototypeOf(it) === Object.getPrototypeOf(function* () {}).prototype);",
    "function* g() { yield 1; } var next = g().next; for (var bad of [undefined, null, 1, 'x', {}, [], Object.create(g.prototype), new Map()]) { try { next.call(bad); print('no error'); } catch (e) { print(e.name + ': ' + e.message); } }
     var other = (function* () { yield 'other'; })(); print(next.call(other).value);",
    // Generators as iterables: the language's own loops and lists.
    "function* g(n) { for (var i = 0; i < n; i++) yield i * i; return 'not seen'; } var out = []; for (var v of g(4)) out.push(v);
     var [a, b, ...rest] = g(5); print(out.join(), [...g(3)].join(), a, b, rest.join(), Array.from(g(3)).join(), Math.max(...g(4)));",
    "var log = []; function* g() { try { yield 1; yield 2; yield 3; } finally { log.push('closed'); } } for (var v of g()) { log.push(v); if (v == 2) break; } var [first] = g(); log.push(first);
     try { for (var w of g()) throw new Error('out'); } catch (e) { log.push(e.message); } print(log.join());",
    // Many generators at once, and a long run of one.
    "function* naturals() { var n = 0; while (true) yield n++; } function* take(it, k) { for (var i = 0; i < k; i++) yield it.next().value; } var n = naturals();
     print([...take(n, 3)].join(), [...take(n, 3)].join()); var sum = 0, big = naturals(); for (var i = 0; i < 20000; i++) sum += big.next().value; print(sum);",
    "function* inner(depth) { if (depth > 0) { var it = inner(depth - 1); for (var r = it.next(); !r.done; r = it.next()) yield r.value + 1; } else yield 0; } print([...inner(50)].join());
     function* deep(d) { yield d > 0 ? deep(d - 1).next().value + 1 : 0; } print(deep(60).next().value); try { deep(1e6).next(); print('no error'); } catch (e) { print(e.name + ': ' + e.message); }",
    // Closures and generators over the same variables.
    "function make() { var shared = 0; function* g() { while (shared < 3) yield shared++; } return [g, () => shared, v => { shared = v; }]; } var [g, get, set] = make(); var it = g();
     print(it.next().value, get(), it.next().value, get()); set(10); print(JSON.stringify(it.next()), get()); set(0); print(JSON.stringify(g().next()), JSON.stringify(it.next()));",
    "var o = { make: function* (x) { var self = this; yield () => self === o; yield (() => this === o)(); yield x; } }; var it = o.make.call(o, 'x'); print(it.next().value(), it.next().value, it.next().value);
     function* outer() { var inner = function* () { yield 'inner'; }; yield inner().next().value; yield typeof arguments; } var jt = outer(); print(jt.next().value, jt.next().value);",
];

#[test]
fn generators_answer_as_chrome_does() {
    as_chrome("GENERATORS", GENERATORS.iter().map(|p| (*p).to_owned()).collect());
}

#[test]
fn generator_methods_and_block_declarations_work() {
    let program = "
        const k = 'comp';
        const obj = {
            v: 10,
            *m(x) { yield this.v; yield x; },
            *[k]() { yield 42; },
        };
        class Base { baseVal() { return 'b'; } }
        class Sub extends Base {
            *inst() { yield super.baseVal(); yield 1; }
            static *stat() { yield 2; }
            *#priv() { yield 3; }
            runPriv() { return [...this.#priv()]; }
        }
        const blockOut = [];
        {
            function* g() { yield 7; yield 8; }
            blockOut.push(...g());
        }
        let sloppyBlock = [];
        {
            function* sg() { yield 9; }
            sloppyBlock.push(...sg());
        }
        const sub = new Sub();
        print(
            [...obj.m(20)].join(','),
            obj.m.name,
            [...obj.comp()].join(','),
            obj.comp.name,
            [...sub.inst()].join(','),
            [...Sub.stat()].join(','),
            sub.runPriv().join(','),
            blockOut.join(','),
            sloppyBlock.join(','),
            typeof g,
        );
    ";
    super::on_script_thread(move || {
        for stress in [0, 1] {
            assert_eq!(
                sg_engine::SgEngine::with_stress(stress)
                    .try_run(program)
                    .map(|o| o.render())
                    .as_deref(),
                Ok("10,20 m 42 comp b,1 2 3 7,8 9 undefined\n# ok\n")
            );
        }
    });
}

#[test]
fn yield_star_delegates_sync_and_async_generators() {
    let program = "
        function* inner() {
            const a = yield 1;
            const b = yield a * 10;
            return b + 1;
        }
        function* outer() {
            const res = yield* inner();
            yield res;
            yield* [100, 200];
            return 'done';
        }
        const it = outer();
        const seq = [
            it.next().value,
            it.next(2).value,
            it.next(3).value,
            it.next().value,
            it.next().value,
            it.next().value,
        ];

        // throw() forwarded to inner catch
        function* catcher() {
            try { yield 'wait'; } catch (e) { yield 'caught:' + e; }
            return 'after';
        }
        function* wrapCatch() { return yield* catcher(); }
        const ct = wrapCatch();
        const c1 = ct.next().value;
        const c2 = ct.throw('boom').value;
        const c3 = ct.next().value;

        // throw() when inner lacks .throw closes inner and throws TypeError
        let closed = false;
        const noThrow = {
            [Symbol.iterator]() { return this; },
            next() { return { value: 'nt', done: false }; },
            return() { closed = true; return { value: undefined, done: true }; },
        };
        function* wrapNoThrow() { yield* noThrow; }
        const nt = wrapNoThrow();
        nt.next();
        let ntErr = '';
        try { nt.throw('x'); } catch (e) { ntErr = e.name; }

        // return() forwarded to inner + outer finally runs
        const log = [];
        function* innerFin() { try { yield 'i1'; } finally { log.push('inner-fin'); } }
        function* outerFin() { try { yield* innerFin(); } finally { log.push('outer-fin'); } }
        const ft = outerFin();
        ft.next();
        const retRes = ft.return('stop');

        // async generator yield* over both async and sync iterables
        async function* aInner() { yield await Promise.resolve('a1'); return 'aret'; }
        async function* aOuter() {
            const r = yield* aInner();
            yield r;
            yield* [Promise.resolve('s1'), 's2'];
        }
        (async () => {
            const ao = [];
            for await (const v of aOuter()) ao.push(v);
            print(seq.join(','), c1, c2, c3, closed, ntErr, retRes.value + '/' + retRes.done, log.join(','), ao.join(','));
        })();
    ";
    super::on_script_thread(move || {
        for stress in [0, 1] {
            assert_eq!(
                sg_engine::SgEngine::with_stress(stress)
                    .try_run(program)
                    .map(|o| o.render())
                    .as_deref(),
                Ok("1,20,4,100,200,done wait caught:boom after true TypeError stop/true inner-fin,outer-fin a1,aret,s1,s2\n# ok\n")
            );
        }
    });
}

/// What is not built yet: each stops the program, where it is created or where it is first used.
const MUST_STOP: &[&str] = &[
    // The words of the error name the function as the program wrote it.
    "function* g() {} try { new g(); } catch (e) { print(e.message); }",
    // A function from text.
    "function* g() {} var G = Object.getPrototypeOf(g).constructor; print(typeof G('yield 1'));",
];

#[test]
fn what_generators_lack_stops_the_program() {
    must_stop(MUST_STOP);
}
