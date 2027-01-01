    // EventTarget (DOM §2.7) for node wrappers, document and window: a
    // JS-side listener registry, and dispatch through capture, target and
    // bubble phases along the wrapper tree (then document, then window).
    // Engine input events still dispatch Rust-side (events.rs, pin §4);
    // this is what page script registers and fires itself.
    // One for the frame tree: a window's functions may be called on another's window or nodes.
    var LISTENERS = SHARED.listeners || (SHARED.listeners = new WeakMap());
    // Its lists and entries, and the path of an event, inherit from nothing: an array of a frame would hold that frame
    // in a list of another window's listeners, and any array would run what a page put on `Array.prototype`.
    function addEntry(list, entry) { list[list.length] = entry; list.length++; }
    function entryList(from) {
        var list = objCreate(null);
        list.length = 0;
        list.heard = 0;
        for (var i = 0; from && i < from.length; i++) addEntry(list, from[i]);
        return list;
    }
    // As the array a page is given.
    var arrayOf = uncurry(Array.prototype.slice);
    // The list of `all[type]` to change. One a dispatch goes through (`heard`) stays as it is, and a copy takes its place.
    function changing(all, type) {
        return all[type].heard === 0 ? all[type] : (all[type] = entryList(all[type]));
    }
    function listenerEntry(cb, capture, once, passive) {
        var l = objCreate(null);
        l.cb = cb; l.capture = capture; l.once = once; l.passive = passive; l.removed = false; l.wheel = null;
        return l;
    }
    function removeEntry(list, at) {
        for (var i = at; i + 1 < list.length; i++) list[i] = list[i + 1];
        list.length--;
        delete list[list.length];
    }
    function thisTarget(o) { return o == null ? g : o; }
    function flag(opts, key) {
        return typeof opts === 'boolean' ? key === 'capture' && opts : !!(opts && opts[key]);
    }
    var PASSIVE_BY_DEFAULT = { wheel: true, mousewheel: true, touchstart: true, touchmove: true };
    // The event a passive listener is hearing now, if one is: it cannot
    // cancel that event. Held here, not on the event, where a page could
    // clear it. The frame tree's: the window that dispatches an event may not be the one whose `preventDefault` is called.
    var PASSIVE = SHARED.passive || (SHARED.passive = objCreate(null));
    // The engine dispatches `wheel` only once something can hear it, so a
    // page with no wheel listener scrolls without running any script.
    // How many wheel and mousewheel listeners there are, and how many of
    // them are not passive, plus whether a handler was ever set; the
    // engine is told when either answer changes (`noteWheel`).
    // A node's and a window's are counted for the window they belong to (`ownerOf`).
    // An entry keeps the counts it was added to (numbers alone, no window):
    // for another target the window that removes it may not be the one that added it.
    var WHEEL = objCreate(null), wheelHandler = false, wheelSaid = '';
    WHEEL.all = WHEEL.blocking = WHEEL.legacy = 0;
    function countWheel(owner, l, type, by) {
        l.wheel.all += by;
        if (!l.passive) l.wheel.blocking += by;
        if (type === 'mousewheel') l.wheel.legacy += by;
        owner.noteWheel();
    }
    // What the frame tree's other windows use of this one: a window's functions may be called on another's nodes,
    // and only the window of a node knows its record, its parents and its engine.
    var HOME = SHARED.home || (SHARED.home = __rk.eventHome), OWN = objCreate(null);
    OWN.wheel = WHEEL;
    OWN.noteWheel = noteWheel;
    OWN.has = function (t) { return t === g || t === doc || !!t[SLOT]; };
    OWN.isRoot = function (t) { return t === g || t === doc || t === doc.documentElement || t === doc.body; };
    OWN.dispatch = function (t, event) { return dispatchTo(t, event); };
    [g, g.Node.prototype].forEach(function (o) {
        var d = objCreate(null);
        d.value = OWN; d.writable = false; d.enumerable = false; d.configurable = false;
        defineOwn(o, HOME, d);
    });
    // The window `t` belongs to, this one for what is neither a node nor a window.
    function ownerOf(t) {
        if (OWN.has(t)) return OWN;
        var home = t[HOME];
        return home !== undefined && home.has(t) ? home : OWN;
    }
    // Whether anything could hear the legacy `mousewheel`: only then does a
    // wheel carry the legacy type, so a page without one pays nothing for
    // it at each node of the path.
    var mousewheelHandler = false;
    function noteWheel() {
        var any = WHEEL.all > 0 || wheelHandler, blocking = WHEEL.blocking > 0 || wheelHandler, now = any + ':' + blocking;
        if (now === wheelSaid) return;
        wheelSaid = now;
        N.noteWheel(any, blocking);
    }
    function wheelType(type) { return type === 'wheel' || type === 'mousewheel'; }
    // The frame tree's, as the type map is: the window that dispatches an
    // event may not be the one that made it.
    var LEGACY_TYPE = SHARED.legacyType || (SHARED.legacyType = new WeakMap());
    EventTarget.prototype.addEventListener = function (type, cb, opts) {
        if (typeof cb !== 'function' && !(cb && typeof cb.handleEvent === 'function')) return;
        var t = thisTarget(this);
        type = String(type);
        // The options first, in Web IDL's order: one may be a getter that adds or removes listeners itself.
        var given = opts && typeof opts === 'object' ? opts : null;
        var capture = flag(opts, 'capture'), once = flag(opts, 'once');
        var passive = given ? given.passive : undefined, signal = given ? given.signal : undefined;
        // The `signal` option: an aborted signal adds nothing, and a later
        // abort removes the listener.
        if (signal != null && signal.aborted) return;
        var all = mapGet(LISTENERS, t);
        if (!all) { all = objCreate(null); mapSet(LISTENERS, t, all); }
        var list = all[type] || (all[type] = entryList(null));
        for (var i = 0; i < list.length; i++) {
            if (list[i].cb === cb && list[i].capture === capture) return;
        }
        // `passive` (DOM §2.7): such a listener cannot cancel the event.
        // Left out, it is on for `wheel`, `mousewheel` and the touch moves
        // on the window, the document, its root and its body, as in Chrome.
        passive = passive !== undefined ? !!passive
            : PASSIVE_BY_DEFAULT[type] === true && ownerOf(t).isRoot(t);
        var l = listenerEntry(cb, capture, once, passive);
        addEntry(changing(all, type), l);
        if (wheelType(type)) { var owner = ownerOf(t); l.wheel = owner.wheel; countWheel(owner, l, type, 1); }
        if (signal != null && typeof signal.addEventListener === 'function') {
            signal.addEventListener('abort', function () { removeFrom(t, type, cb, capture); }, { once: true });
        }
    };
    // Does `target` have a listener for `type` right now? For the installs
    // that keep a target alive only while something can hear it
    // (web_match_media.js prunes its document list of media query lists).
    HOOKS.hasListener = function (target, type) {
        var all = mapGet(LISTENERS, thisTarget(target)), list = all && all[String(type)];
        return !!(list && list.length > 0);
    };
    EventTarget.prototype.removeEventListener = function (type, cb, opts) {
        type = String(type);
        var t = thisTarget(this), capture = flag(opts, 'capture'), all = mapGet(LISTENERS, t), list = all && all[type];
        if (!list) return;
        for (var i = 0; i < list.length; i++) {
            if (list[i].cb === cb && list[i].capture === capture) {
                list[i].removed = true;
                if (wheelType(type)) countWheel(ownerOf(t), list[i], type, -1);
                removeEntry(changing(all, type), i);
                return;
            }
        }
    };
    // For the engine's own removals, which a page's wrapper does not see.
    var removeFrom = uncurry(EventTarget.prototype.removeEventListener);
    // A listener's exception goes to the engine's error log, not to the
    // dispatcher (as in a browser, where it reaches window.onerror).
    var callNow = uncurry(Function.prototype.call);
    function callListener(t, cb, event) {
        try {
            // The call of install time: a page that replaces
            // Function.prototype.call does not stand between the engine's
            // dispatch and a listener.
            return typeof cb === 'function' ? callNow(cb, t, event) : cb.handleEvent(event);
        } catch (e) {
            try { __rk.reportError(e); } catch (_) {}
        }
    }
    function callOnError(t, h, event) {
        try {
            return callNow(h, t, event.message, event.filename, event.lineno, event.colno, event.error);
        } catch (e) {
            try { __rk.reportError(e); } catch (_) {}
        }
    }
    // An element's on<type> handler (HTML §8.1.8): the value assigned through
    // its `on<type>` IDL attribute (`null` included, which turns the handler
    // off), else its `on<type>` content attribute. The attribute's text is
    // the body of `function (event)`, with the element and its document in
    // scope, compiled on first use and again when the text changes. A body
    // that does not compile is logged once and is no handler. Setting or
    // removing the attribute drops the assigned value: the attribute is the
    // handler again (§8.1.8.1 "event handler content attributes").
    var INLINE = new WeakMap(), ASSIGNED = new WeakMap();
    // `src` as the body of `function (event)`, with `el`'s document and
    // then `el` in scope (§8.1.8.1 "getting the current value of the event
    // handler", the scope chain). `this` is whatever the handler is called
    // on: the element, or the Window for a body handler the Window owns.
    //
    // Known deviation (L2): for a handler the Window owns (`<body onload>`,
    // `<frameset onresize>`), the spec's scope chain is the global only: its
    // "element" is null, so neither the document nor the body is put in
    // scope (§8.1.8.1 steps 10 and 12 apply to an element's handler). This
    // compiles every attribute the same way, with the document and the
    // element in scope, so `<body onload="getElementById(...)">` resolves
    // where the spec would throw. Kept deliberately: nothing on the web
    // depends on the throw, and one compile path is one place to get right.
    function compileHandler(src, el) {
        try {
            // A handler attribute is the document's code, whoever set it:
            // its text first, then the one step that compiles it.
            var body = 'return function (event) { with (__rk_doc) { with (__rk_el) {\n' + src + '\n} } };';
            return __rk.compileDocumentFunction('__rk_doc,__rk_el', body)(el.ownerDocument || {}, el);
        } catch (e) {
            try { __rk.reportError(e); } catch (_) {}
            return null;
        }
    }
    function inlineHandler(t, type) {
        var src = t.getAttribute('on' + type);
        return src === null ? null : inlineFrom(t, type, src);
    }
    // The handler `src` is as `t`'s `on<type>` attribute, compiled once.
    function inlineFrom(t, type, src) {
        var all = mapGet(INLINE, t);
        if (!all) { all = {}; mapSet(INLINE, t, all); }
        var c = all[type];
        if (!c || c.src !== src) c = all[type] = { src: src, fn: compileHandler(src, t) };
        return c.fn;
    }
    // HTML §8.1.8.1 "determine the target of an event handler", for a
    // Window type (WINDOW_HANDLER_TYPES) on an element:
    //   1. not a body or frameset element: the element itself;
    //   3. a body/frameset whose node document is not the active document
    //      (a DOMParser body: no Window): null, so the getter answers null
    //      and the setter does nothing;
    //   4. else the Window: the body's or frameset's node document is the
    //      global document, attached to it or not (`createElement('body')`
    //      forwards too; the spec never asks whether it is THE body element).
    function isBodyOrFrameset(t) {
        // The Window is not a node: asking it for `nodeType` would be named access on the
        // Window, a walk of the whole document per event (STRESS-SPEED).
        if (t === g || t.nodeType !== 1) return false;
        var n = t.localName;
        return n === 'body' || n === 'frameset';
    }
    function windowHandlerTarget(t) {
        return isBodyOrFrameset(t) ? (t.ownerDocument === doc ? g : null) : t;
    }
    // `name` on the Window, its prototypes and EventTarget's, but never named access on the
    // Window (web_named_access.js's WindowProperties, which walks the whole document): an
    // element an id or name picks out is not an event handler. Every event that reaches the
    // Window asks for its `on<type>` (STRESS-SPEED: `ontodo-add` and friends on Speedometer).
    // The helpers of install time: a page that replaces them (or `Function.prototype.call`)
    // does not change what dispatch reads.
    var winProtoOf = Object.getPrototypeOf, winOwnDesc = Object.getOwnPropertyDescriptor;
    var winTag = Function.prototype.bind.bind(Function.prototype.call)(Object.prototype.toString);
    var winBindCall = Function.prototype.bind.bind(Function.prototype.call);
    function windowProperty(name) {
        var W = g.Window, named = W && winProtoOf(W.prototype);
        for (var o = g; o; o = winProtoOf(o)) {
            if (o === named && winTag(o) === '[object WindowProperties]') continue;
            var d = winOwnDesc(o, name);
            if (d) return d.get ? winBindCall(d.get)(g) : d.value;
        }
        return undefined;
    }
    function handlerOf(t, type) {
        if (setHas(PLAIN, t)) return undefined;
        // A body or frameset has no handler of its own for a Window type,
        // assigned or inline: the target is the Window (its handler runs
        // when the event reaches the Window) or nothing.
        if (WINDOW_HANDLER_TYPES[type] && isBodyOrFrameset(t)) return undefined;
        var a = mapGet(ASSIGNED, t);
        if (a && type in a) return a[type];
        if (t === g) return windowProperty('on' + type);
        if (!t[SLOT] || t.nodeType !== 1) return t['on' + type];
        // A type with no accessor (a custom event) is still a data property.
        if (!HANDLER_TYPES[type]) {
            var h = t['on' + type];
            if (h !== undefined) return h;
        }
        return inlineHandler(t, type);
    }
    function attributeChanged(t, name) {
        // The native setAttr/removeAttr lowercases the name for HTML elements
        // (`OnClick` is the `onclick` attribute), so compare the lowercased
        // name here too. Lowercasing unconditionally is fine: SVG's on<type>
        // attributes are lowercase already, so a case-sensitive SVG name
        // either is lowercase or names no handler attribute at all.
        name = String(name);
        // `on` in either case, asked before lowering the name (most names are not handlers).
        var n0 = name[0], n1 = name[1];
        if (name.length > 2 && (n0 === 'o' || n0 === 'O') && (n1 === 'n' || n1 === 'N')) {
            name = name.toLowerCase();
            var type = name.slice(2), a = mapGet(ASSIGNED, t);
            if (a) delete a[type];
            // The body's attribute for a Window type is the Window's
            // handler: it replaces what was assigned to `window.on<type>`.
            // Only the body element's attribute (L1): the Window's getter
            // reads `doc.body`'s attribute lazily, so a detached body's
            // attribute, which the spec would also compile into the
            // Window's handler, is left alone rather than dropping the
            // assigned handler for nothing.
            if (WINDOW_HANDLER_TYPES[type] && t === doc.body && windowHandlerTarget(t) === g) {
                delete WINDOW_ASSIGNED[type];
            }
        }
    }
    // HTML §8.1.8.2 GlobalEventHandlers: `on<type>` is an accessor on
    // HTMLElement.prototype (and SVGElement.prototype), not a data property
    // of each element. The getter answers the assigned value, else the
    // compiled content attribute, else null; the setter keeps a function or
    // object and makes anything else null. Script that wraps the native
    // accessor needs the descriptor to exist: a script-retry shim takes
    // `Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'onerror')` and
    // calls `o.get.call(this)` / `o.set.call(this, fn)` from its own, and
    // without it every later `onerror` read and write on any element threw,
    // which stopped Next's bootstrap and webpack's chunk loader at the first
    // `<script src>` they inserted.
    // No `ontouchstart` and its kind: there is no touch input, and pages take the property for a touch screen
    // (Chrome 148 on a Mac has none either, docs/diagnostics/2026-12-21/touch_tests_cft148.txt).
    var HANDLER_TYPES = Object.create(null);
    ('abort animationcancel animationend animationiteration animationstart auxclick beforeinput ' +
     'beforematch beforetoggle blur cancel canplay canplaythrough change click close contextlost ' +
     'contextmenu contextrestored copy cuechange cut dblclick drag dragend dragenter dragleave ' +
     'dragover dragstart drop durationchange emptied ended error focus formdata gotpointercapture ' +
     'input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart ' +
     'lostpointercapture mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup ' +
     'paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove ' +
     'pointerout pointerover pointerrawupdate pointerup progress ratechange reset resize scroll ' +
     'scrollend securitypolicyviolation seeked seeking select selectionchange selectstart ' +
     'slotchange stalled submit suspend timeupdate toggle transitioncancel transitionend transitionrun transitionstart volumechange ' +
     'waiting wheel').split(' ').forEach(function (type) {
        HANDLER_TYPES[type] = true;
        var desc = {
            configurable: true, enumerable: true,
            get: function () { return elementHandlerGet(this, type); },
            set: function (v) { elementHandlerSet(this, type, v); }
        };
        Object.defineProperty(HTMLElement.prototype, 'on' + type, desc);
        Object.defineProperty(g.SVGElement.prototype, 'on' + type, desc);
    });
    function elementHandlerGet(t, type) {
        var a = mapGet(ASSIGNED, t);
        if (a && type in a) return a[type];
        return t[SLOT] && t.nodeType === 1 ? inlineHandler(t, type) : null;
    }
    function handlerValue(v) {
        return typeof v === 'function' || (typeof v === 'object' && v !== null) ? v : null;
    }
    function elementHandlerSet(t, type, v) {
        if (wheelType(type) && typeof v === 'function') { wheelHandler = true; if (type === 'mousewheel') mousewheelHandler = true; noteWheel(); }
        var a = mapGet(ASSIGNED, t);
        if (!a) { a = Object.create(null); mapSet(ASSIGNED, t, a); }
        a[type] = handlerValue(v);
    }
    // HTML §8.1.8.2.1, event handlers on body and frameset elements: the
    // WindowEventHandlers set (onhashchange, onpopstate, onstorage, ...) and
    // the Window-reflecting set (onload, onresize, onscroll, onerror,
    // onfocus, onblur) on the body element are the Window's handlers. The
    // IDL attributes on HTMLBodyElement.prototype (and the frameset's)
    // forward to `window.on<type>` for any body or frameset of the global
    // document (windowHandlerTarget), and `<body onload="...">` is the
    // Window's `load` handler: compiled from the attribute with the
    // document and the body in scope, the Window as `this`, and run by the
    // Window's `load` dispatch (which is where `load` fires; older pages
    // put their start-up there). A frameset document's body element is its
    // frameset (§3.1.3), so `<frameset onload>` is the same. A body in
    // another document has no Window to forward to: null, no assignment.
    //
    // `window.on<type>` for these types is an accessor on the Window over
    // one slot: the value assigned (through the Window or the body), else
    // the body element's compiled content attribute, else null. Setting or
    // removing the body element's attribute drops the assigned value, as
    // on elements. The Window's dispatch reads `window['on' + type]`, so it
    // sees the slot. The other on<type> on the Window stay data properties.
    var WINDOW_HANDLER_TYPES = Object.create(null), WINDOW_ASSIGNED = Object.create(null);
    ('afterprint beforeprint beforeunload blur error focus hashchange languagechange load message ' +
     'messageerror offline online pagehide pagereveal pageshow pageswap popstate rejectionhandled ' +
     'resize scroll storage unhandledrejection unload').split(' ').forEach(function (type) {
        WINDOW_HANDLER_TYPES[type] = true;
        var name = 'on' + type;
        Object.defineProperty(g, name, {
            configurable: true, enumerable: true,
            get: function () {
                if (type in WINDOW_ASSIGNED) return WINDOW_ASSIGNED[type];
                var body = doc.body;
                return body ? inlineHandler(body, type) : null;
            },
            set: function (v) { WINDOW_ASSIGNED[type] = handlerValue(v); }
        });
        // §8.1.8.2 getter step 2 / setter step 2: a null target answers
        // null and takes no assignment.
        var desc = {
            configurable: true, enumerable: true,
            get: function () {
                var target = windowHandlerTarget(this);
                return target === g ? g[name] : target === null ? null : elementHandlerGet(this, type);
            },
            set: function (v) {
                var target = windowHandlerTarget(this);
                if (target === g) g[name] = v; else if (target !== null) elementHandlerSet(this, type, v);
            }
        };
        Object.defineProperty(g.HTMLBodyElement.prototype, name, desc);
        Object.defineProperty(g.HTMLFrameSetElement.prototype, name, desc);
    });
    function invoke(t, event, phase, capture, at, state) {
        mapSet(EV_CURRENT, event, t);
        mapSet(EV_PHASE, event, phase);
        // A listener sees the target as its own tree sees it: a node inside a
        // shadow tree is the host to a listener outside.
        var pinfo = at === undefined ? undefined : mapGet(PINFO, event);
        if (pinfo) {
            mapSet(EV_TARGET, event, pinfo.tgt[at]);
            if (pinfo.rt0) setRelated(event, pinfo.rt[at]);
        } else if (HOOKS.retarget && state.origin) mapSet(EV_TARGET, event, HOOKS.retarget(state.origin, t));
        var type = evType(event);
        var all = mapGet(LISTENERS, t), list = all && all[type];
        // A replayed `load` (below) reaches only what its record holds.
        var only = ONLY !== null && ONLY.event === event ? ONLY : null;
        // The legacy type, at a target with no listener or handler for the
        // event's own (the user's wheel as `mousewheel`). The engine's
        // event changes type in the type map only, never by assignment.
        var legacy = mapGet(LEGACY_TYPE, event);
        if (legacy && mapHas(EVTYPE, event) && !(list && list.length) && typeof handlerOf(t, type) !== 'function' &&
            ((all && all[legacy] && all[legacy].length) || typeof handlerOf(t, legacy) === 'function')) {
            mapSet(EVTYPE, event, legacy);
            try { invoke(t, event, phase, capture, at, state); } finally { mapSet(EVTYPE, event, type); }
            return;
        }
        if (list) {
            list.heard++;
            try {
                for (var i = 0; i < list.length && !state.stopNow; i++) {
                    var l = list[i];
                    if (l.removed || (capture !== null && l.capture !== capture)) continue;
                    if (only && !setHas(only.entries, l)) continue;
                    if (l.once) removeFrom(t, type, l.cb, l.capture);
                    var passiveBefore = PASSIVE.event;
                    PASSIVE.event = l.passive === true ? event : null;
                    try { callListener(t, l.cb, event); } finally { PASSIVE.event = passiveBefore; }
                }
            } finally { list.heard--; }
        }
        // The on<type> handler runs with the non-capture listeners.
        var h = capture || state.stopNow ? null
            : only ? (t === only.target ? only.handler : null) : handlerOf(t, type);
        if (typeof h !== 'function') return;
        // `window.onerror` (HTML §8.1.8.2, the OnErrorEventHandler): for an
        // ErrorEvent at the Window it is called with the event's message,
        // filename, lineno, colno and error, and `true` back cancels.
        var special = t === g && type === 'error' && PROTOS.ErrorEvent !== undefined && isProto(PROTOS.ErrorEvent, event);
        var back = special ? callOnError(t, h, event) : callListener(t, h, event);
        if (back === (special ? true : false) && setHas(CANCELABLE, event)) {
            if (isRealEvent(event)) setAdd(CANCELED, event); else event.defaultPrevented = true;
        }
    }
    // A node's parent, then document's is window (except for `load`, which
    // never reaches window from a node).
    function eventParent(n, event) {
        if (n === g) return null;
        if (n === doc) return evType(event) === 'load' ? null : g;
        if (!n[SLOT]) return null;
        var p = n.parentNode;
        // A composed event goes on from a shadow root to its host.
        return p || (HOOKS.shadowParent ? HOOKS.shadowParent(n, event) : null);
    }
    // The engine's own relatedTarget field is a plain own property: a listener sees the one its tree
    // sees (DOM §2.9 sets it per node of the path).
    function setRelated(event, v) {
        if (hasOwn(event, 'relatedTarget')) { try { event.relatedTarget = v; } catch (_) {} }
    }
    // DOM §2.9 "dispatch": the event path through shadow trees, one entry per node, from the target
    // out: `tgt` the target a listener there sees, `rt` its relatedTarget, `rootClosed` and
    // `slotClosed` what composedPath() hides. A parent is a node's assigned slot, else its parent;
    // a shadow root's is its host, unless the event is not composed and the root is the target's own.
    // The walk stops at the relatedTarget's retargeting: an event between two nodes of one closed
    // tree never reaches outside it, and an event at a host whose relatedTarget is inside it
    // reaches no listener at all (an empty path).
    function shadowPath(t, event) {
        // Lists, and no array's `push`: what a page put on `Array.prototype` is not asked.
        var SE = HOOKS.shadowEvent, nodes = entryList(null);
        var rt0 = hasOwn(event, 'relatedTarget') ? event.relatedTarget : null;
        if (rt0 !== null && rt0 !== g && rt0 !== doc && !(typeof rt0 === 'object' && rt0[SLOT])) rt0 = null;
        var info = objCreate(null);
        info.tgt = entryList(null); info.rt = entryList(null); info.adj = entryList(null);
        info.rootClosed = entryList(null); info.slotClosed = entryList(null); info.shadowed = entryList(null); info.rt0 = rt0;
        // The parent chain, in one host call; the Window after the document (not for `load`).
        var chain = t === g || t === doc ? null : SE.path(t, !!event.composed);
        if (!chain) return null;
        var n = chain.nodes.length;
        if (chain.nodes[n - 1] === doc && evType(event) !== 'load') {
            addEntry(chain.nodes, g); addEntry(chain.flags, 0); addEntry(chain.ids, -1); addEntry(chain.roots, -1);
        }
        var total = chain.nodes.length;
        var related = rt0 ? HOOKS.retarget(rt0, t) : null;
        if (t === related && t !== rt0) return { nodes: nodes, info: info };
        function add(k, adj, rel, cur) {
            var flags = chain.flags[k];
            addEntry(nodes, chain.nodes[k]); addEntry(info.tgt, cur); addEntry(info.adj, adj); addEntry(info.rt, rel);
            addEntry(info.shadowed, (flags & 16) !== 0); addEntry(info.rootClosed, (flags & 2) !== 0); addEntry(info.slotClosed, (flags & 4) !== 0);
        }
        add(0, t, related, t);
        var cur = t, troot = chain.roots[0], inside = true;
        // Out of the target's own tree: the next node is the host of the tree's root.
        if (total > 1 && (chain.flags[1] & 8) && chain.ids[0] === troot) inside = false;
        for (var k = 1; k < total; k++) {
            var parent = chain.nodes[k];
            var rel = rt0 ? HOOKS.retarget(rt0, parent) : null;
            if (parent === g || inside) add(k, null, rel, cur);
            else if (parent === rel) break;
            else { cur = parent; troot = chain.roots[k]; inside = true; add(k, parent, rel, cur); }
            if (k + 1 < total && (chain.flags[k + 1] & 8) && chain.ids[k] === troot) inside = false;
        }
        return { nodes: nodes, info: info };
    }
    // What a `load` dispatched at `target` right now would call: its own
    // listeners and handler, and the capturing listeners above it (`load`
    // does not bubble and stops at the document). `null` when nothing would
    // hear it. For web_frames.js: Chrome fires a blank frame's `load` inside
    // the frame's insertion; the engine's comes later and is replayed to
    // this record, so what was added, or put in a handler's place, after
    // the insertion does not hear it. `parsed`: the frame was the parser's,
    // and at its insertion only its `onload` attribute could be on it.
    //
    // Read from the engine's own records: the handler as assigned or as the
    // `onload` attribute in the node store, the listener registry, and the
    // node store's parent, in a walk with an end.
    var ONLY = null, LOAD_WALK_MAX = 65536;
    HOOKS.loadSnapshot = function (target, parsed) {
        var t = thisTarget(target), s = t[SLOT], a = parsed ? undefined : mapGet(ASSIGNED, t);
        var snap = objCreate(null), any = false;
        snap.target = t; snap.event = null; snap.handler = null; snap.src = null; snap.entries = new WeakSetNow();
        if (a && 'load' in a) { if (typeof a.load === 'function') snap.handler = a.load; }
        else if (s && s.gen === gen) {
            var src = N.attr(s.gen, s.id, 'onload');
            // Compiled when the `load` is replayed, as a dispatch does.
            if (src !== null) snap.src = src;
        }
        for (var n = t, steps = 0; !parsed && n && n !== g && steps < LOAD_WALK_MAX; steps++) {
            var all = mapGet(LISTENERS, n), list = all && all.load;
            for (var i = 0; list && i < list.length; i++) {
                if (n === t || list[i].capture) { setAdd(snap.entries, list[i]); any = true; }
            }
            n = n === doc || !n[SLOT] ? null : related(n, 'parent');
        }
        return any || snap.src !== null || typeof snap.handler === 'function' ? snap : null;
    };
    // Dispatch `event` at the record's target to what the record holds (a
    // listener removed since is not called).
    HOOKS.loadReplay = function (snap, event) {
        var was = ONLY;
        if (snap.src !== null) { snap.handler = inlineFrom(snap.target, 'load', snap.src); snap.src = null; }
        snap.event = event; ONLY = snap;
        try { return dispatchTo(snap.target, event); } finally { ONLY = was; snap.event = null; }
    };
    // Activation behaviour (DOM §2.9 "dispatch", steps 5 and 11): a click
    // (the user's, `el.click()`, or a MouseEvent script dispatches) checks a
    // checkbox before its listeners run and clicks a label's control after.
    // `activation(target)` is web_forms.js's; it answers the function to
    // call with "was not cancelled" once the listeners have run, or null.
    var activation = null, SYNTHETIC_CLICK = Symbol('rustkit.click');
    function activationFor(t, event) {
        if (!activation || evType(event) !== 'click' || !t[SLOT]) return null;
        if (!event[SYNTHETIC_CLICK] && !isMouseClick(event)) return null;
        return activation(t, event);
    }
    EventTarget.prototype.dispatchEvent = function (event) {
        // An Event: made by one of the Event constructors or by the engine
        // (both stamp it). Anything else, a look-alike or a Proxy of an
        // event included, is a TypeError, as in Chrome.
        if (event == null || typeof event !== 'object' || !setHas(STAMPED, event)) {
            throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': " +
                "parameter 1 is not of type 'Event'.");
        }
        // An event already being dispatched cannot be dispatched again.
        if (setHas(DISPATCHING, event)) {
            throw new DOMException("Failed to execute 'dispatchEvent' on 'EventTarget': The event is already being dispatched.", 'InvalidStateError');
        }
        var t = thisTarget(this), owner = ownerOf(t), path = null, i, pinfo = null;
        if (owner !== OWN) return owner.dispatch(t, event);
        // Only the engine's own event, on its one dispatch, is trusted.
        stamp(event);
        if (setHas(UNDISPATCHED, event)) setDrop(UNDISPATCHED, event); else setDrop(TRUSTED, event);
        if (HOOKS.shadowEvent) {
            var built = shadowPath(t, event);
            if (built) { path = built.nodes; pinfo = built.info; mapSet(PINFO, event, pinfo); }
        }
        if (!pinfo) {
            path = entryList(null);
            for (var n = t; n; n = eventParent(n, event)) addEntry(path, n);
        }
        mapSet(EV_TARGET, event, t);
        var state = stateOf(event);
        state.origin = t;
        state.path = path;
        var activated = path.length ? activationFor(t, event) : null;
        setAdd(DISPATCHING, event);
        try {
            // A host the event reached from inside its shadow tree is a target too (`adj`).
            for (i = path.length - 1; i > 0 && !state.stop; i--) {
                invoke(path[i], event, pinfo && pinfo.adj[i] ? 2 : 1, true, pinfo ? i : undefined, state);
            }
            // At its target a node's capturing listeners are first; window and other targets call theirs in order.
            if (t === g || !OWN.has(t)) { if (path.length && !state.stop) invoke(t, event, 2, null, undefined, state); }
            else {
                if (path.length && !state.stop) invoke(t, event, 2, true, pinfo ? 0 : undefined, state);
                if (path.length && !state.stop) invoke(t, event, 2, false, pinfo ? 0 : undefined, state);
            }
            var bubbles = event.bubbles;
            for (i = 1; i < path.length && !state.stop && (bubbles || pinfo); i++) {
                if (pinfo && pinfo.adj[i]) invoke(path[i], event, 2, false, i, state);
                else if (bubbles) invoke(path[i], event, 3, false, pinfo ? i : undefined, state);
            }
        } finally {
            setDrop(DISPATCHING, event);
            state.stop = state.stopNow = false;
            mapSet(EV_CURRENT, event, null);
            mapSet(EV_PHASE, event, 0);
            // After dispatch the target is the outermost host (the node
            // itself when it is in the document), and there is no path.
            if (pinfo) {
                // The last node with a target of its own: if that target, or its relatedTarget, is in a
                // shadow tree, both read null once the dispatch is over; an event no listener heard has
                // no target.
                var last = -1;
                for (var j = pinfo.adj.length - 1; j >= 0 && last < 0; j--) if (pinfo.adj[j]) last = j;
                var SEnd = HOOKS.shadowEvent;
                if (last < 0) mapSet(EV_TARGET, event, null);
                else if (pinfo.shadowed[last] || (pinfo.rt[last] && SEnd && SEnd.inShadow(pinfo.rt[last]))) {
                    mapSet(EV_TARGET, event, null);
                    if (pinfo.rt0) setRelated(event, null);
                } else mapSet(EV_TARGET, event, pinfo.adj[last]);
                mapSet(PINFO, event, null);
            } else mapSet(EV_TARGET, event, HOOKS.retarget ? HOOKS.retarget(t, g) : t);
            state.origin = null;
            state.path = null;
        }
        // The canceled flag, not a property a listener can redefine; an
        // object that is not an Event keeps its own.
        var canceled = isRealEvent(event) ? setHas(CANCELED, event) : event.defaultPrevented === true;
        if (activated) activated(!canceled);
        return !canceled;
    };
    // The engine's own dispatches go through this, whatever a page has put
    // in place of `dispatchEvent` since.
    var dispatchTo = uncurry(EventTarget.prototype.dispatchEvent);
    __rk.dispatchTo = dispatchTo;
    // An event of the engine's at `target`: trusted, built and dispatched with nothing a page can replace.
    __rk.send = function (target, name, type, init) { return dispatchTo(target, trust(make(name, type, init))); };
    // Promise rejection events (HTML §8.1.7.4 "unhandled promise
    // rejections"). The runtime calls this when a turn's microtasks have
    // run (`JsRuntime::set_rejection_events`): once for each promise
    // rejected with no handler (`unhandledrejection`, cancelable), and once
    // more for one that got its handler after that (`rejectionhandled`).
    // The event is the engine's own: trusted, at the Window, built and
    // dispatched with nothing a page can replace. `false` back means a
    // listener canceled it, which keeps the rejection out of the console.
    __rk.fireRejection = function (type, promise, reason) {
        var init = objCreate(null);
        init.cancelable = type === 'unhandledrejection';
        init.promise = promise;
        init.reason = reason;
        var e = make('PromiseRejectionEvent', type, init);
        trust(e);
        return dispatchTo(g, e);
    };

    // The `error` event for an uncaught exception (HTML §8.1.4.6 "report
    // an exception"). The runtime calls this with the exception before it
    // is reported any further (`JsRuntime::set_error_events`), and with
    // what the event is to say, which the runtime decides from the scripts
    // the engine registered (`JsRuntime::register_script`): the thrown
    // value, the message, the file, line and column. Script errors from
    // another origin are reported without detail, as the HTML standard's
    // muted errors: the value is null, the message "Script error.", no
    // file, no position. Nothing here reads a URL or decides that.
    // The event is the engine's own: trusted, cancelable, at the Window,
    // built and dispatched with nothing a page can replace. `false` back
    // means a listener canceled it, which keeps the exception out of the
    // console.
    __rk.fireError = function (value, message, file, line, column) {
        var init = objCreate(null);
        init.cancelable = true;
        init.message = message;
        init.filename = file;
        init.lineno = line;
        init.colno = column;
        init.error = value;
        var e = make('ErrorEvent', 'error', init);
        trust(e);
        return dispatchTo(g, e);
    };
    // `reportError(e)` (HTML §8.1.4.6): `e` is reported as an uncaught
    // exception is, the `error` event first.
    defineOwn(g, 'reportError', {
        value: function reportError(e) {
            if (arguments.length < 1) {
                throw new TypeError("Failed to execute 'reportError' on 'Window': 1 argument required, but only 0 present.");
            }
            // `true`: reported for the page, by the code that called this.
            __rk.reportError(e, true);
        },
        writable: true, enumerable: true, configurable: true
    });

    function Event(type, init) {
        if (!(this instanceof Event)) {
            throw new TypeError("Failed to construct 'Event': Please use the 'new' operator.");
        }
        if (arguments.length < 1) {
            throw new TypeError("Failed to construct 'Event': 1 argument required, but only 0 present.");
        }
        init = init || {};
        // Own properties, defined (not assigned): what a page puts on the
        // prototypes is never run for them. The type is kept here too, and
        // `cancelable` in a private set (WHL3).
        mapSet(EVTYPE, this, String(type));
        defineOwn(this, 'type', getterDesc(TYPE_GET));
        own(this, 'bubbles', !!init.bubbles);
        setCancelable(this, !!init.cancelable);
        own(this, 'composed', !!init.composed);
        stamp(this);
        // On performance.now()'s clock (ms from the time origin), as Chrome's DOMHighResTimeStamp.
        own(this, 'timeStamp', typeof __rk.perfNow === 'function' ? __rk.perfNow() : Date.now());
    }
    var TYPE_GET = Object.getOwnPropertyDescriptor({ get type() { return mapGet(EVTYPE, this); } }, 'type').get;
    function own(o, k, v) { defineOwn(o, k, { value: v, writable: true, enumerable: true, configurable: true }); }
    // The legacy initializers; they do nothing during dispatch.
    // Re-initialising clears the canceled flag (DOM §2.2 "initialize");
    // during dispatch it does nothing.
    Event.prototype.initEvent = function (type, bubbles, cancelable) {
        if (setHas(DISPATCHING, this)) return;
        if (mapHas(EVTYPE, this)) mapSet(EVTYPE, this, String(type)); else this.type = String(type);
        own(this, 'bubbles', !!bubbles);
        setCancelable(this, !!cancelable);
        setDrop(CANCELED, this);
    };
    function cancel(ev) { if (setHas(CANCELABLE, ev) && PASSIVE.event !== ev) setAdd(CANCELED, ev); }
    // `cancelable` is read-only, as in Chrome for Testing 148 (assignment
    // does nothing; strict code throws).
    Object.defineProperty(Event.prototype, 'cancelable', {
        get: function () { return setHas(CANCELABLE, this); }, enumerable: true, configurable: true
    });
    Event.prototype.preventDefault = function () { cancel(this); };
    // Read-only (no setter: an assignment does nothing, and throws in
    // strict code); the canceled flag above (Chrome for Testing 148).
    Object.defineProperty(Event.prototype, 'defaultPrevented', {
        get: function () { return setHas(CANCELED, this); }, enumerable: true, configurable: true
    });
    // The legacy alias (DOM §2.2): false cancels, as preventDefault() does.
    Object.defineProperty(Event.prototype, 'returnValue', {
        get: function () { return !setHas(CANCELED, this); },
        set: function (v) { if (!v) cancel(this); },
        enumerable: true, configurable: true
    });
    // The nodes the event is going through, target first; empty outside dispatch.
    // DOM §2.2 composedPath(): the path as the current listener may see it. A node inside a closed
    // tree is hidden from a listener outside it (and a closed tree's slot, from the tree it slots into).
    Event.prototype.composedPath = function () {
        var path = stateOf(this).path;
        if (!path) return [];
        var pi = mapGet(PINFO, this);
        if (!pi) return arrayOf(path);
        var current = mapGet(EV_CURRENT, this);
        if (!current || !path.length) return [];
        var inner = entryList(null), out = entryList(null), level = 0, at = 0, idx;
        for (idx = path.length - 1; idx >= 0; idx--) {
            if (pi.rootClosed[idx]) level++;
            if (path[idx] === current) { at = idx; break; }
            if (pi.slotClosed[idx]) level--;
        }
        var now = level, max = level;
        for (idx = at - 1; idx >= 0; idx--) {
            if (pi.rootClosed[idx]) now++;
            if (now <= max) addEntry(inner, path[idx]);
            if (pi.slotClosed[idx]) { now--; if (now < max) max = now; }
        }
        for (idx = inner.length - 1; idx >= 0; idx--) addEntry(out, inner[idx]);
        addEntry(out, current);
        now = level; max = level;
        for (idx = at + 1; idx < path.length; idx++) {
            if (pi.slotClosed[idx]) now++;
            if (now <= max) addEntry(out, path[idx]);
            if (pi.rootClosed[idx]) { now--; if (now < max) max = now; }
        }
        return arrayOf(out);
    };
    Event.prototype.stopPropagation = function () { stateOf(this).stop = true; };
    // DOM §2.2: the legacy alias. Reading it is the stop-propagation flag;
    // setting it true is stopPropagation(), setting it false does nothing.
    Object.defineProperty(Event.prototype, 'cancelBubble', {
        get: function () { return stateOf(this).stop; },
        set: function (v) { if (v) stateOf(this).stop = true; },
        enumerable: true, configurable: true
    });
    Event.prototype.stopImmediatePropagation = function () { var s = stateOf(this); s.stop = s.stopNow = true; };
    getter(Event.prototype, 'srcElement', function () { return this.target; });
    getter(Event.prototype, 'target', function () { return mapHas(EV_TARGET, this) ? mapGet(EV_TARGET, this) : null; });
    getter(Event.prototype, 'currentTarget', function () { return mapHas(EV_CURRENT, this) ? mapGet(EV_CURRENT, this) : null; });
    getter(Event.prototype, 'eventPhase', function () { return mapHas(EV_PHASE, this) ? mapGet(EV_PHASE, this) : 0; });
    Object.defineProperty(Event.prototype, Symbol.toStringTag, { value: 'Event', configurable: true });
    ['NONE', 'CAPTURING_PHASE', 'AT_TARGET', 'BUBBLING_PHASE'].forEach(function (k, i) {
        Event[k] = Event.prototype[k] = i;
    });
    function CustomEvent(type, init) {
        if (!(this instanceof CustomEvent)) {
            throw new TypeError("Failed to construct 'CustomEvent': Please use the 'new' operator.");
        }
        Event.apply(this, arguments);
        this.detail = init && init.detail !== undefined ? init.detail : null;
    }
    CustomEvent.prototype = Object.create(Event.prototype, {
        constructor: { value: CustomEvent, writable: true, configurable: true }
    });
    Object.defineProperty(CustomEvent.prototype, Symbol.toStringTag, { value: 'CustomEvent', configurable: true });
    CustomEvent.prototype.initCustomEvent = function (type, bubbles, cancelable, detail) {
        if (setHas(DISPATCHING, this)) return;
        this.initEvent(type, bubbles, cancelable);
        this.detail = detail === undefined ? null : detail;
    };
    g.Event = Event;
    // Defined by index: no array method of another window's realm runs. The
    // first slot a gone realm left, else a new one (REALM-LEAK-FIX).
    var ownProto = Event.prototype, ownProtoSlot = 0;
    while (ownProtoSlot < EVENT_PROTOS.length && EVENT_PROTOS[ownProtoSlot] !== null) ownProtoSlot++;
    if (ownProtoSlot < EVENT_PROTOS.length) EVENT_PROTOS[ownProtoSlot] = ownProto;
    else fixed(EVENT_PROTOS, ownProtoSlot, ownProto);
    // This realm's document is going away (`DomBindings::drop_child`): its
    // `Event.prototype` leaves the table every realm of the tree shares.
    __rk.dropEventProto = function () {
        if (EVENT_PROTOS[ownProtoSlot] === ownProto) EVENT_PROTOS[ownProtoSlot] = null;
    };
    g.CustomEvent = CustomEvent;
    __rk.keepCtor('Event', Event);
    __rk.keepCtor('CustomEvent', CustomEvent);

    // HTML documents have a distinct interface. Keep the realm's constructor
    // even when a script replaces the writable window property.
    var HTMLDocument = function HTMLDocument() {
        throw new TypeError("Failed to construct 'HTMLDocument': Illegal constructor");
    };
    Object.setPrototypeOf(HTMLDocument, Document);
    Object.setPrototypeOf(HTMLDocument.prototype, Document.prototype);
    Object.defineProperty(HTMLDocument, 'prototype', { writable: false });
    Object.defineProperty(HTMLDocument.prototype, Symbol.toStringTag, { value: 'HTMLDocument', configurable: true });
    Object.defineProperty(g, 'HTMLDocument', { value: HTMLDocument, writable: true, configurable: true });

    // DOMParser (HTML §8.5.1). The XML types go to rustkit-dom's XML parser; their document is an XMLDocument.
    var XMLDocument = function XMLDocument() { throw new TypeError('Illegal constructor'); };
    XMLDocument.prototype = Object.create(Document.prototype, {
        constructor: { value: XMLDocument, writable: true, configurable: true }
    });
    Object.setPrototypeOf(XMLDocument, Document);
    Object.defineProperty(XMLDocument.prototype, Symbol.toStringTag, { value: 'XMLDocument', configurable: true });
    Object.defineProperty(g, 'XMLDocument', { value: XMLDocument, writable: true, configurable: true });
    // `strict` (XMLHttpRequest): null for a text that is not well-formed, not a document that shows the error.
    function parseXml(text, type, strict) {
        var d = create(strict ? 'documentXMLStrict' : 'documentXML', text, 'parseFromString');
        if (d === null) return null;
        anyXml = true;
        xmlTypes.set(d, type);
        Object.setPrototypeOf(d, XMLDocument.prototype);
        var doctype = null;
        for (var c = d.firstChild; c; c = c.nextSibling) if (c.nodeType === 10) doctype = c;
        if (doctype) {
            if (g.DocumentType) Object.setPrototypeOf(doctype, g.DocumentType.prototype);
            fixed(doctype, 'publicId', info(doctype, 'publicId'));
            fixed(doctype, 'systemId', info(doctype, 'systemId'));
        }
        fixed(d, 'contentType', type);
        fixed(d, 'compatMode', 'CSS1Compat');
        fixed(d, 'doctype', doctype);
        return d;
    }
    __rk.parseXml = parseXml;
    var DOMParser = function DOMParser() {
        if (!(this instanceof DOMParser)) {
            throw new TypeError("Failed to construct 'DOMParser': Please use the 'new' operator.");
        }
    };
    DOMParser.prototype.parseFromString = function (str, type) {
        type = String(type);
        if (type === 'text/xml' || type === 'application/xml' ||
            type === 'application/xhtml+xml' || type === 'image/svg+xml') return parseXml(String(str), type, false);
        if (type !== 'text/html') {
            throw new TypeError("Failed to execute 'parseFromString' on 'DOMParser': The provided value '" +
                type + "' is not a valid enum value of type DOMParserSupportedType.");
        }
        var parsed = create('document', String(str), 'parseFromString');
        Object.setPrototypeOf(parsed, HTMLDocument.prototype);
        return parsed;
    };
    Object.defineProperty(DOMParser.prototype, Symbol.toStringTag, { value: 'DOMParser', configurable: true });
    g.DOMParser = DOMParser;
    // HTML §6.4.4 "click()": nothing on a disabled form control; otherwise a
    // synthetic pointer event, which in Chrome for Testing 148 is an
    // untrusted, composed PointerEvent with detail 0, button 0, pointerId -1
    // and an empty pointerType, at 0,0, with the window as its view.
    // `clickElement` is that click: script's `click()`, and the click a
    // label's activation gives its control (trusted when the label's was).
    function clickElement(el, trusted) {
        if (el.disabled === true && /^(button|input|select|textarea|fieldset|optgroup|option)$/.test(el.localName)) return;
        var init = { bubbles: true, cancelable: true, composed: true, view: g, detail: 0, button: 0, buttons: 0,
                     pointerId: -1, pointerType: '' };
        var e = make(__rk.hasCtor('PointerEvent') ? 'PointerEvent' : 'MouseEvent', 'click', init);
        // An own property, defined: no setter on a prototype sees the event.
        fixed(e, SYNTHETIC_CLICK, true);
        if (trusted) trust(e);
        // A link's activation behaviour (HTML §4.6.4): the user's click is
        // followed by the engine, script's own click() here.
        if (dispatchTo(el, e) && __rk.followLink) __rk.followLink(el);
    }
    HTMLElement.prototype.click = function click() { clickElement(this, false); };

    // The global `document` becomes the Document wrapper.
    var doc = g.document;
    Object.setPrototypeOf(doc, HTMLDocument.prototype);
    // DOCUMENT-ACCESSORS-ON-PROTOTYPE: readyState, cookie, referrer, URL,
    // domain and lastModified are accessors on Document.prototype, as in
    // Chrome for Testing 148 (enumerable, configurable; cookie and domain
    // with setters; a getter called on a non-document throws TypeError), not
    // own data properties of `document`. A page that wraps one does
    // Object.getOwnPropertyDescriptor(Document.prototype, name).get.call(document)
    // (Transcend's airgap.js on vimeo): that descriptor was undefined.
    // Each document's values live here; the engine writes them through
    // __rk.setDocState, since a page's assignment to a getter-only docAccessor
    // does nothing (TypeError in strict code), as in Chrome.
    var docStateMap = new WeakMap();
    function docPad2(n) { return (n < 10 ? '0' : '') + n; }
    function docLastModifiedNow() {
        var t = new Date();
        return docPad2(t.getMonth() + 1) + '/' + docPad2(t.getDate()) + '/' + t.getFullYear() + ' ' +
            docPad2(t.getHours()) + ':' + docPad2(t.getMinutes()) + ':' + docPad2(t.getSeconds());
    }
    // A document no engine code set up (DOMParser's, createHTMLDocument's)
    // reads Chrome's defaults: complete, the creator's URL, no referrer.
    function docStateOf(d) {
        // A real document is a host node (slotOf throws 'Illegal
        // invocation' for an object that only inherits the prototype).
        if (!(d instanceof Document)) throw new TypeError('Illegal invocation');
        slotOf(d);
        var st = docStateMap.get(d);
        if (!st) {
            st = { readyState: 'complete', URL: docStateMap.get(doc) ? docStateMap.get(doc).URL : 'about:blank',
                   referrer: '', lastModified: docLastModifiedNow() };
            docStateMap.set(d, st);
        }
        return st;
    }
    docStateMap.set(doc, {
        readyState: Object.prototype.hasOwnProperty.call(doc, 'readyState') ? String(doc.readyState) : 'loading',
        URL: Object.prototype.hasOwnProperty.call(doc, 'URL') ? String(doc.URL) : 'about:blank',
        referrer: Object.prototype.hasOwnProperty.call(doc, 'referrer') ? String(doc.referrer) : '',
        lastModified: docLastModifiedNow()
    });
    ['readyState', 'cookie', 'referrer', 'URL', 'domain', 'lastModified'].forEach(function (k) { delete doc[k]; });
    // The window's effective domain (HTML "document.domain"): the host of
    // the page's URL until script sets a parent domain. Every document of
    // this window reads it, as Chrome's DOMParser and createHTMLDocument
    // documents do.
    var docEffectiveDomain = null;
    function docHostOf(url) {
        var m = /^[a-z][a-z0-9+.-]*:\/\/(?:[^@\/?#]*@)?(\[[^\]]*\]|[^:\/?#]*)/i.exec(url);
        return m ? m[1].toLowerCase() : '';
    }
    var docCookieAccess = null;
    function docAccessor(name, get, set) {
        getter(Document.prototype, name, get, set);
    }
    docAccessor('readyState', function () { return docStateOf(this).readyState; });
    docAccessor('URL', function () { return docStateOf(this).URL; });
    docAccessor('referrer', function () { return docStateOf(this).referrer; });
    docAccessor('lastModified', function () { return docStateOf(this).lastModified; });
    docAccessor('domain', function () {
        docStateOf(this);
        return docEffectiveDomain !== null ? docEffectiveDomain : docHostOf(docStateOf(doc).URL);
    }, function (v) {
        docStateOf(this);
        // HTML "document.domain" setter: a document with no browsing context
        // (DOMParser's, createHTMLDocument's) refuses it, as Chrome 148 does.
        if (this !== doc) {
            throw new DOMException("Failed to set the 'domain' property on 'Document': " +
                "the document has no browsing context.", 'SecurityError');
        }
        var now = docEffectiveDomain !== null ? docEffectiveDomain : docHostOf(docStateOf(doc).URL);
        v = String(v).toLowerCase();
        // A single label is a public suffix ('test', 'com'); Chrome refuses it.
        // Multi-label public suffixes (co.uk) need the public suffix list,
        // which the engine does not carry yet.
        if (v.indexOf('.') < 0) {
            throw new DOMException("Failed to set the 'domain' property on 'Document': '" + v +
                "' is a top-level domain.", 'SecurityError');
        }
        // The current host or a parent of it; anything else is refused.
        if (v === '' || !(v === now || (now.length > v.length && now.slice(-(v.length + 1)) === '.' + v))) {
            throw new DOMException("Failed to set the 'domain' property on 'Document': '" + v +
                "' is not a suffix of '" + now + "'.", 'SecurityError');
        }
        docEffectiveDomain = v;
    });
    // The page's own document reads and writes the cookie jar the engine
    // hands over (__rk.cookieAccess); any other document has no cookies.
    docAccessor('cookie', function () {
        docStateOf(this);
        return this === doc && docCookieAccess ? docCookieAccess.get() : '';
    }, function (v) {
        docStateOf(this);
        if (this === doc && docCookieAccess) docCookieAccess.set(String(v));
    });
    __rk.cookieAccess = function (get, set) { docCookieAccess = { get: get, set: set }; };
    // The engine's writes: `document.readyState = ...` and friends from Rust.
    __rk.setDocState = function (d, name, value) {
        var st = docStateOf(d);
        st[name] = String(value);
        if (name === 'URL') docEffectiveDomain = d === doc ? null : docEffectiveDomain;
    };
    // The stub's own factories would shadow the Rust-backed ones.
    delete doc.createElement;
    delete doc.createTextNode;
    delete doc.createDocumentFragment;
    // Document and window inherit these from EventTarget, so element events
    // bubble up to them and a page that wraps one there hears of both.
    ['addEventListener', 'removeEventListener', 'dispatchEvent'].forEach(function (k) {
        delete doc[k];
        delete g[k];
    });

    // For web_forms.js, which deletes it: the engine is told of a
    // checkedness change, and dispatch is given the activation behaviours.
    g.__rkFormInternals = {
        noteChecked: function (el, v) {
            var s = currentSlot(el);
            if (s) N.checked(s.gen, s.id, v);
        },
        noteIndeterminate: function (el, v) {
            var s = currentSlot(el);
            if (s) N.indeterminate(s.gen, s.id, !!v);
        },
        noteSubmit: function (form, submitter) {
            var s = currentSlot(form), b = currentSlot(submitter);
            if (s) N.submit(s.gen, s.id, b ? b.id : null);
        },
        // The DOM's form generation: equal readings mean no form control could
        // have joined or left a form in between.
        formGen: function (el) {
            var s = currentSlot(el);
            return s ? N.info(s.gen, s.id, 'formGen') : null;
        },
        anyFormAttr: function (el) {
            var s = currentSlot(el);
            return s ? N.info(s.gen, s.id, 'anyFormAttr') : null;
        },
        setActivation: function (f) { activation = f; },
        // The engine's own click, reset and dispatch, for the activation
        // behaviours: never the page-visible methods of those names.
        click: clickElement,
        reset: resetForm,
        dispatch: function (target, event) { return dispatchTo(target, event); },
        setImplicitSubmit: function (f) { implicitSubmit = f; },
        setPickOption: function (f) { pickOption = f; }
    };
    // For web_validity.js, which deletes it.
    g.__rkValidityInternals = {
        dispatch: function (target, event) { return dispatchTo(target, event); },
        value: function (el) { return controlValue(el); },
        // Whether the user's typing, not script or the markup, last made the control's value.
        userEdited: function (el) {
            var s = currentSlot(el);
            return !!s && N.userEdited(s.gen, s.id) === true;
        },
        // Show `message`, and `hint` under it, at the control.
        report: function (el, message, hint) {
            var s = currentSlot(el);
            if (s) N.reportValidity(s.gen, s.id, String(message), String(hint || ''));
        }
    };
    // window.stop(): drops the navigations script has asked for and stops the load (the engine
    // takes the flag). The script goes on running. Defined over web_platform.js's no-op.
    Object.defineProperty(g, 'stop', { value: function stop() {
        N.stop();
        // Chrome 148: the document is complete inside the stopping script, and readystatechange
        // fires for it, from a classic parser script as from a deferred or module one (c19, c20).
        if (doc.readyState !== 'complete') {
            __rk.setDocState(doc, 'readyState', 'complete');
            __rk.fire('document', 'readystatechange');
        }
        // What is in flight is aborted, after this script: a fetch rejects with a TypeError, an
        // XHR fires abort. What the page starts afterwards is not touched.
        var mark = __rk.net && __rk.net.mark ? __rk.net.mark() : 0;
        Promise.resolve().then(function () { if (__rk.net && __rk.net.stopAll) __rk.net.stopAll(mark); });
    }, writable: true, configurable: true, enumerable: true });
    // For web_history.js, which deletes it: script asks for a navigation.
    g.__rkNavInternals = { navigate: function (url, replace, kind, policy) { N.navigate(String(url), !!replace, String(kind || 'assign'), String(policy || '')); } };
    // For web_scripts.js, which deletes it: a script element to fetch and run.
    g.__rkScriptInternals = {
        fetch: function (el, url, inOrder) {
            var s = currentSlot(el);
            var co = el.getAttribute ? el.getAttribute('crossorigin') : null;
            var integrity = el.getAttribute ? el.getAttribute('integrity') : null;
            if (s) N.insertedScript(s.id, String(url), !!inOrder, co === null ? null : String(co), integrity === null ? null : String(integrity));
        },
        // What to `import()` for a module script element: its `src`, which no import map changes, held to its
        // `integrity` attribute (null when it has none).
        moduleScript: function (url, integrity) { return N.moduleScript(String(url), integrity === null ? null : String(integrity)); },
        // `document.currentScript` while an inserted inline script runs;
        // answers what it was.
        current: function (el) { var was = currentScript; currentScript = el; return was; }
    };
    // web_cssom.js publishes constructed-sheet text through this. The
    // wrapper's slot is private to this closure.
    __rk.setAdoptedStyles = function (node, json) {
        var s = currentSlot(node);
        if (!s) return;
        N.setAdopted(s.gen, s.id, String(json));
    };
    // web_cssom.js: CSS.registerProperty(); '' or the DOMException name.
    __rk.registerProperty = function (name, syntax, inherits, initial) {
        return N.registerProperty(name, syntax, inherits, initial);
    };
    // web_cssom.js: a <style>'s sheet.disabled, for the sheet it owns now.
    __rk.setSheetDisabled = function (node, on) {
        var s = currentSlot(node);
        if (!s) return;
        N.setSheetDisabled(s.gen, s.id, !!on);
    };
    // web_net_bridge.js: the document's <meta name=referrer> policy (the Document node's
    // `metaReferrer`), '' when none was set or `doc` is another document's.
    __rk.metaReferrerPolicy = function (doc) {
        var s = currentSlot(doc);
        if (!s) return '';
        var p = N.info(s.gen, s.id, 'metaReferrer');
        return typeof p === 'string' ? p : '';
    };
    // web_cssom.js: which sheet a <style> owns now (a number that changes
    // when its children change or it moves); -1 for a node of another
    // document.
    __rk.sheetGeneration = function (node) {
        var s = currentSlot(node);
        if (!s) return -1;
        return N.info(s.gen, s.id, 'sheetGen');
    };
    // web_cssom.js: a <link rel=stylesheet>'s loaded sheet. Without `text`:
    // a number that changes when the sheet does, 0 while it has none. With
    // `text`: the sheet's text, or null when it is another origin's.
    __rk.linkSheet = function (node, text) {
        var s = currentSlot(node);
        if (!s) return text ? null : 0;
        return N.info(s.gen, s.id, text ? 'linkSheetText' : 'linkSheet');
    };

    // For dom/editing.js, which deletes it.
    g.__rkEditInternals = {
        wrap: wrap, slotOf: slotOf, gen: function () { return gen; },
        selectionOf: function (el) { return selectionOf(el); },
        setEngineSelection: function (f) { engineSelection = f; },
        setSelection: function (el, start, end, dir) {
            var s = selectionOf(el);
            s.start = start; s.end = end; s.dir = dir;
        }
    };

    // For node_apis.js, which runs next and deletes it.
    g.__rkNodeInternals = {
        wrap: wrap, slotOf: slotOf, gen: function () { return gen; },
        local: function (id) { return N.info(gen, id, 'local'); },
        setFragmentProto: function (f) { fragmentProto = f; },
        setSvgProtos: function (protos, baseSvg) { svgProtos = protos; svgElemProto = baseSvg; }
    };

    __rk.domReset = function (newGen) {
        gen = newGen;
        cache = objCreate(null);
        TOKENS = objCreate(null);
        tokCount = 0;
        var root = N.root(gen, 'document');
        var desc = objCreate(null);
        desc.value = slotRecord(root, 9); desc.configurable = true;
        defineOwn(doc, SLOT, desc);
        if (typeof root === 'number') cache[root] = doc;
    };
    __rk.domReset(0);
})(globalThis);
