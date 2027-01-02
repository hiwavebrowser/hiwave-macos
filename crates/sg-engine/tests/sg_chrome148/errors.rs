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
];

#[test]
fn errors_answer_as_chrome_does() {
    as_chrome("ERRORS", ERRORS.iter().map(|p| (*p).to_owned()).collect());
}

// ---- lists of the library's part ----

/// `cause`, and the order in which a constructor reads what it was given.
const ERROR_CAUSE: &[&str] = &[
    "var d = e => print(q(Object.getOwnPropertyNames(e)), 'cause' in e ? a(e, 'cause') : 'no cause', a(e, 'message')); d(new Error('m', {cause: 1})); d(new Error('m', {cause: undefined})); d(new Error('m', {})); d(new Error('m')); d(new Error('m', undefined)); d(new Error('m', null)); d(new Error('m', 5)); d(new Error('m', 'cause')); d(new Error(undefined, {cause: 'c'})); d(new Error('', {cause: null})); d(Error('m', {cause: 0})); d(new Error('m', {__proto__: {cause: 'inherited'}})); d(new Error('m', Object.assign(function () {}, {cause: 'f'}))); d(new Error('m', Object.assign([], {cause: 'l'}))); d(new Error({cause: 1})); d(new Error('m', {cause: new Error('in')}));",
    "[TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError].forEach(K => { var e = new K('m', {cause: K}); print(e.cause === K, a(e, 'cause'), Object.getOwnPropertyNames(e).join()); print('cause' in K.prototype); }); print('cause' in Error.prototype, new Error('m').cause);",
    // The order: newTarget's prototype, the message's text, whether there is a cause, the cause.
    "var r = []; var B = function () {}.bind(); Object.defineProperty(B, 'prototype', {get() { r.push('prototype'); return {}; }}); Reflect.construct(TypeError, [{toString() { r.push('message'); return 'm'; }}, {get cause() { r.push('cause'); return 1; }}], B); print(r.join()); t(() => new Error('m', {get cause() { throw 'c'; }})); t(() => new Error({toString() { throw 'm'; }}, {get cause() { throw 'c'; }})); t(() => new Error(Symbol('s'))); t(() => new Error({toString() { return {}; }, valueOf() { return {}; }})); t(() => new Error({toString: undefined, valueOf() { return 'vo'; }}).message); t(() => new Error(null).message); t(() => new Error(false).message); t(() => new Error(-0).message); t(() => new Error([1, [2]]).message); t(() => new Error({}).message);",
    "class E extends Error { constructor(m, o) { super(m, o); } get name() { return 'Mine'; } } var e = new E('m', {cause: 'why'}); print('' + e, e.cause, Object.getOwnPropertyNames(e).join(), Object.keys(e).length, e instanceof E, Error.isError(e)); class F extends TypeError {} e = new F('x', {cause: e}); print('' + e, '' + e.cause, e.cause.cause, F.name, e.name, e.constructor === F); class G extends E { message = 'field'; cause = 'field too'; } e = new G('m', {cause: 1}); print(Object.getOwnPropertyNames(e).join(), a(e, 'message'), a(e, 'cause'), '' + e);",
];

#[test]
fn causes_answer_as_chrome_does() {
    as_chrome("ERROR_CAUSE", showing(ERROR_CAUSE));
}

/// `AggregateError`.
const ERROR_AGGREGATE: &[&str] = &[
    "print(AggregateError.name, AggregateError.length, Object.getPrototypeOf(AggregateError) === Error, Object.getOwnPropertyNames(AggregateError).join()); var P = AggregateError.prototype; print(Object.getOwnPropertyNames(P).join(), Object.getPrototypeOf(P) === Error.prototype, a(P, 'name'), a(P, 'message'), a(P, 'constructor'), w(AggregateError, 'prototype'), 'errors' in P, Object.prototype.toString.call(P)); var g = Object.getOwnPropertyDescriptor(globalThis, 'AggregateError'); print(g.writable, g.enumerable, g.configurable);",
    "var e = new AggregateError([1, 'two', new Error('3')], 'msg', {cause: 'why'}); print(Object.getOwnPropertyNames(e).join(), a(e, 'errors'), a(e, 'message'), a(e, 'cause')); print('' + e, e.name, e instanceof AggregateError, e instanceof Error, Error.isError(e), Object.prototype.toString.call(e), Object.keys(e).length); t(() => Object.getOwnPropertyNames(new AggregateError([]))); t(() => Object.getOwnPropertyNames(new AggregateError([], undefined, {cause: 1}))); t(() => Object.getOwnPropertyNames(AggregateError([], ''))); e = AggregateError(['a', 'b']); t(() => e.errors); print(Array.isArray(e.errors), '' + e, e instanceof AggregateError); var l = [1]; e = new AggregateError(l); print(e.errors === l, e.errors[0]); t(() => new AggregateError([, 1]).errors);",
    // The order, and what each step may throw.
    "var r = []; var it = {[Symbol.iterator]() { r.push('iterator'); return {get next() { r.push('next'); return function () { r.push('step'); return {done: r.length > 9}; }; }, return() { r.push('return'); return {}; }}; }}; var B = function () {}.bind(); Object.defineProperty(B, 'prototype', {get() { r.push('prototype'); return AggregateError.prototype; }}); Reflect.construct(AggregateError, [it, {toString() { r.push('message'); return 'm'; }}, {get cause() { r.push('cause'); }}], B); print(r.join()); t(() => new AggregateError(5, {toString() { throw 'message first'; }})); t(() => new AggregateError(5, 'm', {get cause() { throw 'cause first'; }})); t(() => new AggregateError({[Symbol.iterator]() { return {next() { throw 'step'; }, return() { print('not closed'); }}; }})); t(() => new AggregateError({[Symbol.iterator]() { return {next() { return {get value() { throw 'value'; }}; }, return() { print('not closed'); }}; }}));",
    "t(() => new AggregateError()); t(() => new AggregateError(undefined, 'm')); t(() => new AggregateError(null)); t(() => new AggregateError(5)); t(() => new AggregateError(true)); t(() => new AggregateError({})); t(() => new AggregateError(Symbol('i'))); t(() => new AggregateError(() => {})); t(() => new AggregateError({[Symbol.iterator]: 5})); t(() => new AggregateError({[Symbol.iterator]: null})); t(() => new AggregateError({[Symbol.iterator]() { return 5; }})); t(() => new AggregateError({[Symbol.iterator]() { return {}; }})); t(() => new AggregateError({[Symbol.iterator]() { return {next() { return 1; }}; }})); t(() => new AggregateError([], Symbol('m')));",
    "class A extends AggregateError { constructor(l) { super(l, 'sub', {cause: 1}); this.n = this.errors.length; } } var e = new A([5, 6]); print('' + e, e.n, e instanceof A, e instanceof AggregateError, Object.getOwnPropertyNames(e).join()); function N() {} N.prototype = 5; e = Reflect.construct(AggregateError, [[]], N); print(Object.getPrototypeOf(e) === AggregateError.prototype); Object.setPrototypeOf(Array.prototype, {set 0(v) { print('never'); }}); t(() => new AggregateError([7]).errors); Error.stackTraceLimit = 0; print(new AggregateError([], 'ag').stack);",
];

#[test]
fn aggregate_errors_answer_as_chrome_does() {
    as_chrome("ERROR_AGGREGATE", showing(ERROR_AGGREGATE));
}

/// `Error.prototype.toString`, and what the constructors have.
const ERROR_TEXT: &[&str] = &[
    "var S = Error.prototype.toString; t(() => S.call({})); t(() => S.call({name: 'N'})); t(() => S.call({message: 'M'})); t(() => S.call({name: 'N', message: 'M'})); t(() => S.call({name: '', message: 'M'})); t(() => S.call({name: '', message: ''})); t(() => S.call({name: 'N', message: ''})); t(() => S.call({name: undefined, message: undefined})); t(() => S.call({name: null, message: null})); t(() => S.call({name: 5, message: {toString() { return 'obj'; }}})); t(() => S.call([])); t(() => S.call(function fn() {})); t(() => S.call({name: Symbol('s')})); t(() => S.call({name: 'n', message: Symbol('s')})); t(() => S.call()); t(() => S.call(null)); t(() => S.call(5)); t(() => S.call('s')); t(() => S.call(Symbol('q'))); t(() => S.call(true));",
    // Name and message come from wherever the chain has them, name first.
    "var r = []; t(() => Error.prototype.toString.call({get message() { r.push('message'); return 'm'; }, get name() { r.push('name'); return {toString() { r.push('name text'); return 'n'; }}; }})); print(r.join()); var e = new TypeError('m'); e.name = 'Own'; print('' + e); delete e.name; print('' + e); delete TypeError.prototype.name; print('' + e, e.name); TypeError.prototype.message = 'from proto'; print('' + new TypeError(), '' + new TypeError('')); delete e.message; print('' + e, 'message' in e, e.message); Error.prototype.name = 'Base'; print('' + e, '' + new Error('b')); delete Error.prototype.name; print('' + new Error('b'), '' + new Error()); Error.prototype.message = 'dflt'; print('' + new Error()); Object.setPrototypeOf(e, null); try { '' + e; } catch (x) { print(x.name); } e = Object.create(new RangeError('up')); print('' + e, Error.isError(e), Object.getOwnPropertyNames(e).length);",
    "[Error, TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError].forEach(K => { print(K.name, K.length, a(K, 'name'), a(K, 'length'), w(K, 'prototype'), a(K.prototype, 'name'), a(K.prototype, 'message'), a(K.prototype, 'constructor')); print(Object.getOwnPropertyNames(K).join(), Object.getOwnPropertyNames(K.prototype).join(), Object.getPrototypeOf(K).name, Object.prototype.toString.call(K.prototype), Error.isError(K.prototype)); }); print(a(Error.prototype, 'toString'), Error.prototype.toString.length, a(Error, 'isError'), Error.isError.length, 'toString' in Object.getOwnPropertyDescriptors(TypeError.prototype));",
    "t(() => Error.isError()); t(() => Error.isError(5)); t(() => Error.isError({__proto__: Error.prototype})); t(() => Error.isError(Object.setPrototypeOf(new Error(), null))); t(() => { try { null.x; } catch (e) { return Error.isError(e); } }); print(new Error('a') instanceof Error, Error('a') instanceof Error, TypeError('b').constructor === TypeError, Object.prototype.toString.call(Error('x'))); var e = new Error('m'); e.toString = 5; try { '' + e; print('text'); } catch (x) { print(x.name); }",
];

#[test]
fn the_text_of_an_error_is_chromes() {
    as_chrome("ERROR_TEXT", showing(ERROR_TEXT));
}

/// Errors the language throws.
const ERROR_LANGUAGE_CAUGHT: &[&str] = &[
    // What the language throws: what kind it is and what it has.
    "var c = f => { try { f(); } catch (e) { print(e.constructor.name, Object.getOwnPropertyNames(e).join(), 'cause' in e, w(e, 'message'), Error.isError(e), Object.isExtensible(e)); } }; c(() => null.x); c(() => undefinedName); c(() => { 'use strict'; Object.freeze([1])[0] = 2; }); c(() => { const k = 1; k = 2; }); c(() => Symbol() + ''); c(() => { class A { constructor() { this.x; } } A(); }); c(() => Object.defineProperty(1)); c(() => Reflect.get(1)); c(() => { x; let x; });",
];

#[test]
fn an_error_the_language_throws_looks_as_it_does_in_chrome() {
    // It asks for the attributes of each message, and the messages the interpreter makes are not all built
    // (`vm_messages.rs`): until they are, the program stops.
    assert_eq!(as_chrome_or_stopped("ERROR_LANGUAGE_CAUGHT", showing(ERROR_LANGUAGE_CAUGHT)), 0);
}

/// `Error.captureStackTrace`, `Error.stackTraceLimit`, and a stack that has no calls in it.
const ERROR_STACK: &[&str] = &[
    "print(a(Error, 'stackTraceLimit'), a(Error, 'captureStackTrace'), Error.captureStackTrace.length, 'prototype' in Error.captureStackTrace, 'prepareStackTrace' in Error, Object.hasOwn(TypeError, 'stackTraceLimit'), TypeError.stackTraceLimit); try { new Error.captureStackTrace({}); } catch (e) { print(e.name); } Error.stackTraceLimit = 50; print(Error.stackTraceLimit, Object.keys(Error).join()); print(delete Error.stackTraceLimit, 'stackTraceLimit' in Error, delete Error.captureStackTrace, 'captureStackTrace' in Error);",
    // With a limit of 0, or below, a stack is its first line: the message from when it was made, the name from when it is first read.
    r#"Error.stackTraceLimit = 0; var s = e => print('[' + e.stack + ']'); s(new Error('m')); s(new Error('a\nb')); s(new Error()); s(new Error('')); s(new TypeError('t', {cause: 1})); s(Error.call({}, 'c')); var e = new Error('m'); e.message = 'x'; s(e); e = new Error(); e.message = 'later'; s(e); e = new Error('m'); e.name = 'After'; s(e); e.name = 'Twice'; s(e); e = new Error('m'); s(e); e.name = 'After'; s(e); e = new TypeError('m'); Object.setPrototypeOf(e, null); s(e); class My extends RangeError {} s(new My('s')); My.prototype.name = 'Mine'; s(new My('s')); My.prototype.message = 'pm'; s(new My()); s(Reflect.construct(Error, ['r'], Array)); Error.stackTraceLimit = -1; s(new Error('neg')); Error.stackTraceLimit = NaN; s(new Error('nan')); Error.stackTraceLimit = -Infinity; s(new Error('inf'));"#,
    "Error.stackTraceLimit = 0; var e = new Error('m'); Object.defineProperty(e, 'name', {get() { print('name read'); return 'G'; }}); print('made'); print(e.stack); print(e.stack); class T extends Error { get name() { print('name read'); return 'T'; } get message() { print('message read'); return 'gm'; } } e = new T(); print('made'); print(e.stack); e = new Error('m'); e.name = {toString() { print('text'); return 'obj'; }}; print(e.stack); e = new Error('m'); e.name = undefined; print(e.stack); e = new Error('m'); e.name = ''; print(e.stack); e = new Error('m'); e.name = null; print(e.stack); e = new Error('m'); e.name = 5; print(e.stack); e = new Error('m'); var c = Object.create(e); print(c.stack); e.stack = 5; print(e.stack, c.stack);",
    // The limit is read where it is a plain number; anything else leaves an error whose stack is undefined.
    "var L = v => { Error.stackTraceLimit = v; var e = new Error('m'); print(q(v), w(e, 'stack'), e.stack); e.stack = 1; print(e.stack); }; L('2'); L(undefined); L(null); L({}); L(true); delete Error.stackTraceLimit; print(new Error('m').stack, Object.getOwnPropertyNames(new Error('m')).join()); Object.defineProperty(Error, 'stackTraceLimit', {get() { print('ran'); return 0; }, configurable: true}); print(new Error('m').stack); Object.setPrototypeOf(Error, {stackTraceLimit: 0}); print(new Error('m').stack); delete Error.stackTraceLimit; print(new Error('up').stack, TypeError('t').stack); TypeError.stackTraceLimit = 'x'; print(TypeError('own').stack);",
    // The limit of the moment the error is made.
    "Error.stackTraceLimit = 0; var e = new Error('zero'); Error.stackTraceLimit = 5; print(e.stack); var f = new Error('five'); f.stack = 'mine'; print(f.stack); Error.stackTraceLimit = 'none'; e = new Error('u'); Error.stackTraceLimit = 0; print(e.stack); var r = []; var B = function () {}.bind(); Object.defineProperty(B, 'prototype', {get() { r.push('prototype'); Error.stackTraceLimit = 0; return Error.prototype; }}); Error.stackTraceLimit = 'x'; print(Reflect.construct(Error, ['p'], B).stack); Error.stackTraceLimit = 0; print(new Error({toString() { Error.stackTraceLimit = 'x'; return 'text'; }}).stack); Error.stackTraceLimit = 0; print(new Error('c', {get cause() { Error.stackTraceLimit = 'x'; }}).stack);",
    // captureStackTrace gives any object the property that an error has.
    "var o = {z: 1}; t(() => Error.captureStackTrace(o)); print(Object.getOwnPropertyNames(o).join(), w(o, 'stack'), Object.keys(o).join()); var p = Object.getOwnPropertyDescriptor(o, 'stack'), ep = Object.getOwnPropertyDescriptor(new Error(), 'stack'); print(p.get === ep.get, p.set === ep.set); o.stack = 5; print(o.stack, w(o, 'stack')); t(() => Error.captureStackTrace()); t(() => Error.captureStackTrace(5)); t(() => Error.captureStackTrace(null)); t(() => Error.captureStackTrace('s')); t(() => Error.captureStackTrace(Object.freeze({}))); t(() => Error.captureStackTrace(Object.defineProperty({}, 'stack', {value: 1}))); t(() => Error.captureStackTrace(Object.preventExtensions({stack: 1}))); t(() => Error.captureStackTrace({}, 5)); t(() => Error.captureStackTrace([], {})); t(() => Error.captureStackTrace.call(undefined, {})); t(() => Error.captureStackTrace(Object.freeze(new Error('f')))); t(() => Error.captureStackTrace(Object.seal(new Error('f')))); t(() => Error.captureStackTrace(Object.preventExtensions(new Error('f')))); t(() => Error.captureStackTrace(Object.freeze([])));",
    "var n = o => Object.getOwnPropertyNames(o).join(); var o = {stack: 1, b: 2}; Error.captureStackTrace(o); print(n(o), w(o, 'stack')); var e = new Error('m'); Error.captureStackTrace(e); print(n(e), w(e, 'stack')); delete e.stack; Error.captureStackTrace(e); print(n(e)); o = {set stack(v) { print('set'); }, c: 1}; Error.captureStackTrace(o); print(n(o)); class V extends Error { constructor(m) { super(m); this.name = this.constructor.name; if (Error.captureStackTrace) Error.captureStackTrace(this, V); } } var v = new V('cap'); print('' + v, n(v), v instanceof V, Object.keys(v).join()); function Old(m) { this.name = 'Old'; this.message = m; Error.captureStackTrace(this, Old); } Old.prototype = Object.create(Error.prototype, {constructor: {value: Old}}); var d = new Old('o'); print('' + d, n(d), d instanceof Error, Error.isError(d)); d.stack = 'mine'; print(d.stack);",
    "Error.stackTraceLimit = 0; var s = o => { Error.captureStackTrace(o); return '[' + o.stack + ']'; }; print(s({name: 'A'}), s({message: 'B'}), s({}), s([]), s(function fn() {}), s({constructor: function K() {}}), s({__proto__: null}), s(Object.create(TypeError.prototype, {message: {value: 'tm'}})), s(Object('s')), s({name: 'N', message: 'M'}), s({toString() { print('ran'); return 'x'; }})); var o = {name: 'N', message: 'M'}; Error.captureStackTrace(o); o.name = 'N2'; o.message = 'M2'; print(o.stack); o.name = 'N3'; print(o.stack); o = new Error('m'); o.message = 'M3'; print(s(o)); o.message = 'M4'; print(s(o)); o.stack = 7; print(o.stack, s(o)); o = {get name() { print('name read'); return 'N'; }, get message() { print('message read'); return 'M'; }}; Error.captureStackTrace(o); print('captured'); print(o.stack); var c = Object.create(o); print(c.stack); c.stack = 1; print(o.stack, Object.getOwnPropertyNames(c).length); Error.stackTraceLimit = 'x'; o = {}; Error.captureStackTrace(o); print(o.stack, 'stack' in o); o = new Error('q'); Error.stackTraceLimit = 0; Error.captureStackTrace(o); print(o.stack); Error.stackTraceLimit = 'x'; Error.captureStackTrace(o); print(o.stack);",
    // What the text of a stack does when the name cannot be read.
    "Error.stackTraceLimit = 0; var e = new Error('m'); e.name = Symbol('s'); print(q(e.stack)); e = new Error('m'); Object.defineProperty(e, 'name', {get() { throw 'thrown name'; }}); t(() => e.stack); t(() => e.stack); e = new Error('m'); Object.defineProperty(e, 'name', {get() { throw new RangeError('in name'); }}); t(() => e.stack); e = new Error('m'); e.name = {toString() { throw 'text'; }}; t(() => e.stack); e = new Error('m'); e.name = {toString() { return {}; }, valueOf() { return {}; }}; t(() => e.stack);",
    // The first line is about the object that has the stack, not about the one it is asked of.
    "Error.stackTraceLimit = 0; var e = new Error('m'); var c = Object.create(e); c.name = 'C'; c.message = 'cm'; print(c.stack, '|', e.stack); var o = {name: 'O'}; Error.captureStackTrace(o); c = Object.create(o); c.name = 'C'; print(c.stack); var g = Object.getOwnPropertyDescriptor(e, 'stack').get; print(g.call({}), g.call({name: 'x'}), g.call(5)); e = new Error('m'); Object.freeze(e); print(e.stack); e = new Error('m'); delete e.stack; print(e.stack, g.call(e)); o = {}; Error.captureStackTrace(o); print(delete o.stack, o.stack, g.call(o)); Error.captureStackTrace(o); print(o.stack); o = Object.create(new Error('up')); Error.captureStackTrace(o); print(o.stack); class T extends Error { constructor() { super('sup'); this.message = 'own'; Error.captureStackTrace(this); } } print(new T().stack); o = {message: undefined, name: undefined}; Error.captureStackTrace(o); print(o.stack); o = {message: 5, name: 6}; Error.captureStackTrace(o); print(o.stack);",
];

#[test]
fn stacks_without_calls_answer_as_chrome_does() {
    as_chrome("ERROR_STACK", showing(ERROR_STACK));
}

/// Reading a `stack` whose VM error message is not built yet stops in default (pinned-message) mode.
const STACK_STOPS: &[&str] = &[
    "Error.stackTraceLimit = 0; try { null.x; } catch (e) { print(typeof e.stack); }",
];

#[test]
fn a_stack_the_engine_cannot_tell_stops_the_program() {
    must_stop(STACK_STOPS);
}

#[test]
fn captured_frames_match_chrome() {
    as_chrome("ERROR_FRAMES", vec![include_str!("../chrome148/ERROR_FRAMES.js").to_owned()]);
}

#[test]
fn vm_thrown_prepare_stack_trace_and_edge_cases_work() {
    let cases = [
        // VM-thrown worded errors capture full frames and honor stackTraceLimit.
        (
            "function inner() { undefinedName; } function outer() { inner(); } try { outer(); } catch (e) { var lines = e.stack.split('\\n'); print(lines[0], lines[1].includes('at inner (<anonymous>:'), lines[2].includes('at outer (<anonymous>:')); }",
            "ReferenceError: undefinedName is not defined true true\n# ok\n",
        ),
        (
            "Error.stackTraceLimit = 0; try { undefinedName; } catch (e) { print(e.stack); }",
            "ReferenceError: undefinedName is not defined\n# ok\n",
        ),
        (
            "Error.stackTraceLimit = 1; function a() { const c = 1; c = 2; } function b() { a(); } try { b(); } catch (e) { var lines = e.stack.split('\\n'); print(lines.length, lines[0], lines[1].includes('at a (')); }",
            "2 TypeError: Assignment to constant variable. true\n# ok\n",
        ),
        // Error.prepareStackTrace with CallSite objects, caching, and recursion guard.
        (
            "Error.stackTraceLimit = 0; Error.prepareStackTrace = function (err, sites) { return ['prep', err.message, Array.isArray(sites), sites.length, this === Error].join('|'); }; var e = new Error('m'); print(e.stack, e.stack);",
            "prep|m|true|0|true prep|m|true|0|true\n# ok\n",
        ),
        (
            "Error.stackTraceLimit = 5; Error.prepareStackTrace = function (err, sites) { return sites.map(function (s) { return [s.getFunctionName(), s.getFileName(), s.getLineNumber() > 0, s.isConstructor(), s.isNative(), s.isToplevel()].join(':'); }).join(' | '); }; function Ctor() { this.err = new Error('c'); } function run() { return [1].map(function cb() { return new Ctor().err; })[0]; } print(run().stack);",
            "Ctor:<anonymous>:true:true:false:false | cb:<anonymous>:true:false:false:false | Array.map::false:false:true:false | run:<anonymous>:true:false:false:false | :<anonymous>:true:false:false:true\n# ok\n",
        ),
        // Mutating e.stack during e.name.toString() and non-Error / double throw fallback.
        (
            "Error.stackTraceLimit = 0; var e = new Error('m'); e.name = {toString: function () { e.stack = 1; return 'n'; }}; print(e.stack, e.stack);",
            "n: m n: m\n# ok\n",
        ),
        (
            "Error.stackTraceLimit = 0; var e = new Error('m'); e.name = {toString: function () { throw {x: 1}; }}; print(e.stack); var e2 = new Error('m'); e2.name = {toString: function () { var inner = new Error('i'); Object.defineProperty(inner, 'name', {get() { throw new Error('twice'); }}); throw inner; }}; print(e2.stack);",
            "<error>\n<error>\n# ok\n",
        ),
        // Class methods, default constructors, async functions, and promise callbacks all capture stacks without halting.
        (
            "class A { m() { return new Error('method').stack; } } class B extends A {} print(new B().m().includes('at m ('));",
            "true\n# ok\n",
        ),
        (
            "async function af() { await Promise.resolve(1); return new Error('after-await').stack; } af().then(function (s) { print(s.includes('Error: after-await'), s.includes('at async af (')); });",
            "true true\n# ok\n",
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

/// The errors that a built-in throws: `stack` begins with the message that the error was made with, whatever the page has
/// written there since, and has the page's function.
const STACK_OF_BUILT_INS: &[&str] = &[
    "() => JSON.parse('{')",
    "() => JSON.parse('[1,}')",
    "() => JSON.stringify(1n)",
    "() => [1].forEach(1)",
    "() => [].reduce(function () {})",
    "() => new Map(1)",
    "() => Array.from({[Symbol.iterator]: 1})",
    "() => Object.defineProperty(1, 'a', {})",
    "() => new RegExp('(')",
    "() => decodeURIComponent('%')",
    "() => 'a'.repeat(-1)",
    "() => (1).toFixed(101)",
    "() => new Array(-1)",
    "() => nowhere",
];

#[test]
fn the_stack_of_an_error_that_a_built_in_throws_can_be_read() {
    let program = |f: &&str| {
        format!(
            "var go = {f}; function page() {{ go(); }} for (var changed of [false, true]) try {{ page(); print('no error'); }} catch (e) {{ \
             if (changed) e.message = 'changed'; var stack = e.stack; print(stack.split('\\n    at ')[0]); print(e.message, stack.includes('at page ('), e.stack === stack); }}"
        )
    };
    as_chrome("ERROR_STACK_OF_BUILT_INS", STACK_OF_BUILT_INS.iter().map(program).collect());
}

/// Each place where the message that V8 has is not known. In a browser there is one all the same, and nothing that reads
/// the error ends the script.
#[test]
fn no_message_is_left_out_in_a_browser() {
    let throws = [
        "var o = {}; o.o = o; JSON.stringify(o);",
        "Reflect.construct(() => 1, []);",
        "var o = {5: class {}}; Reflect.construct(new o[5](), []);",
        "Reflect.construct(globalThis, []);",
        "Math.sumPrecise({[Symbol.iterator]() { return {}; }});",
        "Uint8Array.fromBase64('A=A');",
        "var l = [1, 2]; Object.defineProperty(l, 'length', {value: {valueOf() { Object.defineProperty(l, 'length', {writable: false}); return 1; }}, writable: false});",
        "{ using a = {[Symbol.dispose]() { throw 1; }}; throw 2; }",
    ];
    on_script_thread(move || {
        for throws in throws {
            let source = format!(
                "try {{ {throws} print('no error'); }} catch (e) {{ e.stack; '' + e; print(e instanceof Error, typeof e.message, e.message.length > 0); \
                 Error.captureStackTrace(e); print(e.stack.includes(e.message)); }}"
            );
            for stress in [0, 1] {
                let ended = SgEngine::with_stress(stress).in_our_words().try_run(&source).map(|o| o.render());
                assert_eq!(ended.as_deref(), Ok("true string true\ntrue\n# ok\n"), "{source}");
            }
        }
    });
}
