// See `every_dom_member_works_on_a_node_that_moved`. Answers what differs, one line each, or ''.
(function () {
    var W = f.contentWindow, out = [];
    // The arguments of each method, made anew for each call: `n` the node, `p` its parent, `d` its document.
    function el(d, tag) { return d.createElement(tag); }
    var none = function () { return []; };
    var ARGS = {
        appendChild: function (n, d) { return [el(d, 'u')]; }, insertBefore: function (n, d) { return [el(d, 'u'), n.firstChild]; },
        removeChild: function (n) { return [n.firstChild]; }, replaceChild: function (n, d) { return [el(d, 'u'), n.firstChild]; },
        append: function (n, d) { return [el(d, 'u'), 's']; }, prepend: function (n, d) { return ['s', el(d, 'u')]; },
        replaceChildren: function (n, d) { return [el(d, 'u')]; }, before: function (n, d) { return [el(d, 'u'), 's']; },
        after: function () { return ['s']; }, replaceWith: function (n, d) { return [el(d, 'u')]; }, remove: none,
        contains: function (n) { return [n.firstChild]; }, isSameNode: function (n) { return [n]; }, isEqualNode: function (n) { return [n]; },
        getRootNode: none, cloneNode: function () { return [true]; }, compareDocumentPosition: function (n) { return [n.firstChild]; },
        normalize: none, hasChildNodes: none, getAttribute: function () { return ['title']; }, hasAttribute: function () { return ['title']; },
        setAttribute: function () { return ['data-a', '1']; }, removeAttribute: function () { return ['title']; },
        toggleAttribute: function () { return ['hidden']; }, getAttributeNames: none, hasAttributes: none,
        setAttributeNS: function () { return [null, 'data-b', '2']; }, getAttributeNS: function () { return [null, 'title']; },
        hasAttributeNS: function () { return [null, 'title']; }, removeAttributeNS: function () { return [null, 'title']; },
        insertAdjacentElement: function (n, d) { return ['afterbegin', el(d, 'u')]; }, insertAdjacentText: function () { return ['beforeend', 't']; },
        insertAdjacentHTML: function () { return ['beforeend', '<u>h</u>']; }, querySelector: function () { return ['b']; },
        querySelectorAll: function () { return ['b']; }, getElementsByTagName: function () { return ['b']; },
        getElementsByClassName: function () { return ['c']; }, matches: function () { return ['div']; }, webkitMatchesSelector: function () { return ['div']; },
        closest: function () { return ['body']; }, getBoundingClientRect: none, getClientRects: none,
        createElement: function () { return ['u']; }, createTextNode: function () { return ['t']; }, createComment: function () { return ['c']; },
        createDocumentFragment: none, createElementNS: function () { return ['http://www.w3.org/2000/svg', 'g']; },
        importNode: function (n, d) { return [el(d, 'u'), true]; }, adoptNode: function (n, d) { return [el(d, 'u')]; },
        getElementById: function () { return ['home']; }, getAttributeNode: function () { return ['title']; }
    };
    // What the next slices of FRAME-ADOPTION are for, by member: why it is not here yet.
    var LATER = {
        // events and focus
        addEventListener: 2, removeEventListener: 2, dispatchEvent: 2, click: 2, focus: 2, blur: 2, activeElement: 2,
        // shadow trees and scripts
        attachShadow: 3, shadowRoot: 3, assignedSlot: 3
    };
    // A page's node of the same shape, for each kind: a parent with the node in it.
    function make(kind) {
        var p = document.createElement('main');
        p.innerHTML = '<div title=t class="c k"><b class=c>x</b><i>y</i>z</div>';
        var n = p.firstChild;
        if (kind === 'text') n = n.lastChild;
        if (kind === 'fragment') { n = document.createDocumentFragment(); n.append(p.firstChild); }
        return { p: p, n: n };
    }
    // The same, made in the frame and moved here whole.
    function moved(kind) {
        var d = W.document, p = d.createElement('main');
        p.innerHTML = '<div title=t class="c k"><b class=c>x</b><i>y</i>z</div>';
        var n = p.firstChild, all = [p, n, n.firstChild, n.firstChild.firstChild, n.childNodes[1], n.lastChild];
        if (kind === 'text') n = n.lastChild;
        if (kind === 'fragment') { n = d.createDocumentFragment(); n.append(p.firstChild); document.adoptNode(n); }
        document.adoptNode(p);
        return { p: p, n: n, all: all };
    }
    function show(v, t) {
        if (v === null || v === undefined || typeof v !== 'object' && typeof v !== 'function') return String(v);
        if (v === window || v === W) return v === window ? 'window' : 'frame';
        if (v === t.n) return 'n';
        if (v === t.p) return 'p';
        if (v === document) return 'document';
        if (v === W.document) return 'the frame document';
        if (v.nodeType) return v.nodeType + ':' + v.nodeName + ':' + (v.outerHTML || v.textContent) + ':' + (v.ownerDocument === document);
        if (typeof v === 'function') return 'function';
        if (typeof v.length === 'number') return '[' + Array.prototype.map.call(v, function (x) { return show(x, t); }).join() + ']';
        return Object.prototype.toString.call(v);
    }
    function attempt(kind, on, fn, args, whose) {
        var t = on === 'document' ? { p: document.body, n: document } : whose === 'frame' ? moved(kind) : make(kind), r;
        try { r = show(fn.apply(t.n, args ? args(t.n, document) : []), t); } catch (e) { r = 'threw ' + e.name + ' ' + e.message; }
        return r + ' | ' + (on === 'document' ? '' : t.p.outerHTML + ' | ' + (kind === 'fragment' ? t.n.childNodes.length : ''));
    }
    function check(kind, on, names) {
        names.forEach(function (name) {
            var F = W[name].prototype, P = window[name].prototype;
            Object.getOwnPropertyNames(F).forEach(function (k) {
                if (k === 'constructor' || LATER[k]) return;
                var df = Object.getOwnPropertyDescriptor(F, k), dp = Object.getOwnPropertyDescriptor(P, k), a, b;
                if (!dp) { out.push(name + '.' + k + ': only in the frame'); return; }
                if (typeof df.value === 'function') {
                    if (!ARGS[k]) { out.push(name + '.' + k + ': a method with no arguments in this test'); return; }
                    a = attempt(kind, on, df.value, ARGS[k], 'frame'); b = attempt(kind, on, dp.value, ARGS[k], 'page');
                } else if (df.get) {
                    a = attempt(kind, on, df.get, null, 'frame'); b = attempt(kind, on, dp.get, null, 'page');
                } else return;
                if (a !== b) out.push(name + '.' + k + '\n    on a moved node ' + a + '\n    on a page node  ' + b);
                // Written with a value every accessor takes, and read back.
                if (!df.set) return;
                var put = function (d) { return function () { d.set.call(this, '1'); return d.get ? d.get.call(this) : ''; }; };
                a = attempt(kind, on, put(df), null, 'frame'); b = attempt(kind, on, put(dp), null, 'page');
                if (a !== b) out.push(name + '.' + k + ' =\n    on a moved node ' + a + '\n    on a page node  ' + b);
            });
        });
    }
    check('element', 'node', ['HTMLDivElement', 'HTMLElement', 'Element', 'Node']);
    check('text', 'node', ['Text', 'CharacterData', 'Node']);
    check('fragment', 'node', ['DocumentFragment', 'Node']);
    return out.join('\n');
})()
