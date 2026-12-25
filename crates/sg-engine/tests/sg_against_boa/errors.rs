//! The error constructors.
use super::*;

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
