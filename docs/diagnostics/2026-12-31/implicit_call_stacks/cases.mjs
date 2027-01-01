// Operations of a function that run the page's code without a call in the source. Each case is [name, line 2, line 4]:
// what is declared, and what `run` does. record.mjs asks Chrome for the stack of the Error that `say` throws in it.
// crates/sg-store/tests/implicit_calls.rs puts the same script together from cft148.txt.
export const script = (declared, does) =>
  `function say() { throw new Error('m'); }\n${declared}\nfunction run() {\n  ${does}\n}\nrun();\n`;

export const cases = [
  // Calls with a list of arguments.
  ['spread call', 'function f() { say(); }', 'return f(...[1]);'],
  ['spread method call', 'var o = { f() { say(); } };', 'return o.f(...[1]);'],
  ['spread new', 'function F() { say(); }', 'return new F(...[1]);'],
  ['spread super', 'class P { constructor() { say(); } } class K extends P { constructor(a) { super(...a); } }', 'return new K([1]);'],
  // Conversions.
  ['unary plus', 'var o = { valueOf() { say(); } };', 'return +o;'],
  ['minus', 'var o = { valueOf() { say(); } };', 'return -o;'],
  ['bit not', 'var o = { valueOf() { say(); } };', 'return ~o;'],
  ['add left', 'var o = { valueOf() { say(); } };', 'return o + 1;'],
  ['add right', 'var o = { valueOf() { say(); } };', 'return "a" + o;'],
  ['multiply', 'var o = { valueOf() { say(); } };', 'return 2 * o;'],
  ['bit or', 'var o = { valueOf() { say(); } };', 'return o | 0;'],
  ['increment', 'var o = { valueOf() { say(); } };', 'var a = o; a++;'],
  ['less', 'var o = { valueOf() { say(); } };', 'return o < 1;'],
  ['less in a branch', 'var o = { valueOf() { say(); } };', 'if (1 < o) return 1;'],
  ['equal', 'var o = { valueOf() { say(); } };', 'return o == 1;'],
  ['equal in a branch', 'var o = { valueOf() { say(); } };', 'if (1 != o) return 1;'],
  ['template', 'var o = { toString() { say(); } };', 'return `a${o}`;'],
  ['toPrimitive', 'var o = { [Symbol.toPrimitive]() { say(); } };', 'return o + 1;'],
  // Keys.
  ['key read', 'var o = {}, k = { toString() { say(); } };', 'return o[k];'],
  ['key written', 'var o = {}, k = { toString() { say(); } };', 'o[k] = 1;'],
  ['key of a literal', 'var k = { toString() { say(); } };', 'return { [k]: 1 };'],
  ['key asked for', 'var o = {}, k = { toString() { say(); } };', 'return k in o;'],
  ['key deleted', 'var o = {}, k = { toString() { say(); } };', 'return delete o[k];'],
  // instanceof.
  ['hasInstance', 'var C = { [Symbol.hasInstance]() { say(); } };', 'return 1 instanceof C;'],
  ['prototype of instanceof', 'var C = Object.defineProperty(function () {}.bind(), Symbol.hasInstance, { get() { say(); } });', 'return ({}) instanceof C;'],
  // Iterators.
  ['iterator start', 'var o = { [Symbol.iterator]() { say(); } };', 'for (var x of o) ;'],
  ['iterator next', 'var o = { [Symbol.iterator]() { return { next() { say(); } }; } };', 'for (var x of o) ;'],
  ['iterator done', 'var o = { [Symbol.iterator]() { return { next() { return { get done() { say(); } }; } }; } };', 'for (var x of o) ;'],
  ['iterator value', 'var o = { [Symbol.iterator]() { return { next() { return { get value() { say(); } }; } }; } };', 'for (var x of o) ;'],
  ['iterator return', 'var o = { [Symbol.iterator]() { return { next() { return {}; }, return() { say(); } }; } };', 'for (var x of o) break;'],
  ['generator', 'function* o() { say(); }', 'for (var x of o()) ;'],
  ['spread in an array', 'var o = { [Symbol.iterator]() { return { next() { say(); } }; } };', 'return [...o];'],
  ['spread among arguments', 'function f() {} var o = { [Symbol.iterator]() { return { next() { say(); } }; } };', 'return f(...o);'],
  ['array pattern', 'var o = { [Symbol.iterator]() { return { next() { say(); } }; } };', 'var [a] = o;'],
  ['rest of an array pattern', 'var n = 0, o = { [Symbol.iterator]() { return { next() { if (n++) say(); return {}; } }; } };', 'var [a, ...b] = o;'],
  ['yield star', 'var o = { [Symbol.iterator]() { return { next() { say(); } }; } }; function* g() { yield* o; }', 'return g().next();'],
  // Properties by other ways.
  ['copied properties', 'var o = { get x() { say(); } };', 'return { ...o };'],
  ['rest of an object pattern', 'var o = { a: 1, get x() { say(); } };', 'var { a, ...b } = o;'],
  ['super read', 'class P { get x() { say(); } } class K extends P { f() { return super.x; } }', 'return new K().f();'],
  ['super written', 'class P { set x(v) { say(); } } class K extends P { f() { super.x = 1; } }', 'return new K().f();'],
  ['private read', 'class K { get #x() { say(); } f() { return this.#x; } }', 'return new K().f();'],
  ['private written', 'class K { set #x(v) { say(); } f() { this.#x = 1; } }', 'return new K().f();'],
  ['index read', 'var o = { get 0() { say(); } };', 'return o[0];'],
  ['index written', 'var o = { set 0(v) { say(); } };', 'o[0] = 1;'],
  ['symbol read', 'var s = Symbol(), o = { get [s]() { say(); } };', 'return o[s];'],
  ['symbol written', 'var s = Symbol(), o = { set [s](v) { say(); } };', 'o[s] = 1;'],
  ['global read', 'Object.defineProperty(globalThis, "gg", { get() { say(); }, configurable: true });', 'return gg;'],
  ['global written', 'Object.defineProperty(globalThis, "gs", { set(v) { say(); }, configurable: true });', 'gs = 1;'],
  // Proxies.
  ['proxy has', 'var p = new Proxy({}, { has() { say(); } });', 'return "x" in p;'],
  ['proxy delete', 'var p = new Proxy({}, { deleteProperty() { say(); } });', 'return delete p.x;'],
  ['proxy keys', 'var p = new Proxy({}, { ownKeys() { say(); } });', 'for (var x in p) ;'],
  ['proxy key of for-in', 'var p = new Proxy({ a: 1 }, { getOwnPropertyDescriptor() { say(); } });', 'for (var x in p) ;'],
  ['proxy call', 'var p = new Proxy(function () {}, { apply() { say(); } });', 'return p();'],
  ['with', 'var p = new Proxy({}, { has() { say(); } });', 'with (p) x;'],
  // Classes.
  ['class heritage', 'var P = Object.defineProperty(function () {}.bind(), "prototype", { get() { say(); } });', 'class K extends P {}'],
  ['prototype of new', 'function F() {} var P = new Proxy(F, { get() { say(); } });', 'return new P();'],
  ['field initialiser', 'class K { x = say(); }', 'return new K();'],
  ['field of a proxy', 'class B { constructor() { return new Proxy({}, { defineProperty() { say(); } }); } } class K extends B { x = 1; constructor() { super(); } }', 'return new K();'],
  ['prototype of a proxy of a class', 'class P { constructor() {} } class K extends P { constructor() { super(); } } var X = new Proxy(K, { get(t, k) { if (k === "prototype") say(); return t[k]; } });', 'return new X();'],
  ['prototype of a bound function', 'class P { constructor() {} } class K extends P { constructor() { super(); } } var B = function () {}.bind(); Object.defineProperty(B, "prototype", { get() { say(); } });', 'return Reflect.construct(K, [], B);'],
  ['prototype of a bound function, no parent', 'function K() {} var B = function () {}.bind(); Object.defineProperty(B, "prototype", { get() { say(); } });', 'return Reflect.construct(K, [], B);'],
  // A call that looks like a direct `eval`.
  ['a parameter named eval', 'function f(eval) { return eval(1); }', 'return f(say);'],
  ['a parameter named eval, spread', 'function f(eval) { return eval(...[1]); }', 'return f(say);'],
  // Promises.
  ['await of a getter then', 'var o = { get then() { say(); } };', '(async function a() { await o; })();'],
  ['return of a getter then', 'var o = { get then() { say(); } };', '(async function a() { return o; })();'],
  // Where the function goes on, and where every other function is hot.
  ['generator that goes on', 'function* o() { yield 1; say(); }', 'for (var x of o()) ;'],
  ['five deep', 'function e(w) { if (!w) say(); } function d() { e(); } function c(w) { if (!w) d(); } function b() { c(); } function a(w) { if (!w) b(); } for (var w = 0; w < 40; w++) { a(1); c(1); e(1); }', 'a();'],
  ['five deep by operations', 'function e(w) { if (!w) say(); } function d() { e(...[0]); } function c(w) { if (!w) +{ valueOf: d }; } function b() { c(...[0]); } function a(w) { if (!w) +{ valueOf: b }; } for (var w = 0; w < 40; w++) { a(1); c(1); e(1); }', 'a();'],
  // One in another.
  ['nested: a spread in valueOf in sort', 'var o = { valueOf() { return say(...[1]); } };', '[2, 1].sort(() => +o);'],
  ['nested: a getter in toString in forEach', 'var p = { get x() { say(); } }, o = { toString() { return p.x; } };', '[1].forEach(() => `${o}`);'],
  ['nested: replace in a spread', 'function f(s) { return s.replace("a", () => say()); }', 'return f(...["a"]);'],
  ['nested: an iterator in Array.from in valueOf', 'var l = { [Symbol.iterator]() { return { next() { say(); } }; } }, o = { valueOf() { return Array.from(l); } };', 'return o * 2;'],
  ['nested: call in apply with spreads', 'function g() { say(); } function f() { g.call(...[null]); }', 'return f.apply(null, [...[1]]);'],
  ['nested: a getter that forEach reads', 'var l = [1]; Object.defineProperty(l, 0, { get() { say(); } });', 'l.forEach(function () {});'],
  ['after a new that threw', 'var a = () => 1; function K() {} var B = function () {}.bind(); Object.defineProperty(B, "prototype", { get() { say(); } });', 'try { new a(); } catch (e) {} return Reflect.construct(K, [], B);'],
  ['after a field that threw', 'class F { constructor() { return Object.freeze({}); } } class G extends F { x = 1; } function K() {} var B = function () {}.bind(); Object.defineProperty(B, "prototype", { get() { say(); } });', 'try { new G(); } catch (e) {} return Reflect.construct(K, [], B);'],
  ['field of a typed array', 'var P = new Proxy({}, { defineProperty: function trap() { say(); } }); function plain() { Reflect.defineProperty(P, "x", { value: 1 }); } class T extends (function R() { return new Uint8Array(1); }) { 0 = { valueOf: function vo() { plain(); return 0; } }; constructor() { super(); } }', 'new T();'],
  ['callback of Array.from, closing throws', 'var it = { [Symbol.iterator]() { return this; }, next() { return { done: false }; }, return() { throw 1; } };', 'Array.from(it, function cb() { say(); });'],
  ['callback of Array.from, closing throws an error of the engine', 'var it = { [Symbol.iterator]() { return this; }, next() { return { done: false }; }, return() { JSON.parse("{"); } };', 'Array.from(it, function cb() { say(); });'],
  ['callback of Array.from, closing catches one', 'var it = { [Symbol.iterator]() { return this; }, next() { return { done: false }; }, return() { try { null.x; } catch (e) {} return {}; } };', 'Array.from(it, function cb() { say(); });'],
  ['nested: a proxy in JSON.stringify', 'var p = new Proxy({}, { get(t, k) { if (k == "toJSON") say(); } });', 'return JSON.stringify(p);'],
];

// As `cases`, for errors that the engine makes itself: `say` is not called.
export const own = [
  ['new of a native function', '', 'new Math.max();'],
  ['new of a native function, one deeper', 'function f() { new Math.max(); }', 'f();'],
  ['new of a native function, at the top', 'new Math.max();', ''],
  ['spread new of a native function', '', 'new Math.max(...[1]);'],
  ['Reflect.construct of a native function', '', 'Reflect.construct(Math.max, []);'],
  ['new of a bound native function', 'var B = Math.max.bind();', 'new B();'],
  ['new of a proxy of a native function', 'var P = new Proxy(Math.max, {});', 'new P();'],
  ['super of a native function', 'class K extends Object { constructor() { super(); } } Object.setPrototypeOf(K, Math.max);', 'new K();'],
  ['new of an arrow function', 'var a = () => 1;', 'new a();'],
  ['call of a number', 'var x = 1;', 'x();'],
  ['spread call of a number', 'var x = 1;', 'x(...[1]);'],
  ['call of a class', 'class C {}', 'C();'],
  ['spread call of a class', 'class C {}', 'C(...[1]);'],
  ['a class as valueOf', 'class C {} var o = { valueOf: C };', '+o;'],
  ['a class as a callback', 'class C {}', '[1].forEach(C);'],
  ['a number as a callback', '', '[1].forEach(1);'],
  ['a derived class that returns a number', 'class K extends Object { constructor() { return 1; } }', 'new K();'],
  ['a derived class that returns a number, spread', 'class K extends Object { constructor() { return 1; } }', 'new K(...[1]);'],
  ['a derived class that returns a number, Reflect.construct', 'class K extends Object { constructor() { return 1; } }', 'Reflect.construct(K, []);'],
  ['a derived class without super', 'class K extends Object { constructor() {} }', 'new K();'],
  ['a derived class without super, spread', 'class K extends Object { constructor() {} }', 'new K(...[1]);'],
  ['too deep by calls', 'function f() { f(); }', 'f();'],
  ['too deep by new', 'function F() { new F(); }', 'new F();'],
  ['too deep by valueOf', 'var o = { valueOf() { return +o; } };', '+o;'],
];

// Two scripts, one after the other: [name, the first, the second].
export const pairs = [
  ['a function in a block, declared as a setter', 'function say() { throw new Error("m"); }\nObject.defineProperty(globalThis, "gs", { set() { say(); }, configurable: true });', '\n{ function gs() {} }'],
  ['a callback of Array.fromAsync, whose iterator catches an error of its own while it is closed', 'function say() { throw new Error("m"); }\nvar it = { [Symbol.iterator]() { return this; }, next() { return { done: false }; }, return() { try { JSON.parse("{"); } catch (e) {} return {}; } };', '\nArray.fromAsync(it, function cb() { say(); });'],
];
