// What a page can see of a DOMException, and of the SuppressedError of a `using` block: one line for each case. record.mjs runs it in Chrome.
function caught(f) { try { f(); } catch (e) { return e; } }
function select() { return caught(function q() { document.querySelector('!'); }); }
function make() { return new DOMException('m', 'AbortError'); }
function shape(o, k) {
  var d = Object.getOwnPropertyDescriptor(o, k);
  return d ? [d.get ? 'get ' + d.get.name + d.get.length : 'value', !!d.set, d.writable, d.enumerable, d.configurable].join() : 'none';
}
function all(e) {
  return [e.name, e.message, e.code, String(e), Object.prototype.toString.call(e), JSON.stringify(e), Object.getOwnPropertyNames(e), e instanceof Error,
    e instanceof DOMException, Error.isError(e), Object.getPrototypeOf(e) === DOMException.prototype, String(e.stack)].join(' ; ');
}
// Without the message, which is not Chrome's here.
function unsaid(e) { return all(e).split(e.message).join('(message)'); }
var cases = {
  'made': function () { return all(make()); },
  'made of nothing': function () { return all(new DOMException()); },
  'made by Reflect.construct': function () { return all(Reflect.construct(DOMException, ['m', 'AbortError'])); },
  'querySelector': function () { return all(select()); },
  'structuredClone': function () { return unsaid(caught(function c() { structuredClone(function () {}); })); },
  'appendChild': function () { return unsaid(caught(function a() { document.body.appendChild(document.documentElement); })); },
  'removeChild': function () { return unsaid(caught(function r() { document.body.removeChild(document.documentElement); })); },
  'classList': function () { return all(caught(function l() { document.body.classList.add(''); })); },
  'abort': function () { var c = new AbortController(); (function stop() { c.abort(); })(); return all(c.signal.reason); },
  'under a native method': function () { return [1].map(function m() { return select(); })[0].stack; },
  'in a listener': function () { var e, t = new EventTarget(); t.addEventListener('x', function heard() { e = select(); }); t.dispatchEvent(new Event('x')); return e.stack; },
  'prepared': function () { Error.prepareStackTrace = function (e, s) { return 'P' + s.length + e.name + s[0].getFunctionName(); }; try { return select().stack; } finally { delete Error.prepareStackTrace; } },
  'limit 0': function () { Error.stackTraceLimit = 0; try { return select().stack; } finally { Error.stackTraceLimit = 10; } },
  'limit 2': function () { Error.stackTraceLimit = 2; try { return select().stack; } finally { Error.stackTraceLimit = 10; } },
  'captured': function () { var e = make(); Error.captureStackTrace(e); return e.stack + Object.getOwnPropertyNames(e); },
  'stack': function () { var e = select(), was = shape(e, 'stack'); e.stack = 'mine'; return was + e.stack; },
  'names': function () { return Object.getOwnPropertyNames(DOMException.prototype) + ' ' + Object.getOwnPropertySymbols(DOMException.prototype).map(String); },
  'names of the constructor': function () { return Object.getOwnPropertyNames(DOMException).join(); },
  'values': function () { return Object.keys(DOMException).map(function (k) { return DOMException[k] === DOMException.prototype[k] ? DOMException[k] : '?'; }).join(); },
  'shapes': function () { return ['code', 'name', 'message', 'NOT_FOUND_ERR', 'constructor', 'toString', Symbol.toStringTag].map(function (k) { return shape(DOMException.prototype, k); }).join(' ') + ' ' + shape(DOMException, 'NOT_FOUND_ERR') + ' ' + shape(DOMException, 'prototype') + ' ' + shape(globalThis, 'DOMException'); },
  'function': function () { return DOMException.length + String(DOMException) + (Object.getPrototypeOf(DOMException) === Function.prototype) + (Object.getPrototypeOf(DOMException.prototype) === Error.prototype); },
  'called': function () { return String(caught(function () { DOMException('m'); })); },
  'name of another': function () { return [function () { return DOMException.prototype.name; }, function () { return Object.create(DOMException.prototype).code; }, function () { return String(DOMException.prototype); }].map(function (f) { return String(caught(f)); }).join(); },
  'assigned': function () { var e = make(); e.name = 'x'; e.message = 'y'; e.code = 3; return e.name + e.message + e.code + Object.getOwnPropertyNames(e).length; },
  'defined': function () { var e = select(); Object.defineProperty(e, 'name', { value: 'Z' }); return e.stack.split('\n')[0]; },
  'converted': function () { return [new DOMException(null, undefined), new DOMException(undefined, null), new DOMException({ toString: function () { return 'o'; } }, 5)].map(String).join(); },
  'a symbol': function () { return String(caught(function () { new DOMException(Symbol('s')); })); },
  'codes': function () { return ['IndexSizeError', 'NotFoundError', 'SyntaxError', 'DataCloneError', 'NotAllowedError', 'EncodingError', 'toString', '', 'Mine'].map(function (n) { return new DOMException('m', n).code; }).join(); },
  'subclass': function () { class D extends DOMException { constructor() { super('m', 'AbortError'); } } var e = new D; return [e instanceof D, e.name, e.code, String(e.stack), Object.prototype.toString.call(e)].join(); },
  'using': function () {
    var e = caught(function u() {
      using a = { [Symbol.dispose]: function () { throw 1; } };
      throw 2;
    });
    return Object.getOwnPropertyNames(e) + e.stack;
  },
  'using, two': function () {
    var e = caught(function u() { using a = { [Symbol.dispose]: function () { throw 1; } }, b = { [Symbol.dispose]: function () { throw 2; } }; });
    return Object.getOwnPropertyNames(e) + e.stack;
  },
  'cloned': function () { return all(structuredClone(select())); },
  'cloned, made': function () { return all(structuredClone(make())); }
};
var said = Object.keys(cases).map(function run(name) {
  var said;
  try { said = cases[name](); } catch (e) { said = 'throws ' + e; }
  return name + ': ' + String(said).split('\n').join(' | ');
}).join('\n');
