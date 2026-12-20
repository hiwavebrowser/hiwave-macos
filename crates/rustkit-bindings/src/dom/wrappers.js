
(function (g) {
    var N = {
        root: __rustkit_dom_root, byId: __rustkit_dom_by_id,
        collect: __rustkit_dom_collect, info: __rustkit_dom_info,
        attr: __rustkit_dom_attr, mutate: __rustkit_dom_mutate,
        write: __rustkit_dom_write, matches: __rustkit_dom_matches,
        value: __rustkit_dom_value, resolve: __rustkit_dom_resolve,
        checked: __rustkit_dom_checked, indeterminate: __rustkit_dom_indeterminate, submit: __rustkit_dom_submit,
        navigate: __rustkit_dom_navigate, stop: __rustkit_dom_stop, insertedScript: __rustkit_dom_inserted_script,
        hit: __rustkit_dom_hit, svgHit: __rustkit_dom_svg_hit, noteWheel: __rustkit_dom_note_wheel,
        wheelAttribute: __rustkit_dom_wheel_attribute,
        rangeTextRects: __rustkit_dom_range_text_rects, setAdopted: __rustkit_dom_set_adopted,
        setSheetDisabled: __rustkit_dom_set_sheet_disabled,
        registerProperty: __rustkit_dom_register_property,
        scrollElement: __rustkit_dom_scroll_element,
        animate: __rustkit_dom_animate, cssAnimations: __rustkit_dom_css_animations,
        cssControl: __rustkit_dom_css_control, animated: __rustkit_dom_animated,
        styleRead: __rustkit_style_read, styleWrite: __rustkit_style_write,
        handle: __rustkit_dom_handle, sweep: __rustkit_dom_sweep,
        treeRoot: __rustkit_dom_tree_root, noteDetached: __rustkit_dom_note_detached
    };
    delete g.__rustkit_style_read;
    delete g.__rustkit_style_write;
    ['root', 'by_id', 'collect', 'info', 'attr', 'mutate', 'write', 'matches', 'value', 'resolve', 'checked', 'indeterminate', 'submit', 'navigate', 'stop',
        'inserted_script', 'hit', 'svg_hit', 'note_wheel', 'wheel_attribute', 'range_text_rects', 'set_adopted', 'set_sheet_disabled', 'register_property', 'scroll_element', 'animate', 'css_animations', 'css_control', 'animated',
        'handle', 'sweep', 'tree_root', 'note_detached'].forEach(function (n) {
        delete g['__rustkit_dom_' + n];
    });
    // The DOM's dirty flag (a native registered as a global), for
    // web_observers_live.js.
    __rk.domDirty = g.__rustkit_dom_dirty;
    __rk.parseColor = g.__rustkit_parse_color;
    delete g.__rustkit_parse_color;
    // The frame tree's top window as the engine knows it: this window,
    // until it is attached as a frame (`DomBindings::attach_frame`).
    __rk.realTop = g;
    delete g.__rustkit_dom_dirty;

    // Which events the engine made (DOM §2.2 `isTrusted`). The sets are
    // this closure's and are read with methods taken now, before any page
    // script: a page cannot add to them, and replacing `WeakSet.prototype.has`
    // or `Object.defineProperty` afterwards changes nothing here.
    var uncurry = Function.prototype.bind.bind(Function.prototype.call);
    // The constructor of install time too, for a set made later.
    var WeakSetNow = WeakSet;
    var setAdd = uncurry(WeakSet.prototype.add), setHas = uncurry(WeakSet.prototype.has),
        setDrop = uncurry(WeakSet.prototype['delete']);
    var defineOwn = Object.defineProperty;
    // The documents of a frame tree share these (`__rk.shared` is
    // one object for every realm of the runtime): an event made in one
    // window and dispatched in another is stamped once, and reads the same.
    var SHARED = __rk.shared;
    var TRUSTED = SHARED.trusted || (SHARED.trusted = new WeakSet()),
        UNDISPATCHED = SHARED.undispatched || (SHARED.undispatched = new WeakSet()),
        STAMPED = SHARED.stamped || (SHARED.stamped = new WeakSet());
    var TRUST_GET = SHARED.trustGet || (SHARED.trustGet =
        Object.getOwnPropertyDescriptor({ get isTrusted() { return setHas(TRUSTED, this); } }, 'isTrusted').get);
    // Which events are cancelled (DOM §2.2 "canceled flag"). Held here, so
    // `defaultPrevented` is read-only and only `preventDefault()` (or
    // `returnValue = false`, or an on<type> handler returning false) by a
    // listener that may cancel sets it: a passive listener cannot. Shared
    // by the frame tree, as the trust sets are: an event cancelled in one
    // window reads cancelled in the window that made it.
    var CANCELED = SHARED.canceled || (SHARED.canceled = new WeakSet());
    // Whether an event may be cancelled (WHL3): shared the same way, so
    // `cancelable` reads the same in every window of the frame tree. (The
    // slot's name is not an event member's name.)
    var CANCELABLE = SHARED.cancelables || (SHARED.cancelables = new WeakSet());
    function setCancelable(ev, on) { if (on) setAdd(CANCELABLE, ev); else setDrop(CANCELABLE, ev); }
    // A real event is one whose prototype chain holds the `Event.prototype`
    // of some window of the frame tree, not only this one's: an event made
    // in a frame and dispatched here keeps the canceled flag, not a
    // `defaultPrevented` property. Each realm adds its own prototype when
    // its `Event` is defined (below), and a frame's realm takes its own out
    // when the frame goes (`dropEventProto`; REALM-LEAK-FIX: the shared
    // table held every dropped frame's realm alive). A gone realm's slot is
    // null until a new realm takes it.
    var isProto = uncurry(Object.prototype.isPrototypeOf);
    var EVENT_PROTOS = SHARED.eventProtos || (SHARED.eventProtos = []);
    function isRealEvent(ev) {
        for (var k = 0; k < EVENT_PROTOS.length; k++) {
            var proto = EVENT_PROTOS[k];
            if (proto !== null && isProto(proto, ev)) return true;
        }
        return false;
    }
    // Give an event object its `isTrusted`: an own accessor with no setter
    // that cannot be redefined ([LegacyUnforgeable]). Throws a TypeError
    // for an object that will not take it.
    function stamp(ev) {
        if (setHas(STAMPED, ev)) return;
        defineOwn(ev, 'isTrusted', getterDesc(TRUST_GET));
        setAdd(STAMPED, ev);
    }
    // The engine made this event. It reads trusted through its one
    // dispatch, the next `dispatchEvent` of it; one dispatched again (by
    // a page that kept it) is not trusted any more.
    //
    // Only an event this code just made with a constructor kept at install
    // (`make`) can be trusted, and once: whatever a page has put on the
    // window since never builds an event the engine marks.
    //
    // The constructors and prototypes are each window's own (an event is
    // built on the prototype of the window that makes it). What is kept
    // about an event is the frame tree's, as the trust sets are: one
    // window makes an event, another may dispatch it, and a listener may
    // reach it through either window's prototypes; all of them read and
    // write the one record.
    var CTORS = Object.create(null), MADE = SHARED.made || (SHARED.made = new WeakSet());
    // The engine builds its events with nothing a page can reach: these
    // built-ins are taken now, and every descriptor has no prototype.
    var objCreate = Object.create, hasOwn = uncurry(Object.prototype.hasOwnProperty), isArray = Array.isArray, dateNow = Date.now;
    var setProto = Object.setPrototypeOf, mathMax = Math.max, mathRound = Math.round, mathAbs = Math.abs;
    // What describes an engine event (the embedder's literal) inherits
    // from nothing before the engine reads or writes a field of it.
    function bare(o) { return setProto(o, null); }
    // An event's dispatch state under the engine's own keys: own
    // properties of an engine event from the start (`make`). The keys are
    // the frame tree's, like the event state above: an event stopped
    // through one window's prototype is stopped in another's dispatch,
    // and its path reads the same through either.
    var STOP = SHARED.stop || (SHARED.stop = Symbol('rustkit.stop')),
        STOP_NOW = SHARED.stopNow || (SHARED.stopNow = Symbol('rustkit.stopNow'));
    var ORIGIN = SHARED.origin || (SHARED.origin = Symbol('rustkit.origin')),
        PATH = SHARED.path || (SHARED.path = Symbol('rustkit.path'));
    function getterDesc(get) {
        var d = objCreate(null);
        d.get = get; d.set = undefined; d.enumerable = true; d.configurable = false;
        return d;
    }
    function fixed(o, k, v) {
        var d = objCreate(null);
        d.value = v; d.writable = true; d.enumerable = true; d.configurable = false;
        defineOwn(o, k, d);
    }
    // What the engine adds to its event past the interface's fields (a
    // point's page and offset coordinates), defined as the fields are.
    function extra(ev, at) {
        for (var k in at) {
            if (!hasOwn(at, k)) continue;
            if (hasOwn(ev, k)) { fixed(ev, k, at[k]); continue; }
            var d = objCreate(null);
            d.value = at[k]; d.writable = false; d.enumerable = true; d.configurable = true;
            defineOwn(ev, k, d);
        }
    }
    // This window becomes a frame's (`DomBindings::attach_frame`): its
    // `parent`, the frame tree's `top` and its `frameElement`, defined with
    // the built-ins of install whatever the frame's page has done since.
    __rk.becomeFrame = function (up, top, el) {
        function own(name, value, writable) {
            var d = objCreate(null);
            d.value = value; d.writable = writable; d.enumerable = true; d.configurable = true;
            defineOwn(g, name, d);
        }
        own('parent', up, true);
        own('top', top, false);
        own('frameElement', el, false);
        __rk.realTop = top;
        // A frame's document has open/write/close (JETSTREAM-IFRAME-SYNC).
        if (__rk.installFrameWrite) __rk.installFrameWrite(el);
    };
    // An interface's own fields (`[name, default]` pairs), its parent and
    // a finishing step (a direct call; WheelEvent's legacy deltas).
    var FIELDS = Object.create(null), PARENT = Object.create(null), FINISH = Object.create(null);
    // The install scripts give the engine its constructors here (host
    // object only; the last one an install script gives wins).
    var PROTOS = Object.create(null), EVTYPE = SHARED.evType || (SHARED.evType = new WeakMap()),
        KIND = SHARED.kind || (SHARED.kind = new WeakMap());
    // An event's dispatch state, private: `target`, `currentTarget` and
    // `eventPhase` are read-only getters over these (as in Chrome), and an
    // event being dispatched is in DISPATCHING, which the initializers
    // check. Shared by the frame tree: an event in flight in one window
    // is in flight for every window's `initEvent` and `dispatchEvent`, and
    // its target reads the same through every window's `Event.prototype`.
    var EV_TARGET = SHARED.evTarget || (SHARED.evTarget = new WeakMap()),
        EV_CURRENT = SHARED.evCurrent || (SHARED.evCurrent = new WeakMap()),
        EV_PHASE = SHARED.evPhase || (SHARED.evPhase = new WeakMap()),
        DISPATCHING = SHARED.dispatching || (SHARED.dispatching = new WeakSet()),
        // The path of a dispatch that crossed a shadow tree: each node's shadow-adjusted target,
        // relatedTarget and closed-tree flags (DOM §2.9), what composedPath() and each listener read.
        PINFO = SHARED.pinfo || (SHARED.pinfo = new WeakMap());
    __rk.isDispatching = function (e) { return setHas(DISPATCHING, e); };
    var mapGet = uncurry(WeakMap.prototype.get), mapSet = uncurry(WeakMap.prototype.set), mapHas = uncurry(WeakMap.prototype.has);
    __rk.keepCtor = function (name, C, parent, fields) {
        if (typeof C !== 'function') return;
        CTORS[name] = C;
        PROTOS[name] = C.prototype;
        if (typeof parent === 'string') { PARENT[name] = parent; FIELDS[name] = fields || []; }
        // An interface's prototype cannot be replaced (Web IDL).
        try { defineOwn(C, 'prototype', { writable: false }); } catch (_) {}
    };
    // An event's type as its constructor or initEvent set it: what dispatch
    // and activation read, whatever a page defines on the prototypes.
    // An engine event is always in the map; only a page's own event, which
    // is never trusted, falls back to its `type`.
    function evType(e) { return mapHas(EVTYPE, e) ? mapGet(EVTYPE, e) : e.type; }
    __rk.keepFinish = function (name, fn) { if (typeof fn === 'function') FINISH[name] = fn; };
    // A click made by the engine as a mouse or pointer event, or made by
    // script with the MouseEvent of install time.
    function isMouseClick(e) {
        var k = mapGet(KIND, e);
        if (k !== undefined) return k === 'MouseEvent' || k === 'PointerEvent';
        return !!PROTOS.MouseEvent && isProto(PROTOS.MouseEvent, e);
    }
    __rk.hasCtor = function (name) { return typeof CTORS[name] === 'function'; };
    // The engine's event: an object of the interface's prototype with
    // every field an own, non-configurable property, built here and
    // nowhere else (no constructor, no call through a built-in a page can
    // replace). `init` is the engine's own object literal.
    function make(name, type, init) {
        if (!PROTOS[name] || (name !== 'Event' && !FIELDS[name])) name = 'Event';
        var i = init || objCreate(null);
        function arg(k) { return hasOwn(i, k) ? i[k] : undefined; }
        var ev = objCreate(PROTOS[name]);
        mapSet(EVTYPE, ev, '' + type);
        defineOwn(ev, 'type', getterDesc(TYPE_GET));
        fixed(ev, 'bubbles', !!arg('bubbles'));
        setCancelable(ev, !!arg('cancelable'));
        fixed(ev, 'composed', !!arg('composed'));
        stamp(ev);
        // On performance.now()'s clock, the page clock (`__rk.perfNow`, out of page script's reach).
        fixed(ev, 'timeStamp', typeof __rk.perfNow === 'function' ? __rk.perfNow() : dateNow());
        fixed(ev, ORIGIN, null); fixed(ev, PATH, null);
        fixed(ev, STOP, false); fixed(ev, STOP_NOW, false);
        // The fields, the root interface's first.
        var chain = objCreate(null), depth = 0, n;
        for (n = name; n !== 'Event' && FIELDS[n]; n = PARENT[n]) chain[depth++] = n;
        while (depth > 0) {
            var fields = FIELDS[chain[--depth]];
            for (var j = 0; j < fields.length; j++) {
                var f = fields[j], v = arg(f[0]);
                fixed(ev, f[0], v === undefined ? (isArray(f[1]) ? [] : f[1]) : v);
            }
        }
        var finish = FINISH[name];
        if (finish) finish(ev, i);
        mapSet(KIND, ev, name);
        setAdd(MADE, ev);
        return ev;
    }
    __rk.make = make;
    function trust(ev) {
        if (!setHas(MADE, ev) || !mapHas(EVTYPE, ev)) throw new TypeError('not an engine-made event');
        setDrop(MADE, ev);
        stamp(ev);
        setAdd(TRUSTED, ev);
        setAdd(UNDISPATCHED, ev);
        return ev;
    }
    // For the embedder's other scripts, which hold the host object.
    __rk.trust = trust;
    // A field the user edited (it commits with `change` when it loses the
    // focus): kept here, not as a property of the element.
    var EDITED = new WeakSet();
    __rk.markEdited = function (el) { setAdd(EDITED, el); };
    __rk.takeEdited = function (el) { var was = setHas(EDITED, el); if (was) setDrop(EDITED, el); return was; };

    if (typeof g.DOMException !== 'function') {
        g.DOMException = function DOMException(message, name) {
            if (!(this instanceof DOMException)) illegal();
            this.message = message === undefined ? '' : String(message);
            this.name = name === undefined ? 'Error' : String(name);
        };
        // The legacy `code` of the named errors (DOMException.code), as Chrome reports them.
        var DOM_CODES = { IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5,
            NoModificationAllowedError: 7, NotFoundError: 8, NotSupportedError: 9, InUseAttributeError: 10,
            InvalidStateError: 11, SyntaxError: 12, InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15,
            TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20, URLMismatchError: 21,
            QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25 };
        Object.setPrototypeOf(DOM_CODES, null);
        g.DOMException.prototype = Object.create(Error.prototype, {
            constructor: { value: g.DOMException, writable: true, configurable: true },
            code: { get: function () { return DOM_CODES[this.name] || 0; }, configurable: true, enumerable: true }
        });
    }
    var DOMException = g.DOMException;

    var SLOT = Symbol('rustkit.node');
    // The record behind a wrapper: engine-owned, so it inherits nothing (a page's Object.prototype
    // cannot answer for a field it does not have). Fields: id, gen, and the children caches.
    function slotRecord(id, t) { var r = objCreate(null); r.id = id; r.gen = gen; r.tok = null; r.t = t; return r; }
    // Hooks web_shadow.js fills in so that events and tree queries can cross
    // a shadow boundary: `shadowParent(root, event)` is the host a composed
    // event goes on to from a shadow root, `retarget(target, against)` the
    // target as seen from another node's tree, `hostOf(root)` a shadow
    // root's host (or null for any other node). `mutation` is the
    // MutationObserver's (web_mutation_observer.js): set from the first
    // observe(), it sees every write below before it happens and gets back
    // what to record once it has. `scripts` is web_scripts.js's: it hears of
    // each element script creates, each insert before it happens (and gets
    // back what to run once it has), and each write to a node's own data.
    // It inherits from nothing and owns every hook from the start, so a
    // hook nobody installed reads as its own `undefined`.
    var HOOKS = objCreate(null);
    // Counts every tree and data write (attributes and character data included), whether or not a
    // MutationObserver is watching: web_xpath.js's iterators compare it, as Blink compares its DOM tree version.
    var domVersion = 0;
    HOOKS.version = function () { return domVersion; };
    HOOKS.shadowEvent = HOOKS.shadowParent = HOOKS.retarget = HOOKS.hostOf = HOOKS.mutation = HOOKS.scripts = undefined;
    HOOKS.windowNamed = HOOKS.hasListener = HOOKS.loadSnapshot = HOOKS.loadReplay = HOOKS.nodeId = HOOKS.byTag = HOOKS.hasMatcher = HOOKS.frames = HOOKS.attrs = HOOKS.watched = undefined;
    HOOKS.promote = undefined;
    // On the host object, for the embedder's other scripts.
    __rk.domHooks = HOOKS;
    var gen = 0;
    // For web_frames.js (installed only with nested browsing contexts on):
    // the node id of a wrapper of this document, or -1.
    HOOKS.nodeId = function (el) {
        var s = el != null ? el[SLOT] : undefined;
        return s && s.gen === gen ? s.id : -1;
    };
    // The wrappers by node id. An object with index keys, not a Map: Boa reads, writes and
    // deletes an index property without a call, where each `Map` method is a native call.
    var cache = objCreate(null);
    // DOM-NODE-TABLE. A wrapper keeps its node: it is itself a native handle (`N.handle` with its
    // prototype). `cache` holds the wrappers of nodes in the document (and of detached trees not
    // yet swept, or held from Rust) strongly. A detached tree only script holds has its wrappers
    // in a token instead: the token holds a handle on the tree's root and every wrapper of the
    // tree, each wrapper holds the token (`rec.tok`), and `TOKENS` holds the token weakly, by
    // root id. The tree then lives while script can reach any of its wrappers, and goes as one
    // when it cannot (Chrome's lifetime for a detached tree). The sweep's move is native
    // (`N.sweep`); a wrapper in a token is found through its tree's root (`tokenOf`).
    var TOKENS = objCreate(null), tokCount = 0;
    var WeakRefCtor = g.WeakRef, wrDeref = uncurry(g.WeakRef.prototype.deref);
    // The live token of the detached tree rooted at `root`, or null (a dead one's entry goes).
    function tokenAt(root) {
        var r = TOKENS[root];
        if (!r) return null;
        var t = wrDeref(r);
        if (!t) { delete TOKENS[root]; tokCount--; }
        return t || null;
    }
    // The wrapper of node `id` in token `t`, or null. The index is built on the first lookup:
    // most swept trees are never looked into again.
    function tokenFind(t, id) {
        if (!t.byId) {
            t.byId = objCreate(null);
            for (var i = 0; i < t.n; i++) {
                var r = t.ws[i][SLOT];
                if (r.tok === t) t.byId[r.id] = t.ws[i];
            }
        }
        return t.byId[id] || null;
    }
    // The live token of the detached tree node `id` is in, or null. Asks for the tree's root only
    // while some token may live.
    function tokenOf(id) {
        if (!tokCount) return null;
        var root = N.treeRoot(gen, id);
        return root >= 0 ? tokenAt(root) : null;
    }
    // Put a token's wrappers back in `cache` and look at its tree again at the next sweep: done
    // before any tree write that involves a node of the tree, so a tree that goes back in the
    // document (or is changed) is never held weakly while it is in it.
    function promote(o) {
        var rec = o != null ? o[SLOT] : undefined, t = rec && rec.gen === gen && rec.tok;
        if (!t) return;
        for (var i = 0; i < t.n; i++) {
            var r = t.ws[i][SLOT];
            if (r.tok === t) { r.tok = null; cache[r.id] = t.ws[i]; }
        }
        if (tokenAt(t.root) === t) { delete TOKENS[t.root]; tokCount--; }
        N.noteDetached(gen, t.root);
    }
    // For web_shadow.js: attachShadow taking over a declarative root clears its children natively.
    HOOKS.promote = promote;
    __rk.sweepNodes = function () {
        var made = N.sweep(gen, cache, TOKENS, SLOT, tokenAt);
        if (!made) return;
        for (var i = 0; i < made.length; i += 2) {
            if (!TOKENS[made[i]]) tokCount++;
            TOKENS[made[i]] = new WeakRefCtor(made[i + 1]);
        }
    };

    function illegal() { throw new TypeError('Illegal constructor'); }
    // The node interfaces script may construct (DOM §4.5, §4.7, §4.10,
    // §4.14): their factories, filled in below with the document methods.
    // Every other interface here throws. A subclass's instance gets its
    // own prototype.
    var MAKE = objCreate(null);
    function iface(name, parent) {
        var ctor = function () {
            var make = MAKE[name];
            if (!make) illegal();
            if (!new.target) {
                throw new TypeError("Failed to construct '" + name + "': Please use the 'new' operator, " +
                    "this DOM object constructor cannot be called as a function.");
            }
            var made = make.apply(null, arguments);
            if (new.target !== ctor) Object.setPrototypeOf(made, new.target.prototype);
            return made;
        };
        Object.defineProperty(ctor, 'name', { value: name });
        if (parent) Object.setPrototypeOf(ctor.prototype, parent.prototype);
        Object.defineProperty(ctor.prototype, Symbol.toStringTag, { value: name });
        g[name] = ctor;
        return ctor;
    }
    // EventTarget is the one interface of this family script may construct
    // (DOM §2.7), on its own or as the base of a class. PLAIN holds the
    // objects made that way: they have no on<type> handler attributes.
    var PLAIN = new WeakSet();
    var EventTarget = function EventTarget() {
        if (!new.target) {
            throw new TypeError("Failed to construct 'EventTarget': Please use the 'new' operator, " +
                "this DOM object constructor cannot be called as a function.");
        }
        PLAIN.add(this);
    };
    Object.defineProperty(EventTarget.prototype, Symbol.toStringTag, { value: 'EventTarget' });
    g.EventTarget = EventTarget;
    var Node = iface('Node', EventTarget);
    var Document = iface('Document', Node);
    var CharacterData = iface('CharacterData', Node);
    var Text = iface('Text', CharacterData);
    var Comment = iface('Comment', CharacterData);
    var Element = iface('Element', Node);
    var HTMLElement = iface('HTMLElement', Element);
    var HTMLInputElement = iface('HTMLInputElement', HTMLElement);
    var HTMLTextAreaElement = iface('HTMLTextAreaElement', HTMLElement);
    var HTMLFormElement = iface('HTMLFormElement', HTMLElement);
    var HTMLScriptElement = iface('HTMLScriptElement', HTMLElement);
    // No prototype: a tag name is page text, and `constructor` or `toString` must not find a member.
    var elementProtos = objCreate(null);
    elementProtos.input = HTMLInputElement.prototype;
    elementProtos.textarea = HTMLTextAreaElement.prototype;
    elementProtos.form = HTMLFormElement.prototype;
    elementProtos.script = HTMLScriptElement.prototype;
    // The rest of the HTML element interfaces (HTML §4), so `el instanceof
    // HTMLAnchorElement` and `typeof HTMLImageElement` work on real nodes.
    // Tags without an interface of their own stay plain HTMLElement.
    (function () {
        var HTMLMediaElement = iface('HTMLMediaElement', HTMLElement);
        var byTag = {
            a: 'HTMLAnchorElement', area: 'HTMLAreaElement', audio: 'HTMLAudioElement', base: 'HTMLBaseElement',
            body: 'HTMLBodyElement', br: 'HTMLBRElement', button: 'HTMLButtonElement', canvas: 'HTMLCanvasElement',
            data: 'HTMLDataElement', details: 'HTMLDetailsElement', dialog: 'HTMLDialogElement', div: 'HTMLDivElement',
            dl: 'HTMLDListElement', embed: 'HTMLEmbedElement', fieldset: 'HTMLFieldSetElement', frameset: 'HTMLFrameSetElement', head: 'HTMLHeadElement',
            h1: 'HTMLHeadingElement', h2: 'HTMLHeadingElement', h3: 'HTMLHeadingElement', h4: 'HTMLHeadingElement',
            h5: 'HTMLHeadingElement', h6: 'HTMLHeadingElement', hr: 'HTMLHRElement', html: 'HTMLHtmlElement',
            iframe: 'HTMLIFrameElement', img: 'HTMLImageElement', label: 'HTMLLabelElement', legend: 'HTMLLegendElement',
            li: 'HTMLLIElement', link: 'HTMLLinkElement', map: 'HTMLMapElement', meta: 'HTMLMetaElement',
            meter: 'HTMLMeterElement', object: 'HTMLObjectElement', ol: 'HTMLOListElement', optgroup: 'HTMLOptGroupElement',
            option: 'HTMLOptionElement', output: 'HTMLOutputElement', p: 'HTMLParagraphElement', picture: 'HTMLPictureElement',
            pre: 'HTMLPreElement', progress: 'HTMLProgressElement', blockquote: 'HTMLQuoteElement', q: 'HTMLQuoteElement',
            select: 'HTMLSelectElement', slot: 'HTMLSlotElement', source: 'HTMLSourceElement', span: 'HTMLSpanElement',
            style: 'HTMLStyleElement', table: 'HTMLTableElement', td: 'HTMLTableCellElement', th: 'HTMLTableCellElement',
            tr: 'HTMLTableRowElement', thead: 'HTMLTableSectionElement', tbody: 'HTMLTableSectionElement',
            tfoot: 'HTMLTableSectionElement', template: 'HTMLTemplateElement', time: 'HTMLTimeElement',
            title: 'HTMLTitleElement', track: 'HTMLTrackElement', ul: 'HTMLUListElement', video: 'HTMLVideoElement'
        };
        var made = {};
        Object.keys(byTag).forEach(function (tag) {
            var name = byTag[tag];
            if (!made[name]) {
                var parent = (name === 'HTMLAudioElement' || name === 'HTMLVideoElement') ? HTMLMediaElement : HTMLElement;
                made[name] = iface(name, parent);
            }
            elementProtos[tag] = made[name].prototype;
        });
        // Canvas contexts are web_canvas.js's, which takes this way to a canvas's node
        // from the host object.
        __rk.canvasSlot = function (el) { var s = slotOf(el); return [s.gen, s.id]; };
        // MEDIA-AVF M1.2: the media element's state is the engine's, pushed with each
        // event (`__rk.mediaEvent` below) and read here; `load()` and `canPlayType()`
        // ask the engine (`__rk.mediaCall`, web_media.rs). M1.4: `play()`, `pause()`, a
        // `currentTime` write, `volume`, `muted` and `playbackRate` are calls the engine
        // runs at its next turn (where their events fire, as in Chrome 148,
        // docs/diagnostics/2026-12-07/media_play_cft148.json). What a call changes at
        // once (`paused`, `seeking`, `currentTime`) reads from the element's overrides
        // until the engine's state has seen the call (`seq`).
        var media = HTMLMediaElement.prototype;
        ['HAVE_NOTHING', 'HAVE_METADATA', 'HAVE_CURRENT_DATA', 'HAVE_FUTURE_DATA', 'HAVE_ENOUGH_DATA'].forEach(function (k, i) {
            HTMLMediaElement[k] = media[k] = i;
        });
        ['NETWORK_EMPTY', 'NETWORK_IDLE', 'NETWORK_LOADING', 'NETWORK_NO_SOURCE'].forEach(function (k, i) {
            HTMLMediaElement[k] = media[k] = i;
        });
        function mstate(el) { slotOf(el); return mediaStates.get(el) || MEDIA_INITIAL; }
        function mval(el, k) {
            var l = mediaLocal.get(el);
            if (l && l.over && k in l.over) return l.over[k];
            return mstate(el)[k];
        }
        function mcall(el, op, a, b) {
            var s = slotOf(el), r = __rk.mediaCall(s.gen, s.id, op, a, b);
            if (r === 'ok') mediaLocalOf(el).seq++;
            return r;
        }
        function mover(el, values) {
            var l = mediaLocalOf(el);
            l.over = l.over || {};
            for (var k in values) l.over[k] = values[k];
        }
        // `muted` starts as the element was made: with a `muted` attribute from the parser
        // or a clone, true (HTML §4.8.11.10). The attribute is never read again: set or
        // removed by script it changes nothing (Chrome 148, muted_attr_script /
        // muted_attr_parsed), and the engine reads the same default.
        function mmuted(el) {
            var l = mediaLocalOf(el);
            if (l.muted === null) l.muted = __rk.mediaCall(slotOf(el).gen, slotOf(el).id, 'defaultMuted') === true;
            return l.muted;
        }
        function getter(proto, name, read, write) {
            Object.defineProperty(proto, name, { get: read, set: write, enumerable: true, configurable: true });
        }
        function finite(v, name) {
            v = Number(v);
            if (!isFinite(v)) throw new TypeError("Failed to set the '" + name + "' property on 'HTMLMediaElement': The provided double value is non-finite.");
            return v;
        }
        media.load = function load() {
            var s = slotOf(this);
            __rk.mediaCall(s.gen, s.id, 'load');
            // The load algorithm sets playbackRate back to defaultPlaybackRate at once
            // (Chrome 148, rate_limits); a new `src` does it at the load's `emptied`.
            var l = mediaLocal.get(this);
            if (l) l.rate = l.defaultRate;
        };
        media.canPlayType = function canPlayType(type) {
            if (arguments.length < 1) throw new TypeError("Failed to execute 'canPlayType' on 'HTMLMediaElement': 1 argument required, but only 0 present.");
            return __rk.mediaCall(0, 0, 'canPlayType', String(type));
        };
        media.play = function play() {
            var el = this, l = mediaLocalOf(el);
            if (mstate(el).error === 4) {
                return Promise.reject(new g.DOMException('The element has no supported sources.', 'NotSupportedError'));
            }
            var wasPaused = mval(el, 'paused');
            // An element attached to a MediaSource plays on the engine's clock, with no
            // player host (MSE-M2).
            var r = mcall(el, 'play', mmuted(el), mstate(el).mse != null);
            if (r === 'none') return Promise.reject(new g.DOMException('The element has no supported sources.', 'NotSupportedError'));
            if (r === 'blocked') {
                return Promise.reject(new g.DOMException("play() failed because the user didn't interact with the document first.", 'NotAllowedError'));
            }
            var p = new Promise(function (resolve, reject) { l.pending.push([resolve, reject]); });
            if (!wasPaused && mval(el, 'rs') >= 3) {
                // Already playing: the promise resolves (HTML §4.8.11.8, play() step 7).
                var now = l.pending.splice(0);
                Promise.resolve().then(function () { now.forEach(function (x) { x[0](); }); });
            }
            mover(el, { paused: false, ended: false });
            return p;
        };
        media.pause = function pause() {
            if (mcall(this, 'pause') === 'ok') mover(this, { paused: true });
        };
        getter(media, 'paused', function () { return mval(this, 'paused') !== false; });
        getter(media, 'ended', function () { return !!mval(this, 'ended'); });
        getter(media, 'seeking', function () { return !!mval(this, 'seeking'); });
        getter(media, 'currentTime', function () { return mval(this, 't') || 0; }, function (v) {
            v = finite(v, 'currentTime');
            var st = mstate(this);
            if (mcall(this, 'seek', v) !== 'ok') return;
            // Before metadata it is the default playback start position (Chrome 148:
            // the getter reads it, and the element seeks there once metadata is in).
            if (st.rs === 0) { mover(this, { t: Math.max(0, v) }); return; }
            var end = st.duration === null ? v : Math.min(v, st.duration);
            mover(this, { t: Math.max(0, end), seeking: true, ended: false });
        });
        getter(media, 'volume', function () { return mediaLocalOf(this).volume; }, function (v) {
            v = finite(v, 'volume');
            if (v < 0 || v > 1) {
                throw new g.DOMException("Failed to set the 'volume' property on 'HTMLMediaElement': The volume provided (" + v + ") is outside the range [0, 1].", 'IndexSizeError');
            }
            var l = mediaLocalOf(this);
            if (l.volume === v) return;
            l.volume = v;
            mcall(this, 'volume', mmuted(this) ? 0 : v, mmuted(this));
            mcall(this, 'event', 'volumechange');
        });
        getter(media, 'muted', function () { return mmuted(this); }, function (v) {
            v = !!v;
            var l = mediaLocalOf(this);
            if (mmuted(this) === v) { l.muted = v; return; }
            l.muted = v;
            mcall(this, 'volume', v ? 0 : l.volume, v);
            mcall(this, 'event', 'volumechange');
        });
        getter(media, 'defaultMuted', function () { return this.hasAttribute('muted'); }, function (v) {
            if (v) this.setAttribute('muted', ''); else this.removeAttribute('muted');
        });
        getter(media, 'playbackRate', function () { return mediaLocalOf(this).rate; }, function (v) {
            v = finite(v, 'playbackRate');
            // Chrome 148: 0, or [0.0625, 16]; else NotSupportedError, the rate unchanged.
            if (v !== 0 && (v < 0.0625 || v > 16)) {
                throw new g.DOMException("Failed to set the 'playbackRate' property on 'HTMLMediaElement': The provided playback rate (" + v + ") is not in the supported playback range.", 'NotSupportedError');
            }
            var l = mediaLocalOf(this);
            if (l.rate === v) return;
            l.rate = v;
            mcall(this, 'rate', v);
            mcall(this, 'event', 'ratechange');
        });
        getter(media, 'defaultPlaybackRate', function () { return mediaLocalOf(this).defaultRate; }, function (v) {
            v = finite(v, 'defaultPlaybackRate');
            // Chrome 148: a value playbackRate would refuse is ignored, with no error.
            if (v !== 0 && (v < 0.0625 || v > 16)) return;
            var l = mediaLocalOf(this);
            if (l.defaultRate === v) return;
            l.defaultRate = v;
            mcall(this, 'defaultRate', v);
            mcall(this, 'event', 'ratechange');
        });
        ['autoplay', 'loop', 'controls'].forEach(function (name) {
            getter(media, name, function () { return this.hasAttribute(name); }, function (v) {
                if (v) this.setAttribute(name, ''); else this.removeAttribute(name);
            });
        });
        getter(media, 'src', function () {
            var v = this.getAttribute('src');
            if (v === null) return '';
            try { return new g.URL(v, document.baseURI).href; } catch (_) { return v; }
        }, function (v) { this.setAttribute('src', String(v)); });
        getter(media, 'preload', function () {
            var v = this.getAttribute('preload');
            if (v === null) return 'metadata';
            v = v.toLowerCase();
            return v === '' ? 'auto' : (v === 'none' || v === 'metadata' || v === 'auto') ? v : 'metadata';
        }, function (v) { this.setAttribute('preload', String(v)); });
        // AUDIO-CTOR: the `Audio` named constructor (HTML §4.8.10.1): a new <audio> of the
        // window's document, not inserted, with preload="auto" and, when given, the `src`
        // attribute. Nothing loads or plays here (the element is an ordinary audio element).
        function Audio() {
            if (!new.target) {
                throw new TypeError("Failed to construct 'Audio': Please use the 'new' operator, " +
                    "this DOM object constructor cannot be called as a function.");
            }
            var el = g.document.createElement('audio');
            el.setAttribute('preload', 'auto');
            if (arguments.length > 0 && arguments[0] !== undefined) el.setAttribute('src', String(arguments[0]));
            return el;
        }
        Audio.prototype = made.HTMLAudioElement.prototype;
        Object.defineProperty(g, 'Audio', { value: Audio, writable: true, configurable: true, enumerable: false });
        getter(media, 'readyState', function () { return mstate(this).rs; });
        getter(media, 'networkState', function () { return mstate(this).ns; });
        getter(media, 'duration', function () { var d = mstate(this).duration; return d === null ? NaN : d; });
        getter(media, 'currentSrc', function () { return mstate(this).src; });
        // srcObject (HTML §4.8.11.2): Chrome 148's MediaProvider is MediaStream or
        // MediaSourceHandle, neither of which RustKit makes, so only null is taken; a
        // MediaSource attaches by object URL (media_mse_cft148 src_object).
        var srcObjects = new WeakMap();
        getter(media, 'srcObject', function () {
            var v = srcObjects.get(this);
            return v === undefined ? null : v;
        }, function (v) {
            if (v !== null && v !== undefined && !(typeof g.MediaStream === 'function' && v instanceof g.MediaStream)) {
                throw new TypeError("Failed to set the 'srcObject' property on 'HTMLMediaElement': The provided value is not of type '(MediaSourceHandle or MediaStream)'.");
            }
            srcObjects.set(this, v === undefined ? null : v);
        });
        getter(media, 'error', function () {
            var st = mstate(this);
            if (st.error === null) return null;
            if (!st.errorObject) {
                st.errorObject = Object.create(MediaError.prototype);
                Object.defineProperty(st.errorObject, 'code', { value: st.error, enumerable: true });
                Object.defineProperty(st.errorObject, 'message', { value: '', enumerable: true });
            }
            return st.errorObject;
        });
        // HTML §4.8.11.7: TimeRanges, read-only and not constructible.
        var TimeRanges = iface('TimeRanges');
        var rangesOf = new WeakMap();
        function ranges(list) {
            var r = Object.create(TimeRanges.prototype);
            rangesOf.set(r, list.slice());
            return r;
        }
        function rangeAt(r, i, end) {
            var list = rangesOf.get(r);
            if (!list) throw new TypeError('Illegal invocation');
            i = Number(i) >>> 0;
            if (i >= list.length) throw new g.DOMException("The index provided (" + i + ") is greater than or equal to the maximum bound (" + list.length + ").", 'IndexSizeError');
            return list[i][end ? 1 : 0];
        }
        getter(TimeRanges.prototype, 'length', function () { var l = rangesOf.get(this); if (!l) throw new TypeError('Illegal invocation'); return l.length; });
        TimeRanges.prototype.start = function start(i) { return rangeAt(this, i, false); };
        TimeRanges.prototype.end = function end(i) { return rangeAt(this, i, true); };
        // SourceBuffer.buffered (web_mse.js) answers the same interface.
        __rk.timeRanges = ranges;
        // An element attached to a MediaSource reads its buffered ranges live (MSE §2.4.4,
        // as Chrome 148 does at an append's updateend); any other, the engine's state.
        getter(media, 'buffered', function () {
            var st = mstate(this);
            var live = st.mse !== undefined && st.mse !== null && __rk.mseRanges ? __rk.mseRanges(st.mse) : null;
            return ranges(live || st.buffered);
        });
        getter(media, 'seekable', function () { return ranges(mstate(this).seekable); });
        var video = made.HTMLVideoElement.prototype;
        getter(video, 'videoWidth', function () { return mstate(this).w; });
        getter(video, 'videoHeight', function () { return mstate(this).h; });
        // `poster` reflects a URL attribute (HTML §4.8.9): absent is '', present is resolved against the base URL, the
        // way `src` above is.
        getter(video, 'poster', function () {
            var v = this.getAttribute('poster');
            if (v === null) return '';
            try { return new g.URL(v, document.baseURI).href; } catch (_) { return v; }
        }, function (v) { this.setAttribute('poster', String(v)); });
        // HTML §4.8.11. `MediaError` is the interface `video.error` would be,
        // and pages compare against the code constants. There is no playback
        // here, so the constructor stays illegal and `error` stays null.
        var MediaError = iface('MediaError');
        [['MEDIA_ERR_ABORTED', 1], ['MEDIA_ERR_NETWORK', 2], ['MEDIA_ERR_DECODE', 3], ['MEDIA_ERR_SRC_NOT_SUPPORTED', 4]].forEach(function (pair) {
            MediaError[pair[0]] = MediaError.prototype[pair[0]] = pair[1];
        });
        // Interface objects with no element of their own here: the checks
        // `x instanceof HTMLUnknownElement` / `SVGElement` still need a RHS.
        iface('HTMLUnknownElement', HTMLElement);
        var SVGElement = iface('SVGElement', Element);
        var SVGGraphicsElement = iface('SVGGraphicsElement', SVGElement);
        elementProtos.svg = iface('SVGSVGElement', SVGGraphicsElement).prototype;
    })();
    var DocumentFragment = iface('DocumentFragment', Node);
    var NodeList = iface('NodeList');
    var HTMLCollection = iface('HTMLCollection');

    var types = { ELEMENT_NODE: 1, TEXT_NODE: 3, PROCESSING_INSTRUCTION_NODE: 7,
                  COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10,
                  DOCUMENT_FRAGMENT_NODE: 11 };
    Object.keys(types).forEach(function (k) { Node[k] = Node.prototype[k] = types[k]; });

    function slotOf(o) {
        var s = o != null ? o[SLOT] : undefined;
        if (!s) throw new TypeError('Illegal invocation');
        return s;
    }
    // An element's interface; node_apis.js extends this by namespace.
    var elementProto = function (id) {
        return elementProtos[N.info(gen, id, 'local')] || HTMLElement.prototype;
    };
    // A shadow root is a fragment the DOM links to a host (dom/shadow.rs);
    // ShadowRoot is defined later, by web_interfaces.js.
    var fragmentProto = function () { return DocumentFragment.prototype; };
    function wrap(id) {
        if (typeof id !== 'number') return null;
        var w = cache[id];
        if (w) return w;
        // Marks the node wrapped; 256 is added for a node off the page's tree.
        var t = N.info(gen, id, 'wrap'), off = t >= 256, tok = null;
        if (off) {
            t -= 256;
            // A node of a detached tree held weakly: its wrapper, or the token a new one joins.
            tok = tokenOf(id);
            if (tok) {
                w = tokenFind(tok, id);
                if (w) return w;
            }
        }
        var proto = t === 1 ? elementProto(id)
                  : t === 3 ? Text.prototype : t === 9 ? Document.prototype
                  : t === 8 ? Comment.prototype : t === 11 ? fragmentProto(id)
                  : Node.prototype;
        // A node in the page's tree is held by the tree (and, once removed, until the sweep
        // gives it a token). Off the tree, the wrapper is the node's handle.
        w = (off && N.handle(gen, id, proto)) || objCreate(proto);
        var rec = slotRecord(id, t);
        defineOwn(w, SLOT, { value: rec });
        if (tok) {
            rec.tok = tok;
            tok.ws[tok.n++] = w;
            if (tok.byId) tok.byId[id] = w;
        } else {
            cache[id] = w;
        }
        return w;
    }
    // A node createElement / createTextNode / createComment / createDocumentFragment just made:
    // its type and interface are known, so no `info(wrap)` call. It is off the page's tree with no
    // token yet, so its wrapper is its handle, as on wrap()'s off-tree path (DOM-NODE-TABLE).
    // One descriptor, its `value` set per call: defineProperty reads it at once and keeps nothing of it.
    var SLOT_DESC = objCreate(null);
    function wrapNew(id, t, proto) {
        var w = N.handle(gen, id, proto) || objCreate(proto);
        SLOT_DESC.value = slotRecord(id, t);
        defineOwn(w, SLOT, SLOT_DESC);
        SLOT_DESC.value = undefined;
        cache[id] = w;
        return w;
    }
    // A wrapper from an older document answers null/empty: its gen no
    // longer matches, so the host functions return null for it.
    function info(o, field) { var s = slotOf(o); return N.info(s.gen, s.id, field); }
    function related(o, field) { var s = slotOf(o); return s.gen === gen ? wrap(N.info(s.gen, s.id, field)) : null; }
    function list(proto, ids, onlyElements) {
        var out = Object.create(proto), n = 0;
        if (typeof ids === 'string' && ids !== '') {
            ids.split(' ').forEach(function (id) {
                var w = wrap(Number(id));
                if (w && (!onlyElements || w.nodeType === 1)) out[n++] = w;
            });
        }
        Object.defineProperty(out, 'length', { value: n });
        return out;
    }
    // A node's children as the collection `children` (elements) or `childNodes` (nodes): the same
    // object while the child ids the engine reports are the same, as Chrome's live collections are (a
    // new one when they change; a held one stays the snapshot it was). The record keeps two things:
    // `list`, the collection the page gets, and `items`/`n`, the engine's own copy that its readers
    // (firstElementChild and the rest) use, so nothing a page does to its collection reaches them.
    // Built with plain loops and install-time built-ins. Each index of `list` is non-writable and
    // non-configurable, so a page's redefinition throws as Chrome's does.
    var lsSplit = uncurry(String.prototype.split), lsDef = Object.defineProperty;
    function cachedKids(o, onlyElements) {
        var s = slotOf(o);
        var ids = s.gen === gen ? N.info(s.gen, s.id, 'children') : '';
        var key = onlyElements ? 'kidsE' : 'kidsN';
        var c = s[key];
        if (c !== undefined && c.ids === ids) return c;
        var out = objCreate(onlyElements ? HTMLCollection.prototype : NodeList.prototype), n = 0, items = objCreate(null);
        if (typeof ids === 'string' && ids !== '') {
            var parts = lsSplit(ids, ' ');
            for (var i = 0; i < parts.length; i++) {
                var id = +parts[i], w = wrap(id);
                if (w && (!onlyElements || N.info(gen, id, 'type') === 1)) {
                    lsDef(out, n, { value: w, enumerable: true });
                    items[n] = w;
                    n++;
                }
            }
        }
        lsDef(out, 'length', { value: n });
        c = objCreate(null);
        c.ids = ids; c.list = out; c.items = items; c.n = n;
        s[key] = c;
        return c;
    }
    // The document's elements of one tag, for the embedder's scripts
    // (web_frames.js's scan): the native's answer read with plain loops,
    // no string or array method.
    // Whether a selector query can see a node outside the document (the engine's matcher is set).
    HOOKS.hasMatcher = function () {
        var s = doc ? doc[SLOT] : undefined;
        return !!s && s.gen === gen && N.collect(s.gen, s.id, 'hasMatcher', '') === true;
    };
    HOOKS.byTag = function (tag) {
        var s = doc ? doc[SLOT] : undefined, out = objCreate(null), n = 0;
        out.length = 0;
        if (!s || s.gen !== gen) return out;
        var ids = N.collect(s.gen, s.id, 'tag', tag);
        if (typeof ids !== 'string') return out;
        var id = -1;
        for (var i = 0; i <= ids.length; i++) {
            var c = i < ids.length ? ids[i] : ' ';
            if (c >= '0' && c <= '9') { id = (id < 0 ? 0 : id * 10) + (+c); continue; }
            if (id >= 0) { var w = wrap(id); if (w) out[n++] = w; }
            id = -1;
        }
        out.length = n;
        return out;
    };
    function collect(o, kind, arg) {
        var s = slotOf(o);
        return s.gen === gen ? N.collect(s.gen, s.id, kind, String(arg)) : '';
    }
    function getter(proto, name, fn) {
        Object.defineProperty(proto, name, { get: fn, configurable: true, enumerable: true });
    }

    [NodeList, HTMLCollection].forEach(function (C) {
        C.prototype.item = function (i) { return this[i >>> 0] || null; };
        C.prototype[Symbol.iterator] = Array.prototype.values;
    });
    NodeList.prototype.forEach = Array.prototype.forEach;
    NodeList.prototype.entries = Array.prototype.entries;
    NodeList.prototype.keys = Array.prototype.keys;
    NodeList.prototype.values = Array.prototype.values;

    getter(Node.prototype, 'nodeType', function () { return info(this, 'type'); });
    getter(Node.prototype, 'nodeName', function () { return info(this, 'name'); });
    function accessor(proto, name, get, set) {
        Object.defineProperty(proto, name, { get: get, set: set, configurable: true, enumerable: true });
    }
    // Writes to a node's own data. A string answer is the DOMException to
    // throw; an old-document wrapper names no node (-1) and throws NotFoundError.
    function setData(o, op, a, b, method) {
        var s = slotOf(o);
        var m = (domVersion++, HOOKS.mutation) && HOOKS.mutation.data(o, op, a);
        // Custom-element reaction: `HOOKS.attrs` answers a closure for a watched attribute (`HOOKS.watched`: the names some definition observes).
        var ar = HOOKS.attrs && (op === 'setAttr' || op === 'removeAttr') && HOOKS.attrs(o, op, a);
        // The steps that follow an attribute write act on three kinds of name only: `on<type>` (handlers),
        // `async` and `src` (scripts), `src` (frames), `src` and `srcset` (images). Whether the name begins with
        // o, s or a (either case) is one index read, with no call; every other name skips them.
        var c0 = a[0];
        var acts = !(op === 'setAttr' || op === 'removeAttr') ||
            c0 === 'o' || c0 === 's' || c0 === 'a' || c0 === 'O' || c0 === 'S' || c0 === 'A';
        // Removing an absent attribute runs no attribute-change steps (DOM
        // "remove an attribute by name"), so it must not drop an assigned
        // on<type> handler. N.attr matches the name as the write does.
        var changed = acts && (op === 'setAttr' ||
            (op === 'removeAttr' && s.gen === gen && N.attr(s.gen, s.id, a) !== null));
        var r = N.write(gen, op, s.gen === gen ? s.id : -1, a, b);
        if (typeof r === 'string') {
            throw new DOMException("Failed to execute '" + method + "'.", r);
        }
        if (m) m();
        if (acts) {
            if (changed) attributeChanged(o, a);
            if (HOOKS.scripts) HOOKS.scripts.changed(o, op, a);
            if (HOOKS.frames) HOOKS.frames.changed(o, op, a);
        }
        if (ar) ar();
        return r;
    }
    function create(kind, data, method) {
        var r = N.write(gen, 'create:' + kind, data);
        if (typeof r === 'string') {
            throw new DOMException("Failed to execute '" + method + "' on 'Document'.", r);
        }
        return wrap(r);
    }
    // textContent = null writes the empty string (DOM: [LegacyNullToEmptyString]).
    function text(v) { return v === null ? '' : String(v); }
    accessor(Node.prototype, 'textContent', function () { return info(this, 'text'); },
        // DOM-NODE-TABLE: a write that replaces the node's children (this, innerHTML, innerText)
        // changes its tree, as a tree write does: a tree held weakly goes back to strong first, so
        // the children it detaches are swept as roots of their own (Pollux, #1561 R1). In the
        // setters, not in setData: an attribute or style write must not pay the check.
        function (v) { promote(this); setData(this, 'setText', text(v), null, 'textContent'); });
    getter(Node.prototype, 'parentNode', function () { return related(this, 'parent'); });
    getter(Node.prototype, 'parentElement', function () {
        var p = related(this, 'parent'); return p && p.nodeType === 1 ? p : null;
    });
    getter(Node.prototype, 'firstChild', function () { return related(this, 'first'); });
    getter(Node.prototype, 'lastChild', function () { return related(this, 'last'); });
    getter(Node.prototype, 'nextSibling', function () { return related(this, 'next'); });
    getter(Node.prototype, 'previousSibling', function () { return related(this, 'prev'); });
    getter(Node.prototype, 'childNodes', function () { return cachedKids(this, false).list; });
    // A node in a DOMParser document is owned by it; every other node by
    // the global document.
    getter(Node.prototype, 'ownerDocument', function () {
        var s = slotOf(this);
        if (s.t === 9) return null;
        // A node of another document, in a tree or not (HTML2).
        var owner = info(this, 'owner');
        if (typeof owner === 'number' && owner > 0) {
            if (g.document && g.document[SLOT] && g.document[SLOT].id === owner) return g.document;
            var od = wrap(owner); if (od) return od;
        }
        var n = this;
        while (n.parentNode) n = n.parentNode;
        return n.nodeType === 9 ? n : g.document;
    });
    Node.prototype.hasChildNodes = function () { return this.firstChild !== null; };

    // Tree moves. Each is one host write; a failed validity check throws
    // the DOMException the host names and leaves the tree untouched.
    function nodeArg(o, method) {
        if (o == null || !o[SLOT]) {
            throw new TypeError("Failed to execute '" + method +
                "' on 'Node': parameter 1 is not of type 'Node'.");
        }
        return o[SLOT];
    }
    // `replacing`: `child` is the node this call takes out (replaceChild,
    // and replaceWith while `this` is still in place), so the Document
    // checks do not count it.
    // A wrapper from an older document names no node here: -1 makes the host answer NotFoundError
    // instead of reusing its bare id. One function, not one per write (DOM-BINDING-CALL).
    function here(s) { return s.gen === gen ? s.id : -1; }
    function write(op, parent, node, child, method, replacing) {
        var p = slotOf(parent), n = nodeArg(node, method);
        // DOM-NODE-TABLE: a tree held weakly goes back to strong before it changes.
        if (p.tok) promote(parent);
        if (n.tok) promote(node);
        if (child != null) promote(child);
        var c = child == null ? null : here(nodeArg(child, method));
        var isCharData = n.t === 3 || n.t === 8;
        var m = (domVersion++, HOOKS.mutation) && HOOKS.mutation.tree(op, parent, node, child);
        var inserted = op === 'insert' && HOOKS.freshScripts && HOOKS.scripts.inserting(node, parent);
        // A fragment's frames are read before it empties (web_frames.js `before`).
        var inside = op === 'insert' && n.t === 11 && HOOKS.frames ? HOOKS.frames.before(node) : null;
        var noFrames = N.mutate(gen, op, p.gen === gen ? p.id : -1, n.gen === gen ? n.id : -1, c, !!replacing);
        if (typeof noFrames === 'string') throw new DOMException("Failed to execute '" + method + "' on 'Node'.", noFrames);
        if (m) m();
        if (inserted) inserted();
        // A callback could have added frames since the host's check.
        if (!isCharData && (!noFrames || inserted || m) && HOOKS.frames) HOOKS.frames.tree(op, node, parent, inside, n.t);
        return node;
    }
    Node.prototype.appendChild = function (node) {
        var after = HOOKS.appending && HOOKS.appending(node);
        var result = write('insert', this, node, null, 'appendChild');
        if (after) after();
        return result;
    };
    Node.prototype.insertBefore = function (node, child) {
        if (arguments.length < 2) {
            throw new TypeError("Failed to execute 'insertBefore' on 'Node': 2 arguments required.");
        }
        return write('insert', this, node, child, 'insertBefore');
    };
    Node.prototype.removeChild = function (child) {
        return write('remove', this, child, null, 'removeChild');
    };
    // ChildNode.remove(): a no-op for a node without a parent.
    [Element, CharacterData].forEach(function (C) {
        C.prototype.remove = function () {
            var p = this.parentNode;
            if (p) p.removeChild(this);
        };
    });
    // DOM §4.2.3 replace: validate by inserting `node` first (insertBefore
    // throws before touching the tree), then take `child` out.
    Node.prototype.replaceChild = function (node, child) {
        if (arguments.length < 2) {
            throw new TypeError("Failed to execute 'replaceChild' on 'Node': 2 arguments required.");
        }
        nodeArg(node, 'replaceChild');
        nodeArg(child, 'replaceChild');
        if (node === child) {
            if (child.parentNode !== this) {
                throw new DOMException("Failed to execute 'replaceChild' on 'Node'.", 'NotFoundError');
            }
            return child;
        }
        var self = this;
        return batch(function () {
            write('insert', self, node, child, 'replaceChild', true);
            return write('remove', self, child, null, 'replaceChild');
        });
    };

    // ParentNode.append/prepend and ChildNode.before/after/replaceWith
    // (DOM §4.2.6, §4.2.8) take nodes or strings; a string becomes a Text
    // node. DOM gathers them into a DocumentFragment; there are no
    // fragments yet, so the nodes are detached first and then inserted one
    // by one at the same reference point, which gives the same tree. A
    // failed validity check part-way leaves the earlier nodes inserted.
    function toNodes(args) {
        var nodes = Array.prototype.map.call(args, function (a) {
            return a != null && a[SLOT] ? a : g.document.createTextNode(String(a));
        });
        nodes.forEach(function (n) { var p = n.parentNode; if (p) p.removeChild(n); });
        return nodes;
    }
    function insertAll(parent, nodes, ref, method, replacing) {
        nodes.forEach(function (n) { write('insert', parent, n, ref, method, replacing); });
    }
    // DOM queues one record per call of these; they make several writes,
    // which an observer merges into one while `fn` runs.
    function batch(fn) {
        var m = HOOKS.mutation;
        if (!m) return fn();
        m.batch(1);
        try { return fn(); } finally { m.batch(-1); }
    }
    function viableSibling(node, field, nodes) {
        var s = node[field];
        while (s && nodes.indexOf(s) >= 0) s = s[field];
        return s;
    }
    [Element, DocumentFragment].forEach(function (C) {
        C.prototype.append = function () {
            var self = this, nodes = toNodes(arguments);
            batch(function () { insertAll(self, nodes, null, 'append'); });
        };
        C.prototype.prepend = function () {
            var self = this, nodes = toNodes(arguments);
            batch(function () { insertAll(self, nodes, self.firstChild, 'prepend'); });
        };
        C.prototype.replaceChildren = function () {
            var self = this, nodes = toNodes(arguments);
            batch(function () {
                while (self.firstChild) self.removeChild(self.firstChild);
                insertAll(self, nodes, null, 'replaceChildren');
            });
        };
    });
    [Element, CharacterData].forEach(function (C) {
        C.prototype.before = function () {
            var p = this.parentNode;
            if (!p) return;
            var args = Array.prototype.slice.call(arguments);
            var prev = viableSibling(this, 'previousSibling', args);
            var nodes = toNodes(args);
            batch(function () { insertAll(p, nodes, prev ? prev.nextSibling : p.firstChild, 'before'); });
        };
        C.prototype.after = function () {
            var p = this.parentNode;
            if (!p) return;
            var args = Array.prototype.slice.call(arguments);
            var next = viableSibling(this, 'nextSibling', args);
            var nodes = toNodes(args);
            batch(function () { insertAll(p, nodes, next, 'after'); });
        };
        C.prototype.replaceWith = function () {
            var p = this.parentNode;
            if (!p) return;
            var args = Array.prototype.slice.call(arguments);
            var next = viableSibling(this, 'nextSibling', args);
            var self = this, nodes = toNodes(args);
            batch(function () {
                if (self.parentNode === p) {
                    insertAll(p, nodes, self, 'replaceWith', true);
                    p.removeChild(self);
                } else {
                    insertAll(p, nodes, next, 'replaceWith');
                }
            });
        };
    });
    Node.prototype.contains = function (other) {
        for (var n = other; n; n = n.parentNode) if (n === this) return true;
        return false;
    };
    Node.prototype.isSameNode = function (other) { return this === other; };
    Node.prototype.getRootNode = function (options) {
        var n = this;
        while (n.parentNode) n = n.parentNode;
        // { composed: true } continues through shadow roots to their hosts.
        for (var host; options && options.composed && HOOKS.hostOf && (host = HOOKS.hostOf(n));) {
            n = host;
            while (n.parentNode) n = n.parentNode;
        }
        return n;
    };
    Node.prototype.cloneNode = function (deep) {
        var copy = wrap(setData(this, 'clone', !!deep, null, 'cloneNode'));
        if (HOOKS.scripts) HOOKS.scripts.cloned(this, copy);
        return copy;
    };
    // DOM §4.4 "equals": same type, name, attributes (in any order) and
    // data, and equal children in order.
    function equalNodes(a, b) {
        if (a.nodeType !== b.nodeType || a.nodeName !== b.nodeName) return false;
        if (a.nodeType === 1) {
            // The same attributes, in any order (DOM §4.4 "equals").
            var names = a.getAttributeNames();
            if (names.length !== b.getAttributeNames().length) return false;
            for (var k = 0; k < names.length; k++) {
                if (!b.hasAttribute(names[k]) || a.getAttribute(names[k]) !== b.getAttribute(names[k])) return false;
            }
        } else if (a.nodeType === 3 || a.nodeType === 7 || a.nodeType === 8) {
            if (a.textContent !== b.textContent) return false;
        }
        var ac = a.childNodes, bc = b.childNodes;
        if (ac.length !== bc.length) return false;
        for (var i = 0; i < ac.length; i++) if (!equalNodes(ac[i], bc[i])) return false;
        return true;
    }
    Node.prototype.isEqualNode = function (other) {
        slotOf(this);
        if (other === null) return false;
        nodeArg(other, 'isEqualNode');
        return equalNodes(this, other);
    };
    var positions = { DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2,
                      DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8,
                      DOCUMENT_POSITION_CONTAINED_BY: 16,
                      DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: 32 };
    Object.keys(positions).forEach(function (k) { Node[k] = Node.prototype[k] = positions[k]; });
    function ancestry(n) { var out = []; for (; n; n = n.parentNode) out.unshift(n); return out; }
    // DOM §4.4 compareDocumentPosition, answered for `other` relative to
    // `this`. Nodes in different trees get a consistent order by NodeId.
    Node.prototype.compareDocumentPosition = function (other) {
        var o = nodeArg(other, 'compareDocumentPosition'), s = slotOf(this);
        if (this === other) return 0;
        var a = ancestry(this), b = ancestry(other);
        if (a[0] !== b[0]) return 1 | 32 | (s.id < o.id ? 4 : 2);
        var i = 0;
        while (i < a.length && i < b.length && a[i] === b[i]) i++;
        if (i === a.length) return 16 | 4;
        if (i === b.length) return 8 | 2;
        for (var n = a[i]; n; n = n.nextSibling) if (n === b[i]) return 4;
        return 2;
    };
    // DOM §4.4 normalize: merge adjacent Text nodes, drop empty ones.
    Node.prototype.normalize = function () {
        for (var n = this.firstChild; n; ) {
            var next = n.nextSibling;
            if (n.nodeType === 3) {
                var data = n.data;
                while (next && next.nodeType === 3) {
                    data += next.data;
                    var after = next.nextSibling;
                    this.removeChild(next);
                    next = after;
                }
                if (data === '') this.removeChild(n);
                else if (data !== n.data) n.data = data;
            } else {
                n.normalize();
            }
            n = next;
        }
    };
    // `data` is CharacterData's and brand-checks its receiver (WebIDL: Illegal invocation); the
    // native `setText` on an element or fragment replaces its children, so an unchecked setter
    // reached it with no promote (Pollux, #1561 delta R1). `nodeValue` is Node's: a CharacterData
    // node's data, null (and a write that does nothing) for the rest. Chrome for Testing
    // 148.0.7778.216 (tools/parity_oracle/node_table_promote_log.mjs).
    function isCharData(o) { var t = info(o, 'type'); return t === 3 || t === 8 || t === 4 || t === 7; }
    accessor(CharacterData.prototype, 'data',
        function () { if (!isCharData(this)) throw new TypeError('Illegal invocation'); return info(this, 'text'); },
        function (v) {
            if (!isCharData(this)) throw new TypeError('Illegal invocation');
            // Every caller of setText promotes first (textContent too), so none detaches children
            // of a tree held weakly.
            promote(this); setData(this, 'setText', text(v), null, 'data');
        });
    accessor(Node.prototype, 'nodeValue',
        function () { return isCharData(this) ? info(this, 'text') : null; },
        function (v) { if (isCharData(this)) { promote(this); setData(this, 'setText', text(v), null, 'nodeValue'); } });
    getter(CharacterData.prototype, 'length', function () { return (info(this, 'text') || '').length; });

    getter(Element.prototype, 'tagName', function () { return info(this, 'name'); });
    accessor(Element.prototype, 'innerHTML', function () { return info(this, 'innerHTML'); },
        function (v) { promote(this); setData(this, 'setHTML', text(v), null, 'innerHTML'); });
    // The outerHTML setter: the markup, parsed in the context of the
    // element's parent by a holder of the element's document, replaces the
    // element. As Chrome for Testing 148, and not as the HTML spec (which
    // has a no-op and a body context there): an element with no parent, or
    // whose parent is not an element, throws NoModificationAllowedError.
    accessor(Element.prototype, 'outerHTML', function () { return info(this, 'outerHTML'); }, function (v) {
        var parent = this.parentNode;
        if (!parent) {
            throw new DOMException("Failed to set the 'outerHTML' property on 'Element': This element has no parent node.", 'NoModificationAllowedError');
        }
        if (parent.nodeType !== 1) {
            throw new DOMException("Failed to set the 'outerHTML' property on 'Element': This element's parent is of type '" +
                parent.nodeName + "', which is not an element node.", 'NoModificationAllowedError');
        }
        var ctx = parent.localName;
        var holder = parent.namespaceURI === 'http://www.w3.org/2000/svg'
            ? document.createElementNS(parent.namespaceURI, ctx)
            : create('element', ctx, 'outerHTML');
        ownedBy(holder, this.ownerDocument);
        holder.innerHTML = text(v);
        var self = this;
        Array.prototype.slice.call(holder.childNodes).forEach(function (n) { parent.insertBefore(n, self); });
        parent.removeChild(self);
    });
    getter(Element.prototype, 'localName', function () { return info(this, 'local'); });
    accessor(HTMLElement.prototype, 'innerText', function () { return info(this, 'innerText'); },
        function (v) { promote(this); setData(this, 'setInnerText', text(v), null, 'innerText'); });
    // `id` and `className` read the attribute with the engine native and write it with the same
    // write `setAttribute` makes (the mutation record included), without the steps that only act
    // on another name (`on<type>` handlers, `async`, `src`): neither name is one.
    var accStr = String;
    // `name` is a literal that is already lower case, so the custom-element reaction is only asked for
    // when some definition watches it.
    function putPlain(el, name, text) {
        var s = el != null ? el[SLOT] : undefined;
        if (!s) throw new TypeError('Illegal invocation');
        var m = (domVersion++, HOOKS.mutation) && HOOKS.mutation.data(el, 'setAttr', name);
        var ar = HOOKS.attrs && HOOKS.watched[name] === true && HOOKS.attrs(el, 'setAttr', name, true);
        var r = N.write(gen, 'setAttr', s.gen === gen ? s.id : -1, name, text);
        if (typeof r === 'string') throw new DOMException("Failed to execute 'setAttribute'.", r);
        if (m) m();
        if (ar) ar();
    }
    // setAttribute and removeAttribute for a name that none of the steps after a write act on (below): the
    // same write and the same mutation record as `setData`, any case of name.
    function putAttr(el, op, name, text, method) {
        var s = slotOf(el);
        var m = (domVersion++, HOOKS.mutation) && HOOKS.mutation.data(el, op, name);
        var ar = HOOKS.attrs && HOOKS.attrs(el, op, name);
        var r = N.write(gen, op, s.gen === gen ? s.id : -1, name, text);
        if (typeof r === 'string') throw new DOMException("Failed to execute '" + method + "'.", r);
        if (m) m();
        if (ar) ar();
    }
    [['id', 'id'], ['className', 'class']].forEach(function (p) {
        var attr = p[1];
        accessor(Element.prototype, p[0], function () {
            var s = slotOf(this), v = N.attr(s.gen, s.id, attr);
            return v === null ? '' : v;
        }, function (v) { putPlain(this, attr, accStr(v)); });
    });
    getter(Element.prototype, 'children', function () { return cachedKids(this, true).list; });

    // ParentNode / NonDocumentTypeChildNode element traversal (DOM §4.2.6,
    // §4.2.7), over the same tree reads as childNodes and the siblings.
    function elementChildren(o) { return cachedKids(o, true); }
    function elementSibling(o, field) {
        var n = o[field];
        while (n && n.nodeType !== 1) n = n[field];
        return n;
    }
    [Element, Document, DocumentFragment].forEach(function (C) {
        getter(C.prototype, 'firstElementChild', function () { var c = elementChildren(this); return c.n ? c.items[0] : null; });
        getter(C.prototype, 'lastElementChild', function () {
            var c = elementChildren(this); return c.n ? c.items[c.n - 1] : null;
        });
        getter(C.prototype, 'childElementCount', function () { return elementChildren(this).n; });
    });
    [Document, DocumentFragment].forEach(function (C) {
        getter(C.prototype, 'children', function () { return cachedKids(this, true).list; });
    });
    [Element, CharacterData].forEach(function (C) {
        getter(C.prototype, 'nextElementSibling', function () { return elementSibling(this, 'nextSibling'); });
        getter(C.prototype, 'previousElementSibling', function () {
            return elementSibling(this, 'previousSibling');
        });
    });
    // A node is connected when its root is a document (the current one,
    // or a DOMParser one); an old document's wrappers have no parent and
    // are never connected.
    getter(Node.prototype, 'isConnected', function () {
        var n = this;
        while (n.parentNode) n = n.parentNode;
        // A node in a shadow tree is connected when its host is.
        for (var host; HOOKS.hostOf && (host = HOOKS.hostOf(n));) {
            n = host;
            while (n.parentNode) n = n.parentNode;
        }
        return n.nodeType === 9 && slotOf(n).gen === gen;
    });

    // HTML §4.12.3 template.content: the fragment its parsed children
    // were moved into (the host keeps one per template).
    getter(elementProtos.template, 'content', function () { return related(this, 'content'); });

    // HTMLElement reflected attributes (HTML §3.2.6) and dataset (§3.2.6.6).
    ['title', 'lang', 'dir'].forEach(function (k) {
        accessor(HTMLElement.prototype, k, function () { return this.getAttribute(k) || ''; },
            function (v) { this.setAttribute(k, v); });
    });
    accessor(HTMLElement.prototype, 'hidden', function () { return this.hasAttribute('hidden'); },
        function (v) { this.toggleAttribute('hidden', !!v); });
    var datasets = new WeakMap();
    function dataAttr(p) {
        if (typeof p !== 'string' || /-[a-z]/.test(p)) return null;
        return 'data-' + p.replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); });
    }
    // The DOMStringMap's names (HTML §3.2.6.6): each `data-*` attribute
    // with no ASCII upper alpha after the prefix, `-x` camel-cased.
    function dataNames(el) {
        var out = [];
        el.getAttributeNames().forEach(function (a) {
            if (a.slice(0, 5) === 'data-' && !/[A-Z]/.test(a.slice(5))) {
                out.push(a.slice(5).replace(/-([a-z])/g, function (m, c) { return c.toUpperCase(); }));
            }
        });
        return out;
    }
    getter(HTMLElement.prototype, 'dataset', function () {
        slotOf(this);
        var el = this, d = datasets.get(el);
        if (d) return d;
        d = new Proxy({}, {
            get: function (t, p) {
                var a = dataAttr(p);
                if (!a) return undefined;
                var v = el.getAttribute(a);
                return v === null ? undefined : v;
            },
            set: function (t, p, v) {
                var a = dataAttr(p);
                if (!a) {
                    throw new DOMException("Failed to set a named property on 'DOMStringMap': '" +
                        String(p) + "' is not a valid property name.", 'SyntaxError');
                }
                el.setAttribute(a, String(v));
                return true;
            },
            has: function (t, p) { var a = dataAttr(p); return !!a && el.hasAttribute(a); },
            // Enumeration (Object.keys, for-in, JSON.stringify).
            ownKeys: function () { return dataNames(el); },
            getOwnPropertyDescriptor: function (t, p) {
                var a = dataAttr(p), v = a ? el.getAttribute(a) : null;
                return v === null ? undefined
                    : { value: v, writable: true, enumerable: true, configurable: true };
            },
            deleteProperty: function (t, p) {
                var a = dataAttr(p);
                if (a) el.removeAttribute(a);
                return true;
            }
        });
        datasets.set(el, d);
        return d;
    });

    // HTMLScriptElement.src (HTML §4.12.1): the `src` attribute resolved
    // against the document's URL, '' when absent. webpack's `publicPath`
    // reads `document.currentScript.src`.
    accessor(HTMLScriptElement.prototype, 'src', function () {
        var v = this.getAttribute('src');
        if (v === null) return '';
        var r = N.resolve(g.location && g.location.href, v);
        return r === null ? v : r;
    }, function (v) { this.setAttribute('src', v); });

    // Form controls (HTML §4.10). A text control's value lives host-side
    // (its dirty value, which the engine's edit state mirrors for paint);
    // the other input value modes read and write the `value` attribute.
    function controlValue(el, v) {
        var s = slotOf(el);
        var r = s.gen === gen ? (v === undefined ? N.value(s.gen, s.id) : N.value(s.gen, s.id, v)) : null;
        return r === null ? '' : r;
    }
    function inputMode(el) {
        var t = el.type;
        if (t === 'checkbox' || t === 'radio') return 'default/on';
        return /^(hidden|submit|image|reset|button)$/.test(t) ? 'default' : 'value';
    }
    var INPUT_TYPES = /^(hidden|text|search|tel|url|email|password|date|month|week|time|datetime-local|number|range|color|checkbox|radio|file|submit|image|reset|button)$/;
    accessor(HTMLInputElement.prototype, 'type', function () {
        var t = (this.getAttribute('type') || '').toLowerCase();
        return INPUT_TYPES.test(t) ? t : 'text';
    }, function (v) { this.setAttribute('type', v); });
    accessor(HTMLInputElement.prototype, 'value', function () {
        var m = inputMode(this);
        if (m === 'value') return controlValue(this);
        var a = this.getAttribute('value');
        return a === null ? (m === 'default/on' ? 'on' : '') : a;
    }, function (v) {
        v = v === null ? '' : String(v);
        if (inputMode(this) !== 'value') return this.setAttribute('value', v);
        setValueMovingCaret(this, v);
    });
    accessor(HTMLTextAreaElement.prototype, 'value', function () { return controlValue(this); },
        function (v) { setValueMovingCaret(this, v === null ? '' : String(v)); });
    // Setting a different value moves both ends of the selection to its
    // end; the same value leaves the selection alone (HTML §4.10.5.4).
    function setValueMovingCaret(el, v) {
        if (controlValue(el) === v) return;
        var n = controlValue(el, v).length;
        selectionOf(el).start = selectionOf(el).end = n;
    }
    // Script's view of the selection (HTML §4.10.5.2.10).
    // Once a control has an edit state (it was focused, typed in, or
    // script set its selection), the engine's state is the selection
    // (`engineSelection`, from dom/editing.js; CH2.E12); this copy stands
    // in before that.
    var selections = new WeakMap();
    var engineSelection = null;
    function selectionOf(el) {
        var s = selections.get(el);
        if (!s) { s = { start: 0, end: 0, dir: 'none' }; selections.set(el, s); }
        var e = engineSelection ? engineSelection(el) : null;
        if (e) { s.start = e.start; s.end = e.end; s.dir = e.dir; return s; }
        var n = controlValue(el).length;
        s.start = Math.min(s.start, n); s.end = Math.min(s.end, n);
        return s;
    }
    function setSelection(el, start, end, dir) {
        var s = selectionOf(el), n = el.value.length;
        s.end = Math.min(end >>> 0, n);
        s.start = Math.min(start >>> 0, s.end);
        s.dir = dir === 'forward' || dir === 'backward' ? dir : 'none';
        var e = engineSelection ? engineSelection(el, s.start, s.end, s.dir) : null;
        if (e) { s.start = e.start; s.end = e.end; s.dir = e.dir; }
    }
    // Validity (HTML §4.10.20.3) for the constraints this rung models.
    var customValidity = new WeakMap();
    function validityOf(el) {
        var v = el.value, min = el.minLength, max = el.maxLength, pat = el.getAttribute('pattern');
        var patternMismatch = false;
        if (pat !== null && v !== '') {
            try { patternMismatch = !new RegExp('^(?:' + pat + ')$').test(v); } catch (e) {}
        }
        var r = {
            valueMissing: el.required && v === '',
            tooShort: min > 0 && v !== '' && v.length < min,
            tooLong: max >= 0 && v.length > max,
            patternMismatch: patternMismatch,
            typeMismatch: false, stepMismatch: false, rangeUnderflow: false,
            rangeOverflow: false, badInput: false,
            customError: !!customValidity.get(el)
        };
        r.valid = !Object.keys(r).some(function (k) { return r[k]; });
        return r;
    }
    [HTMLInputElement, HTMLTextAreaElement].forEach(function (C) {
        var P = C.prototype;
        getter(P, 'selectionStart', function () { return selectionOf(this).start; });
        getter(P, 'selectionEnd', function () { return selectionOf(this).end; });
        getter(P, 'selectionDirection', function () { return selectionOf(this).dir; });
        P.setSelectionRange = function (start, end, dir) { setSelection(this, start, end, dir); };
        P.select = function () { setSelection(this, 0, this.value.length); };
        getter(P, 'validity', function () { return validityOf(this); });
        getter(P, 'willValidate', function () { return !this.disabled && !this.readOnly; });
        getter(P, 'validationMessage', function () { return customValidity.get(this) || ''; });
        P.setCustomValidity = function (msg) { customValidity.set(this, String(msg)); };
        P.checkValidity = function () {
            if (!this.willValidate || validityOf(this).valid) return true;
            this.dispatchEvent(new Event('invalid', { cancelable: true }));
            return false;
        };
        P.reportValidity = P.checkValidity;
        [['maxLength', 'maxlength'], ['minLength', 'minlength']].forEach(function (p) {
            accessor(P, p[0], function () {
                var n = parseInt(this.getAttribute(p[1]), 10);
                return n >= 0 ? n : -1;
            }, function (v) { this.setAttribute(p[1], String(v)); });
        });
    });
    // HTML §4.10.5.3.2: how many characters wide the field is; 20 unless
    // the attribute is a number above zero.
    // The attribute is read by the rules for parsing non-negative integers
    // (leading whitespace, an optional "+", then digits up to the first
    // other character) and is 20 unless that gives 1 to 2147483647; layout
    // reads it the same way (engine `input_size_attribute`). Setting the
    // property converts to unsigned long: 0 throws, and a value above
    // 2147483647 writes 20 (Chrome for Testing 148).
    accessor(HTMLInputElement.prototype, 'size', function () {
        var m = /^[\t\n\f\r ]*\+?([0-9]+)/.exec(this.getAttribute('size') || '');
        var n = m ? Number(m[1]) : 0;
        return n >= 1 && n <= 2147483647 ? n : 20;
    }, function (v) {
        v = v >>> 0;
        if (v === 0) {
            throw new g.DOMException("Failed to set the 'size' property on 'HTMLInputElement': The value provided is 0, which is an invalid size.", 'IndexSizeError');
        }
        this.setAttribute('size', String(v > 2147483647 ? 20 : v));
    });
    [['rows', 2], ['cols', 20]].forEach(function (p) {
        accessor(HTMLTextAreaElement.prototype, p[0], function () {
            var n = parseInt(this.getAttribute(p[0]), 10);
            return n > 0 ? n : p[1];
        }, function (v) { this.setAttribute(p[0], String(v)); });
    });
    getter(HTMLTextAreaElement.prototype, 'textLength', function () { return this.value.length; });
    getter(HTMLTextAreaElement.prototype, 'type', function () { return 'textarea'; });
    accessor(HTMLTextAreaElement.prototype, 'defaultValue', function () { return this.textContent; },
        function (v) { this.textContent = v; });
    accessor(HTMLInputElement.prototype, 'defaultValue', function () {
        return this.getAttribute('value') || '';
    }, function (v) { this.setAttribute('value', v); });
    [HTMLInputElement, HTMLTextAreaElement].forEach(function (C) {
        ['name', 'placeholder'].forEach(function (k) {
            accessor(C.prototype, k, function () { return this.getAttribute(k) || ''; },
                function (v) { this.setAttribute(k, v); });
        });
        [['disabled', 'disabled'], ['readOnly', 'readonly'], ['required', 'required']].forEach(function (p) {
            accessor(C.prototype, p[0], function () { return this.hasAttribute(p[1]); },
                function (v) { this.toggleAttribute(p[1], !!v); });
        });
        getter(C.prototype, 'form', function () {
            // The form owner (HTML §4.10.17.3): a `form` attribute names it by id
            // (no form when that is not a form), else the nearest form ancestor.
            var id = this.getAttribute('form');
            if (id === null) return this.closest('form');
            var f = this.isConnected ? this.ownerDocument.getElementById(id) : null;
            return f && f.localName === 'form' ? f : null;
        });
    });
    // HTML §4.10.21 form reset, for the controls this rung models: each text
    // control drops its dirty value and shows its default again.
    function controls(form, tags) {
        return Array.prototype.filter.call(form.getElementsByTagName('*'), function (el) {
            return tags.test(el.localName);
        });
    }
    // The form's reset (HTML: "reset" a form): the cancelable `reset`
    // event, then the text controls. Whether it went ahead. The engine's
    // own resets (a reset button) call this, not the form's `reset`
    // property, which a control named `reset` shadows and a page can
    // replace.
    function resetForm(form) {
        // Trusted, also when script called reset() (Chrome 148).
        var e = make('Event', 'reset', { bubbles: true, cancelable: true });
        trust(e);
        if (!dispatchTo(form, e)) return false;
        controls(form, /^(input|textarea)$/).forEach(function (el) {
            var s = slotOf(el);
            if (s.gen === gen && (el.localName === 'textarea' || inputMode(el) === 'value')) {
                N.value(s.gen, s.id, null);
            }
        });
        return true;
    }
    HTMLFormElement.prototype.reset = function reset() { resetForm(this); };
    // Navigation from script is not wired; submission stays engine-side.
    HTMLFormElement.prototype.submit = function () {};
    // `action` is web_reflect.js's: the attribute resolved against the
    // document's base URL.
    [['name', 'name'], ['target', 'target']].forEach(function (p) {
        accessor(HTMLFormElement.prototype, p[0], function () { return this.getAttribute(p[1]) || ''; },
            function (v) { this.setAttribute(p[1], v); });
    });
    getter(HTMLFormElement.prototype, 'method', function () {
        return (this.getAttribute('method') || '').toLowerCase() === 'post' ? 'post' : 'get';
    });
    // A static snapshot, like the other collections here.
    getter(HTMLFormElement.prototype, 'elements', function () {
        var els = controls(this, /^(input|textarea|select|button)$/);
        var out = Object.create(HTMLCollection.prototype);
        els.forEach(function (el, i) { out[i] = el; });
        Object.defineProperty(out, 'length', { value: els.length });
        return out;
    });
    // focus()/blur() and document.activeElement are in node_apis.js.

    Element.prototype.getAttribute = function (name) {
        var s = this != null ? this[SLOT] : undefined;
        if (!s) throw new TypeError('Illegal invocation');
        return N.attr(s.gen, s.id, typeof name === 'string' ? name : String(name));
    };
    Element.prototype.hasAttribute = function (name) {
        var s = this != null ? this[SLOT] : undefined;
        if (!s) throw new TypeError('Illegal invocation');
        return N.attr(s.gen, s.id, typeof name === 'string' ? name : String(name)) !== null;
    };
    // A write to an `<img>`'s `src` or `srcset` starts its load over
    // (E54): the marks script reads `complete` and `decode()` from are
    // updated at once, not on the next event.
    function imageWritten(el, name) {
        var n = String(name);
        if (n.length !== 3 && n.length !== 6) return;
        n = n.toLowerCase();
        if ((n === 'src' || n === 'srcset') && el.tagName === 'IMG' && __rk.imageWritten) {
            __rk.imageWritten(el);
        }
    }
    Element.prototype.setAttribute = function (name, value) {
        if (arguments.length < 2) {
            throw new TypeError("Failed to execute 'setAttribute' on 'Element': 2 arguments required.");
        }
        var n = String(name), c0 = n[0];
        // A name that begins with o, s or a (either case) may be one the steps after a write act on
        // (`on<type>`, `async`, `src`, `srcset`): those take the full write. Any other name is a plain write.
        if (c0 === 'o' || c0 === 's' || c0 === 'a' || c0 === 'O' || c0 === 'S' || c0 === 'A') {
            setData(this, 'setAttr', n, String(value), 'setAttribute');
            imageWritten(this, n);
        } else {
            putAttr(this, 'setAttr', n, String(value), 'setAttribute');
        }
    };
    Element.prototype.removeAttribute = function (name) {
        var n = String(name), c0 = n[0];
        if (c0 === 'o' || c0 === 's' || c0 === 'a' || c0 === 'O' || c0 === 'S' || c0 === 'A') {
            setData(this, 'removeAttr', n, null, 'removeAttribute');
            imageWritten(this, n);
        } else {
            putAttr(this, 'removeAttr', n, null, 'removeAttribute');
        }
    };
    Element.prototype.toggleAttribute = function (name, force) {
        var has = this.hasAttribute(name);
        var want = force === undefined ? !has : !!force;
        if (want && !has) this.setAttribute(name, '');
        if (!want && has) this.removeAttribute(name);
        return want;
    };
    Element.prototype.getAttributeNames = function () {
        var names = info(this, 'attrNames');
        return names ? names.split(' ') : [];
    };
    Element.prototype.hasAttributes = function () { return this.getAttributeNames().length > 0; };

    // DOM "insert adjacent" (insertAdjacentElement/Text) and HTML §8.5
    // insertAdjacentHTML. Answers the parent and the node to insert before.
    function adjacentSpot(el, where, method) {
        var w = String(where).toLowerCase();
        if (w === 'beforebegin') return [el.parentNode, el];
        if (w === 'afterbegin') return [el, el.firstChild];
        if (w === 'beforeend') return [el, null];
        if (w === 'afterend') return [el.parentNode, el.nextSibling];
        throw new DOMException("Failed to execute '" + method + "' on 'Element': The value provided ('" +
            where + "') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.",
            'SyntaxError');
    }
    Element.prototype.insertAdjacentElement = function (where, element) {
        if (!(element instanceof Element)) {
            throw new TypeError("Failed to execute 'insertAdjacentElement' on 'Element': " +
                "parameter 2 is not of type 'Element'.");
        }
        var spot = adjacentSpot(this, where, 'insertAdjacentElement');
        if (!spot[0]) return null;
        return spot[0].insertBefore(element, spot[1]);
    };
    Element.prototype.insertAdjacentText = function (where, data) {
        var t = g.document.createTextNode(String(data));
        var spot = adjacentSpot(this, where, 'insertAdjacentText');
        if (spot[0]) spot[0].insertBefore(t, spot[1]);
    };
    Element.prototype.insertAdjacentHTML = function (where, html) {
        var spot = adjacentSpot(this, where, 'insertAdjacentHTML');
        if (!spot[0] || spot[0].nodeType === 9) {
            throw new DOMException("Failed to execute 'insertAdjacentHTML' on 'Element': " +
                "The element has no parent.", 'NoModificationAllowedError');
        }
        // The fragment parses in the context of the element it lands in
        // (<html> parses as <body>), through a detached holder of that name.
        var ctx = spot[0].localName === 'html' ? 'body' : spot[0].localName;
        var holder = spot[0].namespaceURI === 'http://www.w3.org/2000/svg'
            ? document.createElementNS(spot[0].namespaceURI, ctx)
            : create('element', ctx, 'insertAdjacentHTML');
        // The holder is the target's document's, so the markup parses with
        // that document's scripting flag (Chrome for Testing 148).
        ownedBy(holder, spot[0].nodeType === 9 ? spot[0] : spot[0].ownerDocument);
        holder.innerHTML = String(html);
        Array.prototype.slice.call(holder.childNodes).forEach(function (n) {
            spot[0].insertBefore(n, spot[1]);
        });
    };

    // classList: a DOMTokenList over the class attribute, one per element.
    //
    // Every built-in used here is taken at install time (a page's own
    // `String.prototype.split`, `Array.prototype.indexOf`, `Element.prototype.
    // setAttribute` or `Reflect.get` cannot change what the list does), and the
    // class attribute is read and written through the engine's natives, not
    // through the element's JS methods. The token set is kept with the attribute
    // text it was made from: the same text is not parsed twice, and a token array
    // is never changed after it is stored (a change makes a new one), so one a
    // forEach or iterator holds stays a snapshot.
    var DOMTokenList = iface('DOMTokenList');
    var tlState = new WeakMap();
    var tlStr = String, tlSlice = uncurry(String.prototype.slice), tlCode = uncurry(String.prototype.charCodeAt);
    var tlTest = uncurry(RegExp.prototype.test), tlJoin = uncurry(Array.prototype.join), tlGet = Reflect.get;
    var tlCall = uncurry(Function.prototype.call), tlValues = uncurry(Array.prototype.values);
    var TL_SPACE = /[\t\n\f\r ]/, TL_INDEX = /^(0|[1-9][0-9]*)$/;
    function tlOf(list) {
        var st = mapGet(tlState, list);
        if (!st) throw new TypeError('Illegal invocation');
        return st;
    }
    function tlSpace(c) { return c === 32 || c === 9 || c === 10 || c === 12 || c === 13; }
    function tlIndexOf(ts, t) {
        for (var i = 0; i < ts.length; i++) if (ts[i] === t) return i;
        return -1;
    }
    function tlWithout(ts, at) {
        var out = [];
        for (var i = 0; i < ts.length; i++) if (i !== at) out[out.length] = ts[i];
        return out;
    }
    function tlWith(ts, t) {
        var out = [];
        for (var i = 0; i < ts.length; i++) out[i] = ts[i];
        out[out.length] = t;
        return out;
    }
    // The ordered set of tokens in `v`, and whether `v` already is the serialized
    // set (one space between tokens, none at the ends, no repeats).
    function tlParse(st, v) {
        var out = [], n = v.length, i = 0, clean = true;
        while (i < n) {
            if (tlSpace(tlCode(v, i))) {
                if (i === 0 || i === n - 1 || tlCode(v, i) !== 32 || tlSpace(tlCode(v, i + 1))) clean = false;
                i++;
                continue;
            }
            var j = i + 1;
            while (j < n && !tlSpace(tlCode(v, j))) j++;
            var t = tlSlice(v, i, j);
            if (tlIndexOf(out, t) < 0) out[out.length] = t; else clean = false;
            i = j;
        }
        st.ts = out;
        st.clean = clean;
        return out;
    }
    // The tokens now; `st.raw` is the class attribute's text (null: no attribute).
    function tokens(st) {
        var s = st.el[SLOT], v = N.attr(s.gen, s.id, 'class');
        if (st.ts !== null && v === st.raw) return st.ts;
        st.raw = v;
        return tlParse(st, v === null ? '' : v);
    }
    function checkToken(t, method) {
        if (typeof t !== 'string') t = tlStr(t);
        if (t === '') throw new DOMException("Failed to execute '" + method + "' on 'DOMTokenList': The token provided must not be empty.", 'SyntaxError');
        if (tlTest(TL_SPACE, t)) throw new DOMException("Failed to execute '" + method + "' on 'DOMTokenList': The token provided contains HTML space characters.", 'InvalidCharacterError');
        return t;
    }
    // The update steps: the class attribute becomes the serialized set. `text`
    // is that serialization when the caller has it already.
    // setData for the one attribute name `class`, without the steps that only act on another
    // name: `attributeChanged` (on<type> attributes), `HOOKS.scripts.changed` (`async`, `src`)
    // and `HOOKS.frames.changed` (`src`). It keeps the custom-element reaction (`HOOKS.attrs`). Same write, same mutation record, same errors.
    function putClass(el, text) {
        var s = el[SLOT];
        var m = (domVersion++, HOOKS.mutation) && HOOKS.mutation.data(el, 'setAttr', 'class');
        var ar = HOOKS.attrs && HOOKS.watched.class === true && HOOKS.attrs(el, 'setAttr', 'class', true);
        var r = N.write(gen, 'setAttr', s.gen === gen ? s.id : -1, 'class', text);
        if (typeof r === 'string') throw new DOMException("Failed to execute 'setAttribute'.", r);
        if (m) m();
        if (ar) ar();
    }
    function store(st, ts, text) {
        if (text === undefined) text = tlJoin(ts, ' ');
        putClass(st.el, text);
        st.raw = text; st.ts = ts; st.clean = true;
    }
    getter(DOMTokenList.prototype, 'length', function () { return tokens(tlOf(this)).length; });
    accessor(DOMTokenList.prototype, 'value', function () {
            var st = tlOf(this), s = slotOf(st.el), v = N.attr(s.gen, s.id, 'class');
            return v === null ? '' : v;
        },
        function (v) { putClass(tlOf(this).el, tlStr(v)); });
    DOMTokenList.prototype.toString = function () { return this.value; };
    DOMTokenList.prototype.item = function (i) { var ts = tokens(tlOf(this)); i = i >>> 0; return i < ts.length ? ts[i] : null; };
    DOMTokenList.prototype.contains = function (t) { return tlIndexOf(tokens(tlOf(this)), tlStr(t)) >= 0; };
    DOMTokenList.prototype.add = function () {
        var st = tlOf(this), n = arguments.length, args = [];
        for (var k = 0; k < n; k++) args[k] = checkToken(arguments[k], 'add');
        var ts = tokens(st), raw = st.raw, clean = st.clean, grown = false;
        for (var m = 0; m < n; m++) {
            if (tlIndexOf(ts, args[m]) < 0) { ts = tlWith(ts, args[m]); grown = true; }
        }
        // A token already there still rewrites the attribute (DOM's update steps
        // run, so the text is normalized and an observer gets a record).
        if (n === 1 && grown && clean) store(st, ts, raw === null || raw === '' ? args[0] : raw + ' ' + args[0]);
        else if (!grown && clean && raw !== null) store(st, ts, raw);
        else store(st, ts);
    };
    DOMTokenList.prototype.remove = function () {
        var st = tlOf(this), n = arguments.length, args = [];
        for (var k = 0; k < n; k++) args[k] = checkToken(arguments[k], 'remove');
        var ts = tokens(st), kept = ts;
        for (var m = 0; m < n; m++) {
            var at = tlIndexOf(kept, args[m]);
            if (at >= 0) kept = tlWithout(kept, at);
        }
        // DOM's update steps skip writing a class attribute that isn't there.
        if (st.raw === null) return;
        if (kept === ts && st.clean) store(st, ts, st.raw);
        else store(st, kept);
    };
    DOMTokenList.prototype.toggle = function (t, force) {
        t = checkToken(t, 'toggle');
        var st = tlOf(this), ts = tokens(st), i = tlIndexOf(ts, t);
        if (i >= 0 && force !== true) { store(st, tlWithout(ts, i)); return false; }
        if (i < 0 && force !== false) {
            store(st, tlWith(ts, t), st.clean && (st.raw === null || st.raw === '') ? t : st.clean ? st.raw + ' ' + t : undefined);
            return true;
        }
        return i >= 0;
    };
    DOMTokenList.prototype.replace = function (a, b) {
        a = checkToken(a, 'replace'); b = checkToken(b, 'replace');
        var st = tlOf(this), ts = tokens(st), i = tlIndexOf(ts, a);
        if (i < 0) return false;
        // The new token takes the place of whichever of the two came first; the other goes (DOM replace).
        var j = tlIndexOf(ts, b), out = [], first = j >= 0 && j < i ? j : i;
        for (var k = 0; k < ts.length; k++) {
            if (k === first) out[out.length] = b; else if (k !== i && k !== j) out[out.length] = ts[k];
        }
        store(st, out);
        return true;
    };
    // The callback gets (token, index, the list), as Chrome's does, never the kept array,
    // and the set is read again at each step (a callback that removes a class changes what
    // follows, Chrome 148).
    DOMTokenList.prototype.forEach = function (cb, self) {
        var st = tlOf(this), ts = tokens(st);
        if (typeof cb !== 'function') throw new TypeError("Failed to execute 'forEach' on 'DOMTokenList': parameter 1 is not of type 'Function'.");
        for (var i = 0; i < ts.length; i++) {
            tlCall(cb, self, ts[i], i, this);
            ts = tokens(st);
        }
    };
    // The iterator walks the cached token array itself. Safe only while that array is never
    // mutated after it is stored: every update builds a new array (tlWith/tlWithout/tlParse).
    DOMTokenList.prototype[Symbol.iterator] = function () { return tlValues(tokens(tlOf(this))); };
    var classLists = new WeakMap();
    getter(Element.prototype, 'classList', function () {
        slotOf(this);
        var l = mapGet(classLists, this);
        if (!l) {
            var st = { el: this, raw: null, ts: null, clean: true };
            // The indexed getter (`classList[0]`) answers like item(). A property
            // name that does not start with a digit cannot be an index.
            l = new Proxy(Object.create(DOMTokenList.prototype), {
                get: function (t, p, r) {
                    if (typeof p === 'string') {
                        var c = tlCode(p, 0);
                        if (c >= 48 && c <= 57 && tlTest(TL_INDEX, p)) return tokens(st)[+p];
                    }
                    return tlGet(t, p, r);
                }
            });
            mapSet(tlState, l, st);
            mapSet(classLists, this, l);
        }
        return l;
    });

    // Layout geometry (CSSOM View). The engine publishes where each element's
    // box is after a layout (`set_geometry_source`, built on the first read);
    // a read answers from the last
    // layout, so it can be stale between a script's own DOM writes and the
    // next layout. An element with no box (display:none, not rendered, or
    // measured before any layout) reads as all zeros, and has no offsetParent.
    function finite(v) { v = Number(v); return isFinite(v) ? v : 0; }
    function geom(el, why) {
        var raw = info(el, why ? 'geom:' + why : 'geom');
        if (!raw) return null;
        var p = raw.split(' ');
        var n = [];
        for (var i = 0; i < p.length; i++) n.push(finite(p[i]));
        return { x: n[0], y: n[1], w: n[2], h: n[3], bl: n[4], bt: n[5], cw: n[6], ch: n[7], sw: n[8], sh: n[9], pos: n[10], lx: n[11], ly: n[12], rw: n[13], rh: n[14] };
    }
    // What web_scroll.js scrolls an element with; it takes this and deletes
    // it. read: null when the element cannot scroll now.
    g.__rustkit_element_scroll = {
        read: function (el) {
            var raw = info(el, 'scroll');
            if (!raw) return null;
            var p = raw.split(' ');
            return { x: finite(p[0]), y: finite(p[1]) };
        },
        write: function (el, x, y) { var s = slotOf(el); N.scrollElement(s.gen, s.id, x, y); },
        chain: function (el) {
            var raw = info(el, 'scrollChain');
            if (!raw) return null;
            var p = raw.split(' ');
            return { window: p[0] === 'w', scrollers: p.slice(1).map(function (id) { return wrap(+id); }) };
        },
        byId: function (id) { return wrap(id); }
    };
    // What web_animations.js drives the engine's animated-style layer
    // with, kept on the host object. write: the element's entries,
    // `[[property, value, composite], ...]`, or null for none. css: the
    // engine's CSS animations and transitions as of the last layout.
    // control: pause/play/cancel/finish one of them.
    __rk.animatedStyle = {
        write: function (el, entries) {
            var s = slotOf(el);
            N.animate(s.gen, s.id, entries ? JSON.stringify(entries) : null);
        },
        css: function () { return JSON.parse(N.cssAnimations()); },
        control: function (el, kind, id, op) { var s = slotOf(el); N.cssControl(s.gen, s.id, kind, id, op); },
        byId: function (id) { return wrap(id); }
    };
    function scrollOffset(axis) {
        var v = axis === 'x' ? (g.scrollX || g.pageXOffset) : (g.scrollY || g.pageYOffset);
        return finite(typeof v === 'number' ? v : 0);
    }
    // DOMRect is installed after this layer (web_interfaces.js), so it is
    // looked up when a rect is made. Edges are finite: a NaN here is what
    // `Number.parseInt(getComputedStyle(e).borderRadius) / 2` used to hand
    // to elementFromPoint.
    function rect(x, y, w, h) {
        x = finite(x); y = finite(y); w = finite(w); h = finite(h);
        return typeof g.DOMRect === 'function'
            ? new g.DOMRect(x, y, w, h)
            : { x: x, y: y, width: w, height: h, top: y, left: x, right: x + w, bottom: y + h };
    }
    Element.prototype.getBoundingClientRect = function () {
        var b = geom(this);
        if (!b) return rect(0, 0, 0, 0);
        return rect(b.x - scrollOffset('x'), b.y - scrollOffset('y'), b.rw, b.rh);
    };
    Element.prototype.getClientRects = function () {
        var b = geom(this);
        var out = b ? [rect(b.x - scrollOffset('x'), b.y - scrollOffset('y'), b.rw, b.rh)] : [];
        return out;
    };
    function round(v) { return Math.round(v); }
    getter(HTMLElement.prototype, 'offsetWidth', function () { return round(finite(info(this, 'offsetWidth'))); });
    getter(HTMLElement.prototype, 'offsetHeight', function () { return round(finite(info(this, 'offsetHeight'))); });
    // offsetParent: the nearest positioned ancestor with a box, else body
    // (CSSOM View). A static element also stops at the nearest `td`, `th`
    // or `table` with a box: by element name, whatever its display, as
    // Chromium does. null when the element has no box, is fixed, or is the
    // body itself.
    var TABLE_PARENTS = { TD: 1, TH: 1, TABLE: 1 };
    function offsetParentOf(el) {
        var b = geom(el, 'offset');
        if (!b || b.pos === 2) return null;
        var body = document.body;
        if (el === body || el === document.documentElement) return null;
        var isStatic = b.pos === 0;
        for (var p = el.parentElement; p; p = p.parentElement) {
            if (p === body) return body;
            var pb = geom(p, 'offset');
            if (!pb) continue;
            if (pb.pos !== 0) return p;
            if (isStatic && p.namespaceURI === 'http://www.w3.org/1999/xhtml' && TABLE_PARENTS[p.tagName]) return p;
        }
        return body;
    }
    getter(HTMLElement.prototype, 'offsetParent', function () { return offsetParentOf(this); });
    // Offsets are from the offsetParent's padding edge; from the document
    // origin when that is the body.
    function offsetFrom(el, axis) {
        var b = geom(el, 'offset');
        if (!b) return 0;
        var parent = offsetParentOf(el);
        var base = 0;
        if (parent && parent !== document.body) {
            var pb = geom(parent, 'offset');
            if (pb) base = axis === 'x' ? pb.lx + pb.bl : pb.ly + pb.bt;
        }
        return round((axis === 'x' ? b.lx : b.ly) - base);
    }
    getter(HTMLElement.prototype, 'offsetLeft', function () { return offsetFrom(this, 'x'); });
    getter(HTMLElement.prototype, 'offsetTop', function () { return offsetFrom(this, 'y'); });
    // getComputedStyle. The engine publishes each styled element's computed
    // style (`set_computed_styles`), with or without a box; a read answers
    // from the last layout, with the element's own inline declarations laid
    // over it so that `el.style.display = 'none'` is seen at once. An
    // element with no published style after a layout was not styled (a
    // descendant of display:none, or <head>, <script>, <style>, ...): its
    // display reads 'none'. Before any layout everything reads as the empty
    // string. Custom properties come as `custom` rows on the nearest
    // element (self or ancestor) whose set is its own; `customVars` walks up.
    var COMPUTED_NAMES = {};
    // What a property reads when the engine published no row for it: Chromium's
    // serialized initial value (`computed_read.rs` publishes only what differs).
    var COMPUTED_INITIAL = {
        '-webkit-box-orient': 'horizontal', '-webkit-clip-path': 'none', '-webkit-filter': 'none',
        '-webkit-line-clamp': 'none', '-webkit-mask': 'none', '-webkit-mask-clip': 'border-box',
        '-webkit-mask-image': 'none', '-webkit-mask-origin': 'border-box',
        '-webkit-mask-position': '0% 0%', '-webkit-mask-repeat': 'repeat',
        '-webkit-mask-size': 'auto', '-webkit-text-fill-color': 'rgb(0, 0, 0)',
        'align-content': 'normal', 'align-items': 'normal', 'align-self': 'auto',
        'animation': 'none 0s ease 0s 1 normal none running', 'animation-delay': '0s',
        'animation-direction': 'normal', 'animation-duration': '0s', 'animation-fill-mode': 'none',
        'animation-iteration-count': '1', 'animation-name': 'none',
        'animation-play-state': 'running', 'animation-timing-function': 'ease',
        'aspect-ratio': 'auto', 'backdrop-filter': 'none',
        'background': 'rgba(0, 0, 0, 0) none repeat scroll 0% 0% / auto padding-box border-box',
        'background-clip': 'border-box', 'background-image': 'none',
        'background-origin': 'padding-box', 'background-position': '0% 0%',
        'background-position-x': '0%', 'background-position-y': '0%',
        'background-repeat': 'repeat', 'background-size': 'auto',
        'border': '0px none rgb(0, 0, 0)', 'border-block': '0px none rgb(0, 0, 0)',
        'border-block-end': '0px none rgb(0, 0, 0)', 'border-block-start': '0px none rgb(0, 0, 0)',
        'border-bottom': '0px none rgb(0, 0, 0)', 'border-bottom-color': 'rgb(0, 0, 0)',
        'border-bottom-style': 'none', 'border-collapse': 'separate',
        'border-color': 'rgb(0, 0, 0)', 'border-end-end-radius': '0px',
        'border-end-start-radius': '0px', 'border-inline': '0px none rgb(0, 0, 0)',
        'border-inline-end': '0px none rgb(0, 0, 0)',
        'border-inline-start': '0px none rgb(0, 0, 0)', 'border-left': '0px none rgb(0, 0, 0)',
        'border-left-color': 'rgb(0, 0, 0)', 'border-left-style': 'none',
        'border-right': '0px none rgb(0, 0, 0)', 'border-right-color': 'rgb(0, 0, 0)',
        'border-right-style': 'none', 'border-spacing': '0px', 'border-start-end-radius': '0px',
        'border-start-start-radius': '0px', 'border-style': 'none',
        'border-top': '0px none rgb(0, 0, 0)', 'border-top-color': 'rgb(0, 0, 0)',
        'border-top-style': 'none', 'border-width': '0px', 'box-shadow': 'none', 'clear': 'none',
        'clip-path': 'none', 'column-count': 'auto', 'column-gap': 'normal', 'container': 'none',
        'container-name': 'none', 'container-type': 'normal', 'cursor': 'auto', 'filter': 'none', 'flex': '0 1 auto',
        'flex-basis': 'auto', 'flex-flow': 'row nowrap', 'flex-grow': '0', 'flex-shrink': '1',
        'flex-wrap': 'nowrap', 'font': '16px Times', 'gap': 'normal', 'grid-area': 'auto',
        'grid-auto-columns': 'auto', 'grid-auto-flow': 'row', 'grid-auto-rows': 'auto',
        'grid-column': 'auto', 'grid-column-end': 'auto', 'grid-column-start': 'auto',
        'grid-row': 'auto', 'grid-row-end': 'auto', 'grid-row-start': 'auto',
        'grid-template': 'none', 'grid-template-areas': 'none', 'grid-template-columns': 'none',
        'grid-template-rows': 'none', 'inset': 'auto', 'inset-block': 'auto',
        'inset-block-end': 'auto', 'inset-block-start': 'auto', 'inset-inline': 'auto',
        'inset-inline-end': 'auto', 'inset-inline-start': 'auto', 'justify-content': 'normal',
        'justify-items': 'normal', 'justify-self': 'auto', 'line-break': 'auto', 'margin': '0px',
        'margin-block': '0px', 'margin-block-end': '0px', 'margin-block-start': '0px',
        'margin-inline': '0px', 'margin-inline-end': '0px', 'margin-inline-start': '0px',
        'mask': 'none', 'mask-clip': 'border-box', 'mask-image': 'none',
        'mask-origin': 'border-box', 'mask-position': '0% 0%', 'mask-repeat': 'repeat',
        'mask-size': 'auto', 'max-height': 'none', 'max-width': 'none', 'min-height': '0px',
        'min-width': '0px', 'object-fit': 'fill', 'object-position': '50% 50%', 'order': '0',
        'overflow': 'visible', 'overflow-wrap': 'normal', 'padding': '0px', 'padding-block': '0px',
        'padding-block-end': '0px', 'padding-block-start': '0px', 'padding-inline': '0px',
        'padding-inline-end': '0px', 'padding-inline-start': '0px', 'place-content': 'normal',
        'place-items': 'normal', 'place-self': 'auto', 'rotate': 'none', 'row-gap': 'normal',
        'scale': 'none', 'text-decoration': 'none', 'text-decoration-color': 'rgb(0, 0, 0)',
        'text-decoration-line': 'none', 'text-decoration-style': 'solid', 'text-overflow': 'clip',
        'transform': 'none', 'transition': 'all', 'transition-delay': '0s',
        'transition-duration': '0s', 'transition-property': 'all',
        'transition-timing-function': 'ease', 'translate': 'none', 'vertical-align': 'baseline',
        'word-break': 'normal', 'word-spacing': '0px', 'word-wrap': 'normal'
    };
    // `hasOwn` here is the install-time helper declared above, with the event records.
    // Names a read answers but an enumeration leaves out, as Chromium does:
    // shorthands (still readable by name).
    var COMPUTED_SHORTHANDS = {};
    ('animation background border border-block border-block-end border-block-start border-bottom ' +
     'border-color border-inline border-inline-end border-inline-start border-left border-radius ' +
     'border-right border-style border-top border-width container flex flex-flow font gap grid-area ' +
     'grid-column grid-row grid-template inset inset-block inset-inline margin margin-block ' +
     'margin-inline mask -webkit-mask outline overflow padding padding-block padding-inline place-content ' +
     'place-items place-self text-decoration transition').split(' ').forEach(function (n) {
        COMPUTED_SHORTHANDS[n] = true;
    });
    // `-webkit-` names Chromium answers as the unprefixed property.
    var WEBKIT_ALIASES = {};
    ('transform transform-origin transition transition-property transition-duration ' +
     'transition-delay transition-timing-function animation animation-name animation-duration ' +
     'animation-delay animation-timing-function animation-iteration-count animation-direction ' +
     'animation-fill-mode animation-play-state box-shadow box-sizing flex flex-grow flex-shrink ' +
     'flex-basis flex-direction flex-wrap flex-flow order justify-content align-items align-self ' +
     'align-content border-radius border-top-left-radius border-top-right-radius ' +
     'border-bottom-right-radius border-bottom-left-radius opacity').split(' ').forEach(function (n) {
        WEBKIT_ALIASES['-webkit-' + n] = n;
    });
    // `m.__fill` says whether the initial values stand behind the rows:
    // looked up on read, never copied (`true`, or `'pseudo'`, which leaves
    // out what a box that was never laid out cannot answer).
    function initialOf(m, n) {
        var fill = m.__fill;
        if (!fill || !hasOwn(COMPUTED_INITIAL, n)) return undefined;
        if (fill === 'pseudo' && /^(margin|padding|inset|transform-origin)/.test(n)) return undefined;
        return COMPUTED_INITIAL[n];
    }
    function computedValue(m, n) {
        if (hasOwn(m, n)) return m[n];
        var v = initialOf(m, n);
        if (v === undefined && hasOwn(WEBKIT_ALIASES, n)) return computedValue(m, WEBKIT_ALIASES[n]);
        return v;
    }
    function markFill(m, how) {
        Object.defineProperty(m, '__fill', { value: how, enumerable: false });
    }
    // Inline text the engine is known to drop or to keep only in part: the
    // published row (or the initial value) would be a confident wrong answer,
    // where the text is what the page wrote. Listed in #866.
    function lossyInline(name, v) {
        var t = v.toLowerCase().trim();
        var listed = function () {
            var depth = 0;
            for (var i = 0; i < t.length; i++) {
                var c = t.charAt(i);
                if (c === '(') depth++;
                else if (c === ')') depth--;
                else if (c === ',' && depth === 0) return true;
            }
            return false;
        };
        if (/^(transition|animation)/.test(name) && name !== 'transition-property') return listed();
        if (name === 'box-shadow') return listed();
        if (name === 'transform') {
            return /(3d|rotate[xyz]|translatez|scalez|perspective)\s*\(/.test(t) || /[0-9.](vw|vh|vmin|vmax)\b/.test(t);
        }
        if (name === 'text-decoration') {
            return t.split(/\s+/).some(function (w) { return !/^(none|underline|overline|line-through)$/.test(w); });
        }
        if (name === 'border-color' || name === 'overflow') return /\s/.test(t.replace(/\([^)]*\)/g, ''));
        if (name === 'vertical-align') return /[0-9]/.test(t);
        if (name === 'aspect-ratio') return t.indexOf('/') < 0 && t.indexOf('.') >= 0;
        return name === 'flex-flow' || name === 'background-position-x' || name === 'background-position-y';
    }
    var LOSSY_LONGHANDS = {
        'transition': ['transition-property', 'transition-duration', 'transition-delay', 'transition-timing-function'],
        'animation': ['animation-name', 'animation-duration', 'animation-delay', 'animation-timing-function',
            'animation-iteration-count', 'animation-direction', 'animation-fill-mode', 'animation-play-state'],
        'border-color': ['border-top-color', 'border-right-color', 'border-bottom-color', 'border-left-color'],
        'text-decoration': ['text-decoration-line', 'text-decoration-style', 'text-decoration-color']
    };
    var REPLACED = { IMG: 1, VIDEO: 1, CANVAS: 1, IFRAME: 1, INPUT: 1, SELECT: 1, TEXTAREA: 1,
        BUTTON: 1, OBJECT: 1, EMBED: 1, SVG: 1 };
    // Where layout does not apply, `width`/`height` are the declared values
    // (Chromium's resolved value is the used one only for a laid-out box).
    function declaredBox(el, m, name) {
        if (name !== 'width' && name !== 'height') return false;
        if (m.display === 'none') return true;
        return m.display === 'inline' && !hasOwn(REPLACED, String(el.tagName || '').toUpperCase());
    }
    // Memoized: a page reads the same few dozen names over and over.
    var KEBAB = Object.create(null);
    function kebab(p) {
        var k = KEBAB[p];
        if (k === undefined) {
            k = KEBAB[p] = p.replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); });
        }
        return k;
    }
    function customVars(el) {
        for (var e = el; e; e = e.parentElement) {
            var raw = info(e, 'cstyle');
            if (!raw || raw.indexOf('\ncustom\t') < 0) continue;
            var vars = {};
            raw.split('\n').forEach(function (line) {
                if (line.indexOf('custom\t') !== 0) return;
                var rest = line.slice(7), j = rest.indexOf('\t');
                if (j > 0) vars[rest.slice(0, j)] = rest.slice(j + 1);
            });
            return vars;
        }
        return null;
    }
    // REBUILD-AUDIT-READS: the properties whose resolved value is the used value, which
    // only a layout knows (CSSOM §9 "resolved value": `height`, `margin-*`, `padding-*`,
    // `width` are the used value for an element that is rendered; `bottom`, `left`, `right`,
    // `top` the used value for a positioned element; Blink's `IsLayoutDependent` adds the
    // logical sizes and insets, `transform` (a matrix with percentages resolved against the
    // box), `transform-origin`, `perspective-origin` and the grid templates (the used track
    // sizes)). `line-height` is the resolved computed value (`normal`, or px from the font
    // size): no layout. RustKit adds the border widths and styles and the corner radii (and
    // every shorthand and logical name over them): Blink reads them off the computed style,
    // but `computed_style_lines` takes the widths from the laid-out box (a `none` style is
    // told from its zero width) and resolves radii against the border box, so a box that was
    // never laid out reads 0. A read of one of these lays the page out first (forced layout),
    // as before; every other property reads a style-only build (`cstyle`). Names arrive
    // kebab-cased, flow-relative sizes already mapped to `width`/`height`.
    var LAYOUT_DEPENDENT = { 'width': 1, 'height': 1, 'top': 1, 'right': 1, 'bottom': 1, 'left': 1,
        'transform': 1, 'transform-origin': 1, 'perspective-origin': 1,
        'grid-template-columns': 1, 'grid-template-rows': 1, 'grid-template': 1, 'grid': 1 };
    function layoutDependent(n) {
        if (hasOwn(WEBKIT_ALIASES, n)) n = WEBKIT_ALIASES[n];
        if (hasOwn(LAYOUT_DEPENDENT, n) || /^(margin|padding|inset)(-|$)/.test(n)) return true;
        return /^border(-|$)/.test(n) && !/(-color|^border-(collapse|spacing|image.*))$/.test(n);
    }
    // `mode` 'layout' reads the last layout, laid out again after a write (`computed`);
    // 'style' reads a style-only build (`cstyle`, REBUILD-AUDIT-READS).
    function computedMap(el, pseudo, mode) {
        var style = mode === 'style';
        var raw = info(el, style ? 'cstyle' : 'computed');
        var m = {}, own = null, prefix = pseudo ? pseudo + ' ' : null;
        if (raw) {
            raw.split('\n').forEach(function (line) {
                var i = line.indexOf('\t');
                if (i <= 0) return;
                var name = line.slice(0, i);
                if (name === 'custom') return;
                // The element's rows, then its pseudo-elements' (`::before name`).
                if (name.charAt(0) !== ':') m[name] = line.slice(i + 1);
                else if (prefix && name.indexOf(prefix) === 0) {
                    var key = name.slice(prefix.length), val = line.slice(i + 1);
                    own = own || {};
                    if (key === 'custom') {
                        // The pseudo's own custom properties (`--c\tvalue`):
                        // only a pseudo that declares some publishes them.
                        var j = val.indexOf('\t');
                        if (j > 0) {
                            if (!own.__vars) Object.defineProperty(own, '__vars', { value: {}, enumerable: false });
                            own.__vars[val.slice(0, j)] = val.slice(j + 1);
                        }
                    } else own[key] = val;
                }
            });
            markFill(m, true);
        } else if (info(el, style ? 'haslayout' : 'laidout')) {
            m.display = 'none';
            m.visibility = 'visible';
        }
        // Unset radii are 0px, the way Chrome serialises the computed
        // initial value. An empty string makes Number.parseInt return NaN.
        if (raw || info(el, style ? 'haslayout' : 'laidout')) {
            ['border-radius', 'border-top-left-radius', 'border-top-right-radius',
             'border-bottom-right-radius', 'border-bottom-left-radius'].forEach(function (n) {
                if (!Object.prototype.hasOwnProperty.call(m, n)) m[n] = '0px';
            });
        }
        // A layout that has seen the attribute already answers for what it
        // publishes: `transform: rotate(10deg)` reads a matrix, `width: 50%`
        // pixels. The text stands in where the engine published no row (the
        // initial values stand behind the rows, they are not rows), where the
        // row is empty, where the engine is known to drop part of the value,
        // where layout does not apply, and when the write has not been laid
        // out (the forced-layout budget). `display: none` has no transform.
        // A declaration `el.style` leaves out (a bad url, CH2.E29) is not
        // here at all, so the cascaded value shows. No row cannot be read as
        // "initial" in general: the engine stores `justify-content:
        // flex-start` and `align-items: stretch` as its defaults
        // and publishes no row for them, where Chromium reads the value.
        var inline = el.style;
        if (inline) {
            var stale = !!info(el, style ? 'stale:style' : 'stale');
            var slot = inline.length ? slotOf(el) : null;
            // A flow-relative size and its physical property are one property (LOGICAL-SIZE):
            // the later of the two declarations is the one that counts, under the physical name.
            // Only when the inline style holds a flow-relative size does this change anything.
            var lastOf = null;
            for (var i = 0; i < inline.length; i++) {
                if (hasOwn(LOGICAL_SIZES, inline.item(i))) { lastOf = {}; break; }
            }
            if (lastOf) {
                for (var i = 0; i < inline.length; i++) {
                    var nm = inline.item(i);
                    if (hasOwn(LOGICAL_SIZES, nm)) lastOf[LOGICAL_SIZES[nm]] = i;
                    else if (hasOwn(PHYSICAL_SIZES, nm)) lastOf[nm] = i;
                }
            }
            for (var i = 0; i < inline.length; i++) {
                var name = inline.item(i);
                // Computed custom properties come from the published set,
                // including the empty set for invalid or cyclic values.
                // Inline text can contain var() or lose to !important.
                if (raw && !stale && name.indexOf('--') === 0) continue;
                var v = inline.getPropertyValue(name);
                if (lastOf) {
                    // An earlier declaration of the same size is overridden; a flow-relative one
                    // stands in for its physical property from here on.
                    var physical = hasOwn(LOGICAL_SIZES, name) ? LOGICAL_SIZES[name] : name;
                    if (hasOwn(lastOf, physical)) {
                        if (lastOf[physical] !== i) continue;
                        name = physical;
                    }
                }
                if (!v) continue;
                // An animated property (Web Animations' layer, a CSS
                // animation or transition) reads the engine's row: the
                // animation is above the inline text in the cascade.
                if (slot && N.animated(slot.gen, slot.id, name)) continue;
                if (name === 'opacity') {
                    // #861: a plain value is seen at once, as a number in 0..1.
                    // What needs the cascade (`calc()`, `var()`, `inherit`) or
                    // is invalid reads the last layout's row.
                    if (/^[+-]?(\d*\.)?\d+(e[+-]?\d+)?%?$/i.test(v)) {
                        var n = parseFloat(v) / (v.charAt(v.length - 1) === '%' ? 100 : 1);
                        m[name] = String(Math.min(1, Math.max(0, n)));
                    }
                    continue;
                }
                if (name === 'transform' && m.display === 'none' && !stale) continue;
                var lossy = !stale && lossyInline(name, v);
                if (stale || lossy || !hasOwn(m, name) || m[name] === '' || declaredBox(el, m, name)) {
                    m[name] = v;
                }
                // The longhands of a shorthand the engine dropped part of are
                // unknown too: they read '' (as before #866), not a guess.
                if (lossy && hasOwn(LOSSY_LONGHANDS, name)) {
                    LOSSY_LONGHANDS[name].forEach(function (n) { if (!inline.getPropertyValue(n)) m[n] = ''; });
                }
            }
        }
        return pseudo ? pseudoMap(m, own, pseudo) : m;
    }
    // What a pseudo-element reads: its own cascaded rows, or, with no rule
    // that set `content`, the initial values and what it inherits.
    var INHERITED = ['color', 'font-family', 'font-size', 'font-style', 'font-weight', 'letter-spacing',
        'line-height', 'text-align', 'text-transform', 'visibility', 'white-space'];
    function pseudoMap(m, own, pseudo) {
        var isBox = pseudo === '::before' || pseudo === '::after';
        if (own) {
            if (own.content === 'normal') own.content = 'none';
            markFill(own, 'pseudo');
            return own;
        }
        if (!m.display) return {};
        var out = { display: 'inline', position: 'static', width: 'auto', height: 'auto',
            content: isBox ? 'none' : 'normal' };
        INHERITED.forEach(function (n) { if (m[n]) out[n] = m[n]; });
        return out;
    }
    // The canonical name of getComputedStyle's second argument, '' for the
    // element itself, or null for one that names no pseudo-element.
    function pseudoArgument(p) {
        if (p === undefined || p === null) return '';
        p = String(p).toLowerCase();
        if (p === '') return '';
        var named = /^(?:::?)?(before|after|first-line|first-letter)$/.exec(p);
        if (named) return '::' + named[1];
        return /^::(marker|selection|backdrop|placeholder)$/.test(p) ? p : null;
    }
    // css-logical-1 §4.1 in horizontal-tb: the flow-relative sizes are the physical ones.
    var LOGICAL_SIZES = {
        'inline-size': 'width', 'block-size': 'height',
        'min-inline-size': 'min-width', 'min-block-size': 'min-height',
        'max-inline-size': 'max-width', 'max-block-size': 'max-height'
    };
    var PHYSICAL_SIZES = { 'width': 1, 'height': 1, 'min-width': 1, 'min-height': 1, 'max-width': 1, 'max-height': 1 };
    function makeComputed(el, pseudo) {
        // REBUILD-AUDIT-READS: nothing is resolved at the call. The first read of a property
        // takes the map of its kind (`layoutDependent`): a layout's, or a style-only build's.
        // Each map is kept once taken, as the one map was before, so a value read stays what
        // it read; the map not yet taken reads the DOM as it is at its first read.
        var maps = { layout: null, style: null };
        function mapOf(mode) {
            return maps[mode] || (maps[mode] = pseudo === null ? {} : computedMap(el, pseudo, mode));
        }
        function mapFor(n) { return mapOf(layoutDependent(n) ? 'layout' : 'style'); }
        // Listed on demand: a read of one property should not pay for the
        // list. Longhands with a value, `-webkit-` names last, as Chromium.
        // Built once per object. Only a published value can be empty; a name
        // from the initial table never is, so it is not looked at.
        var sorted = null;
        function names() {
            if (sorted) return sorted;
            var seen = Object.create(null), list = [];
            var add = function (n) {
                if (seen[n] || hasOwn(COMPUTED_SHORTHANDS, n)) return;
                seen[n] = true;
                list.push(n);
            };
            // The list is the whole declaration: the layout's map.
            var m = mapOf('layout');
            for (var n in m) {
                if (hasOwn(m, n) && m[n] !== '') add(n);
                else if (hasOwn(m, n)) seen[n] = true;
            }
            if (m.__fill) {
                for (var k in COMPUTED_INITIAL) {
                    if (!(k in seen) && initialOf(m, k) !== undefined) add(k);
                }
                var vars = publishedVars();
                if (vars) Object.keys(vars).forEach(add);
            }
            var webkit = [], plain = [];
            list.forEach(function (x) { (x.charCodeAt(0) === 45 ? webkit : plain).push(x); });
            sorted = plain.sort().concat(webkit.sort());
            return sorted;
        }
        var cache = Object.create(null);
        function read(n, vars) {
            var v = cache[n];
            if (v !== undefined) return v;
            // A flow-relative size reads its physical property (horizontal-tb; LOGICAL-SIZE).
            var name = hasOwn(LOGICAL_SIZES, n) ? LOGICAL_SIZES[n] : n;
            v = computedValue(mapFor(name), name);
            if (v === undefined) return customValue(n, vars);
            return (cache[n] = v);
        }
        var decl = Object.create(CSSStyleDeclaration.prototype);
        function ro() { throw new DOMException('These styles are computed, and therefore read-only.', 'NoModificationAllowedError'); }
        // A retained getComputedStyle object can outlive the current
        // publication. Only share the set within one serialization.
        function publishedVars() {
            return mapOf('style').__vars || customVars(el);
        }
        function customValue(n, vars) {
            if (pseudo === null || n.indexOf('--') !== 0) return '';
            if (vars === undefined) vars = publishedVars();
            return vars && Object.prototype.hasOwnProperty.call(vars, n) ? vars[n] : '';
        }
        var own = {
            // A custom property name is case-sensitive (Primer's
            // `--fgColor-*`): only a standard property is kebab-cased.
            getPropertyValue: function (n) { n = String(n); if (n.indexOf('--') !== 0) n = kebab(n); return read(n); },
            getPropertyPriority: function () { return ''; },
            item: function (i) { return names()[i >>> 0] || ''; },
            setProperty: ro, removeProperty: ro,
            parentRule: null
        };
        Object.keys(own).forEach(function (k) {
            Object.defineProperty(decl, k, { value: own[k], writable: false, configurable: true, enumerable: false });
        });
        Object.defineProperty(decl, 'cssText', { configurable: true, enumerable: false,
            get: function () {
                var list = names(), vars = publishedVars();
                return list.map(function (n) { return n + ': ' + read(n, vars) + ';'; }).join(' ');
            } });
        Object.defineProperty(decl, 'length', { configurable: true, enumerable: false,
            get: function () { return names().length; } });
        return new Proxy(decl, {
            get: function (t, p, r) {
                if (typeof p !== 'string') return Reflect.get(t, p, r);
                var c0 = p.charCodeAt(0);
                if (c0 >= 48 && c0 <= 57 && /^(0|[1-9][0-9]*)$/.test(p)) return names()[+p];
                if (p in t) return Reflect.get(t, p, r);
                var n = p.indexOf('--') === 0 ? p : kebab(p).replace(/^webkit-/, '-webkit-');
                return p === 'cssFloat' ? (mapOf('style')['float'] || '') : read(n);
            },
            set: function (t, p) { if (typeof p === 'string' && !(p in t)) ro(); return false; }
        });
    }
    g.getComputedStyle = function getComputedStyle(el, pseudo) {
        if (!el || el.nodeType !== 1) {
            throw new TypeError("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'.");
        }
        return makeComputed(el, pseudoArgument(pseudo));
    };

    // The root element's client size is the viewport's, and its scroll size
    // is the document's (the body's bottom/right edge, at least the viewport).
    function isRoot(el) { return el === document.documentElement; }
    function viewport(axis) {
        var v = axis === 'x' ? g.innerWidth : g.innerHeight;
        return typeof v === 'number' ? v : 0;
    }
    function documentExtent(axis) {
        var body = document.body, b = body ? geom(body) : null;
        var edge = b ? (axis === 'x' ? b.x + b.w + b.sw - b.cw : b.y + b.h + b.sh - b.ch) : 0;
        return Math.max(viewport(axis), edge);
    }
    getter(Element.prototype, 'clientWidth', function () {
        if (isRoot(this)) return round(viewport('x'));
        var b = geom(this, 'client'); return b ? round(b.cw) : 0;
    });
    getter(Element.prototype, 'clientHeight', function () {
        if (isRoot(this)) return round(viewport('y'));
        var b = geom(this, 'client'); return b ? round(b.ch) : 0;
    });
    getter(Element.prototype, 'clientLeft', function () { var b = geom(this, 'client'); return b ? round(b.bl) : 0; });
    getter(Element.prototype, 'clientTop', function () { var b = geom(this, 'client'); return b ? round(b.bt) : 0; });
    getter(Element.prototype, 'scrollWidth', function () {
        if (isRoot(this)) return round(documentExtent('x'));
        var b = geom(this, 'scroll_size'); return b ? round(Math.max(b.sw, b.cw)) : 0;
    });
    getter(Element.prototype, 'scrollHeight', function () {
        if (isRoot(this)) return round(documentExtent('y'));
        var b = geom(this, 'scroll_size'); return b ? round(Math.max(b.sh, b.ch)) : 0;
    });

    // style: a CSSStyleDeclaration over the style attribute, one per
    // element. Reads parse the attribute; writes reserialize it, so the
    // cascade sees them through the attribute (and the write marks Style).
    var CSSStyleDeclaration = iface('CSSStyleDeclaration');
    var OWNER = Symbol('rustkit.styleOwner');
    // The attribute is a declaration list (CH2.E27): only a top-level `;`
    // ends a declaration, not one inside a string, a ()/[]/{} block, an
    // unquoted url( token (one token to its first unescaped `)`, with no
    // string, comment or block inside: `url(a/*b)`, `url(it's)`) or a
    // comment; `\;` is text. Comments drop out. At the end a custom property
    // keeps its text as written; any other declaration gets its open url,
    // string and blocks closed. rustkit_cssparser::split_declaration_list is
    // the Rust copy of this rule; both run declaration_list_cases.json.
    function splitDecls(text) {
        var out = [], cur = '', closers = [], quote = null, openUrl = false, i = 0, c, j;
        var pairs = objCreate(null);
        pairs['('] = ')'; pairs['['] = ']'; pairs['{'] = '}';
        while (i < text.length) {
            c = text.charAt(i++);
            if (c === '\\') { cur += c + text.charAt(i++); continue; }
            if (quote) { if (c === quote) quote = null; cur += c; continue; }
            if (c === '/' && text.charAt(i) === '*') {
                var end = text.indexOf('*/', i + 1);
                i = end < 0 ? text.length : end + 2;
                cur += ' ';
                continue;
            }
            if (c === '(' && /(^|[^\w\-\\\u0080-￿])url$/i.test(cur)) {
                cur += c;
                for (j = i; j < text.length && /\s/.test(text.charAt(j)); j++) {}
                if (text.charAt(j) === '"' || text.charAt(j) === "'") { closers.push(')'); continue; }
                openUrl = true;
                while (i < text.length) {
                    c = text.charAt(i++);
                    cur += c;
                    if (c === '\\') cur += text.charAt(i++);
                    else if (c === ')') { openUrl = false; break; }
                }
                continue;
            }
            if (c === '"' || c === "'") quote = c;
            else if (pairs[c]) closers.push(pairs[c]);
            else if (closers.length && c === closers[closers.length - 1]) closers.pop();
            else if (c === ';' && !closers.length) { out.push(cur); cur = ''; continue; }
            cur += c;
        }
        if (!/^\s*--/.test(cur)) {
            if (openUrl) cur += ')';
            if (quote) cur += quote;
            while (closers.length) cur += closers.pop();
        }
        out.push(cur);
        return out;
    }
    // A value holding a bad url (CSS Syntax 3 §4.3.6: an unquoted url with a
    // quote, `(`, inner whitespace, a control character or a broken escape in
    // it) is invalid for every property, so the declaration is not in the
    // block (CH2.E29: Chromium's `el.style.length` leaves it out and the
    // earlier value stands). The same rule as `rustkit_css::mask::parse_css_url`.
    //
    // The value is read as the CSS tokenizer reads it (SEC-STYLE-URL): a
    // function name is an identifier with its escapes decoded (`\75rl(` is
    // `url(`), strings and comments are skipped, an identifier after `#` or
    // `@`, or one that starts with a digit, is not a function name, and
    // whitespace is CSS whitespace. Pinned against Chrome 148 in
    // style_value_url_tests.rs. Every built-in it uses is taken now, so page
    // script cannot change the answer.
    //
    // Only a `url(` or an escape can make a value bad, so a value with
    // neither (almost every value a page writes) is answered by one search.
    var urlLower = uncurry(String.prototype.toLowerCase), urlIndexOf = uncurry(String.prototype.indexOf);
    var urlCode = uncurry(String.prototype.charCodeAt);
    // A property name or priority as the declaration methods compare it, with the same taken built-ins.
    var cssTrim = uncurry(String.prototype.trim), toDOMString = String;
    function propertyName(name) {
        name = cssTrim(toDOMString(name));
        return urlCode(name, 0) === 45 && urlCode(name, 1) === 45 ? name : urlLower(name);
    }
    function cssNewline(c) { return c === 10 || c === 13 || c === 12; }
    function cssSpace(c) { return c === 32 || c === 9 || cssNewline(c); }
    // A value without its leading and trailing CSS whitespace (space, tab, newlines; not NBSP or the other
    // characters JavaScript's trim takes, which CSS reads as name characters).
    var cssSlice = uncurry(String.prototype.slice);
    function cssTrimValue(v) {
        var a = 0, b = v.length;
        while (a < b && cssSpace(urlCode(v, a))) a++;
        while (b > a && cssSpace(urlCode(v, b - 1))) b--;
        return a === 0 && b === v.length ? v : cssSlice(v, a, b);
    }
    function hexValue(c) {
        if (c >= 48 && c <= 57) return c - 48;
        if (c >= 65 && c <= 70) return c - 55;
        if (c >= 97 && c <= 102) return c - 87;
        return -1;
    }
    function identCode(c) {
        return (c >= 97 && c <= 122) || (c >= 65 && c <= 90) || (c >= 48 && c <= 57) || c === 95 || c === 45 || c >= 128;
    }
    // A backslash at `i` starts an escape unless a newline follows it.
    function validEscape(value, i) {
        return urlCode(value, i) === 92 && !(i + 1 < value.length && cssNewline(urlCode(value, i + 1)));
    }
    // The index just past the escape whose backslash is at `i` (§4.3.7: up to six hex digits and one
    // whitespace, or one other character).
    function escapeEnd(value, i) {
        var n = value.length, j = i + 1, k;
        if (j >= n) return j;
        if (hexValue(urlCode(value, j)) < 0) return j + 1;
        for (k = 0; k < 6 && j < n && hexValue(urlCode(value, j)) >= 0; k++) j++;
        if (j + 1 < n && urlCode(value, j) === 13 && urlCode(value, j + 1) === 10) return j + 2;
        if (j < n && cssSpace(urlCode(value, j))) return j + 1;
        return j;
    }
    // Characters the engine's url reader (`rustkit_css::mask::parse_css_url`: Rust's `char::is_whitespace` and
    // `is_control`) refuses in an unquoted url although CSS does not (NUL reads as U+FFFD, NBSP is a url
    // character): refused here too while the engine does, so a value kept here is one the engine reads alike.
    function engineRefusesInUrl(c) {
        return c === 0 || (c >= 0x7f && c <= 0x9f) || c === 0xa0 || c === 0x1680 || (c >= 0x2000 && c <= 0x200a) ||
            c === 0x2028 || c === 0x2029 || c === 0x202f || c === 0x205f || c === 0x3000;
    }
    function hasBadUrl(value) {
        if (urlIndexOf(urlLower(value), 'url(') < 0 && urlIndexOf(value, '\\') < 0) return false;
        var n = value.length, i = 0, c, q, h, k, cp, prev = -1;
        while (i < n) {
            c = urlCode(value, i);
            if (c === 34 || c === 39) {
                // A string: to its closing quote; a backslash takes the next character.
                for (i++; i < n; i++) {
                    q = urlCode(value, i);
                    if (q === 92) { i++; continue; }
                    if (q === c || cssNewline(q)) break;
                }
                prev = c; i++;
                continue;
            }
            if (c === 47 && i + 1 < n && urlCode(value, i + 1) === 42) {
                k = urlIndexOf(value, '*/', i + 2);
                i = k < 0 ? n : k + 2;
                prev = 32;
                continue;
            }
            if (!identCode(c) && !validEscape(value, i)) { prev = c; i++; continue; }
            // An identifier run, decoded: its length and its first three code points (plain variables, not an
            // array page script could reach through Array.prototype).
            var count = 0, c0 = -1, c1 = -1, c2 = -1;
            while (i < n) {
                c = urlCode(value, i);
                if (identCode(c)) { cp = c; i++; }
                else if (validEscape(value, i)) {
                    i++;
                    if (i >= n) { cp = 0xfffd; }
                    else if (hexValue(urlCode(value, i)) >= 0) {
                        cp = 0;
                        for (k = 0; k < 6 && i < n && (h = hexValue(urlCode(value, i))) >= 0; k++, i++) cp = cp * 16 + h;
                        if (i < n && urlCode(value, i) === 13 && i + 1 < n && urlCode(value, i + 1) === 10) i += 2;
                        else if (i < n && cssSpace(urlCode(value, i))) i++;
                        if (cp === 0 || (cp >= 0xd800 && cp <= 0xdfff) || cp > 0x10ffff) cp = 0xfffd;
                    } else { cp = urlCode(value, i); i++; }
                } else break;
                if (count === 0) c0 = cp; else if (count === 1) c1 = cp; else if (count === 2) c2 = cp;
                count++;
            }
            var isUrl = count === 3 && prev !== 35 && prev !== 64 &&
                (c0 === 117 || c0 === 85) && (c1 === 114 || c1 === 82) && (c2 === 108 || c2 === 76) &&
                i < n && urlCode(value, i) === 40;
            prev = 97;
            if (!isUrl) continue;
            // The url's contents (§4.3.6), after `(` and any whitespace.
            for (i++; i < n && cssSpace(urlCode(value, i)); i++) {}
            // A quoted url is a function with a string: the string rule above reads it.
            if (i < n && (urlCode(value, i) === 34 || urlCode(value, i) === 39)) continue;
            for (; i < n; i++) {
                c = urlCode(value, i);
                if (c === 41) break;
                if (cssSpace(c)) {
                    for (k = i; k < n && cssSpace(urlCode(value, k)); k++) {}
                    // Whitespace is allowed only before the closing `)` (or the end).
                    if (k < n && urlCode(value, k) !== 41) return true;
                    i = k - 1;
                    continue;
                }
                if (c === 34 || c === 39 || c === 40 || c <= 8 || c === 11 || (c >= 14 && c <= 31) || c === 127) return true;
                if (engineRefusesInUrl(c)) return true;
                if (c === 92) {
                    if (!validEscape(value, i)) return true;
                    i = escapeEnd(value, i) - 1;
                }
            }
            i++;
            prev = 41;
        }
        return false;
    }
    // How many times an inline style attribute's text has been parsed (`__rk.inlineStyleParses`): the
    // measure behind MotionMark's Multiply, which reads and writes thousands of inline properties a frame.
    var inlineStyleParses = 0;
    __rk.inlineStyleParses = function () { return inlineStyleParses; };
    // Each element's declarations as last parsed, with the attribute text they were parsed from: a read
    // of unchanged text needs no parse. Keyed by the text itself, so a script's setAttribute (or anything
    // else that changes the attribute) is read afresh. Readers see the kept declarations' fields; writers
    // work on copies, and a write keeps its own copy.
    //
    // This state outlives a call, so it is made only of what page script cannot reach or change: lists and
    // declarations inherit from nothing, are filled by assignment with an explicit count, and hold only
    // strings and booleans; the built-ins on these paths are taken now. A parse (the older code below, which
    // reads built-ins as it goes) is kept only while those built-ins are still the ones this script
    // started with, and only when it produced plain strings: each field of its output is read once, and
    // the value checked is the value kept. A parse that page script disturbed in a way that check does not
    // see (an index accessor on Array.prototype, say) still yields plain strings, kept until the text
    // changes.
    var parsedStyles = new WeakMap(), mapDelete = uncurry(WeakMap.prototype.delete);
    var ownKey = uncurry(Object.prototype.hasOwnProperty), strCode = uncurry(String.prototype.charCodeAt);
    var strLower = uncurry(String.prototype.toLowerCase), fromCode = String.fromCharCode;
    var ownDescriptor = Object.getOwnPropertyDescriptor;
    var PARSER_BUILTINS = [
        [Array.prototype, 'filter'], [Array.prototype, 'forEach'], [Array.prototype, 'push'], [Array.prototype, 'pop'],
        [String.prototype, 'charAt'], [String.prototype, 'substr'], [String.prototype, 'slice'],
        [String.prototype, 'indexOf'], [String.prototype, 'trim'], [String.prototype, 'toLowerCase'],
        [String.prototype, 'replace'], [RegExp.prototype, 'test'], [RegExp.prototype, 'exec']
    ];
    var PARSER_ORIGINALS = [];
    for (var pb = 0; pb < PARSER_BUILTINS.length; pb++) {
        PARSER_ORIGINALS[pb] = ownDescriptor(PARSER_BUILTINS[pb][0], PARSER_BUILTINS[pb][1]).value;
    }
    // Whether the parser's built-ins are as they were: an own data property holding the original. A
    // descriptor read runs no page code.
    function parserPristine() {
        for (var i = 0; i < PARSER_BUILTINS.length; i++) {
            var d = ownDescriptor(PARSER_BUILTINS[i][0], PARSER_BUILTINS[i][1]);
            if (!d || !ownKey(d, 'value') || d.value !== PARSER_ORIGINALS[i]) return false;
        }
        return true;
    }
    function newList() {
        var l = objCreate(null);
        l.n = 0;
        return l;
    }
    function newDecl(name, value, important) {
        var d = objCreate(null);
        d.name = name; d.value = value; d.important = important;
        return d;
    }
    function listAdd(l, d) {
        l[l.n] = d;
        l.n = l.n + 1;
    }
    // The parser's output as a private list. `clean` is false when an entry was not plain strings and a
    // boolean (the parse is then not kept).
    function fromParse(out) {
        var l = newList(), n = out.length, clean = typeof n === 'number';
        for (var i = 0; clean && i < n; i++) {
            // Each field is read once: what is checked is what is kept.
            var x = out[i], name, value, important;
            if (x !== null && typeof x === 'object') { name = x.name; value = x.value; important = x.important; }
            if (typeof name === 'string' && typeof value === 'string' && typeof important === 'boolean') {
                listAdd(l, newDecl(name, value, important));
            } else {
                clean = false;
            }
        }
        l.clean = clean;
        return l;
    }
    function copyList(src) {
        var l = newList();
        for (var i = 0; i < src.n; i++) listAdd(l, newDecl(src[i].name, src[i].value, src[i].important));
        return l;
    }
    function exactOf(l) {
        for (var i = 0; i < l.n; i++) {
            if (!nameRoundTrips(l[i].name) || !roundTrips(l[i].value)) return false;
        }
        return true;
    }
    function keep(el, text, list, exact) {
        var e = objCreate(null);
        e.text = text; e.list = list; e.exact = exact;
        mapSet(parsedStyles, el, e);
    }
    // The kept declarations, for reading only.
    function keptDecls(st) {
        var el = st[OWNER], raw = el.getAttribute('style'), text = raw == null ? '' : raw;
        // An attribute read that answers something other than a string (page script's own getAttribute) is
        // parsed as its text and nothing is kept.
        var keepable = typeof text === 'string';
        if (!keepable) text = '' + text;
        var kept = mapGet(parsedStyles, el);
        if (keepable && kept && kept.text === text) return kept.list;
        var list = fromParse(parseDecls(text));
        if (keepable && list.clean && parserPristine()) keep(el, text, list, exactOf(list));
        else mapDelete(parsedStyles, el);
        return list;
    }
    // A copy, for a caller that changes it.
    function decls(st) {
        return copyList(keptDecls(st));
    }
    function declNamed(st, name) {
        var list = keptDecls(st);
        for (var i = 0; i < list.n; i++) if (list[i].name === name) return list[i];
        return null;
    }
    function parseDecls(text) {
        var out = [];
        inlineStyleParses++;
        splitDecls(text).forEach(function (d) {
            var i = d.indexOf(':');
            if (i < 0) return;
            var name = propertyName(d.slice(0, i)), value = cssTrimValue(d.slice(i + 1));
            var important = /!\s*important$/i.test(value);
            if (important) value = value.replace(/\s*!\s*important$/i, '');
            if (!name || !value) return;
            if (hasBadUrl(value)) return;
            out = out.filter(function (x) { return x.name !== name; });
            out.push({ name: name, value: value, important: important });
        });
        return out;
    }
    // A declaration whose serialization reads back as itself: a plain property name (an identifier or a
    // custom property), and a value with no quote, escape, `;`, `!`, brace, comment or control character
    // whose parentheses and brackets nest and close in order (`rotate(9deg)`, `hsla(…)`). Anything else
    // is parsed again on the next read, which is always right. Character codes, not patterns.
    function isLowerAlpha(c) { return c >= 97 && c <= 122; }
    function isDigit(c) { return c >= 48 && c <= 57; }
    function nameRoundTrips(name) {
        var n = name.length, i = 0;
        if (n === 0) return false;
        if (n >= 2 && strCode(name, 0) === 45 && strCode(name, 1) === 45) {
            if (n === 2) return false;
            for (i = 2; i < n; i++) {
                var k = strCode(name, i);
                if (!isLowerAlpha(k) && !(k >= 65 && k <= 90) && !isDigit(k) && k !== 45 && k !== 95) return false;
            }
            return true;
        }
        if (strCode(name, 0) === 45) i = 1;
        if (i >= n || !isLowerAlpha(strCode(name, i))) return false;
        for (i = i + 1; i < n; i++) {
            var c = strCode(name, i);
            if (!isLowerAlpha(c) && !isDigit(c) && c !== 45) return false;
        }
        return true;
    }
    function roundTrips(value) {
        // The open brackets, entries 0..depth-1.
        var open = objCreate(null), depth = 0, prev = -1;
        for (var i = 0; i < value.length; i++) {
            var c = strCode(value, i);
            // " ' \ ; ! { } and control characters
            if (c === 34 || c === 39 || c === 92 || c === 59 || c === 33 || c === 123 || c === 125 || c < 32 || c === 127) return false;
            // `/*` and `*/`
            if ((prev === 47 && c === 42) || (prev === 42 && c === 47)) return false;
            if (c === 40) open[depth++] = 41;
            else if (c === 91) open[depth++] = 93;
            else if (c === 41 || c === 93) { if (depth === 0 || open[--depth] !== c) return false; }
            prev = c;
        }
        return depth === 0;
    }
    function serializeDecls(ds) {
        var text = '';
        for (var i = 0; i < ds.n; i++) {
            var d = ds[i];
            text += (i ? ' ' : '') + d.name + ': ' + d.value + (d.important ? ' !important' : '') + ';';
        }
        return text;
    }
    // `ds` is a private list the caller made and drops: it is written, and kept under the text written when
    // every declaration in it reads back as itself, so the next read of that text needs no parse. If the
    // write itself changes the attribute again (a custom element's attributeChangedCallback), the text no
    // longer matches and the next read parses.
    function storeDecls(st, ds) {
        var el = st[OWNER], text = serializeDecls(ds), exact = exactOf(ds);
        el.setAttribute('style', text);
        if (exact) keep(el, text, ds, true);
        else mapDelete(parsedStyles, el);
    }
    // `backgroundColor` -> `background-color`, each name converted once (a null-prototype table: no
    // inherited key answers, and page script cannot reach it). The conversion reads character codes.
    var cssNames = objCreate(null), cssNameCount = 0;
    function cssName(prop) {
        if (ownKey(cssNames, prop)) return cssNames[prop];
        var name = cssNameOf(prop);
        if (cssNameCount < 4096) { cssNames[prop] = name; cssNameCount++; }
        return name;
    }
    function cssNameOf(prop) {
        if (prop === 'cssFloat') return 'float';
        if (strCode(prop, 0) === 45 && strCode(prop, 1) === 45) return prop;
        var out = '', dash = false, i;
        for (i = 0; i < prop.length; i++) if (strCode(prop, i) === 45) { dash = true; break; }
        if (dash) return strLower(prop);
        for (i = 0; i < prop.length; i++) {
            var c = strCode(prop, i);
            out += c >= 65 && c <= 90 ? '-' + fromCode(c + 32) : fromCode(c);
        }
        // `webkitX` -> `-webkit-x` (and moz, ms).
        var prefixes = ['webkit-', 'moz-', 'ms-'];
        for (i = 0; i < prefixes.length; i++) {
            var pre = prefixes[i], match = out.length > pre.length;
            for (var j = 0; match && j < pre.length; j++) if (strCode(out, j) !== strCode(pre, j)) match = false;
            if (match) return '-' + out;
        }
        return out;
    }
    // NATIVE-SETPROPERTY: inline style reads and writes are one host call each (`inline_style.rs`, the
    // same results as the JavaScript copy here, which interprets ~6,800 opcodes per write). Only what
    // runs page code stays here: the arguments' string conversions, and a MutationObserver's or a
    // custom element's hook around a write that changed the attribute, made as `putPlain` makes them.
    // `__rk.styleNative(false)` puts the JavaScript copy back, for the cross-check tests.
    var styleNative = true, styleString = String;
    __rk.styleNative = function (on) { styleNative = on === true; };
    function styleRead(st, op, arg) {
        var s = slotOf(st[OWNER]), r = N.styleRead(s.gen, s.id, op, arg);
        return r === -1 ? (op === 'length' ? 0 : '') : r;
    }
    function styleWrite(el, op, name, value, priority) {
        var s = slotOf(el);
        var m = (domVersion++, HOOKS.mutation) && HOOKS.mutation.data(el, 'setAttr', 'style');
        var ar = HOOKS.attrs && HOOKS.watched.style === true && HOOKS.attrs(el, 'setAttr', 'style', true);
        var r = N.styleWrite(gen, s.gen === gen ? s.id : -1, op, name, value, priority);
        if (r === -1) throw new DOMException("Failed to execute 'setAttribute'.", 'NotFoundError');
        // `set` answers whether it wrote; `remove` the value the property had, written when it had one.
        if (r === true || (op === 'remove' && r !== '')) {
            if (m) m();
            if (ar) ar();
        }
        return r;
    }
    var styleMethods = {
        getPropertyValue: function (name) {
            if (styleNative) return styleRead(this, 'value', styleString(name));
            var d = declNamed(this, propertyName(name));
            return d ? d.value : '';
        },
        getPropertyPriority: function (name) {
            if (styleNative) return styleRead(this, 'priority', styleString(name));
            var d = declNamed(this, propertyName(name));
            return d && d.important ? 'important' : '';
        },
        setProperty: function (name, value, priority) {
            if (styleNative) {
                styleWrite(this[OWNER], 'set', styleString(name), value == null ? '' : styleString(value), styleString(priority || ''));
                return;
            }
            name = propertyName(name);
            value = value == null ? '' : cssTrimValue(toDOMString(value));
            // Plain strings from here on: what is serialised is what is kept and checked.
            if (typeof name !== 'string') name = '' + name;
            if (typeof value !== 'string') value = '' + value;
            if (value === '') { this.removeProperty(name); return; }
            // An invalid value changes nothing (the attribute is not rewritten).
            if (hasBadUrl(value)) return;
            var important = urlLower(toDOMString(priority || '')) === 'important';
            // The same declaration again changes nothing: the attribute is
            // not rewritten (Blink's set-property returns "did not change"),
            // so a geometry read after it lays nothing out (LAT7).
            var same = declNamed(this, name);
            if (same && same.value === value && same.important === important) return;
            var ds = decls(this), d = null;
            for (var i = 0; i < ds.n; i++) if (ds[i].name === name) { d = ds[i]; break; }
            if (d) { d.value = value; d.important = important; }
            else listAdd(ds, newDecl(name, value, important));
            storeDecls(this, ds);
        },
        removeProperty: function (name) {
            if (styleNative) return styleWrite(this[OWNER], 'remove', styleString(name), '', '');
            name = propertyName(name);
            if (typeof name !== 'string') name = '' + name;
            var ds = decls(this), old = this.getPropertyValue(name), kept = newList();
            for (var i = 0; i < ds.n; i++) if (ds[i].name !== name) listAdd(kept, ds[i]);
            if (kept.n !== ds.n) storeDecls(this, kept);
            return old;
        },
        item: function (i) {
            if (styleNative) return styleRead(this, 'item', i >>> 0);
            var ds = keptDecls(this); i = i >>> 0; return i < ds.n ? ds[i].name : '';
        }
    };
    Object.keys(styleMethods).forEach(function (k) { CSSStyleDeclaration.prototype[k] = styleMethods[k]; });
    getter(CSSStyleDeclaration.prototype, 'length', function () {
        return styleNative ? styleRead(this, 'length', 0) : keptDecls(this).n;
    });
    accessor(CSSStyleDeclaration.prototype, 'cssText', function () {
        if (styleNative) return styleRead(this, 'text', '');
        return this[OWNER].getAttribute('style') ? serializeDecls(keptDecls(this)) : '';
    }, function (v) { this[OWNER].setAttribute('style', v == null ? '' : String(v)); });
    // Property names (el.style.backgroundColor) go through a Proxy, so any
    // CSS property reads and writes without a per-property table.
    var styles = new WeakMap();
    function styleFor(el) {
        var st = styles.get(el);
        if (st) return st;
        var target = Object.create(CSSStyleDeclaration.prototype);
        Object.defineProperty(target, OWNER, { value: el });
        st = new Proxy(target, {
            get: function (t, p) {
                if (typeof p !== 'string' || p in t) return Reflect.get(t, p, st);
                if (/^\d+$/.test(p)) return t.item(Number(p)) || undefined;
                return t.getPropertyValue(cssName(p));
            },
            set: function (t, p, v) {
                if (typeof p !== 'string' || p in t) return Reflect.set(t, p, v, st);
                // `setProperty(name, v)` with no priority, without the method call (NATIVE-SETPROPERTY).
                if (styleNative) styleWrite(t[OWNER], 'set', cssName(p), v == null ? '' : styleString(v), '');
                else t.setProperty(cssName(p), v);
                return true;
            }
        });
        styles.set(el, st);
        return st;
    }
    accessor(Element.prototype, 'style', function () { slotOf(this); return styleFor(this); },
        function (v) { this.style.cssText = v; });

    // querySelector/All, getElementsBy* on both Document and Element. The
    // collections are static snapshots (pin §4: live HTMLCollection later).
    function select(o, sel, method, kind) {
        var ids = collect(o, kind || 'selector', sel);
        if (ids === false) {
            throw new DOMException("Failed to execute '" + method + "': '" + sel +
                "' is not a valid selector.", 'SyntaxError');
        }
        return ids;
    }
    var queries = {
        querySelector: function (sel) {
            var ids = select(this, sel, 'querySelector', 'selector1');
            return ids ? wrap(Number(ids.split(' ')[0])) : null;
        },
        querySelectorAll: function (sel) {
            return list(NodeList.prototype, select(this, sel, 'querySelectorAll'), false);
        },
        getElementsByTagName: function (tag) {
            return list(HTMLCollection.prototype, collect(this, 'tag', tag), false);
        },
        getElementsByClassName: function (cls) {
            return list(HTMLCollection.prototype, collect(this, 'class', cls), false);
        }
    };
    Object.keys(queries).forEach(function (k) {
        Element.prototype[k] = queries[k];
        Document.prototype[k] = queries[k];
    });
    DocumentFragment.prototype.querySelector = queries.querySelector;
    DocumentFragment.prototype.querySelectorAll = queries.querySelectorAll;
    // NonElementParentNode on a fragment: the id table only knows the
    // document, so walk the fragment's own subtree.
    // A DOMParser document's ids are not in the table either.
    function findById(root, id) {
        id = String(id);
        function find(n) {
            for (var c = n.firstChild; c; c = c.nextSibling) {
                if (c.nodeType !== 1) continue;
                if (id !== '' && c.getAttribute('id') === id) return c;
                var hit = find(c);
                if (hit) return hit;
            }
            return null;
        }
        return find(root);
    }
    DocumentFragment.prototype.getElementById = function (id) { return findById(this, id); };
    function matches(el, sel, method) {
        var s = slotOf(el);
        if (s.gen !== gen) return false;
        var r = N.matches(s.gen, s.id, String(sel));
        if (r === 'SyntaxError') {
            throw new DOMException("Failed to execute '" + method + "' on 'Element': '" +
                sel + "' is not a valid selector.", 'SyntaxError');
        }
        return r === true;
    }
    Element.prototype.matches = function (sel) { return matches(this, sel, 'matches'); };
    Element.prototype.webkitMatchesSelector = function (sel) {
        return matches(this, sel, 'webkitMatchesSelector');
    };
    Element.prototype.closest = function (sel) {
        for (var el = this; el; el = el.parentElement) {
            if (matches(el, sel, 'closest')) return el;
        }
        return null;
    };
    // A node a document makes is that document's (`adoptTo`): one made by
    // a DOMParser document is in a document with scripting off.
    function ownedBy(node, doc) {
        var s = node && node[SLOT], d = doc && doc[SLOT];
        if (s && d && s.gen === gen && d.gen === gen && doc.nodeType === 9) N.write(gen, 'adoptTo', s.id, d.id);
        return node;
    }
    __rk.adoptTo = function (node, doc) {
        var s = node && node[SLOT], d = doc && doc[SLOT];
        if (s && d && s.gen === gen && d.gen === gen) N.write(gen, 'adoptTo', s.id, d.id);
    };
    // The custom element constructor also needs to create an unupgraded
    // element, without re-entering its own definition.
    HOOKS.createPlain = function (doc, tag) {
        tag = typeof tag === 'string' ? tag : String(tag);
        var d = doc && doc[SLOT];
        var ownerId = (d && d.gen === gen && d.t === 9) ? d.id : -1;
        var r = N.write(gen, 'create:element', tag, ownerId);
        if (typeof r === 'string') {
            throw new DOMException("Failed to execute 'createElement' on 'Document'.", r);
        }
        // The host lowercases ASCII only (`to_ascii_lowercase`); toLowerCase would also fold the
        // Kelvin sign. createElement makes an HTML element in every document, so its interface is
        // what elementProto gives the HTML namespace (node_apis.js answers base(id) for it).
        // A name already in the table is lowercase: the common one answers with one property read, no
        // regular expression (DOM-BINDING-CALL).
        var lt = tag, proto = elementProtos[tag];
        if (!proto) {
            lt = /[A-Z]/.test(tag) ? tag.replace(/[A-Z]+/g, function (c) { return c.toLowerCase(); }) : tag;
            proto = elementProtos[lt] || HTMLElement.prototype;
        }
        var el = wrapNew(r, 1, proto);
        // Only a <script> is told of its creation (`created` answers for anything else with no change).
        if (lt === 'script' && HOOKS.scripts) HOOKS.scripts.created(el);
        return el;
    };
    Document.prototype.createElement = function (tag) {
        var el = HOOKS.createPlain(this, tag);
        return HOOKS.createdElement ? HOOKS.createdElement(el) : el;
    };
    Document.prototype.createTextNode = function (data) {
        var d = this && this[SLOT];
        var ownerId = (d && d.gen === gen && d.t === 9) ? d.id : -1;
        var r = N.write(gen, 'create:text', typeof data === 'string' ? data : String(data), ownerId);
        if (typeof r === 'string') {
            throw new DOMException("Failed to execute 'createTextNode' on 'Document'.", r);
        }
        return wrapNew(r, 3, Text.prototype);
    };
    Document.prototype.createComment = function (data) {
        var d = this && this[SLOT];
        var ownerId = (d && d.gen === gen && d.t === 9) ? d.id : -1;
        var r = N.write(gen, 'create:comment', typeof data === 'string' ? data : String(data), ownerId);
        if (typeof r === 'string') {
            throw new DOMException("Failed to execute 'createComment' on 'Document'.", r);
        }
        return wrapNew(r, 8, Comment.prototype);
    };
    // DOM §4.5 importNode: a copy for this document. Nodes here all share
    // the one Rust Document, so importing is cloning.
    Document.prototype.importNode = function (node, deep) {
        nodeArg(node, 'importNode');
        if (node.nodeType === 9) {
            throw new DOMException("Failed to execute 'importNode' on 'Document': " +
                'The node provided is a document, which may not be imported.', 'NotSupportedError');
        }
        return ownedBy(node.cloneNode(!!deep), this);
    };
    Document.prototype.createDocumentFragment = function () {
        var d = this && this[SLOT];
        var ownerId = (d && d.gen === gen && d.t === 9) ? d.id : -1;
        var r = N.write(gen, 'create:fragment', '', ownerId);
        if (typeof r === 'string') {
            throw new DOMException("Failed to execute 'createDocumentFragment' on 'Document'.", r);
        }
        return wrapNew(r, 11, DocumentFragment.prototype);
    };
    // `new DocumentFragment()`, `new Text(data)` and `new Comment(data)` make
    // nodes of the current document, as its factories do; cargurus.com's
    // header (Radix UI Select) builds its portal in a `new DocumentFragment()`.
    MAKE.DocumentFragment = function () { return Document.prototype.createDocumentFragment.call(g.document); };
    MAKE.Text = function (data) { return Document.prototype.createTextNode.call(g.document, data === undefined ? '' : data); };
    MAKE.Comment = function (data) { return Document.prototype.createComment.call(g.document, data === undefined ? '' : data); };
    // `new Document()`: a new document with no children.
    MAKE.Document = function () {
        var d = new g.DOMParser().parseFromString('<html></html>', 'text/html');
        while (d.firstChild) d.removeChild(d.firstChild);
        return d;
    };
    // DOM Range (DOM §5) and createContextualFragment (DOM Parsing). A new
    // range is collapsed at the start of its document. createContextualFragment
    // parses in the context of the start node (a body, when that node is the
    // document) and returns a fragment; its scripts run when it is inserted.
    var RANGE = Symbol('rustkit.range');
    function nodeLength(node) {
        return (node.nodeType === 3 || node.nodeType === 8) ? node.length : node.childNodes.length;
    }
    function childIndex(parent, node) {
        var i = 0;
        for (var c = parent.firstChild; c; c = c.nextSibling, i++) if (c === node) return i;
        return -1;
    }
    // Is boundary `a` strictly before boundary `b`?
    function pointBefore(a, b) {
        if (a.node === b.node) return a.offset < b.offset;
        var pos = a.node.compareDocumentPosition(b.node);
        if (pos & 16) {
            var child = b.node;
            while (child.parentNode && child.parentNode !== a.node) child = child.parentNode;
            return a.offset <= childIndex(a.node, child);
        }
        if (pos & 8) {
            var down = a.node;
            while (down.parentNode && down.parentNode !== b.node) down = down.parentNode;
            return childIndex(b.node, down) < b.offset;
        }
        return (pos & 4) !== 0;
    }
    function rangeBoundary(node, offset, method) {
        if (node == null || !node[SLOT]) {
            throw new TypeError("Failed to execute '" + method + "' on 'Range': parameter 1 is not of type 'Node'.");
        }
        if (node.nodeType === 10) {
            throw new DOMException("Failed to execute '" + method + "' on 'Range': the given Node has an invalid node type.", 'InvalidNodeTypeError');
        }
        offset = Number(offset);
        var len = nodeLength(node);
        if (!isFinite(offset) || offset < 0 || offset > len) {
            throw new DOMException("Failed to execute '" + method + "' on 'Range': The offset is outside the node's length.", 'IndexSizeError');
        }
        return { node: node, offset: offset };
    }
    function makeRange(doc) {
        var range = Object.create(Range.prototype);
        range[RANGE] = {
            start: { node: doc, offset: 0 },
            end: { node: doc, offset: 0 }
        };
        return range;
    }
    function Range() {
        if (!new.target) {
            throw new TypeError("Failed to construct 'Range': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
        }
        var made = makeRange(g.document);
        Object.setPrototypeOf(made, Range.prototype);
        // makeRange already set the prototype via Object.create; copy the slot.
        this[RANGE] = made[RANGE];
    }
    Object.defineProperty(Range.prototype, Symbol.toStringTag, { value: 'Range' });
    g.Range = Range;
    // AbstractRange and StaticRange (DOM §5.3, §5.4): a StaticRange is four
    // plain values, never updated and never validated beyond its containers'
    // types. `InputEvent.getTargetRanges()` answers them.
    function AbstractRange() { throw new TypeError('Illegal constructor'); }
    Object.defineProperty(AbstractRange.prototype, Symbol.toStringTag, { value: 'AbstractRange', configurable: true });
    Object.setPrototypeOf(Range.prototype, AbstractRange.prototype);
    Object.setPrototypeOf(Range, AbstractRange);
    g.AbstractRange = AbstractRange;
    var STATIC = Symbol('rustkit.staticRange');
    function StaticRange(init) {
        if (!new.target) throw new TypeError("Failed to construct 'StaticRange': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
        if (arguments.length < 1) throw new TypeError("Failed to construct 'StaticRange': 1 argument required, but only 0 present.");
        if (init === null || typeof init !== 'object') throw new TypeError("Failed to construct 'StaticRange': The provided value is not of type 'StaticRangeInit'.");
        ['startContainer', 'startOffset', 'endContainer', 'endOffset'].forEach(function (k) {
            if (init[k] === undefined) {
                throw new TypeError("Failed to construct 'StaticRange': Failed to read the '" + k + "' property from 'StaticRangeInit': Required member is undefined.");
            }
        });
        [init.startContainer, init.endContainer].forEach(function (n) {
            if (!(n instanceof Node)) throw new TypeError("Failed to construct 'StaticRange': Failed to read a container from 'StaticRangeInit': it is not of type 'Node'.");
            if (n.nodeType === 10 || n.nodeType === 2) {
                throw new DOMException("Failed to construct 'StaticRange': Neither startContainer nor endContainer can be a DocumentType or Attribute node.", 'InvalidNodeTypeError');
            }
        });
        Object.defineProperty(this, STATIC, { value: {
            startContainer: init.startContainer, startOffset: init.startOffset >>> 0,
            endContainer: init.endContainer, endOffset: init.endOffset >>> 0 } });
    }
    StaticRange.prototype = Object.create(AbstractRange.prototype, { constructor: { value: StaticRange, writable: true, configurable: true } });
    Object.setPrototypeOf(StaticRange, AbstractRange);
    Object.defineProperty(StaticRange.prototype, Symbol.toStringTag, { value: 'StaticRange', configurable: true });
    ['startContainer', 'startOffset', 'endContainer', 'endOffset'].forEach(function (k) {
        getter(StaticRange.prototype, k, function () {
            var s = this[STATIC];
            if (!s) throw new TypeError('Illegal invocation');
            return s[k];
        });
    });
    getter(StaticRange.prototype, 'collapsed', function () {
        var s = this[STATIC];
        if (!s) throw new TypeError('Illegal invocation');
        return s.startContainer === s.endContainer && s.startOffset === s.endOffset;
    });
    g.StaticRange = StaticRange;
    function slots(range, method) {
        var r = range && range[RANGE];
        if (!r) {
            throw new TypeError("Failed to execute '" + method + "' on 'Range': Illegal invocation");
        }
        return r;
    }
    getter(Range.prototype, 'startContainer', function () { return slots(this, 'startContainer').start.node; });
    getter(Range.prototype, 'startOffset', function () { return slots(this, 'startContainer').start.offset; });
    getter(Range.prototype, 'endContainer', function () { return slots(this, 'endContainer').end.node; });
    getter(Range.prototype, 'endOffset', function () { return slots(this, 'endContainer').end.offset; });
    getter(Range.prototype, 'collapsed', function () {
        var r = slots(this, 'collapsed');
        return r.start.node === r.end.node && r.start.offset === r.end.offset;
    });
    getter(Range.prototype, 'commonAncestorContainer', function () {
        var r = slots(this, 'commonAncestorContainer');
        var seen = [];
        for (var n = r.start.node; n; n = n.parentNode) seen.push(n);
        for (var m = r.end.node; m; m = m.parentNode) if (seen.indexOf(m) >= 0) return m;
        return r.start.node;
    });
    Range.prototype.setStart = function (node, offset) {
        var r = slots(this, 'setStart');
        var p = rangeBoundary(node, offset, 'setStart');
        r.start = p;
        if (pointBefore(r.end, r.start)) r.end = { node: p.node, offset: p.offset };
    };
    Range.prototype.setEnd = function (node, offset) {
        var r = slots(this, 'setEnd');
        var p = rangeBoundary(node, offset, 'setEnd');
        r.end = p;
        if (pointBefore(r.end, r.start)) r.start = { node: p.node, offset: p.offset };
    };
    Range.prototype.selectNode = function (node) {
        slots(this, 'selectNode');
        if (node == null || !node[SLOT]) {
            throw new TypeError("Failed to execute 'selectNode' on 'Range': parameter 1 is not of type 'Node'.");
        }
        var parent = node.parentNode;
        if (!parent) {
            throw new DOMException("Failed to execute 'selectNode' on 'Range': the given Node has no parent.", 'InvalidNodeTypeError');
        }
        var index = childIndex(parent, node);
        this.setStart(parent, index);
        this.setEnd(parent, index + 1);
    };
    Range.prototype.selectNodeContents = function (node) {
        slots(this, 'selectNodeContents');
        this.setStart(node, 0);
        this.setEnd(node, nodeLength(node));
    };
    Range.prototype.collapse = function (toStart) {
        var r = slots(this, 'collapse');
        if (toStart || toStart === undefined) r.end = { node: r.start.node, offset: r.start.offset };
        else r.start = { node: r.end.node, offset: r.end.offset };
    };
    function contentsOf(range, cutting) {
        var r = slots(range, cutting ? 'deleteContents' : 'cloneContents');
        var frag = g.document.createDocumentFragment();
        if (r.start.node === r.end.node && r.start.offset === r.end.offset) return frag;
        var n = r.start.node;
        if (r.start.node === r.end.node) {
            if (n.nodeType === 3 || n.nodeType === 8) {
                var data = n.data.slice(r.start.offset, r.end.offset);
                // Cutting hands the removed text back too (extractContents, surroundContents).
                frag.appendChild(g.document.createTextNode(data));
                if (cutting) n.data = n.data.slice(0, r.start.offset) + n.data.slice(r.end.offset);
            } else {
                var kids = Array.prototype.slice.call(n.childNodes, r.start.offset, r.end.offset);
                kids.forEach(function (k) {
                    frag.appendChild(cutting ? k : k.cloneNode(true));
                });
            }
            if (cutting) r.end = { node: n, offset: r.start.offset };
            return frag;
        }
        // The ends sit in different nodes: clone or remove each whole node
        // strictly inside the range, and the partial character data at each end.
        function takeText(node, from, to) {
            var piece = node.data.slice(from, to);
            if (cutting) node.data = node.data.slice(0, from) + node.data.slice(to);
            else frag.appendChild(g.document.createTextNode(piece));
            if (cutting) frag.appendChild(g.document.createTextNode(piece));
        }
        if ((r.start.node.nodeType === 3 || r.start.node.nodeType === 8) && r.start.offset < r.start.node.length) {
            takeText(r.start.node, r.start.offset, r.start.node.length);
        }
        var cur = r.start.node;
        while (cur && cur !== r.end.node) {
            var next = cur.nextSibling || (cur.parentNode && cur.parentNode.nextSibling);
            if (cur !== r.start.node && cur.parentNode && pointBefore({ node: cur.parentNode, offset: childIndex(cur.parentNode, cur) }, r.end)
                && pointBefore(r.start, { node: cur.parentNode, offset: childIndex(cur.parentNode, cur) + 1 })) {
                frag.appendChild(cutting ? cur : cur.cloneNode(true));
            }
            cur = next;
            if (cur === r.start.node) break;
        }
        if ((r.end.node.nodeType === 3 || r.end.node.nodeType === 8) && r.end.offset > 0 && r.end.node !== r.start.node) {
            takeText(r.end.node, 0, r.end.offset);
        }
        if (cutting) r.end = { node: r.start.node, offset: r.start.offset };
        return frag;
    }
    Range.prototype.cloneContents = function () { return contentsOf(this, false); };
    Range.prototype.deleteContents = function () { contentsOf(this, true); };
    // DOM §5.5 extractContents: what deleteContents removes, handed back.
    Range.prototype.extractContents = function () { return contentsOf(this, true); };
    function isInclusiveAncestor(ancestor, node) {
        for (; node; node = node.parentNode) if (node === ancestor) return true;
        return false;
    }
    // DOM §5.5 insertNode: split a Text start node, insert before the reference
    // node, and (for a collapsed range) put the end after what went in.
    Range.prototype.insertNode = function (node) {
        var r = slots(this, 'insertNode');
        if (node == null || !node[SLOT]) {
            throw new TypeError("Failed to execute 'insertNode' on 'Range': parameter 1 is not of type 'Node'.");
        }
        var s = r.start.node;
        if (s.nodeType === 8 || (s.nodeType === 3 && !s.parentNode) || s === node) {
            throw new DOMException("Failed to execute 'insertNode' on 'Range': The node to be inserted cannot be placed at the range start.", 'HierarchyRequestError');
        }
        var wasCollapsed = r.start.node === r.end.node && r.start.offset === r.end.offset;
        var ref;
        var parent;
        if (s.nodeType === 3) {
            var off = r.start.offset;
            parent = s.parentNode;
            ref = g.document.createTextNode(s.data.slice(off));
            s.data = s.data.slice(0, off);
            parent.insertBefore(ref, s.nextSibling);
            // The end boundary that sat in the cut-off tail moves with it.
            if (!wasCollapsed && r.end.node === s && r.end.offset > off) {
                r.end = { node: ref, offset: r.end.offset - off };
            }
        } else {
            ref = r.start.offset < s.childNodes.length ? s.childNodes[r.start.offset] : null;
            parent = s;
        }
        if (node === ref) ref = ref.nextSibling;
        var newOffset = (ref ? childIndex(parent, ref) : nodeLength(parent)) + (node.nodeType === 11 ? node.childNodes.length : 1);
        parent.insertBefore(node, ref);
        if (wasCollapsed) r.end = { node: parent, offset: newOffset };
    };
    // DOM §5.5 surroundContents: refuse a range that cuts an element in two,
    // empty `newParent`, move the contents into it, and select it.
    Range.prototype.surroundContents = function (newParent) {
        var r = slots(this, 'surroundContents');
        if (newParent == null || !newParent[SLOT]) {
            throw new TypeError("Failed to execute 'surroundContents' on 'Range': parameter 1 is not of type 'Node'.");
        }
        function partiallyContained(node) {
            return node.nodeType !== 3 && isInclusiveAncestor(node, r.start.node) !== isInclusiveAncestor(node, r.end.node);
        }
        for (var a = r.start.node; a; a = a.parentNode) {
            if (partiallyContained(a)) {
                throw new DOMException("Failed to execute 'surroundContents' on 'Range': The Range has partially selected a non-Text node.", 'InvalidStateError');
            }
        }
        for (var b = r.end.node; b; b = b.parentNode) {
            if (partiallyContained(b)) {
                throw new DOMException("Failed to execute 'surroundContents' on 'Range': The Range has partially selected a non-Text node.", 'InvalidStateError');
            }
        }
        if (newParent.nodeType === 9 || newParent.nodeType === 10 || newParent.nodeType === 11) {
            throw new DOMException("Failed to execute 'surroundContents' on 'Range': The node provided is of an invalid type.", 'InvalidNodeTypeError');
        }
        var fragment = contentsOf(this, true);
        while (newParent.firstChild) newParent.removeChild(newParent.firstChild);
        this.insertNode(newParent);
        newParent.appendChild(fragment);
        this.selectNode(newParent);
    };
    function rangeContext(node) {
        if (node.nodeType === 1) return node;
        if (node.nodeType === 3 || node.nodeType === 8) return node.parentElement;
        return null;
    }
    Range.prototype.createContextualFragment = function (html) {
        var r = slots(this, 'createContextualFragment');
        var ctx = rangeContext(r.start.node);
        var tag = ctx && ctx.localName ? ctx.localName : 'body';
        var home = r.start.node.nodeType === 9 ? r.start.node : r.start.node.ownerDocument;
        var hs = home && home[SLOT];
        var made = N.write(gen, 'create:fragmentHTML', tag, String(html), hs && hs.gen === gen ? hs.id : -1);
        if (typeof made === 'string') {
            throw new DOMException("Failed to execute 'createContextualFragment' on 'Range'.", made);
        }
        var frag = wrap(made);
        // Mark every script in the fragment (not ones parked in a template's
        // content) so insertion prepares them. innerHTML does not.
        function markScripts(node) {
            if (node.nodeType === 1 && node.localName === 'script' && HOOKS.scripts) HOOKS.scripts.created(node);
            if (node.localName === 'template') return;
            for (var c = node.firstChild; c; c = c.nextSibling) markScripts(c);
        }
        markScripts(frag);
        return frag;
    };
    Document.prototype.createRange = function () {
        return makeRange(this.nodeType === 9 ? this : g.document);
    };
    // Range stringifier (DOM §5.5): the data of the Text nodes the range
    // contains, the partial ends included.
    function nextInTree(n) {
        if (n.firstChild) return n.firstChild;
        return nextSkipping(n);
    }
    function nextSkipping(n) {
        while (n) {
            if (n.nextSibling) return n.nextSibling;
            n = n.parentNode;
        }
        return null;
    }
    function rangeText(r) {
        var s = r.start, e = r.end;
        if (s.node === e.node && s.node.nodeType === 3) return s.node.data.slice(s.offset, e.offset);
        var out = s.node.nodeType === 3 ? s.node.data.slice(s.offset) : '';
        var n = s.node.nodeType === 3 ? nextSkipping(s.node)
              : (s.offset < s.node.childNodes.length ? s.node.childNodes[s.offset] : nextSkipping(s.node));
        while (n) {
            if (n === e.node) {
                if (n.nodeType === 3) {
                    out += n.data.slice(0, e.offset);
                    break;
                }
                n = nextInTree(n);
                continue;
            }
            var p = n.parentNode;
            if (!p || !pointBefore({ node: p, offset: childIndex(p, n) }, e)) break;
            if (n.nodeType === 3) out += n.data;
            n = nextInTree(n);
        }
        return out;
    }
    Range.prototype.toString = function () { return rangeText(slots(this, 'toString')); };
    // The rects of a range (CSSOM View §10.1): the client rects of each
    // element it selects whose parent it does not select, and of the part
    // of each text node it selects or ends in, in tree order. The text
    // rects are per line and per character (layout's `text_range_rects`).
    var DOMRectList = g.DOMRectList;
    if (typeof DOMRectList !== 'function') {
        DOMRectList = function DOMRectList() { throw new TypeError('Illegal constructor'); };
        Object.defineProperty(DOMRectList.prototype, Symbol.toStringTag, { value: 'DOMRectList' });
        DOMRectList.prototype.item = function (i) { i = i >>> 0; return i < this.length ? this[i] : null; };
        g.DOMRectList = DOMRectList;
    }
    function rectList(rects) {
        var list = Object.create(DOMRectList.prototype);
        rects.forEach(function (r, i) { Object.defineProperty(list, i, { value: r, enumerable: true }); });
        Object.defineProperty(list, 'length', { value: rects.length });
        return list;
    }
    function rangeRects(r) {
        // `out` in tree order, a text node as null until the one host call
        // below answers for all of them (`asks`).
        var out = [], asks = [], start = r.start, end = r.end;
        // The first node at or after the start, and the first one past the end.
        var node = start.node.nodeType === 1 || start.node.nodeType === 9 || start.node.nodeType === 11
            ? (start.node.childNodes[start.offset] || nextSkipping(start.node)) : start.node;
        var stop = end.node.nodeType === 1 || end.node.nodeType === 9 || end.node.nodeType === 11
            ? (end.node.childNodes[end.offset] || nextSkipping(end.node)) : nextSkipping(end.node);
        // A node is selected when the range holds all of it: neither end
        // is in it. (Every node this is asked about is one the walk below
        // visits, or the parent of one: none is wholly before the start or
        // wholly after the end.) Looked up in two sets made once, not by
        // counting siblings for each node: a range over a long list asked
        // about every item, and counted to it each time.
        var holdsAnEnd = new Set();
        [start.node, end.node].forEach(function (n) { for (; n; n = n.parentNode) holdsAnEnd.add(n); });
        function selected(n) { return !!n.parentNode && !holdsAnEnd.has(n); }
        for (; node && node !== stop; node = nextInTree(node)) {
            if (node.nodeType === 3) {
                var from = node === start.node ? start.offset : 0;
                var to = node === end.node ? end.offset : node.length;
                var s = node[SLOT];
                if (s && s.gen === gen) {
                    asks.push(s.id + ' ' + from + ' ' + to);
                    out.push(null);
                }
            } else if (node.nodeType === 1 && selected(node) && !(node.parentNode && node.parentNode.nodeType === 1 && selected(node.parentNode))) {
                var own = node.getClientRects();
                for (var k = 0; k < own.length; k++) out.push(own[k]);
            }
        }
        if (!asks.length) return out;
        var answers = JSON.parse(N.rangeTextRects(gen, asks.join(';'))), next = 0, all = [];
        var sx = scrollOffset('x'), sy = scrollOffset('y');
        out.forEach(function (item) {
            if (item !== null) { all.push(item); return; }
            var flat = answers[next++] || [];
            for (var i = 0; i + 3 < flat.length; i += 4) all.push(rect(flat[i] - sx, flat[i + 1] - sy, flat[i + 2], flat[i + 3]));
        });
        return all;
    }
    Range.prototype.getClientRects = function () {
        return rectList(rangeRects(slots(this, 'getClientRects')));
    };
    // The smallest rect around those that are not empty in both
    // directions; all zeros when there are none.
    Range.prototype.getBoundingClientRect = function () {
        var rects = rangeRects(slots(this, 'getBoundingClientRect')).filter(function (b) { return b.width !== 0 || b.height !== 0; });
        if (!rects.length) return rect(0, 0, 0, 0);
        var left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
        rects.forEach(function (b) {
            left = Math.min(left, b.left); top = Math.min(top, b.top);
            right = Math.max(right, b.right); bottom = Math.max(bottom, b.bottom);
        });
        return rect(left, top, right - left, bottom - top);
    };
    Range.prototype.cloneRange = function () {
        var r = slots(this, 'cloneRange');
        var made = makeRange(g.document);
        made[RANGE].start = { node: r.start.node, offset: r.start.offset };
        made[RANGE].end = { node: r.end.node, offset: r.end.offset };
        return made;
    };
    if (!Range.prototype.setStartBefore) {
        Range.prototype.setStartBefore = function (n) { this.setStart(n.parentNode, childIndex(n.parentNode, n)); };
        Range.prototype.setStartAfter = function (n) { this.setStart(n.parentNode, childIndex(n.parentNode, n) + 1); };
        Range.prototype.setEndBefore = function (n) { this.setEnd(n.parentNode, childIndex(n.parentNode, n)); };
        Range.prototype.setEndAfter = function (n) { this.setEnd(n.parentNode, childIndex(n.parentNode, n) + 1); };
    }
    Range.prototype.detach = function () {};

    // The document's selection (Selection API §2): at most one range, and a
    // direction that says which end is the anchor. The engine paints it and
    // moves it with the mouse: `__rk.setSelection` is how a drag reaches
    // script, `__rk.takeSelection` how a script's change reaches the engine.
    var SELN = { range: null, backward: false, gen: -1, sent: '', pending: false };
    function selRange() {
        if (SELN.gen !== gen) {
            SELN.range = null;
            SELN.gen = gen;
        }
        return SELN.range;
    }
    function selectionChanged() {
        if (SELN.pending) return;
        SELN.pending = true;
        Promise.resolve().then(function () {
            SELN.pending = false;
            if (!g.Event) return;
            dispatchTo(g.document, new Event('selectionchange', { bubbles: false, cancelable: false }));
        });
    }
    function setSel(anchor, focus) {
        selRange();
        if (!anchor) {
            if (!SELN.range) return;
            SELN.range = null;
            SELN.backward = false;
            selectionChanged();
            return;
        }
        var backward = pointBefore(focus, anchor);
        var range = makeRange(g.document);
        range[RANGE].start = backward ? focus : anchor;
        range[RANGE].end = backward ? anchor : focus;
        SELN.range = range;
        SELN.backward = backward;
        selectionChanged();
    }
    function selEnds() {
        var r = selRange();
        if (!r) return null;
        var s = r[RANGE];
        return SELN.backward ? { anchor: s.end, focus: s.start } : { anchor: s.start, focus: s.end };
    }
    function Selection() { throw new TypeError('Illegal constructor'); }
    var selection = Object.create(Selection.prototype);
    Object.defineProperty(Selection.prototype, Symbol.toStringTag, { value: 'Selection' });
    g.Selection = Selection;
    getter(Selection.prototype, 'anchorNode', function () { var e = selEnds(); return e ? e.anchor.node : null; });
    getter(Selection.prototype, 'anchorOffset', function () { var e = selEnds(); return e ? e.anchor.offset : 0; });
    getter(Selection.prototype, 'focusNode', function () { var e = selEnds(); return e ? e.focus.node : null; });
    getter(Selection.prototype, 'focusOffset', function () { var e = selEnds(); return e ? e.focus.offset : 0; });
    getter(Selection.prototype, 'isCollapsed', function () { var r = selRange(); return !r || r.collapsed; });
    getter(Selection.prototype, 'rangeCount', function () { return selRange() ? 1 : 0; });
    getter(Selection.prototype, 'type', function () {
        var r = selRange();
        return !r ? 'None' : r.collapsed ? 'Caret' : 'Range';
    });
    getter(Selection.prototype, 'direction', function () {
        var r = selRange();
        return !r || r.collapsed ? 'none' : SELN.backward ? 'backward' : 'forward';
    });
    Selection.prototype.getRangeAt = function (i) {
        var r = selRange();
        if (!r || Number(i) !== 0) {
            throw new DOMException("Failed to execute 'getRangeAt' on 'Selection': " + i + " is not a valid index.", 'IndexSizeError');
        }
        return r;
    };
    Selection.prototype.addRange = function (range) {
        slots(range, 'addRange');
        if (selRange()) return;
        SELN.range = range;
        SELN.backward = false;
        selectionChanged();
    };
    Selection.prototype.removeRange = function (range) {
        if (selRange() !== range) {
            throw new DOMException("Failed to execute 'removeRange' on 'Selection': The given range isn't in document.", 'NotFoundError');
        }
        setSel(null);
    };
    Selection.prototype.removeAllRanges = function () { setSel(null); };
    Selection.prototype.empty = Selection.prototype.removeAllRanges;
    Selection.prototype.collapse = function (node, offset) {
        if (node == null) return setSel(null);
        var p = rangeBoundary(node, offset || 0, 'collapse');
        setSel(p, { node: p.node, offset: p.offset });
    };
    Selection.prototype.setPosition = Selection.prototype.collapse;
    Selection.prototype.collapseToStart = function () {
        var r = selRange();
        if (!r) throw new DOMException("Failed to execute 'collapseToStart' on 'Selection': there is no selection.", 'InvalidStateError');
        var s = r[RANGE].start;
        setSel({ node: s.node, offset: s.offset }, { node: s.node, offset: s.offset });
    };
    Selection.prototype.collapseToEnd = function () {
        var r = selRange();
        if (!r) throw new DOMException("Failed to execute 'collapseToEnd' on 'Selection': there is no selection.", 'InvalidStateError');
        var e = r[RANGE].end;
        setSel({ node: e.node, offset: e.offset }, { node: e.node, offset: e.offset });
    };
    Selection.prototype.extend = function (node, offset) {
        var ends = selEnds();
        if (!ends) throw new DOMException("Failed to execute 'extend' on 'Selection': This Selection object doesn't have any Ranges.", 'InvalidStateError');
        var p = rangeBoundary(node, offset || 0, 'extend');
        setSel({ node: ends.anchor.node, offset: ends.anchor.offset }, p);
    };
    Selection.prototype.setBaseAndExtent = function (an, ao, fn, fo) {
        var a = rangeBoundary(an, ao, 'setBaseAndExtent');
        var f = rangeBoundary(fn, fo, 'setBaseAndExtent');
        setSel(a, f);
    };
    Selection.prototype.selectAllChildren = function (node) {
        var a = rangeBoundary(node, 0, 'selectAllChildren');
        setSel(a, { node: node, offset: node.childNodes.length });
    };
    Selection.prototype.deleteFromDocument = function () {
        var r = selRange();
        if (r) {
            r.deleteContents();
            selectionChanged();
        }
    };
    Selection.prototype.containsNode = function (node, partly) {
        var r = selRange();
        if (!r || !node || !node.parentNode) return false;
        var s = r[RANGE];
        var at = { node: node.parentNode, offset: childIndex(node.parentNode, node) };
        var after = { node: node.parentNode, offset: at.offset + 1 };
        if (partly) return pointBefore(at, s.end) && pointBefore(s.start, after);
        return !pointBefore(at, s.start) && !pointBefore(s.end, after);
    };
    Selection.prototype.modify = function () {};
    Selection.prototype.toString = function () {
        var r = selRange();
        return r ? rangeText(r[RANGE]) : '';
    };
    g.getSelection = function () { return selection; };
    Document.prototype.getSelection = function () { return selection; };
    // The engine moved the selection (a drag, a double-click): ids and
    // UTF-16 offsets, or null to clear it.
    __rk.setSelection = function (aId, aOff, fId, fOff) {
        var a = typeof aId === 'number' ? wrap(aId) : null;
        var f = typeof fId === 'number' ? wrap(fId) : null;
        if (!a || !f) setSel(null);
        else setSel({ node: a, offset: Math.min(aOff, nodeLength(a)) }, { node: f, offset: Math.min(fOff, nodeLength(f)) });
        SELN.sent = selKey();
    };
    function selKey() {
        var e = selEnds();
        if (!e) return '';
        var a = e.anchor.node[SLOT], f = e.focus.node[SLOT];
        if (!a || !f || a.gen !== gen || f.gen !== gen) return '';
        return a.id + ' ' + e.anchor.offset + ' ' + f.id + ' ' + e.focus.offset;
    }
    // Plain-text editing in a contenteditable host (CH2.E2): the engine
    // hands each editing key here; it edits the DOM at the selection,
    // moves the selection, and fires `input` at the host. Returns true
    // when something changed.
    function inside(host, node) {
        for (var n = node; n; n = n.parentNode) if (n === host) return true;
        return false;
    }
    function lastDeep(n) { while (n.lastChild) n = n.lastChild; return n; }
    function firstDeep(n) { while (n.firstChild) n = n.firstChild; return n; }
    function prevLeaf(host, n) {
        while (n && n !== host) {
            if (n.previousSibling) return lastDeep(n.previousSibling);
            n = n.parentNode;
        }
        return null;
    }
    function nextLeaf(host, n) {
        while (n && n !== host) {
            if (n.nextSibling) return firstDeep(n.nextSibling);
            n = n.parentNode;
        }
        return null;
    }
    function isLeaf(n) { return (n.nodeType === 3 && n.data.length > 0) || n.localName === 'br'; }
    // The text node or <br> just before / after a collapsed point, or null.
    function leafBefore(host, p) {
        var n = p.node.nodeType === 3 ? prevLeaf(host, p.node)
              : p.offset > 0 ? lastDeep(p.node.childNodes[p.offset - 1]) : prevLeaf(host, p.node);
        while (n && !isLeaf(n)) n = prevLeaf(host, n);
        return n;
    }
    function leafAfter(host, p) {
        var n = p.node.nodeType === 3 ? nextLeaf(host, p.node)
              : p.offset < p.node.childNodes.length ? firstDeep(p.node.childNodes[p.offset]) : nextLeaf(host, p.node);
        while (n && !isLeaf(n)) n = nextLeaf(host, n);
        return n;
    }
    function caretAt(node, offset) { setSel({ node: node, offset: offset }, { node: node, offset: offset }); }
    function insertText(host, p, text) {
        if (p.node.nodeType === 3) {
            p.node.data = p.node.data.slice(0, p.offset) + text + p.node.data.slice(p.offset);
            caretAt(p.node, p.offset + text.length);
            return;
        }
        var before = p.offset > 0 ? p.node.childNodes[p.offset - 1] : null;
        if (before && before.nodeType === 3) {
            before.data += text;
            caretAt(before, before.data.length);
            return;
        }
        var t = g.document.createTextNode(text);
        p.node.insertBefore(t, p.node.childNodes[p.offset] || null);
        caretAt(t, text.length);
    }
    function preformatted(host) {
        if (/^plaintext-only$/i.test(host.getAttribute('contenteditable') || '')) return true;
        var ws = g.getComputedStyle ? String(g.getComputedStyle(host).whiteSpace || '') : '';
        return /^(pre|pre-wrap|pre-line|break-spaces)$/.test(ws);
    }
    __rk.editKey = function (hostId, op, text) {
        var host = typeof hostId === 'number' ? wrap(hostId) : null;
        if (!host) return false;
        var r = selRange();
        if (!r || !inside(host, r[RANGE].start.node) || !inside(host, r[RANGE].end.node)) {
            caretAt(host, host.childNodes.length);
            r = selRange();
        }
        if (op === 'all') {
            setSel({ node: host, offset: 0 }, { node: host, offset: host.childNodes.length });
            return true;
        }
        var p = r[RANGE].start, leaf;
        if (op === 'left' || op === 'right') {
            if (!r.collapsed) {
                var end = op === 'left' ? r[RANGE].start : r[RANGE].end;
                caretAt(end.node, end.offset);
                return true;
            }
            if (op === 'left') {
                if (p.node.nodeType === 3 && p.offset > 0) { caretAt(p.node, p.offset - 1); return true; }
                leaf = leafBefore(host, p);
                if (!leaf) return false;
                if (leaf.nodeType === 3) caretAt(leaf, leaf.data.length - 1);
                else caretAt(leaf.parentNode, childIndex(leaf.parentNode, leaf));
            } else {
                if (p.node.nodeType === 3 && p.offset < p.node.data.length) { caretAt(p.node, p.offset + 1); return true; }
                leaf = leafAfter(host, p);
                if (!leaf) return false;
                if (leaf.nodeType === 3) caretAt(leaf, 1);
                else caretAt(leaf.parentNode, childIndex(leaf.parentNode, leaf) + 1);
            }
            return true;
        }
        var inputType, data = null, changed = false;
        if (!r.collapsed) {
            r.deleteContents();
            p = r[RANGE].start;
            caretAt(p.node, p.offset);
            changed = true;
        }
        if (op === 'insert') {
            inputType = 'insertText';
            data = String(text);
            // A typed space at an edge or beside another space would
            // collapse away: it goes in as a no-break space, as in Chrome.
            if (data === ' ' && !preformatted(host)) {
                var t = p.node.nodeType === 3 ? p.node.data : '';
                var prev = t.charAt(p.offset - 1), next = t.charAt(p.offset);
                if (!prev || !next || prev === ' ' || next === ' ') data = ' ';
            }
            insertText(host, p, data);
            changed = true;
        } else if (op === 'enter') {
            inputType = 'insertParagraph';
            if (preformatted(host)) {
                insertText(host, p, '\n');
            } else {
                var br = g.document.createElement('br');
                var after = null;
                if (p.node.nodeType === 3) {
                    var rest = p.node.data.slice(p.offset);
                    p.node.data = p.node.data.slice(0, p.offset);
                    p.node.parentNode.insertBefore(br, p.node.nextSibling);
                    after = g.document.createTextNode(rest);
                    br.parentNode.insertBefore(after, br.nextSibling);
                } else {
                    p.node.insertBefore(br, p.node.childNodes[p.offset] || null);
                }
                // A line break at the very end needs a second one to
                // show the new empty line.
                if (!leafAfter(host, { node: br.parentNode, offset: childIndex(br.parentNode, br) + 1 })) {
                    br.parentNode.insertBefore(g.document.createElement('br'), br.nextSibling);
                }
                if (after) caretAt(after, 0);
                else caretAt(br.parentNode, childIndex(br.parentNode, br) + 1);
            }
            changed = true;
        } else if (op === 'back' || op === 'del') {
            inputType = op === 'back' ? 'deleteContentBackward' : 'deleteContentForward';
            if (!changed) {
                if (op === 'back' && p.node.nodeType === 3 && p.offset > 0) {
                    var cut = p.offset - 1;
                    var code = p.node.data.charCodeAt(cut);
                    if (cut > 0 && code >= 0xDC00 && code <= 0xDFFF) cut--;
                    p.node.data = p.node.data.slice(0, cut) + p.node.data.slice(p.offset);
                    caretAt(p.node, cut);
                    changed = true;
                } else if (op === 'del' && p.node.nodeType === 3 && p.offset < p.node.data.length) {
                    var stop = p.offset + 1;
                    var hi = p.node.data.charCodeAt(p.offset);
                    if (hi >= 0xD800 && hi <= 0xDBFF) stop++;
                    p.node.data = p.node.data.slice(0, p.offset) + p.node.data.slice(stop);
                    caretAt(p.node, p.offset);
                    changed = true;
                } else {
                    leaf = op === 'back' ? leafBefore(host, p) : leafAfter(host, p);
                    if (leaf && leaf.nodeType === 3) {
                        if (op === 'back') {
                            leaf.data = leaf.data.slice(0, -1);
                            caretAt(leaf, leaf.data.length);
                        } else {
                            leaf.data = leaf.data.slice(1);
                            caretAt(leaf, 0);
                        }
                        changed = true;
                    } else if (leaf) {
                        var parent = leaf.parentNode, at = childIndex(parent, leaf);
                        parent.removeChild(leaf);
                        if (p.node.nodeType !== 3) caretAt(parent, at);
                        changed = true;
                    }
                }
            }
        }
        if (!changed) return false;
        var ev = make('InputEvent', 'input', { bubbles: true, composed: true, view: g, data: data, inputType: inputType });
        trust(ev);
        dispatchTo(host, ev);
        return true;
    };
    // The selection as the engine last heard it changed: null when it did
    // not, else '' (none) or "anchorId anchorOffset focusId focusOffset".
    __rk.takeSelection = function () {
        var key = selKey();
        if (key === SELN.sent) return null;
        SELN.sent = key;
        return key;
    };
    // An `<svg>` is one box in the layout. The shape of it a client point
    // is on, else the `<svg>`: found host-side, from the shapes' geometry
    // (svg_geometry.rs `shape_at`), with nothing a page can replace on the
    // way.
    var svgClientRect = Element.prototype.getBoundingClientRect;
    function svgShapeAt(svg, x, y) {
        var s = svg[SLOT];
        if (!s || s.gen !== gen) return svg;
        var r = svgClientRect.call(svg), b = geom(svg, 'client');
        var id = N.svgHit(s.gen, s.id, x - r.left - (b ? round(b.bl) : 0), y - r.top - (b ? round(b.bt) : 0), r.width, r.height);
        return id >= 0 ? (wrap(id) || svg) : svg;
    }
    function pointHit(x, y, method) {
        x = Number(x);
        y = Number(y);
        // WebIDL `double` throws on NaN and infinities. Chrome does the same
        // for elementFromPoint; the coordinates have to be finite before the call.
        if (!isFinite(x) || !isFinite(y)) {
            throw new TypeError("Failed to execute '" + method + "' on 'Document': The provided double value is non-finite.");
        }
        var w = g.innerWidth, h = g.innerHeight;
        if (typeof w === 'number' && typeof h === 'number' && (x < 0 || y < 0 || x >= w || y >= h)) return null;
        var id = N.hit(x, y);
        // A point of the viewport no box is under is the root element's
        // (Chrome for Testing 148: HTML below a short body, not BODY).
        if (id === -1) {
            var root = g.document.documentElement;
            return root && root[SLOT] ? root[SLOT].id : null;
        }
        return id == null ? null : id;
    }
    Document.prototype.elementFromPoint = function (x, y) {
        var id = pointHit(x, y, 'elementFromPoint');
        if (id == null) return null;
        var node = wrap(id);
        while (node && node.nodeType !== 1) node = node.parentElement || node.parentNode;
        // An `<svg>` is one box in the layout: the shape under the point
        // is found from its geometry (web_svg_geometry.js).
        if (node && node.localName === 'svg') node = svgShapeAt(node, Number(x), Number(y));
        return node && node.nodeType === 1 ? node : null;
    };
    Document.prototype.elementsFromPoint = function (x, y) {
        var el = pointHit(x, y, 'elementsFromPoint');
        if (el == null) return [];
        var node = wrap(el);
        while (node && node.nodeType !== 1) node = node.parentElement || node.parentNode;
        var out = [];
        for (; node && node.nodeType === 1; node = node.parentElement) out.push(node);
        return out;
    };
    // Named access on the Window object (web_named_access.js): the element
    // the id or name picks out, an HTMLCollection when several do, else
    // undefined. Looked up each time, so ids added or removed are seen.
    HOOKS.windowNamed = function (name) {
        var d = g.document;
        if (!d || typeof name !== 'string' || name === '') return undefined;
        var ids = collect(d, 'windowNamed', name);
        if (!ids) return undefined;
        if (ids === 'frame') return HOOKS.windowNamed.FRAME;
        var c = list(HTMLCollection.prototype, ids, true);
        return c.length === 0 ? undefined : c.length === 1 ? c[0] : c;
    };
    // Answered for a name only an iframe/frame carries (unsupported).
    Object.defineProperty(HOOKS.windowNamed, 'FRAME', { value: Object.freeze({}) });
    Document.prototype.getElementById = function (id) {
        var s = slotOf(this);
        if (this !== g.document) return findById(this, id);
        return s.gen === gen ? wrap(N.byId(s.gen, String(id))) : null;
    };
    // A DOMParser document answers these from its own tree.
    function childNamed(n, name) {
        for (var c = n && n.firstChild; c; c = c.nextSibling) {
            if (c.nodeType === 1 && (!name || c.localName === name)) return c;
        }
        return null;
    }
    ['documentElement', 'head', 'body'].forEach(function (k) {
        getter(Document.prototype, k, function () {
            var s = slotOf(this);
            if (this !== g.document) {
                var root = childNamed(this);
                return k === 'documentElement' ? root : childNamed(root, k);
            }
            return s.gen === gen ? wrap(N.root(s.gen, k)) : null;
        });
    });
    // `document.title` (HTML §3.1.3): the document's first HTML <title>
    // in tree order (an SVG <title> inside the page is not one). Read, it
    // is that element's own text with ASCII whitespace stripped and
    // collapsed; set, it replaces the element's children, making a <title>
    // at the end of the head when the document has none.
    // Chrome 148 goes one step past the standard: set with no <title> and
    // no <head> to hold one, the value is still read back until a <title>
    // appears. `titleless` keeps that value.
    var titleless = new WeakMap();
    function titleElement(doc) {
        var all = doc.querySelectorAll('title');
        for (var i = 0; i < all.length; i++) {
            if (all[i].namespaceURI === 'http://www.w3.org/1999/xhtml') return all[i];
        }
        return null;
    }
    function collapsed(text) {
        return text.replace(/[\t\n\f\r ]+/g, ' ').replace(/^ | $/g, '');
    }
    accessor(Document.prototype, 'title', function () {
        var t = titleElement(this);
        if (!t) return collapsed(titleless.get(this) || '');
        titleless.delete(this);
        var text = '';
        for (var c = t.firstChild; c; c = c.nextSibling) {
            if (c.nodeType === 3) text += c.data;
        }
        return collapsed(text);
    }, function (value) {
        value = String(value);
        var t = titleElement(this);
        if (!t) {
            var head = this.head;
            if (!head) { titleless.set(this, value); return; }
            t = this.createElement('title');
            head.appendChild(t);
        }
        titleless.delete(this);
        t.textContent = value;
    });

    // `document.currentScript` (HTML §3.1.1): the classic <script> element
    // being run, else null. Pages lean on it constantly: inline scripts
    // that end in `document.currentScript.remove()`, and webpack's
    // `publicPath` detection (`document.currentScript.src`). With it
    // missing, both threw "cannot convert null or undefined to object" and
    // the rest of the script never ran. The engine names the element
    // through `__rk.setCurrentScript(id)` before each script and clears it
    // after; the hook is not enumerable.
    var currentScript = null;
    getter(Document.prototype, 'currentScript', function () {
        var s = slotOf(this); return s.gen === gen ? currentScript : null;
    });
    __rk.setCurrentScript = function (id) { currentScript = typeof id === 'number' ? wrap(id) : null; };
    // The engine reports a script's outcome to its element: `load` or
    // `error`, which do not bubble (HTML "execute the script element").
    __rk.fireOn = function (id, type) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (target) dispatchTo(target, new Event(type));
    };
    // The engine reports that an `<img>`'s image failed to load (a 404, a
    // failed connection, bytes that do not decode, its budget spent): the
    // element is marked with the `src`/`srcset` that failed, which is what
    // `img.complete` reads (web_reflect.js), and hears `error`.
    var failedImages = new WeakMap();
    __rk.imageFailed = function (id) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!target) return;
        loadedImages.delete(target);
        failedImages.set(target, [target.getAttribute('src'), target.getAttribute('srcset')]);
        var ev = make('Event', 'error');
        trust(ev);
        dispatchTo(target, ev);
        settleDecodes(target, false);
    };
    // The engine reports that an `<img>`'s image is in (E54): the element
    // is marked with the `src`/`srcset` that loaded, the image's own size
    // and the URL it came from, which `complete`, `naturalWidth`,
    // `naturalHeight` and `currentSrc` read (web_reflect.js), and then
    // hears `load`: trusted, at the element only. The mark and the event
    // are one step, so a handler never runs for an image that reads as
    // still loading.
    var loadedImages = new WeakMap();
    // MEDIA-AVF M1.2: each media element's state as the engine last pushed it, read
    // by the HTMLMediaElement getters. `__rk.mediaEvent(id, type, state)` sets it (when
    // `state` is given, as JSON) and then fires `type` (when given): trusted, at the
    // element only, so a handler reads the state as of its own event.
    // M1.4: what a playback call changed at once (`over`), the volume, muted and rate
    // script set, and the play() promises waiting (HTML §4.8.11.8): resolved when
    // `playing` fires, rejected when `pause` or a new load's `emptied` (AbortError) or a
    // source failure (NotSupportedError) does.
    var MEDIA_INITIAL = { rs: 0, ns: 0, duration: null, src: '', error: null, w: 0, h: 0, buffered: [], seekable: [], paused: true, seeking: false, ended: false, t: 0, seq: 0 };
    var mediaStates = new WeakMap();
    var mediaLocal = new WeakMap();
    function mediaLocalOf(el) {
        var l = mediaLocal.get(el);
        if (!l) {
            l = { seq: 0, over: null, volume: 1, muted: null, rate: 1, defaultRate: 1, pending: [] };
            mediaLocal.set(el, l);
        }
        return l;
    }
    __rk.mediaEvent = function (id, type, state) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!target) return;
        if (state) {
            var st = JSON.parse(state);
            // JSON has no Infinity: an MSE stream of unknown length sends it as a string.
            if (st.duration === 'Infinity') st.duration = Infinity;
            mediaStates.set(target, st);
            var l = mediaLocal.get(target);
            if (l && l.over && st.seq >= l.seq) l.over = null;
        }
        if (!type) return;
        // A new load (HTML §4.8.11.5): playbackRate is back to defaultPlaybackRate (the
        // engine fires `ratechange` when that changed it).
        var reset = mediaLocal.get(target);
        if (type === 'emptied' && reset) reset.rate = reset.defaultRate;
        var ev = make('Event', type);
        trust(ev);
        dispatchTo(target, ev);
        var local = mediaLocal.get(target);
        if (!local || !local.pending.length) return;
        if (type === 'emptied') {
            local.pending.splice(0).forEach(function (x) {
                x[1](new g.DOMException('The play() request was interrupted by a new load request.', 'AbortError'));
            });
        } else if (type === 'playing') {
            local.pending.splice(0).forEach(function (x) { x[0](); });
        } else if (type === 'pause') {
            local.pending.splice(0).forEach(function (x) {
                x[1](new g.DOMException('The play() request was interrupted by a call to pause().', 'AbortError'));
            });
        } else if (type === 'error' && mediaStates.get(target).error === 4) {
            local.pending.splice(0).forEach(function (x) {
                x[1](new g.DOMException('The element has no supported sources.', 'NotSupportedError'));
            });
        }
    };
    // MEDIA-AVF M1 step 5: the engine asks for a `controls` media element's controls
    // (web_media_controls.js builds them).
    __rk.mediaControls = function (id) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (target && __rk.buildMediaControls) __rk.buildMediaControls(target);
    };
    __rk.imageLoaded = function (id, width, height, url) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!target) return;
        failedImages.delete(target);
        // No URL: a `data:` image, which is its own `src`.
        loadedImages.set(target, [target.getAttribute('src'), target.getAttribute('srcset'), width, height, url || target.getAttribute('src') || '']);
        var ev = make('Event', 'load');
        trust(ev);
        dispatchTo(target, ev);
        settleDecodes(target, true);
    };
    // `decode()` promises waiting on an `<img>` (web_reflect.js): each with
    // the `src`/`srcset` it waits for. They settle with the image's event,
    // and resolve when the engine gives up on it (E54 R1: a slow image the
    // engine stopped loading hears nothing, and a decode waiting on it
    // would wait for good). A `src` change rejects them, as in Chrome.
    var pendingDecodes = new WeakMap();
    var gaveUpImages = new WeakMap();
    function decodeError() {
        var E = g.DOMException;
        return E ? new E('The source image cannot be decoded.', 'EncodingError') : new Error('The source image cannot be decoded.');
    }
    function sameSource(img, mark) {
        return !!mark && mark[0] === img.getAttribute('src') && mark[1] === img.getAttribute('srcset');
    }
    function settleDecodes(img, ok) {
        var list = pendingDecodes.get(img);
        if (!list) return;
        pendingDecodes.delete(img);
        list.forEach(function (p) { if (ok) p[2](); else p[3](decodeError()); });
    }
    __rk.decodeWait = function (img, resolve, reject) {
        if (sameSource(img, gaveUpImages.get(img))) return resolve();
        var list = pendingDecodes.get(img) || [];
        list.push([img.getAttribute('src'), img.getAttribute('srcset'), resolve, reject]);
        pendingDecodes.set(img, list);
    };
    __rk.imageGaveUp = function (id) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!target) return;
        gaveUpImages.set(target, [target.getAttribute('src'), target.getAttribute('srcset')]);
        settleDecodes(target, true);
    };
    __rk.imageWritten = function (img) {
        // A failure is not held against the restarted load, nor is a
        // give-up; a successful image stays readable while the same
        // `src` reloads (its mark is checked against `src`).
        failedImages.delete(img);
        gaveUpImages.delete(img);
        var list = pendingDecodes.get(img);
        if (!list) return;
        var keep = list.filter(function (p) { return sameSource(img, p); });
        list.filter(function (p) { return !sameSource(img, p); }).forEach(function (p) { p[3](decodeError()); });
        if (keep.length) pendingDecodes.set(img, keep); else pendingDecodes.delete(img);
    };
    // The mark of the image an `<img>` shows now: null while its current
    // `src`/`srcset` has not loaded.
    __rk.imageLoadedFor = function (img) {
        var mark = loadedImages.get(img);
        if (!mark || mark[0] !== img.getAttribute('src') || mark[1] !== img.getAttribute('srcset')) return null;
        return mark;
    };
    __rk.imageFailedFor = function (img) { return failedImages.get(img) || null; };
    // The engine's CSS transitions report their phases (css-transitions-2
    // §4): a trusted TransitionEvent that bubbles; `transitionend` can be
    // cancelled, the others not. An element taken out of the document
    // still hears its `transitioncancel`.
    __rk.fireTransition = function (id, type, init) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!target) return;
        init = bare(init);
        init.bubbles = true;
        init.cancelable = type === 'transitionend';
        var ev = make('TransitionEvent', type, init);
        trust(ev);
        dispatchTo(target, ev);
    };
    // Likewise the engine's `@keyframes` animations (css-animations-1 §5):
    // a trusted AnimationEvent that bubbles and cannot be cancelled.
    __rk.fireAnimation = function (id, type, init) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!target) return;
        init = bare(init);
        init.bubbles = true;
        init.cancelable = false;
        var ev = make('AnimationEvent', type, init);
        trust(ev);
        dispatchTo(target, ev);
    };
    // The engine delivers the user's mouse input: a trusted event that
    // bubbles and can be cancelled (UI Events §3.4), except the enter and
    // leave events, which do neither and go to one element each.
    // `pointer*` and `click` are PointerEvents of the mouse (Pointer
    // Events §4, §12); `mousedown`, `mouseup` and `click` carry the click
    // count. Returns false when a listener called preventDefault().
    __rk.fireMouse = function (id, type, init) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!target) return true;
        init = bare(init);
        // The pointer is on a shape of an `<svg>`, which the layout
        // sees as one box: the event's target is the shape.
        if (target.localName === 'svg' && typeof init.clientX === 'number') {
            target = svgShapeAt(target, init.clientX, init.clientY);
        }
        // `auxclick` and `contextmenu` are PointerEvents too (Chromium 143).
        var pointer = type === 'click' || type === 'auxclick' || type === 'contextmenu' ||
            type.indexOf('pointer') === 0;
        var edge = /(enter|leave)$/.test(type);
        var press = type === 'mousedown' || type === 'mouseup' || type === 'click' || type === 'auxclick';
        init.bubbles = !edge;
        init.cancelable = !edge && type !== 'pointercancel';
        init.composed = !edge;
        init.view = g;
        init.detail = typeof init.detail === 'number' ? init.detail : (press ? 1 : 0);
        init.relatedTarget = typeof init.related === 'number' ? wrap(init.related) : null;
        if (pointer) {
            init.pointerId = 1;
            init.pointerType = 'mouse';
            init.isPrimary = true;
            init.pressure = init.buttons ? 0.5 : 0;
        }
        var ev = make(pointer && __rk.hasCtor('PointerEvent') ? 'PointerEvent' : 'MouseEvent', type, init);
        // Where the point is in the document and in the target's box.
        var at = bare({
            pageX: init.clientX + (g.scrollX || 0), pageY: init.clientY + (g.scrollY || 0),
            offsetX: init.offsetX, offsetY: init.offsetY,
            movementX: init.movementX, movementY: init.movementY
        });
        // A move or a boundary event has no button of its own: `which`
        // is the primary button while it is held.
        if (!press && !pointer) at.which = init.buttons & 1;
        extra(ev, at);
        trust(ev);
        return dispatchTo(target, ev);
    };

    // Whether a wheel at this element can be cancelled: something on its
    // way up to the window listens for `wheel` and is not passive (an
    // `onwheel` handler never is). Chrome for Testing 148 asks the same
    // before it scrolls: with only passive listeners it scrolls first and
    // tells them afterwards.
    // On the host object, like the key dispatch: not the page's to call.
    // The path is walked with the dispatch's own parent links and plain
    // loops: nothing a page can replace (an array method, a parentNode
    // getter) runs here.
    function blocks(list) {
        if (!list) return false;
        for (var i = 0; i < list.length; i++) if (!list[i].removed && !list[i].passive) return true;
        return false;
    }
    __rk.wheelBlocks = function (id) {
            var n = typeof id === 'number' ? wrap(id) : null, probe = { type: 'wheel' };
            // The legacy type is looked for only when something could hear
            // it: each handler lookup reads the node's attributes.
            var legacy = mousewheelListeners > 0 || mousewheelHandler || N.wheelAttribute();
            while (n) {
                var all = LISTENERS.get(n);
                if (all && (blocks(all.wheel) || (legacy && blocks(all.mousewheel)))) return true;
                if (typeof handlerOf(n, 'wheel') === 'function' || (legacy && typeof handlerOf(n, 'mousewheel') === 'function')) return true;
                n = eventParent(n, probe);
            }
            return false;
    };
    // The engine delivers the user's wheel (UI Events §5.5): a trusted
    // WheelEvent that bubbles, in pixels, with the legacy deltas Chrome
    // reports (120 a notch, a notch per 100px and at least one). Before
    // the scroll when it can be cancelled (`wheelBlocks`), and then it
    // returns false when a listener called preventDefault(): the engine
    // leaves the scroll alone. After the scroll, and not cancelable, when
    // only passive listeners hear it.
    __rk.fireWheel = function (id, init, cancelable) {
            var target = typeof id === 'number' ? wrap(id) : null;
            if (!target || !__rk.hasCtor('WheelEvent')) return true;
            init = bare(init);
            if (target.localName === 'svg') target = svgShapeAt(target, init.clientX, init.clientY);
            init.bubbles = true;
            init.cancelable = cancelable !== false;
            init.composed = true;
            init.view = g;
            init.deltaZ = 0;
            init.deltaMode = 0;
            var notches = function (d) { return d === 0 ? 0 : -120 * (d < 0 ? -1 : 1) * mathMax(1, mathRound(mathAbs(d) / 100)); };
            init.wheelDeltaX = notches(init.deltaX);
            init.wheelDeltaY = notches(init.deltaY);
            var ev = make('WheelEvent', 'wheel', init);
            // A target with no `wheel` listener or handler hears the legacy
            // `mousewheel` instead (Chrome for Testing 148; the user's
            // wheel only). Kept in a private map, read by `invoke`.
            if (mousewheelListeners > 0 || mousewheelHandler || N.wheelAttribute()) mapSet(LEGACY_TYPE, ev, 'mousewheel');
            var at = bare({
                pageX: init.clientX + (g.scrollX || 0), pageY: init.clientY + (g.scrollY || 0),
                offsetX: init.offsetX, offsetY: init.offsetY
            });
            extra(ev, at);
            trust(ev);
            return dispatchTo(target, ev);
    };

    // The engine's drag-and-drop processing model (HTML §6.11.5) delivers
    // a trusted DragEvent with the drag's DataTransfer (web_dnd.js): every
    // drag event bubbles; dragleave and dragend cannot be cancelled. `op`
    // is the current drag operation. Returns 'notCancelled:operation',
    // the operation being what the dataTransfer's effects allow after the
    // listeners ran.
    __rk.fireDrag = function (id, type, init, op) {
        var store = __rk.dragStore;
        var target = typeof id === 'number' ? wrap(id) : null;
        if (!store || !target) return '1:none';
        init = bare(init);
        if (type === 'dragstart') store.begin(target);
        var dt = store.prepare(type, op);
        var cancelable = type !== 'dragleave' && type !== 'dragend';
        init.bubbles = true;
        init.cancelable = cancelable;
        init.composed = true;
        init.view = g;
        init.detail = 0;
        init.relatedTarget = typeof init.related === 'number' ? wrap(init.related) : null;
        init.dataTransfer = dt;
        var ev = make(__rk.hasCtor('DragEvent') ? 'DragEvent' : 'MouseEvent', type, init);

        var at = bare({
            pageX: init.clientX + (g.scrollX || 0), pageY: init.clientY + (g.scrollY || 0),
            offsetX: init.offsetX, offsetY: init.offsetY, movementX: 0, movementY: 0, dataTransfer: dt
        });
        extra(ev, at);
        trust(ev);
        var notCancelled = dispatchTo(target, ev);
        // A cancelled dragstart ends the drag before it began.
        var settled = store.settle(type === 'dragstart' && !notCancelled ? 'dragend' : type);
        return (notCancelled ? '1:' : '0:') + settled;
    };

    // The engine delivers the user's key press or release to the focused
    // element: a trusted KeyboardEvent that bubbles and can be cancelled
    // (UI Events §3.7). With nothing focused in the engine (`id` null) it
    // goes to the page's active element: what script focused, else the
    // body. Returns false when a listener called preventDefault().
    // On the host object, not the document: a page can neither call it
    // (the event is trusted) nor replace it. The key arrives as an
    // argument, never in script source (`DomBindings::fire_key_event`).
    __rk.fireKey = function (id, type, init) {
            // The focused element itself, inside a shadow tree too (not
            // `document.activeElement`, its host there).
            var target = typeof id === 'number' ? wrap(id) : (__rk.focusedElement() || g.document.activeElement);
            if (!target) return true;
            init = bare(init);
            init.bubbles = true;
            init.cancelable = true;
            init.composed = true;
            init.view = g;
            // The legacy codes (UI Events §7.3; Chrome for Testing 148):
            // `keydown` and `keyup` carry the key's virtual-key code and no
            // charCode; `keypress` carries the character in both.
            if (type === 'keypress') {
                init.keyCode = init.charCode = init.key === 'Enter' ? 13 : (init.key.codePointAt(0) || 0);
            } else {
                init.keyCode = virtualKey(init.key);
                init.charCode = 0;
            }
            var ev = make('KeyboardEvent', type, init);
            trust(ev);
            return dispatchTo(target, ev);
    };
    // A key's Windows virtual-key code, which is what `keyCode` is on every
    // platform, for a US layout: a letter is its capital, a shifted digit or
    // mark is the key it is on.
    var VK_NAMED = { Backspace: 8, Tab: 9, Enter: 13, Shift: 16, Control: 17, Alt: 18, Pause: 19, CapsLock: 20,
        Escape: 27, PageUp: 33, PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39,
        ArrowDown: 40, Insert: 45, Delete: 46, Meta: 91, ContextMenu: 93, NumLock: 144, ScrollLock: 145 };
    var VK_MARKS = { ' ': 32, ')': 48, '!': 49, '@': 50, '#': 51, '$': 52, '%': 53, '^': 54, '&': 55, '*': 56, '(': 57,
        ';': 186, ':': 186, '=': 187, '+': 187, ',': 188, '<': 188, '-': 189, '_': 189, '.': 190, '>': 190,
        '/': 191, '?': 191, '`': 192, '~': 192, '[': 219, '{': 219, '\\': 220, '|': 220, ']': 221, '}': 221,
        "'": 222, '"': 222 };
    function virtualKey(key) {
        if (hasOwn(VK_NAMED, key)) return VK_NAMED[key];
        if (hasOwn(VK_MARKS, key)) return VK_MARKS[key];
        if (/^[a-z]$/.test(key)) return key.charCodeAt(0) - 32;
        if (/^[A-Z0-9]$/.test(key)) return key.charCodeAt(0);
        var f = /^F([1-9]|1[0-9]|2[0-4])$/.exec(key);
        return f ? 111 + Number(f[1]) : 0;
    }
    // The text a key is about to insert in an editable element: a trusted
    // `textInput` TextEvent after the keypress, before the insertion and its
    // `input` (Chrome for Testing 148). Returns false when cancelled.
    // On the host object, as `fireKey` is.
    __rk.fireTextInput = function (id, data) {
            var target = typeof id === 'number' ? wrap(id) : null;
            if (!target || typeof __rk.newTextEvent !== 'function') return true;
            var ev = make('TextEvent', 'textInput', { bubbles: true, cancelable: true, composed: true, view: g, data: data });
            trust(ev);
            return dispatchTo(target, ev);
    };
    // What the user typed changed the control's value: `input`, which
    // bubbles and cannot be cancelled (Input Events §5.1). `data` is the
    // inserted text, null for a deletion.
    // These three are the engine's alone: on the host object (`__rk`),
    // which page script cannot reach, not on `document`.
    __rk.fireInput = function (id, data) {
            var target = typeof id === 'number' ? wrap(id) : null;
            if (!target) return;
            // The user edited it: `change` when it loses the focus
            // (node_apis.js).
            __rk.markEdited(target);
            var ev = make('InputEvent', 'input', {
                bubbles: true, composed: true, view: g, data: data,
                inputType: data === null ? 'deleteContentBackward' : 'insertText'
            });
            trust(ev);
            dispatchTo(target, ev);
    };
    // The user picked an option of a select in its drop-down or with a
    // key (web_forms.js's pick: selectedness, `input`, `change`). Returns
    // whether the selection changed.
    var pickOption = null;
    __rk.pickOption = function (id, index) {
        var target = typeof id === 'number' ? wrap(id) : null;
        return !!(target && pickOption && pickOption(target, index));
    };
    // Enter in a field (web_forms.js's implicit submission).
    var implicitSubmit = null;
    __rk.implicitSubmit = function (id) {
        var target = typeof id === 'number' ? wrap(id) : null;
        if (target && implicitSubmit) implicitSubmit(target);
    };

    // EventTarget (DOM §2.7) for node wrappers, document and window: a
    // JS-side listener registry, and dispatch through capture, target and
    // bubble phases along the wrapper tree (then document, then window).
    // Engine input events still dispatch Rust-side (events.rs, pin §4);
    // this is what page script registers and fires itself.
    var LISTENERS = new WeakMap();
    function thisTarget(o) { return o == null ? g : o; }
    function flag(opts, key) {
        return typeof opts === 'boolean' ? key === 'capture' && opts : !!(opts && opts[key]);
    }
    var PASSIVE_BY_DEFAULT = { wheel: true, mousewheel: true, touchstart: true, touchmove: true };
    // The event a passive listener is hearing now, if one is: it cannot
    // cancel that event. Held here, not on the event, where a page could
    // clear it.
    var passiveNow = null;
    // The engine dispatches `wheel` only once something can hear it, so a
    // page with no wheel listener scrolls without running any script.
    // How many wheel and mousewheel listeners there are, and how many of
    // them are not passive, plus whether a handler was ever set; the
    // engine is told when either answer changes (`noteWheel`).
    var wheelListeners = 0, wheelBlocking = 0, wheelHandler = false, wheelSaid = '';
    // Whether anything could hear the legacy `mousewheel`: only then does a
    // wheel carry the legacy type, so a page without one pays nothing for
    // it at each node of the path.
    var mousewheelListeners = 0, mousewheelHandler = false;
    function noteWheel() {
        var now = (wheelListeners > 0 || wheelHandler) + ':' + (wheelBlocking > 0 || wheelHandler);
        if (now === wheelSaid) return;
        wheelSaid = now;
        N.noteWheel(wheelListeners > 0 || wheelHandler, wheelBlocking > 0 || wheelHandler);
    }
    function wheelType(type) { return type === 'wheel' || type === 'mousewheel'; }
    // The frame tree's, as the type map is: the window that dispatches an
    // event may not be the one that made it.
    var LEGACY_TYPE = SHARED.legacyType || (SHARED.legacyType = new WeakMap());
    EventTarget.prototype.addEventListener = function (type, cb, opts) {
        if (typeof cb !== 'function' && !(cb && typeof cb.handleEvent === 'function')) return;
        var t = thisTarget(this), all = LISTENERS.get(t);
        if (!all) { all = objCreate(null); LISTENERS.set(t, all); }
        type = String(type);
        var list = all[type] || (all[type] = []), capture = flag(opts, 'capture');
        // The `signal` option: an aborted signal adds nothing, and a later
        // abort removes the listener.
        var signal = opts && typeof opts === 'object' ? opts.signal : undefined;
        if (signal != null && signal.aborted) return;
        for (var i = 0; i < list.length; i++) {
            if (list[i].cb === cb && list[i].capture === capture) return;
        }
        // `passive` (DOM §2.7): such a listener cannot cancel the event.
        // Left out, it is on for `wheel`, `mousewheel` and the touch moves
        // on the window, the document, its root and its body, as in Chrome.
        var passive = opts && typeof opts === 'object' && opts.passive !== undefined ? !!opts.passive
            : PASSIVE_BY_DEFAULT[type] === true && (t === g || t === doc || t === doc.documentElement || t === doc.body);
        list.push({ cb: cb, capture: capture, once: flag(opts, 'once'), passive: passive, removed: false });
        if (wheelType(type)) { wheelListeners++; if (!passive) wheelBlocking++; if (type === 'mousewheel') mousewheelListeners++; noteWheel(); }
        if (signal != null && typeof signal.addEventListener === 'function') {
            signal.addEventListener('abort', function () { t.removeEventListener(type, cb, capture); }, { once: true });
        }
    };
    // Does `target` have a listener for `type` right now? For the installs
    // that keep a target alive only while something can hear it
    // (web_match_media.js prunes its document list of media query lists).
    HOOKS.hasListener = function (target, type) {
        var all = LISTENERS.get(thisTarget(target)), list = all && all[String(type)];
        return !!(list && list.length > 0);
    };
    EventTarget.prototype.removeEventListener = function (type, cb, opts) {
        var all = LISTENERS.get(thisTarget(this)), list = all && all[String(type)];
        if (!list) return;
        var capture = flag(opts, 'capture');
        for (var i = 0; i < list.length; i++) {
            if (list[i].cb === cb && list[i].capture === capture) {
                list[i].removed = true;
                if (wheelType(String(type))) { wheelListeners--; if (!list[i].passive) wheelBlocking--; if (String(type) === 'mousewheel') mousewheelListeners--; noteWheel(); }
                list.splice(i, 1);
                return;
            }
        }
    };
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
        var all = INLINE.get(t);
        if (!all) { all = {}; INLINE.set(t, all); }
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
        if (PLAIN.has(t)) return undefined;
        // A body or frameset has no handler of its own for a Window type,
        // assigned or inline: the target is the Window (its handler runs
        // when the event reaches the Window) or nothing.
        if (WINDOW_HANDLER_TYPES[type] && isBodyOrFrameset(t)) return undefined;
        var a = ASSIGNED.get(t);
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
            var type = name.slice(2), a = ASSIGNED.get(t);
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
     'slotchange stalled submit suspend timeupdate toggle touchcancel touchend touchmove ' +
     'touchstart transitioncancel transitionend transitionrun transitionstart volumechange ' +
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
        var a = ASSIGNED.get(t);
        if (a && type in a) return a[type];
        return t[SLOT] && t.nodeType === 1 ? inlineHandler(t, type) : null;
    }
    function handlerValue(v) {
        return typeof v === 'function' || (typeof v === 'object' && v !== null) ? v : null;
    }
    function elementHandlerSet(t, type, v) {
        if (wheelType(type) && typeof v === 'function') { wheelHandler = true; if (type === 'mousewheel') mousewheelHandler = true; noteWheel(); }
        var a = ASSIGNED.get(t);
        if (!a) { a = Object.create(null); ASSIGNED.set(t, a); }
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
    function invoke(t, event, phase, capture, at) {
        mapSet(EV_CURRENT, event, t);
        mapSet(EV_PHASE, event, phase);
        // A listener sees the target as its own tree sees it: a node inside a
        // shadow tree is the host to a listener outside.
        var pinfo = at === undefined ? undefined : mapGet(PINFO, event);
        if (pinfo) {
            mapSet(EV_TARGET, event, pinfo.tgt[at]);
            if (pinfo.rt0) setRelated(event, pinfo.rt[at]);
        } else if (HOOKS.retarget && event[ORIGIN]) mapSet(EV_TARGET, event, HOOKS.retarget(event[ORIGIN], t));
        var type = evType(event);
        var all = LISTENERS.get(t), list = all && all[type];
        // A replayed `load` (below) reaches only what its record holds.
        var only = ONLY !== null && ONLY.event === event ? ONLY : null;
        // The legacy type, at a target with no listener or handler for the
        // event's own (the user's wheel as `mousewheel`). The engine's
        // event changes type in the type map only, never by assignment.
        var legacy = mapGet(LEGACY_TYPE, event);
        if (legacy && mapHas(EVTYPE, event) && !(list && list.length) && typeof handlerOf(t, type) !== 'function' &&
            ((all && all[legacy] && all[legacy].length) || typeof handlerOf(t, legacy) === 'function')) {
            mapSet(EVTYPE, event, legacy);
            try { invoke(t, event, phase, capture, at); } finally { mapSet(EVTYPE, event, type); }
            return;
        }
        if (list) {
            list = list.slice();
            for (var i = 0; i < list.length && !event[STOP_NOW]; i++) {
                var l = list[i];
                if (l.removed || l.capture !== capture) continue;
                if (only && !setHas(only.entries, l)) continue;
                if (l.once) t.removeEventListener(type, l.cb, { capture: l.capture });
                var passiveBefore = passiveNow;
                passiveNow = l.passive === true ? event : null;
                try { callListener(t, l.cb, event); } finally { passiveNow = passiveBefore; }
            }
        }
        // The on<type> handler runs with the non-capture listeners.
        var h = capture || event[STOP_NOW] ? null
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
        var SE = HOOKS.shadowEvent, nodes = [];
        var rt0 = hasOwn(event, 'relatedTarget') ? event.relatedTarget : null;
        if (rt0 !== null && rt0 !== g && rt0 !== doc && !(typeof rt0 === 'object' && rt0[SLOT])) rt0 = null;
        var info = { tgt: [], rt: [], adj: [], rootClosed: [], slotClosed: [], shadowed: [], rt0: rt0 };
        // The parent chain, in one host call; the Window after the document (not for `load`).
        var chain = t === g || t === doc ? null : SE.path(t, !!event.composed);
        if (!chain) return null;
        var n = chain.nodes.length;
        if (chain.nodes[n - 1] === doc && evType(event) !== 'load') {
            chain.nodes.push(g); chain.flags.push(0); chain.ids.push(-1); chain.roots.push(-1);
        }
        var total = chain.nodes.length;
        var related = rt0 ? HOOKS.retarget(rt0, t) : null;
        if (t === related && t !== rt0) return { nodes: nodes, info: info };
        function add(k, adj, rel, cur) {
            nodes.push(chain.nodes[k]); info.tgt.push(cur); info.adj.push(adj); info.rt.push(rel);
            info.shadowed.push((chain.flags[k] & 16) !== 0); info.rootClosed.push((chain.flags[k] & 2) !== 0); info.slotClosed.push((chain.flags[k] & 4) !== 0);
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
        var t = thisTarget(target), s = t[SLOT], a = parsed ? undefined : ASSIGNED.get(t);
        var snap = objCreate(null), any = false;
        snap.target = t; snap.event = null; snap.handler = null; snap.src = null; snap.entries = new WeakSetNow();
        if (a && 'load' in a) { if (typeof a.load === 'function') snap.handler = a.load; }
        else if (s && s.gen === gen) {
            var src = N.attr(s.gen, s.id, 'onload');
            // Compiled when the `load` is replayed, as a dispatch does.
            if (src !== null) snap.src = src;
        }
        for (var n = t, steps = 0; !parsed && n && n !== g && steps < LOAD_WALK_MAX; steps++) {
            var all = LISTENERS.get(n), list = all && all.load;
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
        // Only the engine's own event, on its one dispatch, is trusted.
        stamp(event);
        if (setHas(UNDISPATCHED, event)) setDrop(UNDISPATCHED, event); else setDrop(TRUSTED, event);
        var t = thisTarget(this), path = [], i, pinfo = null;
        if (HOOKS.shadowEvent) {
            var built = shadowPath(t, event);
            if (built) { path = built.nodes; pinfo = built.info; mapSet(PINFO, event, pinfo); }
        }
        if (!pinfo) {
            for (var n = t; n; n = eventParent(n, event)) path.push(n);
        }
        mapSet(EV_TARGET, event, t);
        event[ORIGIN] = t;
        event[PATH] = path;
        var activated = path.length ? activationFor(t, event) : null;
        setAdd(DISPATCHING, event);
        try {
            for (i = path.length - 1; i > 0 && !event[STOP]; i--) invoke(path[i], event, 1, true, pinfo ? i : undefined);
            if (path.length && !event[STOP]) invoke(t, event, 2, true, pinfo ? 0 : undefined);
            if (path.length && !event[STOP]) invoke(t, event, 2, false, pinfo ? 0 : undefined);
            if (event.bubbles) {
                for (i = 1; i < path.length && !event[STOP]; i++) invoke(path[i], event, 3, false, pinfo ? i : undefined);
            }
        } finally {
            setDrop(DISPATCHING, event);
            event[STOP] = event[STOP_NOW] = false;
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
            event[ORIGIN] = null;
            event[PATH] = null;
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
    function cancel(ev) { if (setHas(CANCELABLE, ev) && passiveNow !== ev) setAdd(CANCELED, ev); }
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
        var path = this[PATH];
        if (!path) return [];
        var pi = mapGet(PINFO, this);
        if (!pi) return path.slice();
        var current = mapGet(EV_CURRENT, this);
        if (!current || !path.length) return [];
        var out = [current], level = 0, at = 0, idx;
        for (idx = path.length - 1; idx >= 0; idx--) {
            if (pi.rootClosed[idx]) level++;
            if (path[idx] === current) { at = idx; break; }
            if (pi.slotClosed[idx]) level--;
        }
        var now = level, max = level;
        for (idx = at - 1; idx >= 0; idx--) {
            if (pi.rootClosed[idx]) now++;
            if (now <= max) out.unshift(path[idx]);
            if (pi.slotClosed[idx]) { now--; if (now < max) max = now; }
        }
        now = level; max = level;
        for (idx = at + 1; idx < path.length; idx++) {
            if (pi.slotClosed[idx]) now++;
            if (now <= max) out.push(path[idx]);
            if (pi.rootClosed[idx]) { now--; if (now < max) max = now; }
        }
        return out;
    };
    Event.prototype.stopPropagation = function () { this[STOP] = true; };
    // DOM §2.2: the legacy alias. Reading it is the stop-propagation flag;
    // setting it true is stopPropagation(), setting it false does nothing.
    Object.defineProperty(Event.prototype, 'cancelBubble', {
        get: function () { return this[STOP] === true; },
        set: function (v) { if (v) this[STOP] = true; },
        enumerable: true, configurable: true
    });
    Event.prototype.stopImmediatePropagation = function () { this[STOP] = this[STOP_NOW] = true; };
    getter(Event.prototype, 'srcElement', function () { return this.target; });
    getter(Event.prototype, 'target', function () { return mapHas(EV_TARGET, this) ? mapGet(EV_TARGET, this) : null; });
    getter(Event.prototype, 'currentTarget', function () { return mapHas(EV_CURRENT, this) ? mapGet(EV_CURRENT, this) : null; });
    getter(Event.prototype, 'eventPhase', function () { return mapHas(EV_PHASE, this) ? mapGet(EV_PHASE, this) : 0; });
    Object.defineProperty(Event.prototype, Symbol.toStringTag, { value: 'Event' });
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
    Object.defineProperty(CustomEvent.prototype, Symbol.toStringTag, { value: 'CustomEvent' });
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

    // DOMParser (HTML §8.5.1), for 'text/html' only: the XML types need an
    // XML parser, which RustKit does not have yet.
    var DOMParser = function DOMParser() {
        if (!(this instanceof DOMParser)) {
            throw new TypeError("Failed to construct 'DOMParser': Please use the 'new' operator.");
        }
    };
    DOMParser.prototype.parseFromString = function (str, type) {
        type = String(type);
        if (type === 'text/xml' || type === 'application/xml' ||
            type === 'application/xhtml+xml' || type === 'image/svg+xml') {
            __rk.unsupported('DOMParser', 'parseFromString(XML)');
            throw new DOMException("Failed to execute 'parseFromString' on 'DOMParser': " +
                "XML documents are not supported yet.", 'NotSupportedError');
        }
        if (type !== 'text/html') {
            throw new TypeError("Failed to execute 'parseFromString' on 'DOMParser': The provided value '" +
                type + "' is not a valid enum value of type DOMParserSupportedType.");
        }
        return create('document', String(str), 'parseFromString');
    };
    Object.defineProperty(DOMParser.prototype, Symbol.toStringTag, { value: 'DOMParser' });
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
    Object.setPrototypeOf(doc, Document.prototype);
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
        // No `set` key at all for a getter-only member: Boa refuses an
        // explicit `set: undefined`.
        var desc = { get: get, enumerable: true, configurable: true };
        if (set) desc.set = set;
        Object.defineProperty(Document.prototype, name, desc);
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
    // Document and window trade the lifecycle's per-object listener lists
    // for the shared EventTarget, so element events bubble up to them.
    ['addEventListener', 'removeEventListener', 'dispatchEvent'].forEach(function (k) {
        delete doc[k];
        g[k] = EventTarget.prototype[k];
    });

    // For web_forms.js, which deletes it: the engine is told of a
    // checkedness change, and dispatch is given the activation behaviours.
    g.__rkFormInternals = {
        noteChecked: function (el, v) {
            var s = el != null ? el[SLOT] : undefined;
            if (s && s.gen === gen) N.checked(s.gen, s.id, v);
        },
        noteIndeterminate: function (el, v) {
            var s = el != null ? el[SLOT] : undefined;
            if (s && s.gen === gen) N.indeterminate(s.gen, s.id, !!v);
        },
        noteSubmit: function (form, submitter) {
            var s = form != null ? form[SLOT] : undefined, b = submitter != null ? submitter[SLOT] : undefined;
            if (s && s.gen === gen) N.submit(s.gen, s.id, b && b.gen === gen ? b.id : null);
        },
        // The DOM's form generation: equal readings mean no form control could
        // have joined or left a form in between.
        formGen: function (el) {
            var s = el != null ? el[SLOT] : undefined;
            return s && s.gen === gen ? N.info(s.gen, s.id, 'formGen') : null;
        },
        anyFormAttr: function (el) {
            var s = el != null ? el[SLOT] : undefined;
            return s && s.gen === gen ? N.info(s.gen, s.id, 'anyFormAttr') : null;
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
            var s = el[SLOT];
            var co = el.getAttribute ? el.getAttribute('crossorigin') : null;
            if (s && s.gen === gen) N.insertedScript(s.id, String(url), !!inOrder, co === null ? null : String(co));
        },
        // `document.currentScript` while an inserted inline script runs;
        // answers what it was.
        current: function (el) { var was = currentScript; currentScript = el; return was; }
    };
    // web_cssom.js publishes constructed-sheet text through this. The
    // wrapper's slot is private to this closure.
    __rk.setAdoptedStyles = function (node, json) {
        var s = node != null ? node[SLOT] : undefined;
        if (!s || s.gen !== gen) return;
        N.setAdopted(s.gen, s.id, String(json));
    };
    // web_cssom.js: CSS.registerProperty(); '' or the DOMException name.
    __rk.registerProperty = function (name, syntax, inherits, initial) {
        return N.registerProperty(name, syntax, inherits, initial);
    };
    // web_cssom.js: a <style>'s sheet.disabled, for the sheet it owns now.
    __rk.setSheetDisabled = function (node, on) {
        var s = node != null ? node[SLOT] : undefined;
        if (!s || s.gen !== gen) return;
        N.setSheetDisabled(s.gen, s.id, !!on);
    };
    // web_net_bridge.js: the document's <meta name=referrer> policy (the Document node's
    // `metaReferrer`), '' when none was set or `doc` is another document's.
    __rk.metaReferrerPolicy = function (doc) {
        var s = doc != null ? doc[SLOT] : undefined;
        if (!s || s.gen !== gen) return '';
        var p = N.info(s.gen, s.id, 'metaReferrer');
        return typeof p === 'string' ? p : '';
    };
    // web_cssom.js: which sheet a <style> owns now (a number that changes
    // when its children change or it moves); -1 for a node of another
    // document.
    __rk.sheetGeneration = function (node) {
        var s = node != null ? node[SLOT] : undefined;
        if (!s || s.gen !== gen) return -1;
        return N.info(s.gen, s.id, 'sheetGen');
    };
    // web_cssom.js: a <link rel=stylesheet>'s loaded sheet. Without `text`:
    // a number that changes when the sheet does, 0 while it has none. With
    // `text`: the sheet's text, or null when it is another origin's.
    __rk.linkSheet = function (node, text) {
        var s = node != null ? node[SLOT] : undefined;
        if (!s || s.gen !== gen) return text ? null : 0;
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
        extendElementProto: function (f) {
            var base = elementProto;
            elementProto = function (id) { return f(id, base); };
        }
    };

    __rk.domReset = function (newGen) {
        gen = newGen;
        cache = objCreate(null);
        TOKENS = objCreate(null);
        tokCount = 0;
        var root = N.root(gen, 'document');
        Object.defineProperty(doc, SLOT, { value: slotRecord(root, 9), configurable: true });
        if (typeof root === 'number') cache[root] = doc;
    };
    __rk.domReset(0);
})(globalThis);
