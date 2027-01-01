// Named access on the Window object (HTML §7.2.2.3, WebIDL §3.7.4 named
// properties object). `<div id="target">` makes bare `target` and
// `window.target` the element; several matches give an HTMLCollection.
//
// Why: WPT tests and real pages read elements by id as globals. Without this
// `target.textContent` throws ReferenceError.
//
// How: as in browsers, a WindowProperties object sits on window's prototype
// chain (window -> Window.prototype -> WindowProperties -> EventTarget.prototype).
// It is a Proxy that answers a name only when nothing further up the chain
// has it, by asking the document (dom.rs `HOOKS.windowNamed`) each time, so
// ids added or removed after load are seen. Being on the prototype, it is
// shadowed by window's own properties (var/function/let declarations,
// assignments) and adds nothing to Object.keys(window) or for-in.
//
// Honest limits: an iframe/frame's browsing-context name is a named property
// only with nested contexts on (web_frames.js), an HTMLCollection result is a
// snapshot, and an object element is exposed whatever its fallback content.
(function (g) {
    var HOOKS = __rk.domHooks, Window = g.Window;
    if (!HOOKS || typeof HOOKS.windowNamed !== 'function' || typeof Window !== 'function') return;
    var named = HOOKS.windowNamed, FRAME = named.FRAME;
    var W = Window.prototype;
    // Of install time, and the traps inherit from nothing: most reads of a window's name pass here.
    var has = Reflect.has, get = Reflect.get, ownDesc = Reflect.getOwnPropertyDescriptor, objCreate = Object.create;
    var target = Object.create(Object.getPrototypeOf(W));
    Object.defineProperty(target, Symbol.toStringTag, { value: 'WindowProperties', configurable: true });

    // A frame's name is its window, before any element of that id or name
    // (Chrome 148). With frames off there are no child navigables: a name only
    // an iframe/frame carries stays unresolved and is reported.
    function resolve(key) {
        var w = __rk.frames ? __rk.frames.named(key) : null;
        if (w) return w;
        var v = named(key);
        if (v !== FRAME) return v;
        __rk.unsupported('Window', 'named access (iframe name)');
        return undefined;
    }
    function lookup(t, key) {
        if (typeof key !== 'string' || has(t, key)) return undefined;
        return resolve(key);
    }
    var traps = objCreate(null);
    traps.has = function (t, key) { return has(t, key) || lookup(t, key) !== undefined; };
    traps.get = function (t, key, receiver) {
        var v = lookup(t, key);
        return v !== undefined ? v : get(t, key, receiver);
    };
    traps.getOwnPropertyDescriptor = function (t, key) {
        var own = ownDesc(t, key);
        if (own || typeof key !== 'string') return own;
        var v = resolve(key);
        if (v === undefined) return undefined;
        var d = objCreate(null);
        d.value = v; d.writable = true; d.enumerable = false; d.configurable = true;
        return d;
    };
    var WindowProperties = new Proxy(target, traps);
    // The Window's own tag: without one, `Object.prototype.toString.call(window)` finds the tag above.
    Object.defineProperty(W, Symbol.toStringTag, { value: 'Window', configurable: true });
    Object.setPrototypeOf(W, WindowProperties);
})(globalThis);
