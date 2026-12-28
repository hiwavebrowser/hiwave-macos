//! `console`: what a program can notice of it, which is the properties a message reads and the errors it lets through.
//! Recorded with the debugger attached. Without it Chrome 148 answers the same, but for an error that has a getter
//! `name` of its own: only the debugger reads that, so no program here has one.
use super::*;
use sg_vm::{Host, Side, Zone};
use std::cell::RefCell;
use std::rc::Rc;

/// What the programs below print with. `O` is an object that logs how it is read, `A` gives any object a getter that
/// logs for each property a message might read (`bad` throws), `G` one that logs its tag alone. `C` calls a method of
/// `console` and prints what came of it and the log.
const HELP: &str = r#"var log = [];
function O(n) { return {toString: function () { log.push(n + '.s'); return n; }, valueOf: function () { log.push(n + '.v'); return 7; }, get [Symbol.toStringTag]() { log.push(n + '.tag'); return n; }}; }
function A(n, o, bad) { ['toString', 'valueOf', 'constructor', 'message', 'toJSON', 'length', 'x', '0', '1'].concat([Symbol.toPrimitive, Symbol.toStringTag, Symbol.iterator]).forEach(function (k) { try { Object.defineProperty(o, k, {configurable: true, get: function () { log.push(n + '.' + (typeof k === 'symbol' ? k.description.slice(7) : k)); if (k === bad) throw 1; return k === 'toString' ? function () { log.push(n + '.toString()'); return n; } : undefined; }}); } catch (e) {} }); return o; }
function G(n) { return Object.defineProperty({}, Symbol.toStringTag, {get: function () { log.push(n); return n; }}); }
function C(m) { var r; try { r = String(console[m].apply(console, [].slice.call(arguments, 1))); } catch (e) { r = e === null || typeof e !== 'object' ? 'threw ' + String(e) : e.name + ': ' + e.message; } print(m, r, '|', log.join(' ')); log = []; }
function L() { console.log.apply(console, arguments); print(log.join(' ')); log = []; }
"#;

/// The object, its names and its functions.
const CONSOLE_SHAPE: &[&str] = &[
    r#"Reflect.ownKeys(console).forEach(function (k) { if (k === 'memory') { print('memory', console.propertyIsEnumerable(k)); return; } if (k === 'context') { print('context'); return; } var d = Object.getOwnPropertyDescriptor(console, k), v = d.value; print(String(k), typeof v === 'function' ? v.name + '/' + v.length + ' ' + ('prototype' in v) : v, d.writable, d.enumerable, d.configurable); }); print(Object.keys(console).join()); var r = []; for (var k in console) r.push(k); print(r.length);"#,
    r#"var p = Object.getPrototypeOf(console); print(p === Object.prototype, Object.getPrototypeOf(p) === Object.prototype, Reflect.ownKeys(p).length, String(console), Object.isExtensible(console), typeof console); var g = Object.getOwnPropertyDescriptor(globalThis, 'console'); print(g.writable, g.enumerable, g.configurable, g.value === console); try { new console.log(); } catch (e) { print(e.name); } try { Map.prototype.get.call(console); } catch (e) { print(e.message); }"#,
    // The methods need no `this`, and are a program's to replace.
    r#"var f = console.log; print(f('x'), f.call(1, 'x'), f.call(null)); var old = console.warn; console.warn = function () { log.push('mine'); return old.apply(this, arguments); }; C('warn', O('a')); console.log = 5; print(console.log, delete console.log, 'log' in console); console.extra = 1; print(Object.keys(console).slice(-2).join()); console = 3; print(console);"#,
];

/// Every method with nothing, with one value and with several.
const CONSOLE_METHODS: &[&str] = &[
    r#"['debug', 'error', 'info', 'log', 'warn', 'dir', 'dirxml', 'table', 'trace', 'group', 'groupCollapsed', 'groupEnd', 'clear', 'count', 'countReset', 'assert', 'profile', 'profileEnd', 'time', 'timeLog', 'timeEnd', 'timeStamp'].forEach(function (m) { C(m); C(m, O('a')); C(m, O('a'), O('b'), O('c')); C(m, '%s %d %i %f %o %O %c %%', O('a'), O('b'), O('c'), O('d'), O('e'), O('f'), O('g'), O('h')); [false, true, undefined, null, Symbol('q'), 1n, '', 0, -0].forEach(function (v) { C(m, v, O('a')); }); });"#,
    r#"var bad = {toString: function () { throw 'boom'; }}; ['debug', 'dir', 'table', 'trace', 'group', 'groupEnd', 'clear', 'count', 'countReset', 'assert', 'profile', 'profileEnd', 'time', 'timeLog', 'timeEnd', 'timeStamp', 'createTask'].forEach(function (m) { C(m, bad); C(m, false, '%s', bad); }); C('log', '%s', bad); C('log', '%d', bad); C('log', '%f', bad, O('a')); C('log', '%s', O('a'), bad); C('log', '%s%s', O('a'), bad, O('b'));"#,
    // A timer's values are read only while it runs.
    r#"C('timeLog', O('n'), O('a')); C('time', 'k'); C('timeLog', 'k', O('a'), O('b')); C('timeLog', 'k', '%s', O('a')); C('time', 'k', O('a')); C('timeEnd', 'k', O('a')); C('timeLog', 'k', O('a')); C('timeEnd', 'k'); C('time', O('k')); C('timeLog', O('k'), O('a')); C('time'); C('timeLog', undefined, O('a')); C('timeLog', 'default', O('b')); C('timeEnd', undefined); C('timeLog', 'default', O('b')); C('time', null); C('timeLog', 'null', O('c')); C('time', 1); C('timeLog', '1', O('d')); C('time', '__proto__'); C('timeLog', '__proto__', O('e')); C('timeLog', 'toString', O('f')); C('count', O('x'), O('y')); C('count', 'constructor'); C('countReset', 'constructor');"#,
    r#"C('assert'); C('assert', O('t')); C('assert', '', O('a')); C('assert', NaN, '%s%d%o', O('a'), O('b'), O('c'), O('d')); C('assert', 0n, O('a')); C('assert', 'yes', O('a')); C('assert', undefined, '%s', O('a')); C('table', [O('a')], [O('b')]); C('table', {r: O('a')}); C('table', [[O('a')], [O('b')]], ['x']);"#,
];

/// Which properties of a value a message reads.
const CONSOLE_VALUES: &[&str] = &[
    r#"function Sub() {} var v = {object: {}, array: [], func: function () {}, cls: class {}, arrow: () => 1, native: Math.max, error: new Error('m'), type: new TypeError('m'), date: new Date(0), map: new Map([[1, 2]]), set: new Set([1]), str: Object('s'), num: Object(1), bool: Object(true), sym: Object(Symbol('q')), big: Object(1n), args: (function () { return arguments; })(1, 2), buffer: new ArrayBuffer(2), iter: [1][Symbol.iterator](), nul: Object.create(null), bound: function () {}.bind(), errproto: Object.create(Error.prototype), made: new Sub(), math: Object.create(Math)}; for (var k in v) { var o = A(k, v[k]); ['log', 'dir', 'table', 'group'].forEach(function (m) { C(m, o); }); C('assert', false, o); C('log', [o], o); C('log', '%s', o); C('log', '%d', o); C('log', '%o', o); }"#,
    // An error on the way ends that value only; one from the tag has the value converted instead.
    r#"L(A('x', {}, Symbol.toStringTag), G('after')); L([A('x', {}, Symbol.toStringTag), G('y')], G('after')); L(A('f', function () {}, 'toString'), G('y')); L(A('f', function () {}, Symbol.toPrimitive), G('y')); L(A('d', new Date(0), Symbol.toPrimitive), G('y')); L([A('e', new Error(1), 'toString'), G('y')]); L(Object.create(A('p', {}, Symbol.toStringTag))); L(Object.create(new Error('i')));"#,
    r#"var f = function () {}; f.toString = function () { log.push('called'); throw 1; }; L(f, G('y')); L([f, G('y')]); f[Symbol.toPrimitive] = function (h) { log.push('prim ' + h); return {}; }; L(f, G('y')); f[Symbol.toPrimitive] = 5; L(f, G('y')); f[Symbol.toPrimitive] = null; f.toString = function () { log.push('s'); return {}; }; f.valueOf = function () { log.push('v'); return Symbol(); }; L(f, G('y')); f.valueOf = function () { log.push('v'); return f; }; L(f, G('y')); f.toString = 1; L(f, G('y')); f.toString = Object.prototype.toString; f[Symbol.toStringTag] = 'F'; L(f, G('y')); f[Symbol.toPrimitive] = function (h) { log.push('prim ' + h); return 1; }; L(f, G('y')); class E extends Error { toString() { log.push('E'); return 'x'; } } L(new E('q')); L(function () {}, G('y'));"#,
    r#"var t = {toString: function () { log.push('again'); console.log(G('inner')); return 'x'; }}; C('log', '%s', t); var f = function () {}; f.toString = function () { log.push('f'); C('log', '%s', t, G('z')); return 'f'; }; C('log', f, G('last'));"#,
];

/// The elements of arrays: which are read, how many and how deep.
const CONSOLE_ARRAYS: &[&str] = &[
    r#"var a = [G('t0'), G('t1')]; Object.defineProperty(a, 2, {get: function () { log.push('g2'); return G('t2'); }}); a[4] = G('t4'); L(a); L(a, a); L([a, [a]]); C('table', a); C('dir', a); var th = [G('h0')]; Object.defineProperty(th, 1, {get: function () { log.push('h1'); throw 1; }}); th[2] = G('h2'); L(th, G('x')); var del = [G('e0'), 1, G('e2')]; Object.defineProperty(del, 0, {get: function () { del.length = 1; del[3] = G('e3'); return G('e0'); }, configurable: true}); L(del); L(del); var z = [G('z0'), G('z1')]; z.length = 5; L(z);"#,
    // An array inside itself is passed over.
    r#"var c = [G('a')]; c.push([c, G('b')], c, G('c')); L(c); L(c, c); var s = [G('sh')]; L([s, s, [s]]); class M extends Array {} var m = new M(); m.push(G('m')); L(m); L(Object.create([G('inh')])); var h = [, G('h')]; Array.prototype[0] = G('inherited'); L(h); delete Array.prototype[0]; a = [G('p')]; Object.setPrototypeOf(a, null); L(a);"#,
    // At most 10,000 elements for each value, and 33 arrays in one another. What goes past that ends the value.
    r#"function big(n, p) { var a = [G(p + '0')]; for (var i = 0; i < n - 2; i++) a.push(0); a.push(G(p + '$')); return a; } L(big(10000, 'a')); L(big(10001, 'a'), G('x')); L(big(6000, 'a'), big(6000, 'b')); L([big(6000, 'a'), G('m'), big(6000, 'b'), G('n')], G('o')); L([big(5000, 'a'), big(4998, 'b')]); L([big(5000, 'a'), big(4999, 'b')]); L([G('p'), big(9998, 'a')]); L([G('p'), big(9999, 'a'), G('q')]); L([[], [], big(9997, 'a')]); L([[], [], big(9998, 'a')]); L([big(9990, 'a'), 1, 2, 3, [1, 2, 3], [1, 2, 3, 4, 5, 6, 7, 8, 9, G('r')], G('s')]);"#,
    r#"function nest(n) { var o = [G('d' + n)]; for (var i = n - 1; i >= 0; i--) o = [G('d' + i), o, G('e' + i)]; return o; } L(nest(3)); L(nest(31)); L(nest(32)); L(nest(33)); L(nest(34), G('after')); var sp = []; sp[4000000000] = G('far'); L(sp, G('x')); sp = new Array(10000); sp[3] = G('s3'); L(sp);"#,
];

/// What is still read of a value after an error, and whose label an error leaves.
const CONSOLE_ERRORS: &[&str] = &[
    // `X` stands for an element whose getter throws.
    r#"function X() {} function row() { var a = [], v = [].slice.call(arguments); v.forEach(function (e, i) { if (e === X) Object.defineProperty(a, i, {get: function () { log.push(i + '!'); throw 1; }}); else a[i] = e; }); return a; } function N() { L(row.apply(null, arguments), G('z')); } function tag() { return A('t', {}, Symbol.toStringTag); } function bad() { return A('b', new Error('e'), 'toString'); } var f = function () {}; N(X, G('a'), f, G('y')); [1, 's', '', Object(1), Symbol('q'), undefined, null, 1n, new Error('e'), Object.assign(new Date(0), {toString: function () { return 'd'; }}), f, [], new Array(3), [[]], [undefined], Object('s'), [1]].forEach(function (v) { N(X, v, G('y')); }); N(row(X, G('a')), G('y')); N(row(X), G('y')); N(row(row(X)), G('y')); N(row(tag(), G('a')), G('y')); N(row(bad(), G('a')), G('y')); N(X, row(G('a'), G('b')), G('y')); N(X, row(X), G('y')); N(X, X, G('y'), X, G('w')); L(tag(), G('z')); N(G('a'), tag(), G('y')); N(X, tag(), G('y')); N(X, bad(), G('y')); N(f, G('y')); var c = row(X, 0, G('y')); c[1] = c; L(c, G('z')); c[1] = [c]; L(c, G('z')); c = [G('a')]; c.push(c); N(X, c, G('y'));"#,
    // A label that cannot be converted is `default`, and `timeLog` forgets the error once it has read values.
    r#"var b = {toString: function () { log.push('B'); throw 'boom'; }}; [Symbol('q'), b].forEach(function (l) { C('timeLog', l, O('a')); C('time', l); C('timeLog', 'default', O('d')); C('timeLog', l); C('timeLog', l, O('a'), O('c')); C('timeLog', l, '%s', O('a')); C('timeLog', l, undefined); C('time', l); C('timeEnd', l); C('timeLog', 'default', O('d')); ['count', 'countReset', 'countReset', 'timeStamp', 'profile', 'profileEnd'].forEach(function (m) { C(m, l); }); });"#,
];

/// The specifiers of the first text and of every text a `%s` puts in.
const CONSOLE_FORMAT: &[&str] = &[
    r#"var hit, yes = []; function H(n) { return {toString: function () { hit += n; return n; }}; } for (var i = 0; i < 300; i++) { hit = ''; console.log('%' + String.fromCharCode(i) + '%s', H('a'), H('b')); if (hit !== 'a') yes.push(i + ':' + hit); } print(yes.join(' '));"#,
    r#"[['%s'], ['%s', 0], ['%d', 0], ['%i', 0], ['%f', 0], ['%o', 0], ['%O', 0], ['%c', 0], ['%_', 0], ['%j', 0], ['%%', 0], ['%', 0], ['% s', 0], ['%S', 0], ['%s%s', 0], ['%s', 0, 1], ['a', '%s', 1], ['%s', '%s', 1], ['%s %s', '%s', 1, 2], ['%o', '%s', 2], ['%s %d', '%s %s', 1, 2, 3, 4], ['%%s', 1], ['%c%s', 0, 1], ['%c%s', '%s', 1, 2], ['%s%c', '%c%s', 1, 2, 3], ['%d', '%s', 0], ['%s', '%d%%%s%', 0, 1, 2], ['%%%s', 0], ['%s%', 'x', 0], ['%o%s', 0, 1], ['%O%s', '%s', 1], ['', 0], ['%s%s%s%s', 0, 1, 2]].forEach(function (a) { C.apply(null, ['log'].concat(a.map(function (v) { return typeof v === 'number' ? O('abcde'[v]) : v; }))); });"#,
    r#"C('log', O('%s'), O('b')); C('log', Object('%s'), O('b')); C('log', '%s', O('%s%s'), O('a'), O('b'), O('c')); C('log', '%s', Symbol('%s'), O('a')); C('log', '%s', ['%s'], O('a')); C('log', '%s', Object(Symbol('w'))); C('log', '%s', Object.create(null)); C('log', '%d', Object.create(null)); C('log', '%d', Symbol(), O('a')); C('log', '%f%s', Symbol(), O('a')); C('log', '%s', 1n, O('a')); C('log', '%d', 1n, O('a')); C('log', '%i', Object(1n), O('a')); C('log', '%s', function () {}); C('log', '%s', new Error('%s'), O('a')); C('log', '%s', Math.max, O('a')); C('log', '%s'); C('log');"#,
    // Three wordings of what a value has in place of a conversion.
    r#"[5, 'x', {}, true].forEach(function (v) { var f = function () {}; f[Symbol.toPrimitive] = v; C('log', '%s', f, O('a')); C('log', '%f', f, O('a')); ['%s', '%d', '%i', '%f'].forEach(function (s) { C('log', s, {[Symbol.toPrimitive]: v}, O('a')); }); C('log', f, O('a')); }); C('log', '%d', {[Symbol.toPrimitive]: function () { return {}; }}); C('log', '%i', {[Symbol.toPrimitive]: function (h) { log.push(h); return '12px'; }});"#,
    // The program's own functions of these names are not asked.
    r#"parseInt = parseFloat = String = function () { log.push('BAD'); return 1; }; Object.prototype.toString = function () { log.push('replaced'); return 'r'; }; Function.prototype.toString = function () { log.push('f'); return '%s'; }; C = console.log; C('%d%i%f%s', 1, '2', '3', {}); C({}, [{}]); C(function () {}); C('%s', C, {toString: function () { log.push('last'); return 'l'; }}); print(log.join(' '));"#,
];

const CONSOLE_TASK: &[&str] = &[
    r#"var t = console.createTask('n'), u = console.createTask('m'); print(Reflect.ownKeys(t).join(), String(t), Object.getPrototypeOf(t) === Object.prototype, u.run === t.run, t.run.name, t.run.length); var d = Object.getOwnPropertyDescriptor(t, 'run'); print(d.writable, d.enumerable, d.configurable); function T(f) { try { print('ok', String(f())); } catch (e) { print(e.name + ': ' + e.message); } } T(function () { return t.run(function () { 'use strict'; return [this, arguments.length].join(); }, 1, 2); }); [undefined, 1, {}, 'f'].forEach(function (v) { T(function () { return t.run(v); }); T(function () { return t.run.call({}, v); }); }); T(function () { return t.run(function () { throw new RangeError('in'); }); }); T(function () { var r = t.run; return r(function () {}); }); T(function () { return t.run.call(5, function () {}); }); T(function () { return t.run.call(u, function () { return t.run(function () { return 'nested'; }); }); });"#,
    r#"function T(f) { try { print('ok', String(f())); } catch (e) { print(e.name + ': ' + e.message); } } ['', undefined, null, 1, Object('a'), {}, Symbol('s'), 'a'].forEach(function (v) { T(function () { return console.createTask(v); }); }); T(function () { return console.createTask(); }); T(function () { return console.createTask.call(undefined, 'x', 1); }); T(function () { return Map.prototype.get.call(console.createTask('x')); }); var t = Object.create(console.createTask('x')); T(function () { return t.run(function () {}); });"#,
];

/// What is Chrome's browser's and not the language's, and what a function's source text would decide.
const MUST_STOP: &[&str] = &["print(typeof console.memory);", "console.memory = 1; print(1);", "print(typeof console.context);"];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{HELP}{p}")).collect());
}

#[test]
fn the_object_is_chromes() {
    check("CONSOLE_SHAPE", CONSOLE_SHAPE);
}

#[test]
fn each_method_reads_what_chromes_does() {
    check("CONSOLE_METHODS", CONSOLE_METHODS);
}

#[test]
fn a_message_reads_of_a_value_what_chromes_does() {
    check("CONSOLE_VALUES", CONSOLE_VALUES);
}

#[test]
fn a_message_reads_of_an_array_what_chromes_does() {
    check("CONSOLE_ARRAYS", CONSOLE_ARRAYS);
}

#[test]
fn errors_end_what_they_do_in_chrome() {
    check("CONSOLE_ERRORS", CONSOLE_ERRORS);
}

#[test]
fn specifiers_take_the_values_chromes_do() {
    check("CONSOLE_FORMAT", CONSOLE_FORMAT);
}

#[test]
fn a_task_runs_as_in_chrome() {
    check("CONSOLE_TASK", CONSOLE_TASK);
}

#[test]
fn what_is_not_built_stops() {
    on_script_thread(|| {
        for source in MUST_STOP {
            assert!(SgEngine::new().try_run(source).is_err(), "answered: {source}");
        }
    });
}

/// Keeps what it is told, as `method: text`. Its clock goes on by 5 ms each time it is asked.
struct Listening(Rc<RefCell<Vec<String>>>, std::cell::Cell<f64>);

impl Host for Listening {
    fn now(&self) -> f64 {
        self.1.set(self.1.get() + 5.0);
        self.1.get()
    }

    fn zone(&self, _: i64, _: Side) -> Option<Zone> {
        None
    }

    fn console(&self, method: &str, text: &str) {
        self.0.borrow_mut().push(format!("{method}: {text}"));
    }
}

/// The messages' texts are the ones Chrome 148 writes to its log (`--enable-logging`), but for the time a timer took.
#[test]
fn the_host_is_told_chromes_text() {
    let told = on_script_thread(|| {
        let mut engine = SgEngine::new();
        let told = Rc::new(RefCell::new(Vec::new()));
        engine.set_host(Box::new(Listening(told.clone(), std::cell::Cell::new(0.0))));
        engine
            .try_run(
                r#"console.log('x %s y %d z %% %c %o', 1, 2, 3, 4, 5); console.log('%s', '%d', 7.5, '%s', 8); console.log('%s'); console.log(); console.log('');
console.log(null, undefined, true, 1, -0, 's', 1n, Symbol('z'), Symbol()); console.log([1, [2, [3]], , null, undefined, 'x', {}, Symbol('w')]);
console.log({}, [], new Error('msg'), new Map(), Math, JSON, (function () { return arguments; })(1), Object.create(null)); console.log(Object('st'), Object(1), Object(true), Object(2n), Object(Symbol('ws')));
console.log({[Symbol.toStringTag]: 'TT'}); console.log(Object.defineProperty({}, Symbol.toStringTag, {get: function () { throw 1; }}), 'after'); var f = function () {}; f.toString = function () { throw 1; }; console.log('a', [1, f, 2], 'x'); f.toString = function () { return 5; }; console.log(f, [f]);
var a = [1]; a.push(a, 2); console.log(a); console.log([a, a]); console.log(NaN, Infinity, 1e21, 0.1); console.log('%d', '12.7px'); console.log('%f', '12.7px'); console.log('%d', 1e21); console.log('%i', -0.5); console.log('%d', {}); console.log('%s', Symbol('q'));
var b = []; for (var i = 0; i < 10001; i++) b.push(0); console.log('over', b, 'then'); console.dir(); console.dir({}); console.trace(); console.trace('tr'); console.group(); console.groupEnd();
console.count(); console.count(undefined); console.count('lab'); console.countReset('nope'); console.countReset('lab'); console.count('lab'); console.assert(true, 'no'); console.assert(false); console.assert(false, 'why %s', 1, {});
console.time('t'); console.time('t'); console.timeLog('t', 'x', {}); console.timeEnd('t'); console.timeEnd('t'); console.timeLog('zz');
try { console.count(Symbol()); } catch (e) {} try { console.time(Symbol()); } catch (e) {} console.timeLog(Symbol(), 'v'); try { console.timeEnd(Symbol()); } catch (e) {} console.log(Object.defineProperty([0, 1], 0, {get: function () { throw 1; }}), 'e');"#,
            )
            .expect("it is all built");
        let told = told.borrow().clone();
        told
    });
    let want = [
        "log: x %s y %d z %% %c %o 1 2 3 4 5", "log: %s %d 7 %s 8", "log: %s", "log: ",
        "log: null undefined true 1 0 s 1n Symbol(z) Symbol()", "log: 1,2,3,,,,x,[object Object],Symbol(w)",
        "log: [object Object]  Error: msg [object Map] [object Math] [object JSON] [object Arguments] [object Object]", "log: st 1 true 2n Symbol(ws)",
        "log: [object TT]", "log:  after", "log: a  x", "log: 5 5",
        "log: 1,,2", "log: 1,,2,1,,2", "log: NaN Infinity 1e+21 0.1", "log: %d 12", "log: %f 12.7", "log: %d 1", "log: %i 0", "log: %d NaN", "log: %s Symbol(q)",
        "log: over  then", "dir: [object Object]", "trace: console.trace", "trace: tr", "group: console.group", "groupEnd: console.groupEnd",
        "count: default: 1", "count: default: 2", "count: lab: 1", "countReset: Count for 'nope' does not exist", "count: lab: 1", "assert: console.assert", "assert: why %s 1 [object Object]",
        "time: Timer 't' already exists", "timeLog: t: 5 ms x [object Object]", "timeEnd: t: 10 ms", "timeEnd: Timer 't' does not exist", "timeLog: Timer 'zz' does not exist",
        "count: default: 3", "timeLog: default: 5 ms v", "timeEnd: default: 10 ms", "log:  e",
    ];
    assert_eq!(told, want);
}
