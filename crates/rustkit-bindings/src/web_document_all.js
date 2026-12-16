// document.all: an HTMLAllCollection with the [[IsHTMLDDA]] slot (Annex B.3.6): typeof "undefined", falsy,
// == null, !== undefined. Pinned against Chrome for Testing 148.0.7778.216 (docs/diagnostics/2026-12-16/document-all-cft148.json).
// Why: Polymer Resin's `d || d === document.all` guard took the sanitising branch for every undefined value when
// document.all was undefined, which blanked YouTube's /results.
// Not covered: document.all[0], document.all.name and document.all(0) (the object has no exotic [[Get]] or [[Call]]).
(function (g) {
    'use strict';
    var make = g.__rk_html_dda;
    if (typeof make !== 'function' || !g.Document || !g.Document.prototype) { return; }
    var NAMED = { a: 1, applet: 1, button: 1, embed: 1, form: 1, frame: 1, frameset: 1, iframe: 1, img: 1,
                  input: 1, map: 1, meta: 1, object: 1, select: 1, textarea: 1 };
    function list() { return g.document.getElementsByTagName('*'); }
    function namedItem(name) {
        var all = list();
        name = String(name);
        for (var i = 0; i < all.length; i++) {
            var el = all[i];
            if (el.getAttribute('id') === name) { return el; }
            if (NAMED[el.localName] && el.getAttribute('name') === name) { return el; }
        }
        return null;
    }
    function HTMLAllCollection() {
        throw new TypeError("Failed to construct 'HTMLAllCollection': Illegal constructor");
    }
    var proto = HTMLAllCollection.prototype;
    var define = function (name, desc) { Object.defineProperty(proto, name, desc); };
    define('length', { get: function length() { return list().length; }, enumerable: true, configurable: true });
    define('item', { value: function item(index) {
        var n = Number(index);
        if (index === undefined || n !== n || String(index) === '' || String(n) !== String(index).trim()) {
            return arguments.length === 0 ? null : namedItem(index);
        }
        return list()[n] || null;
    }, writable: true, enumerable: true, configurable: true });
    define('namedItem', { value: function namedItem_(name) { return namedItem(name); },
                          writable: true, enumerable: true, configurable: true });
    Object.defineProperty(proto.namedItem, 'name', { value: 'namedItem', configurable: true });
    define(Symbol.iterator, { value: function values() { return Array.prototype[Symbol.iterator].call(list()); },
                              writable: true, configurable: true });
    define(Symbol.toStringTag, { value: 'HTMLAllCollection', configurable: true });
    Object.defineProperty(g, 'HTMLAllCollection', { value: HTMLAllCollection, writable: true, configurable: true });
    var all = make();
    Object.setPrototypeOf(all, proto);
    Object.defineProperty(g.Document.prototype, 'all', {
        get: function all_() { return all; }, enumerable: true, configurable: true
    });
})(globalThis);
