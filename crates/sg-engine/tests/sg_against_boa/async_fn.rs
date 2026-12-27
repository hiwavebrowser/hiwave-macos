//! `async` functions, `async` arrows, `async` methods, `await`, and `%AsyncFunction%`.
use super::*;

const ASYNC_FUNCTIONS: &[&str] = &[
    // Shape of AsyncFunction, AsyncFunction.prototype, and async function objects.
    r"async function f(a, b = 1) {}
      var af = async function named(x) {};
      var ar = async (x, y) => x + y;
      var o = { async m(a) {} };
      class C { async m(a) {} static async s(a, b) {} }
      var AP = Object.getPrototypeOf(f);
      var AF = AP.constructor;
      print(typeof f, f.name, f.length, 'prototype' in f, Object.getPrototypeOf(f) === AP);
      print(af.name, af.length, 'prototype' in af, Object.getPrototypeOf(af) === AP);
      print(ar.name, ar.length, 'prototype' in ar, Object.getPrototypeOf(ar) === AP);
      print(o.m.name, o.m.length, 'prototype' in o.m, Object.getPrototypeOf(o.m) === AP);
      print(C.prototype.m.name, C.prototype.m.length, C.s.name, C.s.length, Object.getPrototypeOf(C.s) === AP);
      print(AF.name, AF.length, Object.getPrototypeOf(AF) === Function, Object.getPrototypeOf(AP) === Function.prototype);
      print(Object.prototype.toString.call(f), Object.prototype.toString.call(ar), AP[Symbol.toStringTag]);
      for (var fn of [f, ar, o.m, C.prototype.m]) { try { new fn(); print('ok'); } catch (e) { print(e.name); } }",

    // Basic sync return, fall-through, hoisting, block-scoped async declaration, default parameter naming.
    r"print(typeof hoisted);
      hoisted().then(function (v) { print('hoisted', v); });
      async function hoisted() { return 42; }
      async function empty() {}
      empty().then(function (v) { print('empty', v); });
      { async function blk() { return 'block'; } blk().then(function (v) { print(v); }); }
      print(typeof blk);
      function def(g = async function () {}, h = async () => 1) { print(g.name, h.name); }
      def();
      var k = 'comp';
      var obj = { [k]: async function () {}, ['a' + 1]: async () => 2 };
      print(obj.comp.name, obj.a1.name);",

    // Await primitives, resolved/pending/rejected promises, thenables, and expressions.
    r"async function run() {
        var a = await 10;
        var b = await Promise.resolve(20);
        var p = new Promise(function (res) { Promise.resolve().then(function () { res(30); }); });
        var c = await p;
        var d = await { then: function (res) { res(40); } };
        var sum = (await 1) + (await Promise.resolve(2)) + (await 3);
        var arr = [await 'x', await Promise.resolve('y')];
        print(a, b, c, d, sum, arr.join('-'));
        return a + b + c + d;
      }
      run().then(function (v) { print('done', v); });",

    // Exact microtask ordering: await Promise.resolve vs await value vs Promise.then.
    r"var log = [];
      async function a() {
        log.push('a1');
        await Promise.resolve();
        log.push('a2');
        await 1;
        log.push('a3');
      }
      a().then(function () { log.push('a-end'); });
      Promise.resolve().then(function () { log.push('p1'); }).then(function () { log.push('p2'); }).then(function () { log.push('p3'); }).then(function () { print(log.join(',')); });
      log.push('sync');",

    // Synchronous throws (body, parameter defaults, destructuring) reject the returned promise.
    r"async function syncThrow() { throw new RangeError('boom'); }
      async function paramDefault(a = (() => { throw new TypeError('def'); })()) { return a; }
      async function paramDestruct({ x }) { return x; }
      syncThrow().catch(function (e) { print('sync', e.name, e.message); });
      paramDefault().catch(function (e) { print('def', e.name, e.message); });
      paramDestruct(null).catch(function (e) { print('dest', e.name); });
      print('no-sync-throw');",

    // Rejected awaits, try/catch/finally, return await vs return promise.
    r"async function caught() {
        try {
          await Promise.reject('bad1');
          print('unreachable');
        } catch (e) {
          print('caught', e);
        } finally {
          await Promise.resolve();
          print('finally1');
        }
        return 'ok';
      }
      async function returnAwait() {
        try { return await Promise.reject('ra'); } catch (e) { return 'fixed:' + e; }
      }
      async function returnBare() {
        try { return Promise.reject('rb'); } catch (e) { return 'never'; }
      }
      async function finallyReturn() {
        try { return await Promise.resolve(7); } finally { await Promise.resolve(); print('fin-ret'); }
      }
      async function finallyThrow() {
        try { return 1; } finally { await Promise.resolve(); throw 'fin-err'; }
      }
      caught().then(function (v) { print('c', v); });
      returnAwait().then(function (v) { print('ra', v); });
      returnBare().catch(function (e) { print('rb', e); });
      finallyReturn().then(function (v) { print('fr', v); });
      finallyThrow().catch(function (e) { print('ft', e); });",

    // Loops, closures over let bindings, recursive async calls, and throwing thenable getter.
    r"async function sumLoop(n) {
        var s = 0, fns = [];
        for (let i = 1; i <= n; i++) {
          s += await Promise.resolve(i);
          fns.push(function () { return i; });
        }
        return s + ':' + fns.map(function (f) { return f(); }).join(',');
      }
      async function fact(n) { return n <= 1 ? 1 : n * (await fact(n - 1)); }
      async function badThenable() {
        try { await { get then() { throw new Error('then-get'); } }; } catch (e) { return e.message; }
      }
      sumLoop(4).then(function (v) { print('loop', v); });
      fact(5).then(function (v) { print('fact', v); });
      badThenable().then(function (v) { print('thenable', v); });",

    // Async arrows, this/arguments/new.target, class public/static/private async methods & super.
    r"function Holder(v) {
        this.v = v;
        var a = async () => [this.v, arguments.length, new.target === Holder, await Promise.resolve(v * 2)];
        return a();
      }
      new Holder(9).then(function (r) { print('arrow', r.join(',')); });
      var obj = { x: 3, async add(y) { return this.x + (await Promise.resolve(y)); } };
      obj.add(4).then(function (v) { print('obj', v); });
      class Base { greet() { return 'hi'; } }
      class Sub extends Base {
        #secret = 11;
        async #priv(k) { return this.#secret + (await Promise.resolve(k)); }
        async run(k) { return super.greet() + ':' + (await this.#priv(k)); }
        static async stat(v) { return await Promise.resolve(v + 1); }
      }
      new Sub().run(5).then(function (v) { print('sub', v); });
      Sub.stat(99).then(function (v) { print('stat', v); });",
];

const MUST_STOP: &[&str] = &[
    "async function* g() { yield 1; } g();",
    "async function f(xs) { for await (var x of xs) {} } f([]);",
    "var AF = Object.getPrototypeOf(async function () {}).constructor; AF('return 1');",
];

#[test]
fn async_functions_answer_as_chrome() {
    as_chrome("ASYNC_FUNCTIONS", ASYNC_FUNCTIONS.iter().map(|p| (*p).to_owned()).collect());
}

#[test]
fn what_async_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}
