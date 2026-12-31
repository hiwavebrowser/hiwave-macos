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
// The error of a call, without where it was.
function said(f) { try { f(); return 'nothing'; } catch (e) { return e.name + ': ' + e.message; } }
function element(name) { return document.createElement(name); }
function type(name) { return document.implementation.createDocumentType(name, '', ''); }
function fragment() { var f = document.createDocumentFragment(); [].forEach.call(arguments, function (n) { f.appendChild(n); }); return f; }
function page() { return document.implementation.createHTMLDocument('t'); }
function empty() { var d = page(); while (d.firstChild) d.removeChild(d.firstChild); return d; }
var kinds = {
  element: function () { return element('div'); }, svg: function () { return document.createElementNS('http://www.w3.org/2000/svg', 'g'); },
  text: function () { return document.createTextNode('t'); }, comment: function () { return document.createComment('c'); }, doctype: function () { return type('html'); },
  fragment: function () { return fragment(); }, two: function () { return fragment(element('a'), element('b')); }, words: function () { return fragment(document.createTextNode('t')); },
  shadow: function () { return element('div').attachShadow({ mode: 'open' }); }, document: page, empty: empty
};
var cases = {
  'made': function () { return all(make()); },
  'made of nothing': function () { return all(new DOMException()); },
  'made by Reflect.construct': function () { return all(Reflect.construct(DOMException, ['m', 'AbortError'])); },
  'querySelector': function () { return all(select()); },
  'structuredClone': function () { return all(caught(function c() { structuredClone(function () {}); })); },
  'appendChild': function () { return all(caught(function a() { document.body.appendChild(document.documentElement); })); },
  'removeChild': function () { return all(caught(function r() { document.body.removeChild(document.documentElement); })); },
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
  // Without the first line: V8 writes it before Blink says which call it was.
  'made by the browser for the page': function () {
    return [function a() { document.body.appendChild(null); }, function s() { structuredClone(); }, function l() { document.body.append({ toString: function mine() { throw new Error('m'); } }); }].map(function (f) { return caught(f).stack.split('\n').slice(1).join('\n'); }).join('\n');
  },
  'cloned': function () { return all(structuredClone(select())); },
  'cloned, made': function () { return all(structuredClone(make())); }
};
Object.keys(kinds).forEach(function (kind) {
  var make = kinds[kind];
  cases['into ' + kind] = function () {
    return Object.keys(kinds).map(function (other) { return other + ' ' + said(function () { make().appendChild(kinds[other]()); }); }).concat(
      said(function () { make().insertBefore(element('i'), element('b')); }), said(function () { make().replaceChild(element('i'), element('b')); }),
      said(function () { make().removeChild(element('b')); })).join(' ; ');
  };
});
cases['into itself'] = function () {
  var d = element('div'), p = d.appendChild(element('p')), t = p.appendChild(document.createTextNode('t')), b = element('b'), m = element('template');
  return ['append', 'prepend', 'replaceChildren'].map(function (k) { return said(function () { p[k](d); }); }).concat(
    ['before', 'after', 'replaceWith'].map(function (k) { return said(function () { t[k](d); }); }),
    ['before', 'after', 'replaceWith'].map(function (k) { return said(function () { p.firstElementChild || p.appendChild(element('u')); p.firstElementChild[k](d); }); }),
    [function () { d.appendChild(d); }, function () { p.insertBefore(d, t); }, function () { p.insertBefore(d, b); }, function () { p.replaceChild(d, b); }, function () { p.append(b, d); },
      function () { m.content.appendChild(m); }, function () { document.body.appendChild(document); }, function () { var h = element('div'); h.attachShadow({ mode: 'open' }).appendChild(h); }].map(said)).join(' ; ');
};
cases['into a document'] = function () {
  var d = page(), e = empty(), root = d.documentElement;
  e.appendChild(type('a'));
  return [function () { d.insertBefore(element('a'), d.firstChild); }, function () { d.insertBefore(type('a'), root); }, function () { d.replaceChild(type('a'), root); }, function () { d.replaceChild(element('a'), d.firstChild); },
    function () { e.appendChild(type('b')); }, function () { e.insertBefore(element('a'), e.firstChild); }, function () { e.replaceChild(element('a'), e.firstChild); }, function () { e.replaceChild(document.createTextNode('t'), e.firstChild); },
    function () { e.appendChild(kinds.two()); }].map(said).join(' ; ');
};
cases['no node'] = function () {
  var d = element('div');
  return [function () { d.appendChild(null); }, function () { d.appendChild({}); }, function () { d.appendChild(); }, function () { d.insertBefore(element('a')); }, function () { d.insertBefore(element('a'), {}); },
    function () { d.insertBefore(); }, function () { d.insertBefore(null, null); }, function () { d.removeChild('a'); }, function () { d.removeChild(); }, function () { d.replaceChild(element('a')); }, function () { d.replaceChild(element('a'), null); },
    function () { d.replaceChild(null, null); }].map(said).join(' ; ');
};
cases['not cloned'] = function () {
  var t = document.createTextNode('t'), port = new MessageChannel().port1;
  return [function f(a) { return a; }, function () { return 1; }.bind(), () => 1, class A { }, Math.max, Symbol('s'), Symbol(), { a: function () { } }, [[Symbol('in')]], new Map([[1, function m() { }]]), document.body, t, document, Promise.resolve(), new WeakMap, new WeakSet, new WeakRef({}),
    new Event('x'), new AbortController, new MessageChannel, (function* () { })(), function long() { /* 0123456789012345678901234567890123456789012345678901234567890123456789 */ }, document.body.style].map(function (v) { return said(function () { structuredClone(v); }); }).concat(
    said(function () { structuredClone(); }), said(function () { port.postMessage(function () { }); }), said(function () { postMessage(function () { }, '*'); }), said(function () { history.pushState(function () { }, ''); })).join(' ; ');
};
var lines = Object.keys(cases).map(function run(name) {
  var line;
  try { line = cases[name](); } catch (e) { line = 'throws ' + e; }
  return name + ': ' + String(line).split('\n').join(' | ');
}).join('\n');
