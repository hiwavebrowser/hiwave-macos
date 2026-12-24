// Shadow DOM, the script-visible half (DOM §4.8, HTML §4.2.2): attachShadow,
// Element.shadowRoot, ShadowRoot (a DocumentFragment with host/mode/
// innerHTML), <slot> assignment (assignedNodes/assignedElements,
// assignedSlot), and the event path through a shadow boundary (composed
// events go on to the host; a listener outside sees the host as the target;
// composedPath()).
//
// The shadow tree is part of the one Rust DOM (rustkit-dom `shadow.rs`): a
// shadow root is a node its host owns, and slot assignment is computed
// there. Script reads and writes it through `__rkShadowInternals`
// (dom/shadow.rs). Style, layout and paint walk the flat tree built from
// the same nodes, so what is attached here renders: a host shows its shadow
// tree, a slot its assigned nodes (or its fallback), and light children
// assigned to no slot do not render. Declarative shadow roots
// (`<template shadowrootmode>`) are attached by the parser.
//
// A <style> in a shadow root styles that tree only, and document rules
// stop at the boundary (engine `shadow_tree.rs`: `:host`, `::slotted`).
// `slotchange` fires in the microtask after the script that changed a slot's
// nodes, once per slot (rustkit-dom `slot_changes.rs`).
// What this is not, yet: `::part` is not understood.
// `adoptedStyleSheets` is installed by web_cssom.js, which loads next, and
// the engine applies that CSS with this tree's `<style>` elements.
// composedPath() hides the inside of a closed shadow root from listeners
// outside it (DOM section 2.2), and an event's path is built once, before
// its first listener runs (dom.rs `shadowPath`, one host call).
//
// The event hooks are installed only once a document has a shadow root
// (attachShadow, or a declarative one when the document is bound).
(function (g) {
    var HOOKS = __rk.domHooks;
    var document = g.document;
    var S = g.__rkShadowInternals;
    delete g.__rkShadowInternals;
    if (!S || !HOOKS || !document || !g.Element || !g.ShadowRoot || !g.DocumentFragment) return;
    var ShadowRoot = g.ShadowRoot;

    function domError(message, name) {
        return typeof g.DOMException === 'function' ? new g.DOMException(message, name) : (function () { var e = new Error(message); e.name = name; return e; })();
    }
    function method(obj, name, fn) {
        Object.defineProperty(obj, name, { value: fn, writable: true, configurable: true, enumerable: true });
    }
    function getter(obj, name, fn, set) {
        Object.defineProperty(obj, name, { get: fn, set: set, configurable: true, enumerable: true });
    }

    // A shadow root's "mode delegatesFocus slotAssignment", from the DOM;
    // null for any other node.
    function initOf(n) {
        if (!n || n.nodeType !== 11) return null;
        var init = S.call('init', n);
        if (init === null) return null;
        var p = init.split(' ');
        return { mode: p[0], delegatesFocus: p[1] === '1', slotAssignment: p[2], clonable: p[3] === '1', serializable: p[4] === '1' };
    }
    // The Window is not a node: it has no `nodeType` or `parentNode`, and reading either from it
    // would be named access on the Window, a walk of the whole document. An event's path ends
    // at the Window, so retargeting asks about it on every dispatch (STRESS-SPEED). Only this
    // realm's Window (`g`) is recognised: a dispatch that reaches another realm's Window through
    // this realm's code (nested contexts) takes the old route, with the same result and the walk.
    function hostOf(n) { return n && n !== g && n.nodeType === 11 ? S.node('host', n) : null; }
    // The focus code (dom/node_apis.js, installed before this file) crosses
    // shadow roots through it.
    __rk.shadowHost = hostOf;

    // ---- the tree
    function rootNode(n) { while (n !== g && n.parentNode) n = n.parentNode; return n; }
    // `a` is a shadow-including inclusive ancestor of `b`.
    function includes(a, b) {
        for (var n = b; n;) {
            if (n === a) return true;
            n = n === g ? null : n.parentNode || hostOf(n);
        }
        return false;
    }
    // DOM §2.7 "retarget".
    function retarget(a, b) {
        var fast = S.retarget(a, b);
        if (fast !== undefined) return fast;
        for (;;) {
            var r = rootNode(a);
            var host = hostOf(r);
            if (!host) return a;
            if (b && includes(r, b)) return a;
            a = host;
        }
    }
    // After each write, once there is a shadow root: one microtask asks the DOM which slots are owed the event
    // (DOM §4.3.4 "notify mutation observers"). The standard has one step for slots and observers, so whichever
    // microtask comes first does both, and the other finds its turn taken.
    var asked = 0, turns = 0;
    function slotsMayChange() {
        if (asked) return;
        var mine = asked = ++turns;
        Promise.resolve().then(function () { if (asked === mine) deliver(false); });
    }
    // The slots are taken first, then the records are delivered, then the events fire: a slot an observer changes
    // again gets an event of its own. With no slot changed, the observers wait for their own microtask.
    function deliver(observersTurn) {
        asked = 0;
        var owed = S.nodes('slotchanges', document);
        if ((owed.length || observersTurn) && HOOKS.notifyObservers) HOOKS.notifyObservers();
        owed.forEach(function (slot) {
            var e = __rk.make('Event', 'slotchange', { bubbles: true });
            __rk.trust(e);
            __rk.dispatchTo(slot, e);
        });
    }
    var installed = false;
    function installHooks() {
        if (installed) return;
        installed = true;
        HOOKS.slots = slotsMayChange;
        HOOKS.deliver = deliver;
        HOOKS.hostOf = hostOf;
        HOOKS.shadowParent = function (n, event) { return event.composed ? hostOf(n) : null; };
        HOOKS.retarget = retarget;
        // What dispatch's path building asks (DOM §2.9 "dispatch"): a node's parent chain, and whether a
        // node is in a shadow tree.
        HOOKS.shadowEvent = {
            path: function (n, composed) { return S.path(n, composed); },
            inShadow: function (n) { var r = n === g ? g : rootNode(n); return r !== g && r.nodeType === 11 && initOf(r) !== null; }
        };
    }
    // A newly bound document may come with declarative shadow roots.
    var reset = __rk.domReset;
    if (typeof reset === 'function') {
        __rk.domReset = function (newGen) {
            var r = reset.apply(this, arguments);
            if (S.call('any', document) === true) {
                installHooks();
                // The parser's own slots have what they had when the page was parsed: no script was there to hear of it.
                S.nodes('slotchanges', document);
            }
            return r;
        };
    }

    // setHTMLUnsafe and parseHTMLUnsafe may have made some too.
    HOOKS.shadowRootsMade = function () { if (S.call('any', document) === true) installHooks(); };

    // ---- attachShadow, shadowRoot
    var E = g.Element.prototype;
    method(E, 'attachShadow', function attachShadow(init) {
        if (init === null || typeof init !== 'object') {
            throw new TypeError("Failed to execute 'attachShadow' on 'Element': The provided value is not of type 'ShadowRootInit'.");
        }
        var mode = String(init.mode);
        if (mode !== 'open' && mode !== 'closed') {
            throw new TypeError("Failed to execute 'attachShadow' on 'Element': The provided value '" + mode + "' is not a valid enum value of type ShadowRootMode.");
        }
        var flags = (init.delegatesFocus ? 'd' : '') + (init.slotAssignment === 'manual' ? 'm' : '') +
            (init.clonable ? 'c' : '') + (init.serializable ? 's' : '');
        // DOM-NODE-TABLE: taking over a declarative root clears its children natively; a tree held
        // weakly goes back to strong first, so they are swept as roots of their own (#1561 delta R1).
        if (HOOKS.promote) HOOKS.promote(this);
        var id = S.call('attach', this, mode, flags);
        if (typeof id !== 'number') {
            var why = S.call('root', this) !== null
                ? 'Shadow root cannot be created on a host which already hosts a shadow tree.'
                : 'This element does not support attachShadow';
            throw domError("Failed to execute 'attachShadow' on 'Element': " + why, 'NotSupportedError');
        }
        installHooks();
        return S.node('root', this);
    });
    // A closed user-agent shadow root for `el` (a media element's controls,
    // web_media_controls.js), which `attachShadow` would refuse. Null when it has one.
    __rk.uaShadow = function (el) {
        var root = S.node('uaAttach', el);
        if (root) installHooks();
        return root;
    };
    getter(E, 'shadowRoot', function () {
        var r = S.node('root', this);
        return r && initOf(r).mode === 'open' ? r : null;
    });

    // ---- ShadowRoot
    var P = ShadowRoot.prototype;
    function rec(self, name) {
        var r = self != null && typeof self === 'object' && self.nodeType === 11 ? initOf(self) : null;
        if (!r) throw new TypeError("Failed to read the '" + name + "' property from 'ShadowRoot': Illegal invocation");
        return r;
    }
    getter(P, 'host', function () { rec(this, 'host'); return hostOf(this); });
    getter(P, 'mode', function () { return rec(this, 'mode').mode; });
    getter(P, 'delegatesFocus', function () { return rec(this, 'delegatesFocus').delegatesFocus; });
    getter(P, 'slotAssignment', function () { return rec(this, 'slotAssignment').slotAssignment; });
    getter(P, 'clonable', function () { return rec(this, 'clonable').clonable; });
    getter(P, 'serializable', function () { return rec(this, 'serializable').serializable; });
    // The focused element retargeted against this root (HTML §6.6.4): the
    // focused element or the host of the shadow tree it is in, whichever
    // is in this tree; null when the focus is not in it.
    getter(P, 'activeElement', function () {
        rec(this, 'activeElement');
        var el = __rk.focusedElement();
        while (el) {
            var top = el;
            while (top.parentNode) top = top.parentNode;
            if (top === this) return el;
            el = hostOf(top);
        }
        return null;
    });
    var sheets = new WeakMap();
    getter(P, 'adoptedStyleSheets', function () {
        rec(this, 'adoptedStyleSheets');
        var s = sheets.get(this);
        if (!s) { s = []; sheets.set(this, s); }
        return s;
    }, function (v) {
        rec(this, 'adoptedStyleSheets');
        sheets.set(this, Array.prototype.slice.call(v));
    });
    function escapeText(s) { return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'); }
    function serialize(node) {
        switch (node.nodeType) {
            case 1: return node.outerHTML;
            case 3: return escapeText(node.data);
            case 8: return '<!--' + node.data + '-->';
            default: return '';
        }
    }
    getter(P, 'innerHTML', function () {
        rec(this, 'innerHTML');
        return Array.prototype.map.call(this.childNodes, serialize).join('');
    }, function (html) {
        rec(this, 'innerHTML');
        // Parsed in the host's document, with its scripting flag (a
        // template's contents would parse with scripting off): a holder of
        // that document, the host's context being an ordinary element.
        var holder = holderFor(this);
        holder.innerHTML = String(html);
        this.replaceChildren.apply(this, Array.prototype.slice.call(holder.childNodes));
    });
    function holderFor(root) {
        return (root.host && root.host.ownerDocument || document).createElement('div');
    }
    method(P, 'setHTMLUnsafe', function setHTMLUnsafe(html) {
        rec(this, 'setHTMLUnsafe');
        if (!arguments.length) {
            throw new TypeError("Failed to execute 'setHTMLUnsafe' on 'ShadowRoot': 1 argument required, but only 0 present.");
        }
        var holder = holderFor(this);
        holder.setHTMLUnsafe(html);
        this.replaceChildren.apply(this, Array.prototype.slice.call(holder.childNodes));
    });
    // HTML §8.5.4: innerHTML with the shadow roots asked for, as
    // declarative ones.
    function getHTML(options) {
        var listed = options && options.shadowRoots ? Array.prototype.slice.call(options.shadowRoots) : [];
        return S.call('html', this, options && options.serializableShadowRoots ? 's' : '',
            listed.map(function (root) { rec(root, 'shadowRoots'); return HOOKS.nodeId(root); }).join(' '));
    }
    method(P, 'getHTML', getHTML);
    method(E, 'getHTML', getHTML);
    method(P, 'getSelection', function getSelection() { return g.getSelection ? g.getSelection() : null; });
    Object.defineProperty(P, Symbol.toStringTag, { value: 'ShadowRoot', configurable: true });
    // The elements under `node`, in tree order (a plain walk, so nothing here
    // depends on the selector matcher).
    function elementsUnder(node, out) {
        var kids = node.children;
        for (var i = 0; i < kids.length; i++) { out.push(kids[i]); elementsUnder(kids[i], out); }
        return out;
    }
    // getElementById on a fragment.
    if (typeof g.DocumentFragment.prototype.getElementById !== 'function') {
        method(g.DocumentFragment.prototype, 'getElementById', function getElementById(id) {
            id = String(id);
            var all = elementsUnder(this, []);
            for (var i = 0; i < all.length; i++) if (all[i].id === id) return all[i];
            return null;
        });
    }

    // ---- slots: assignment is the DOM's (the one the flat tree uses).
    var HTMLSlotElement = g.HTMLSlotElement;
    function slotName(slot) { return slot.getAttribute('name') || ''; }
    function inShadowTree(n) { return initOf(rootNode(n)) !== null; }
    function assigned(slot) { return S.nodes('assigned', slot); }
    function flattened(slot, out) {
        var list = assigned(slot);
        if (!list.length) list = Array.prototype.slice.call(slot.childNodes);   // fallback content
        list.forEach(function (n) {
            if (n.nodeType === 1 && n.localName === 'slot' && inShadowTree(n)) flattened(n, out);
            else out.push(n);
        });
        return out;
    }
    if (HTMLSlotElement) {
        var SP = HTMLSlotElement.prototype;
        getter(SP, 'name', function () { return slotName(this); }, function (v) { this.setAttribute('name', v); });
        method(SP, 'assignedNodes', function assignedNodes(options) {
            return options && options.flatten ? flattened(this, []) : assigned(this);
        });
        method(SP, 'assignedElements', function assignedElements(options) {
            var list = options && options.flatten ? flattened(this, []) : assigned(this);
            return list.filter(function (n) { return n.nodeType === 1; });
        });
        method(SP, 'assign', function assign() {
            var ids = Array.prototype.map.call(arguments, function (n) {
                if (n === null || typeof n !== 'object' || (n.nodeType !== 1 && n.nodeType !== 3)) {
                    throw new TypeError("Failed to execute 'assign' on 'HTMLSlotElement': parameter 1 is not of type 'Element' or 'Text'.");
                }
                return S.id(n);
            });
            S.call('assign', this, ids.join(' '));
            if (HOOKS.slots) HOOKS.slots();
        });
    }
    // The parent in the flat tree, through open and closed roots alike (dom/node_apis.js, what can take the focus):
    // null at the top, `false` for a node that is not in the flat tree.
    __rk.flatParent = function (n) {
        var p = n.parentNode;
        if (!p) return hostOf(n);
        if (p.nodeType === 1) {
            if (S.call('root', p) !== null) return S.node('slot', n) || false;
            if (p.localName === 'slot' && inShadowTree(p) && assigned(p).length) return false;
        }
        return p;
    };
    // Element.assignedSlot and Text.assignedSlot: only through an open shadow root.
    function assignedSlot() {
        var slot = S.node('slot', this);
        return slot && initOf(rootNode(slot)).mode === 'open' ? slot : null;
    }
    getter(E, 'assignedSlot', assignedSlot);
    if (g.Text) getter(g.Text.prototype, 'assignedSlot', assignedSlot);
})(typeof globalThis === 'object' ? globalThis : this);
