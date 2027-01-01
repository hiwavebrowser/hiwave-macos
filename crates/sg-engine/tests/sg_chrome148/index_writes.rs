//! `array[index] = value`, and the array methods that write elements: every list runs with the store never writing an
//! element in one step (`Store::put_element`), as it may, and with the store doing so wherever it is allowed to.
use super::array::showing;
use super::*;

/// What stands in the way of a write, or does not, and what an array is afterwards. `own` lists an object's own
/// properties, with the attributes that are not those of an assignment. `told` answers with the error a method throws,
/// `tried` with its name only: the message of a refused assignment in strict code is not built, and reading it stops the
/// program.
const WRITES: &str = r#"var O = Object.prototype, getOwn = Object.getOwnPropertyDescriptor;
function own(a) { return Object.getOwnPropertyNames(a).filter(function (k) { return k !== 'length' || !Array.isArray(a); }).map(function (k) { var d = getOwn(a, k), f = (d.enumerable ? '' : 'e') + (d.configurable ? '' : 'c') + (d.get || d.set ? 'accessor' : d.writable ? '' : 'w'); return k + ':' + (d.get || d.set ? '' : q(d.value)) + (f ? '!' + f : ''); }).join(' ') + (Array.isArray(a) ? ' #' + a.length + (getOwn(a, 'length').writable ? '' : ' fixed') : '') + (Object.isExtensible(a) ? '' : ' closed'); }
function accessor(n) { return {get: function () { log.push('get ' + n); return 'got'; }, set: function (v) { log.push('set ' + n + '=' + q(v) + (this === O || this === A ? ' on a prototype' : '')); }, enumerable: true, configurable: true}; }
var obstacles = {none: function () {}, accessor: function (a, k) { Object.defineProperty(a, k, accessor('own')); }, 'getter only': function (a, k) { Object.defineProperty(a, k, {get: function () { return 'got'; }, configurable: true}); },
'read-only': function (a, k) { Object.defineProperty(a, k, {value: 'fixed', writable: false}); }, hidden: function (a, k) { Object.defineProperty(a, k, {value: 'hidden', enumerable: false, writable: true, configurable: true}); }, frozen: Object.freeze, sealed: Object.seal, closed: Object.preventExtensions,
'length fixed': function (a) { Object.defineProperty(a, 'length', {writable: false}); }, far: function (a) { a[7000] = 'far'; }, named: function (a) { a.name = 'n'; a[-1] = 'm'; }, gone: function (a, k) { delete a[k]; },
'on Array.prototype': function (a, k) { A[k] = 'inherited'; }, 'setter on Array.prototype': function (a, k) { Object.defineProperty(A, k, accessor('Array')); }, 'read-only on Array.prototype': function (a, k) { Object.defineProperty(A, k, {value: 'fixed', writable: false, configurable: true}); },
'on Object.prototype': function (a, k) { O[k] = 'inherited'; }, 'setter on Object.prototype': function (a, k) { Object.defineProperty(O, k, accessor('Object')); }, 'read-only on Object.prototype': function (a, k) { Object.defineProperty(O, k, {value: 'fixed', writable: false, configurable: true}); },
'no prototype': function (a) { Object.setPrototypeOf(a, null); }, 'inherits an array': function (a, k) { var p = []; Object.defineProperty(p, k, accessor('parent')); Object.setPrototypeOf(a, p); }, 'inherits a string': function (a) { Object.setPrototypeOf(a, Object('abcde')); }, 'inherits arguments': function (a) { Object.setPrototypeOf(a, (function (x, y, z) { return arguments; })(1, 2, 3)); }, 'inherits a frozen array': function (a) { Object.setPrototypeOf(a, Object.freeze([7, 8, 9])); }, 'inherits a plain object': function (a, k) { var p = {}; p[k] = 'inherited'; Object.setPrototypeOf(a, Object.create(p)); }};
function clean() { for (var p = [A, O], i = 0; i < 2; i++) Object.getOwnPropertyNames(p[i]).forEach(function (k) { if (k >>> 0 == k) delete p[i][k]; }); A.length = 0; }
function told(f) { try { var r = f(); return r === undefined ? '' : q(r); } catch (e) { return e.name + ': ' + e.message; } } function tried(f) { try { var r = f(); return r === undefined ? '' : q(r); } catch (e) { return e.name; } }
function show() { var l = log.join(', '); log = []; print([].join.call(arguments, ' | ') + (l ? ' | ' + l : '')); }
"#;

const INDEX_WRITES: &[&str] = &[
    // Each obstacle against each way to write: an element, a hole, the next index, a gap and one far away.
    r#"var ways = {sloppy: function (a, k) { a[k] = 'v'; }, strict: function (a, k) { 'use strict'; a[k] = 'v'; }}; for (var o in obstacles) for (var w in ways) [1, 2, 4, 6, 5000].forEach(function (k) { var a = [1, 2, , 4]; obstacles[o](a, k); log = []; var r = tried(function () { ways[w](a, k); }); clean(); show(o, w, k, r, own(a)); });"#,
    r#"var ways = {text: function (a, k) { a['' + k] = 'v'; }, add: function (a, k) { a[k] += 'v'; }, step: function (a, k) { a[k]++; }, 'set as': function (a, k) { return Reflect.set(a, k, 'v'); }, 'set for another': function (a, k) { var other = [0]; return [Reflect.set(a, k, 'v', other), own(other)].join(); }, define: function (a, k) { return Reflect.defineProperty(a, k, {value: 'v', writable: true, enumerable: true, configurable: true}); }}; for (var o in obstacles) for (var w in ways) [1, 2, 4].forEach(function (k) { var a = [1, 2, , 4]; obstacles[o](a, k); log = []; var r = tried(function () { return ways[w](a, k); }); clean(); show(o, w, k, r, own(a)); });"#,
    // The methods that write elements.
    r#"var calls = {push: ['p', 'r'], unshift: ['u'], splice: [1, 1, 's', 't'], fill: ['f'], reverse: [], sort: [], shift: [], copyWithin: [1, 0], pop: []}; for (var o in obstacles) for (var n in calls) [1, 2, 4, 5].forEach(function (k) { var a = [3, 2, , 1]; obstacles[o](a, k); log = []; var r = told(function () { var x = A[n].apply(a, calls[n]); return x === a ? 'itself' : x; }); clean(); show(o, n, k, r, own(a)); });"#,
    // The obstacle comes up between two writes of one loop.
    r#"var arrays = {empty: function () { return []; }, holes: function () { return new Array(8); }, full: function () { return [0, 0, 0, 0, 0, 0, 0, 0]; }}; for (var o in obstacles) for (var n in arrays) { var a = arrays[n](); log = []; var r = tried(function () { 'use strict'; for (var i = 0; i < 9; i++) { if (i === 4) obstacles[o](a, 5); a[i] = i; } }); clean(); show(o, n, r, own(a)); }"#,
    // The right side, the key and the object, each evaluated before anything is written.
    r#"var changes = {push: function (a) { a.push('x'); }, cut: function (a) { a.length = 1; }, longer: function (a) { a.length = 9; }, freeze: Object.freeze, fix: obstacles['length fixed'], getter: function (a) { obstacles.accessor(a, 2); }, setter: function (a) { obstacles['setter on Array.prototype'](a, 2); }, proto: function (a) { Object.setPrototypeOf(a, null); }, gone: function (a) { delete a[2]; }};
for (var c in changes) { [2, 3, 'next'].forEach(function (k) { var a = [1, 2, 3]; if (k === 3) delete a[2]; var r = tried(function () { 'use strict'; a[k === 'next' ? a.length : k] = (changes[c](a), 'v'); }); clean(); show('value', c, k, r, own(a)); });
var a = [1, 2, 3], b = a; tried(function () { a[{toString: function () { log.push('key'); changes[c](b); return '2'; }}] = (log.push('value'), 'v'); }); clean(); show('key', c, own(b)); }
var a = [1], b = a; a[1] = a = ['new']; show(own(a), own(b)); a = b = []; a[a.length] = a[a.length] = a[a.length] = 'v'; show(own(a)); a = []; a[a.length] = a.push('p') + a.length; show(own(a));
[null, undefined].forEach(function (v) { show(tried(function () { v[(log.push('key'), {toString: function () { log.push('text'); return '1'; }})] = log.push('value'); })); });"#,
    // An ordinary array that others inherit from: its own writes are plain ones, and the others notice them.
    r#"var P = [, , ,], h = [1, , , 4], o = Object.create(P), deep = []; Object.setPrototypeOf(h, P); Object.setPrototypeOf(deep, h); function look(l) { show(l, q([h[1], 1 in h, h.length, o[1], deep[1], deep[3], deep[5], h.indexOf('p')]), own(P), own(h), own(o), own(deep)); } look('before'); P[1] = 'p'; look('P[1]');
h[1] = 'h'; deep[1] = 'd'; o[1] = 'o'; look('each its own'); delete h[1]; look('without h[1]'); P[P.length] = 'q'; look('P appended'); h[h.length] = 'next'; deep[deep.length] = 'next'; look('appended'); P.push('r', 's'); h.push('t', 'u'); deep.push('v'); look('pushed');
Object.defineProperty(P, 6, accessor('P')); h[h.length] = 'x'; look('a setter below'); h.push('y', 'z'); look('pushed over the setter'); Object.defineProperty(P, 2, {value: 'fixed', writable: false}); h[2] = 'no'; look('read-only below'); show(tried(function () { 'use strict'; h[2] = 'no'; }));
P = [, ]; h = [, , ,]; Object.setPrototypeOf(h, P); for (var i = 0; i < 3; i++) { P[i] = 'p' + i; h[i] = (h[i] || '-') + i; } show(own(P), own(h)); P = []; h = []; Object.setPrototypeOf(h, P); for (i = 0; i < 4; i++) { if (i === 2) Object.defineProperty(P, 3, accessor('late')); h[i] = i; } show(own(h));"#,
    // The two objects every array inherits from, as what is written to.
    r#"var a = [, 2]; A[0] = 'A0'; show(a[0], 0 in a, own(a), A.length); a[0] = 'mine'; show(own(a), [, ][0]); A[A.length] = 'A1'; show([, , ][1], A.length); A.push('A2', 'A3'); show([, , , , ][3], A.length); var b = [, , , ,]; b[3] = 'own'; b[2] += '!'; show(own(b), b.join()); clean(); show([, ][0], A.length, 0 in A);
O[0] = 'O0'; O[1] = 'O1'; show([, ][0], ({})[1], own([, , ])); var c = [, , ]; c[1] = 'c'; O[1] = 'again'; show(own(c), [, , ][1]); O.length = 5; show(q(O), [].length); delete O.length; clean(); show([, ][0], ({})[1]);
Object.freeze(a = [, 1]); A[0] = 'late'; show(a[0], own(a)); clean(); (function () { 'use strict'; Object.defineProperty(A, 1, {value: 'fixed', writable: false, configurable: true}); show(tried(function () { [0][1] = 1; }), tried(function () { A[1] = 2; }), tried(function () { [0].push(1); })); })(); clean();"#,
    // `push` where `length` cannot follow: what is left behind.
    r#"[4294967295, 4294967294, 4294967293].forEach(function (n) { [0, 1, 2, 3].forEach(function (m) { var a = []; a.length = n; var r = tried(function () { return a.push.apply(a, ['x', 'y', 'z'].slice(0, m)); }); show(n, m, r, own(a)); }); }); var a = []; a[4294967294] = 'last'; a[4294967295] = 'name'; show(own(a), Object.keys(a).join()); a = [1]; a[4294967294.5] = 'half'; a[4294967296] = 'past'; show(own(a)); show(tried(function () { a.length = 4294967295; a[a.length] = 'n'; return a.length; }), own(a));"#,
    // `push` refused, or the array changed, between two of its elements.
    r#"var middle = {setter: function (a) { Object.defineProperty(A, 4, accessor('Array')); }, 'read-only': function (a) { obstacles['read-only on Array.prototype'](a, 4); }, freezes: function (a) { Object.defineProperty(A, 4, {set: function () { Object.freeze(this); }, configurable: true}); }, closes: function (a) { Object.defineProperty(A, 4, {set: function () { Object.preventExtensions(this); }, configurable: true}); }, cuts: function (a) { Object.defineProperty(A, 4, {set: function () { this.length = 1; }, configurable: true}); }, lengthens: function (a) { Object.defineProperty(A, 4, {set: function () { this.length = 50; }, configurable: true}); }, 'pushes too': function (a) { Object.defineProperty(A, 4, {set: function (v) { delete A[4]; this.push('inner', v); }, configurable: true}); }, 'fixes length': function (a) { Object.defineProperty(A, 4, {set: function () { obstacles['length fixed'](this); }, configurable: true}); }, 'then no prototype': function (a) { Object.defineProperty(A, 4, {set: function () { Object.setPrototypeOf(this, null); }, configurable: true}); }, 'last one': function (a) { Object.defineProperty(A, 5, {set: function () { this.length = 2; }, configurable: true}); }};
for (var m in middle) [1, 2, 3, 4].forEach(function (n) { var a = [0, 1, 2]; middle[m](a); log = []; var r = told(function () { return A.push.apply(a, ['a', 'b', 'c', 'd'].slice(0, n)); }); clean(); show(m, n, r, own(a)); });
[Object.freeze, Object.seal, Object.preventExtensions, obstacles['length fixed'], obstacles.none].forEach(function (f) { [0, 1].forEach(function (n) { var a = [1, , 3]; f(a); show(told(function () { return A.push.apply(a, ['x'].slice(0, n)); }), own(a)); }); }); var o = {length: 2, 2: 'there', 3: 'too'}; show(A.push.call(o, 'x', 'y', 'z'), own(o));"#,
    // `push` whose last element goes in as one step and whose `length` is still to be set, or refuses to be.
    // Only the name of an error on an object: a function's would have its source text in it, which is not built.
    r#"var once = {nothing: function () {}, lengthens: function (a) { a.length = 50; }, 'sets it right': function (a) { a.length = 6; }, shortens: function (a) { a.length = 2; }, 'fixes a longer one': function (a) { a.length = 50; obstacles['length fixed'](a); }, 'fixes the right one': function (a) { a.length = 6; obstacles['length fixed'](a); }, closes: Object.preventExtensions};
for (var m in once) [1, 2, 3, 4].forEach(function (n) { var a = [0, 1, 2]; Object.defineProperty(A, 4, {set: function () { delete A[4]; once[m](this); }, configurable: true}); var r = told(function () { return A.push.apply(a, ['a', 'b', 'c', 'd'].slice(0, n)); }); clean(); show(m, n, r, own(a)); });
var made = {plain: function () { return {length: 2, 2: 'there', 3: 'too'}; }, text: function () { return {length: '2', 2: 'there', 3: 'too'}; }, none: function () { return {0: 'there', 1: 'too'}; }, fixed: function () { return Object.defineProperty({2: 'there', 3: 'too'}, 'length', {value: 2}); }, getter: function () { return {get length() { log.push('get'); return 2; }, set length(v) { log.push('set ' + v); }, 2: 'there', 3: 'too'}; }, below: function () { return Object.setPrototypeOf({2: 'there', 3: 'too'}, {length: 2}); }, 'function': function () { var f = function (x, y) {}; f[2] = 'there'; f[3] = 'too'; return f; }};
for (var m in made) [0, 1, 2, 3].forEach(function (n) { var o = made[m](), r; log = []; try { r = A.push.apply(o, ['x', 'y', 'z'].slice(0, n)); } catch (e) { r = e.name; } show(m, n, r, own(o)); });"#,
    // Rows filled up, down and in steps, cut and filled again.
    r#"function sum(a) { var s = 0, n = 0; for (var k in a) { s += a[k]; n++; } return [a.length, n, s, Object.keys(a).slice(0, 3).join(), Object.keys(a).slice(-3).join()].join('/'); } var fills = {up: function (a, n) { for (var i = 0; i < n; i++) a[i] = i; }, down: function (a, n) { for (var i = n - 1; i >= 0; i--) a[i] = i; }, odd: function (a, n) { for (var i = 1; i < n; i += 2) a[i] = i; }, steps: function (a, n) { for (var s = 0; s < 7; s++) for (var i = s; i < n; i += 7) a[i] = i; }, ends: function (a, n) { for (var i = 0; i < n / 2; i++) { a[i] = i; a[n - 1 - i] = n - 1 - i; } }};
for (var f in fills) [5, 100, 1024, 1025, 1026, 1500].forEach(function (n) { var a = new Array(n), b = []; fills[f](a, n); fills[f](b, n); show(f, n, sum(a), sum(b)); a.length = 3; a[3] = 1; a[5] = 1; b.length = 0; b[0] = 7; b[1] = 7; show(own(a), own(b)); }); var a = [1, 2, 3]; delete a[2]; a[2] = 'again'; a.pop(); a[a.length] = 'n'; delete a[1]; a[4] = 'four'; a[3] = 'three'; a[1] = 'one'; show(own(a));"#,
    // What is not an array, and keys that are not indices.
    r#"(function (x, y) { arguments[0] = 'a'; arguments[1] = 'b'; arguments[2] = 'c'; arguments[5] = 'd'; show(x, y, arguments.length, own(arguments)); y = 'new'; show(arguments[1]); delete arguments[0]; arguments[0] = 'back'; show(x, own(arguments)); })(1, 2, 3); (function (x) { 'use strict'; arguments[0] = 'a'; arguments[1] = 'b'; show(x, own(arguments)); })(1);
var s = Object('abc'); s[1] = 'no'; s[3] = 'd'; s[3] = 'e'; show(own(s), tried(function () { 'use strict'; s[1] = 'no'; }), tried(function () { 'use strict'; 'abc'[1] = 'no'; }), tried(function () { 'use strict'; 'abc'[5] = 'no'; }), tried(function () { 'use strict'; (5)[0] = 'no'; })); 'abc'[1] = 'no'; (5)[0] = 'no';
[{}, function f() {}, new Date(0), new Map(), new Set(), Object.create(null), Object.create([1, 2])].forEach(function (o) { var n = own(o).length; o[0] = 'a'; o[0] = 'b'; o[2] = 'c'; o[1] = 'd'; Object.freeze(o); o[0] = 'no'; o[7] = 'no'; show(own(o).slice(0, 60), o.length); });
var a = [0, 1]; a[-0] = 'zero'; a[-1] = 'minus'; a[1.5] = 'half'; a['01'] = 'name'; a['1'] = 'text'; a[1.5 + 0.5] = 'two'; a[NaN] = 'nan'; a[true] = 'yes'; a[null] = 'null'; a[[3]] = 'list'; a[Symbol.iterator] = null; a[1e0 * 4] = 'four'; show(own(a), a[Symbol.iterator]); a.length = '2'; show(own(a));
class L extends Array { constructor() { super(); this[0] = 'made'; this[1] = 'too'; } put(v) { super[this.length] = v; this[this.length] = v; } } var l = new L(); l.put('v'); l[l.length] = 'w'; show(own(l), l instanceof L); class G extends Array { set 0(v) { log.push('set 0 ' + v); } get 1() { return 'one'; } } var g = new G(); g[0] = 'x'; g[1] = 'y'; g[2] = 'z'; g[1] = 'w'; show(own(g), g[1]);"#,
];

/// Steps on three arrays, one the prototype of the next, with obstacles that come and go.
const STEPS: &str = r#"function go(seed, steps) { var x = seed * 7919 + 1; function below(n) { x = (x * 48271) % 2147483647; return x % n; } function pick(l) { return l[below(l.length)]; }
var names = Object.keys(obstacles), all; function make() { all = [[], [1, 2, 3], new Array(1 + below(6))]; if (below(2)) Object.setPrototypeOf(all[1], all[0]); if (below(2)) Object.setPrototypeOf(all[2], all[1]); } make();
for (var s = 0; s < steps; s++) { if (below(12) === 0) make(); var a = pick(all), k = below(7), v = s, what = below(20), r; if (what < 8) r = tried(function () { 'use strict'; a[k] = v; }); else if (what < 11) r = tried(function () { a[a.length] = v; }); else if (what < 13) r = tried(function () { return A.push.call(a, v, 'and'); }); else if (what === 13) r = tried(function () { return A.pop.call(a); }); else if (what === 14) r = tried(function () { a.length = below(5); }); else if (what === 15) r = tried(function () { delete a[k]; }); else if (what === 16) r = tried(function () { A.reverse.call(a); }); else if (what === 17) r = tried(function () { A.splice.call(a, k, 1, v, v); }); else { r = pick(names); if (r === 'far') r = 'none'; tried(function () { obstacles[r](a, k); }); if (below(3) === 0) clean(); } show(s, all.indexOf(a), k, what, r, all.map(own).join(' ; ')); } clean(); }
"#;

fn programs() -> Vec<String> {
    showing(INDEX_WRITES).iter().map(|p| with_writes(p)).collect()
}

fn steps(seeds: std::ops::RangeInclusive<u32>) -> Vec<String> {
    let show = &showing(&[""])[0];
    seeds.map(|seed| format!("{show}{WRITES}{STEPS}go({seed}, 40);")).collect()
}

/// The helpers of [`WRITES`] between those every list here starts with and the program itself.
fn with_writes(program: &str) -> String {
    let show = &showing(&[""])[0];
    format!("{show}{WRITES}{}", &program[show.len()..])
}

/// As Chrome, with the store writing no element in one step, with every one it may, and with the browser's store.
fn both_ways(list: &str, programs: Vec<String>, stresses: &'static [u32]) {
    let equal = |want: &str, got: &str| want == got;
    against_recorded_at(list, list, programs.clone(), equal, stresses, SgEngine::with_stress);
    against_recorded_at(list, list, programs.clone(), equal, stresses, |stress| SgEngine::with_stress(stress).putting_elements());
    against_recorded_at(list, list, programs, equal, stresses, in_browsers_store);
}

#[test]
fn index_writes_answer_as_chrome_does() {
    both_ways("INDEX_WRITES", programs(), &[0]);
}

/// A collection at every write: a few of the programs, the long ones left out.
#[test]
fn index_writes_answer_as_chrome_does_while_the_heap_moves() {
    let some = |i: &usize| [3, 4, 5, 6, 8].contains(i);
    let programs = programs().into_iter().enumerate().filter(|(i, _)| some(i)).map(|(_, p)| p).collect();
    both_ways("INDEX_WRITES_MOVED", programs, &[1]);
}

#[test]
fn random_index_writes_answer_as_chrome_does() {
    both_ways("INDEX_STEPS", steps(1..=40), &[0]);
}
