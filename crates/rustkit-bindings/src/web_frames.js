// Nested browsing contexts, Stage 2 (docs/diagnostics/2026-11-11/
// nested-browsing-contexts-plan.md): the page half of `<iframe>`.
//
// Installed by `DomBindings::enable_frames`, which the engine calls only with
// `EngineConfig::nested_contexts` on. Without it nothing here exists and an
// iframe's `contentWindow`/`contentDocument` stay `null` (web_reflect.js).
//
// What it does: tells the engine which frame to load what (an iframe going
// into the document, by a node insertion or as parsed markup (`innerHTML`),
// its `src` set while it is in, it leaving), and answers
// `contentWindow` / `contentDocument` with the window the engine attached.
// The engine does the fetching, the origin check, the child realm, the
// child's scripts and the `load` event (`__rk.frames.loaded`).
//
// Stated limits of this stage: `contentWindow` is `null` until the engine
// has drained the request (after the script that inserted the frame
// returns; HTML makes it `about:blank` at once). The blank document's
// `load` comes with it, a turn late, and goes only to what could hear it
// at the insertion, where Chrome fires it: a listener added or a handler
// set after the insertion never hears the blank `load` (`navigate`).
// A cross-origin frame is
// left blank: `contentWindow` and `contentDocument` stay `null`, and `load`
// fires. A frame with a `sandbox` attribute is left blank the same way: the
// engine reads the attribute itself when the request below is made
// (`FrameRequest::sandbox`), nothing here does.
(function (g) {
    var HOOKS = __rk.domHooks;
    var request = g.__rustkit_frame_request, prebuild = g.__rustkit_frame_prebuild;
    // Taken off the window first, whatever follows.
    delete g.__rustkit_frame_request;
    delete g.__rustkit_frame_prebuild;
    if (!HOOKS || !HOOKS.nodeId || typeof request !== 'function' || __rk.frames) return;
    // Taken now, before page script: the engine's side below (the scan,
    // a frame's size) calls only these and plain loops.
    var URL_ = g.URL, doc = g.document;
    var uncurry = Function.prototype.bind.bind(Function.prototype.call);
    var getProto = Object.getPrototypeOf, gOPD = Object.getOwnPropertyDescriptor, create = Object.create;
    // The getter of an accessor found on `o` or its prototypes, uncurried.
    function getterOf(o, name) {
        for (; o; o = getProto(o)) {
            var d = gOPD(o, name);
            if (d) return typeof d.get === 'function' ? uncurry(d.get) : null;
        }
        return null;
    }
    function methodOf(o, name) { return o && typeof o[name] === 'function' ? uncurry(o[name]) : null; }
    var E = g.Element && g.Element.prototype;
    var docAll = methodOf(doc, 'querySelectorAll'), elAll = methodOf(E, 'querySelectorAll'),
        getAttr = methodOf(E, 'getAttribute'), connected = getterOf(g.Node && g.Node.prototype, 'isConnected'),
        baseURI = getterOf(doc, 'baseURI'), firstChild = getterOf(g.Node && g.Node.prototype, 'firstChild'), trim = uncurry(String.prototype.trim),
        exec = uncurry(RegExp.prototype.exec), round = Math.round, toFloat = parseFloat, toInt = parseInt;
    var frames = create(null); // node id -> { el, win }
    function isConnected(n) { return connected ? connected(n) : n.isConnected; }
    function record(el) { var r = create(null); r.el = el; r.win = null; r.host = null; r.name = null; return r; }

    // `window.length`, `window[i]` and the frames' names (HTML §7.2.2.2 and
    // .3; Chrome 148, frame_window_cases.json): this document's frames in the
    // order they went in, wherever in the tree. The indices are own properties, as many as there are frames.
    var defineOwn = Object.defineProperty, shown = 0, made = 0;
    function ordered() {
        var out = [];
        for (var id in frames) {
            var r = frames[id], i = out.length;
            for (; i > 0 && out[i - 1].at > r.at; i--) out[i] = out[i - 1];
            out[i] = r;
        }
        return out;
    }
    function windowOf(r) { attach(r.el); return r.win; }
    function indexGetter(i) { return function () { var r = ordered()[i]; return r ? windowOf(r) : undefined; }; }
    function reindex() {
        var n = 0;
        for (var id in frames) n++;
        for (; shown < n; shown++) {
            defineOwn(g, String(shown), { get: indexGetter(shown), enumerable: true, configurable: true });
        }
        while (shown > n) delete g[String(--shown)];
    }
    defineOwn(g, 'length', {
        get: function () { return shown; },
        set: function (v) { defineOwn(g, 'length', { value: v, writable: true, enumerable: true, configurable: true }); },
        enumerable: true, configurable: true
    });
    // A frame's name is its iframe's `name` when it goes in; from then on it is
    // the frame's own `window.name`.
    function nameOf(r) {
        if (r.win) return String(r.win.name);
        return r.name === null ? (getAttr(r.el, 'name') || '') : r.name;
    }

    function isFrame(n) {
        return n != null && n.nodeType === 1 && n.localName === 'iframe';
    }
    // `known`: `n` is an element (the caller has its type), so a `localName` of 'iframe' alone says it
    // is a frame, with no `nodeType` read.
    function each(n, f, known) {
        if (known ? n.localName === 'iframe' : isFrame(n)) return f(n);
        if (n == null) return;
        // A node with no children holds no frame: no query (the common insert is a bare element, and
        // the query costs a native walk and a list object).
        if (firstChild && firstChild(n) === null) return;
        var list = n === doc && docAll ? docAll(n, 'iframe')
            : n.nodeType === 1 && elAll ? elAll(n, 'iframe')
            : typeof n.querySelectorAll === 'function' ? n.querySelectorAll('iframe') : null;
        for (var i = 0; list && i < list.length; i++) f(list[i]);
    }
    // The URL the frame is to show: about:srcdoc for a `srcdoc`, its `src` resolved, or about:blank.
    function target(el) {
        if (getAttr(el, 'srcdoc') !== null) return 'about:srcdoc';
        var src = getAttr(el, 'src');
        if (src === null || trim(src) === '') return 'about:blank';
        try { return new URL_(src, (baseURI ? baseURI(doc) : doc.baseURI) || g.location.href).href; } catch (e) { return 'about:blank'; }
    }
    // `inserted`: a script just put the frame into the document; `parsed`:
    // the parser did, and the scan found it. Chrome fires the initial
    // about:blank's `load` inside the insertion, so only what was on the
    // frame by then hears it. The engine's comes after the inserting script
    // returns: what would hear it is recorded now (`HOOKS.loadSnapshot`)
    // and the `load` is replayed to that record (`loaded`), or not asked
    // for at all when the record is empty.
    var NORMAL = 0, QUIET = 1, INITIAL = 2;
    // The document's spare child (JETSTREAM-IFRAME-SYNC): `{ win, become }`,
    // a realm the engine built at a drain, bound to an about:blank document.
    // A frame this document's script inserts with no `src` (or about:blank)
    // can take it: `contentWindow` / `contentDocument` answer inside the
    // insertion, as in Chrome, and the engine adopts it at the drain. It is
    // attached at the first such read before the drain (SPARE-COST): a frame
    // nobody reads first (Speedometer's runner, each iteration) is built at the
    // drain as with spares off, and the spare stays. One at a time; the
    // engine offers the next.
    var spare = null;
    var heardAt = create(null); // node id -> what could hear the blank load
    function navigate(el, inserted, parsed) {
        var id = HOOKS.nodeId(el);
        if (id < 0) return;
        var url = target(el), mode = NORMAL;
        // A frame that shows a document keeps it, and its window, until the new one is in.
        var old = frames[id];
        frames[id] = record(el);
        if (old && !inserted && !parsed) { frames[id].win = old.win; frames[id].host = old.host; }
        frames[id].name = old && old.name !== null ? (old.win ? String(old.win.name) : old.name) : (getAttr(el, 'name') || '');
        if (old) frames[id].at = old.at; else reindex();
        // A later `src` leaves the record: the blank request made before
        // it is still to be answered.
        if ((inserted || parsed) && url === 'about:blank' && HOOKS.loadSnapshot) {
            var snap = HOOKS.loadSnapshot(el, !!parsed);
            if (snap) { heardAt[id] = snap; mode = INITIAL; } else { delete heardAt[id]; mode = QUIET; }
        }
        // The spare may serve the insertion's blank document (`attach`, at
        // the first read). Not for a sandboxed frame (the engine leaves it
        // blank: the floor). Only once the engine kept the request: a
        // refused one (past the bound) leaves the spare with the document.
        var kept = request(id, url, mode) === true;
        if (kept && (inserted || parsed) && url === 'about:blank' && getAttr(el, 'sandbox') === null) {
            frames[id].lazy = true;
        }
    }
    // The frame's record, with the spare attached first if the frame may
    // take it and its blank request is still waiting for the drain.
    function attach(el) {
        var r = frames[HOOKS.nodeId(el)];
        if (!r || r.win || !r.lazy) return r;
        r.lazy = false;
        if (spare && isConnected(el) && typeof prebuild === 'function' && prebuild(HOOKS.nodeId(el)) === true) {
            var s = spare;
            spare = null;
            r.win = s.win;
            r.win.name = r.name;
            r.host = s.become(g, __rk.realTop, el, __rk);
        }
        return r;
    }
    // The window of a frame that left: closed, with no parent (Chrome 148).
    function left(r) {
        if (!r.win) return;
        try {
            defineOwn(r.win, 'closed', { value: true, enumerable: true, configurable: true });
            defineOwn(r.win, 'parent', { value: null, writable: true, enumerable: true, configurable: true });
        } catch (e) {}
    }
    function gone(el) {
        var id = HOOKS.nodeId(el);
        if (id < 0 || !frames[id]) return;
        left(frames[id]);
        delete frames[id];
        delete heardAt[id];
        reindex();
        request(id, null);
    }

    // A frame that is in the document and has not been asked for yet.
    // `inserted` as for `navigate`.
    function fresh(f, inserted) {
        var id = HOOKS.nodeId(f);
        if (id >= 0 && !frames[id] && isConnected(f)) navigate(f, inserted);
    }
    // The same, for a frame a script's insertion just put in (a fragment's
    // children, parsed markup).
    function arrived(f) { fresh(f, true); }
    // The frames whose element is no longer in the document have left.
    function sweep() {
        for (var id in frames) {
            if (!isConnected(frames[id].el)) { left(frames[id]); delete frames[id]; delete heardAt[id]; request(+id, null); }
        }
        reindex();
    }
    // A frame a script put in, if it is in the document (one function, not one per insert).
    function goIn(f) { if (isConnected(f)) navigate(f, true); }
    HOOKS.frames = Object.setPrototypeOf({
        // Before a fragment goes in: the frames in it, while they are still its children. After the
        // insert it is empty, and the parent holds them among everything else it has: querying the
        // parent then walked all of it for every fragment (DOM-BINDING-CALL).
        before: function (frag) {
            // With no selector matcher a query cannot see a detached fragment: the old way, the parent
            // afterwards (`true`), as develop did.
            if (!HOOKS.hasMatcher()) return true;
            var list = elAll ? elAll(frag, 'iframe') : frag.querySelectorAll('iframe');
            return list.length === 0 ? null : list;
        },
        // `parent`: where `node` went. A fragment's children are under it by now, the fragment empty;
        // `inside` is what `before` found in it.
        // `type`: `node`'s nodeType as the binding already holds it (an element or a fragment here).
        tree: function (op, node, parent, inside, type) {
            if (op === 'insert' && type === 11) {
                if (inside === true) each(parent, arrived);
                else for (var i = 0; inside && i < inside.length; i++) arrived(inside[i]);
            }
            else if (op === 'insert') each(node, goIn, type === 1);
            else if (op === 'remove') each(node, gone);
        },
        changed: function (node, op, name) {
            // An element's children replaced by parsed markup or by text:
            // the frames that left, then the frames that came.
            if (op === 'setHTML' || op === 'setText' || op === 'setInnerText') {
                sweep();
                if (op === 'setHTML') each(node, arrived);
                return;
            }
            if ((op !== 'setAttr' && op !== 'removeAttr') || node.localName !== 'iframe') return;
            name = String(name).toLowerCase();
            // `src` counts only when it is set and no `srcdoc` is over it.
            var goes = name === 'srcdoc' || (name === 'src' && op === 'setAttr' && getAttr(node, 'srcdoc') === null);
            if (goes && isFrame(node) && isConnected(node)) navigate(node);
        }
    }, null);

    // The engine's side, on the host object.
    __rk.frames = Object.setPrototypeOf({
        // The parser's iframes, once the document is in.
        scan: function () {
            var list = HOOKS.byTag('iframe');
            for (var i = 0; i < list.length; i++) {
                var f = list[i], id = HOOKS.nodeId(f);
                if (id >= 0 && !frames[id] && isConnected(f)) navigate(f, false, true);
            }
        },
        // The frame takes the window (or, with null, gives it up). What
        // the window is to be told when it took one: this window and the
        // frame's element (the caller adds the tree's top); or null.
        attach: function (id, win) {
            var r = frames[id];
            if (!r) return null;
            r.win = win;
            r.host = null;
            if (win && r.name) win.name = r.name;
            var h = create(null);
            h.up = g; h.el = r.el; h.top = null; h.host = __rk;
            return h;
        },
        // The host object of the document the frame shows (`attach`'s other half).
        keep: function (id, host) { var r = frames[id]; if (r) r.host = host; },
        hostOf: function (el) { var r = attach(el); return r && r.win && r.host || null; },
        // Whether `el` is in this document and shows the window `win`.
        shows: function (el, win) { var r = frames[HOOKS.nodeId(el)]; return !!r && r.win === win && isConnected(el); },
        // The window of the first frame, in tree order, whose name is `name`.
        // The window of the first frame whose name is `name`.
        named: function (name) {
            if (!shown || name === '') return null;
            var list = ordered();
            for (var i = 0; i < list.length; i++) if (nameOf(list[i]) === name) return windowOf(list[i]);
            return null;
        },
        // Send the frame named `name`, here or below, to `href`; its window keeps until then.
        goNamed: function (name, href) {
            var list = ordered(), i;
            for (i = 0; i < list.length; i++) {
                if (nameOf(list[i]) === name) return request(HOOKS.nodeId(list[i].el), href, NORMAL) === true;
            }
            for (i = 0; i < list.length; i++) {
                var h = list[i].host;
                if (h && h.frames && h.frames.goNamed(name, href)) return true;
            }
            return false;
        },
        below: function (name) {
            var w = this.named(name), list = w ? [] : ordered();
            for (var i = 0; !w && i < list.length; i++) {
                var h = list[i].host;
                if (h && h.frames) w = h.frames.below(name);
            }
            return w;
        },
        // The frame named `name` here (node id), for the engine's own targets (a form's); -1 for none.
        idNamed: function (name) {
            var list = ordered();
            for (var i = 0; i < list.length; i++) if (nameOf(list[i]) === name) return HOOKS.nodeId(list[i].el);
            return -1;
        },
        // `initial`: the document is the blank one of the frame's
        // insertion, whose `load` goes to what was recorded then.
        loaded: function (id, initial) {
            var r = frames[id];
            if (!r) return false;
            // The engine's own event, through its own dispatch: whatever
            // the page has put on the element or the prototypes since.
            var ev = __rk.trust(__rk.make('Event', 'load'));
            if (initial) {
                var snap = heardAt[id];
                delete heardAt[id];
                if (snap && HOOKS.loadReplay) HOOKS.loadReplay(snap, ev);
            } else {
                // A record still held is for a blank document that was
                // never made (a frame left blank by the engine): let it go.
                delete heardAt[id];
                __rk.dispatchTo(r.el, ev);
            }
            return true;
        },
        // The engine's spare child for this document (JETSTREAM-IFRAME-SYNC).
        offerSpare: function (s) {
            if (spare || !s || !s.win || typeof s.become !== 'function') return false;
            spare = s;
            return true;
        },
        // Whether the frame still holds a window (it may have left the
        // document in the script that inserted it).
        holds: function (id) { var r = frames[id]; return !!(r && r.win); },
        // The child's viewport until layout sizes frames (Stage 3): the
        // element's own CSS px width/height, its attributes, or 300x150.
        size: function (id) {
            var r = frames[id], w = 300, h = 150;
            if (!r) return '300x150';
            // The inline style is read from the `style` attribute's text.
            var el = r.el, st = getAttr(el, 'style') || '';
            function px(re) { var m = exec(re, st); return m ? round(toFloat(m[1])) : 0; }
            function attr(n) { var v = getAttr(el, n); return v && exec(/^\s*[0-9]+\s*$/, v) ? toInt(v, 10) : 0; }
            w = px(/(?:^|;)\s*width\s*:\s*([0-9.]+)px\s*(?:;|$)/i) || attr('width') || w;
            h = px(/(?:^|;)\s*height\s*:\s*([0-9.]+)px\s*(?:;|$)/i) || attr('height') || h;
            return w + 'x' + h;
        }
    }, null);

    // `window.focus()`: the document of this window takes the tree's focus.
    Object.defineProperty(g, 'focus', {
        value: function focus() { __rk.claimFocus(); }, writable: true, enumerable: true, configurable: true
    });

    // `window.origin` of an `about:` frame is its page's, which it inherits.
    var originOf = getterOf(g, 'origin');
    if (originOf) defineOwn(g, 'origin', {
        get: function () {
            var el = __rk.frameEl;
            return el && String(g.location.href).slice(0, 6) === 'about:' ? el.ownerDocument.defaultView.origin : originOf(g);
        },
        enumerable: true, configurable: true
    });

    var F = g.HTMLIFrameElement && g.HTMLIFrameElement.prototype;
    if (F) {
        Object.defineProperty(F, 'contentWindow', {
            get: function () { var r = attach(this); return r && r.win || null; },
            enumerable: true, configurable: true
        });
        Object.defineProperty(F, 'contentDocument', {
            get: function () { var r = attach(this); return r && r.win ? r.win.document : null; },
            enumerable: true, configurable: true
        });
    }
})(globalThis);
