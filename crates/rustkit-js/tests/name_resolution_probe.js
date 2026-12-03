// GLOBAL/LEXICAL NAME RESOLUTION probe (name-resolution): classic scripts, run in order, split at
// the "//--- script" lines. Each pushes its results to __out; the expected text is __out.join('|').
var __out = [];
var V = 1;
globalThis.P = 'prop';
function readV() { return V; }
function readP() { return P; }
function readLL() { return LL; }
function readMath() { return typeof Math; }
var count = 0;
Object.defineProperty(globalThis, 'GT', { get() { return ++count; }, configurable: true });
function readGT(n) { var s = 0; for (var i = 0; i < n; i++) s += GT; return s; }
function loopV(n) { var s = 0; for (var i = 0; i < n; i++) s += V; return s; }
__out.push(readV(), readP(), readMath(), readGT(3), loopV(5));
try { readLL(); __out.push('no error'); } catch (e) { __out.push(e.name); }
//--- script
// Warm the global read sites, then a later script shadows the global property P with a `let`.
for (var i = 0; i < 50; i++) { readP(); readV(); readMath(); }
__out.push(readP());
//--- script
let P = 'lexical';
let LL = 'late';
const GC = 'const';
function readGC() { return GC; }
function loopGC(n) { var s = ''; for (var i = 0; i < n; i++) s = GC; return s; }
__out.push(readP(), readLL(), P, globalThis.P, readV(), readMath(), loopGC(4));
try { GC = 1; } catch (e) { __out.push(e.name); }
//--- script
// A global property read in a loop, deleted, re-created; a getter replaced by a data property.
globalThis.D = 4;
function readD() { return D; }
var ds = 0; for (var i = 0; i < 20; i++) ds += readD();
delete globalThis.D;
try { readD(); __out.push('still'); } catch (e) { __out.push(ds, e.name); }
globalThis.D = 7; __out.push(readD());
Object.defineProperty(globalThis, 'GT', { value: 'data', writable: true, configurable: true });
__out.push(readGT(2), count);
// `with`: a name the object has, has not, loses part-way, and hides by @@unscopables.
function withRead(o) { var x = 'local'; var r = []; with (o) { for (var i = 0; i < 3; i++) r.push(x); } return r.join(); }
__out.push(withRead({}), withRead({ x: 'obj' }));
var wo = { x: 'a' };
function withDel() { var x = 'local'; var r = []; with (wo) { for (var i = 0; i < 3; i++) { r.push(x); if (i == 0) delete wo.x; } } return r.join(); }
__out.push(withDel());
var uo = { x: 'u' }; uo[Symbol.unscopables] = { x: true };
function withUnscopable() { var x = 'local'; with (uo) { return x; } }
__out.push(withUnscopable());
function withGlobal() { var r = []; with ({ V: 'shadow' }) { for (var i = 0; i < 2; i++) r.push(V); } r.push(V); return r.join(); }
__out.push(withGlobal());
// eval: a var a direct eval adds, one that shadows an outer variable, one deleted again.
function evalVar() { var r = []; function g() { return typeof ev === 'undefined' ? 'none' : ev; } for (var i = 0; i < 3; i++) r.push(g()); eval('var ev = "e"'); for (var j = 0; j < 3; j++) r.push(g()); return r.join(); }
__out.push(evalVar());
function evalShadow() { var V2 = 'outer'; function mid() { function inner() { return V2; } var r = [inner(), inner()]; eval('var V2 = "eval"'); r.push(inner(), inner()); return r.join(); } return mid(); }
__out.push(evalShadow());
function evalDelete() { function g() { return typeof ed === 'undefined' ? 'none' : ed; } eval('var ed = 1'); var a = g(); delete ed; return a + ',' + g(); }
__out.push(evalDelete());
function evalGlobalShadow() { function g() { return V; } var r = [g()]; eval('var V = "local"'); r.push(g()); return r.join(); }
__out.push(evalGlobalShadow(), V);
// TDZ: an outer `let` read by a closure before and after its declaration runs.
function tdz() { var r = []; function i() { return tv; } for (var k = 0; k < 2; k++) { try { r.push(i()); } catch (e) { r.push(e.name); } } let tv = 'v'; r.push(i(), i()); return r.join(); }
__out.push(tdz());
// Outer function variables read and written in loops (the closure read path).
function counter() { var c = 0; var step = 2; return function (n) { for (var i = 0; i < n; i++) c += step; return c; }; }
var ctr = counter(); ctr(10); __out.push(ctr(5));
function nested() { var a = 'a'; return function () { var b = 'b'; return function () { var s = ''; for (var i = 0; i < 3; i++) s += a + b; return s; }; }; }
__out.push(nested()()());
function blockScoped() { var fs = []; for (let i = 0; i < 3; i++) { fs.push(function () { return i; }); } return fs.map(function (f) { return f(); }).join(); }
__out.push(blockScoped());
