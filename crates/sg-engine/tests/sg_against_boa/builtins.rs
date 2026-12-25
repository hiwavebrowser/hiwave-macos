//! The built-in objects that exist: Object, Function, Array.
use super::*;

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
