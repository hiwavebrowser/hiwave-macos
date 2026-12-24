// Session history of one document (HTML §7.4) and the anchor URL parts
// (HTMLHyperlinkElementUtils, HTML §4.6.3).
//
// pushState/replaceState add or rewrite entries of the current document, and
// back/forward/go move between them, updating `location` and firing
// `popstate` from a task. A step to another document, and `go(0)`, is a
// request to the embedder (the live app), as any other navigation is. The
// embedder says where this document is in the tab's history
// (`__rk.historyRestore`); without it (`set_location` alone) the document
// is the only one there is.
(function (g) {
    var loc = g.location;
    // This document's entries, and how many the tab has before and after them.
    // `placed`: the embedder keeps the tab's history and is told of changes.
    var entries, index, before = 0, after = 0, placed = false;
    // Chrome 148 keeps this many entries in a tab and drops the oldest.
    var MOST_ENTRIES = 50;
    // Entries added so far; steps to another document not taken yet, and how
    // often such steps were dropped.
    var added = 0, leaving = 0, drops = 0;

    function domError(message, name) {
        return new DOMException(message, name);
    }
    // Script asks for another document (HTML §7.4.2 "navigate"). The page
    // is not replaced here: the request goes to the engine, and whoever
    // embeds it (the live app) loads the URL. A capture never takes it.
    var nav = g.__rkNavInternals || {};
    delete g.__rkNavInternals;
    var hrefValue = loc.href, syncing = false;
    function sameDocument(a, b) {
        return a.href.split('#')[0] === b.href.split('#')[0];
    }
    // A navigation that replaces the session history entry instead of
    // adding one (HTML §7.4.2.2 "navigate", historyHandling "replace"):
    // `location.replace()`, a reload, the document's own URL again, and a
    // declarative refresh. Chrome's Back does not return to them.
    var replacing = false;
    // `kind` says what asked, for the engine's log (NAV-FORMS): `link`,
    // `assign`, `replace`, `reload` or `refresh`.
    // The document base URL (`<base href>`, else the document's URL): what a relative
    // URL given to the location setters, `pushState` or an anchor's URL parts is parsed
    // against, as Chrome 148 does (NAV-FORMS-2). They used the document's URL.
    function docBase() {
        var b = g.document && g.document.baseURI;
        return typeof b === 'string' && b ? b : hrefValue;
    }
    // `policy`: a link's own referrer policy ('' for none, the page's then).
    function requestNavigation(target, replace, kind, policy) {
        if (!nav.navigate || (target.protocol !== 'http:' && target.protocol !== 'https:')) return;
        // After a step to another document in the same turn: in Chrome the step
        // wins, unless the user has just used the page.
        if (leaving && !OPEN.active()) return;
        __rk.historyStay();
        nav.navigate(target.href, !!(replace || replacing || target.href === hrefValue),
            kind || (replacing ? 'replace' : 'assign'), policy || '');
    }
    // `location.href = url`, and through it assign(), replace() and
    // `document.location = url`. `location` keeps the document's URL until
    // a navigation replaces the document; it used to read back the string
    // script assigned, relative or not. Another fragment of this document
    // is the fragment navigation; anything else is a request.
    function go(target, kind, policy) {
        var current;
        try { current = new URL(hrefValue); } catch (e) { return; }
        // Only a URL with a fragment is a fragment navigation; the
        // document's own URL without one loads it again (HTML §7.4.2.2
        // step 12), as `location.href = location.href` does in Chrome.
        if (!sameDocument(current, target) || target.href.indexOf('#') < 0) return requestNavigation(target, false, kind, policy);
        if (target.href !== current.href) __rk.fragmentNavigation(target.href);
    }
    // `location.reload()`: the same URL again, as a request like the rest.
    function reload() {
        try { requestNavigation(new URL(hrefValue), true, 'reload'); } catch (e) {}
    }
    loc.reload = function () { reload(); };
    loc.replace = function (url) {
        replacing = true;
        try { loc.href = String(url); } finally { replacing = false; }
    };
    // Location's stringifier (HTML §7.2.4): `String(location)` and
    // `new URL(path, location)` read its URL. Without it the object read as
    // `[object Location]` and squarespace's app threw Invalid URL.
    Object.defineProperty(loc, 'toString', {
        value: function toString() { return loc.href; },
        writable: false, enumerable: true, configurable: false
    });
    // `<meta http-equiv=refresh>` (HTML §4.2.5.3, "shared declarative
    // refresh steps"): once the document has loaded, the first one that
    // parses asks for its URL (or this document again) after its seconds.
    // A page that waits and then retries or moves on (a 503's "try again
    // shortly") did neither until 2026-10-16.
    function parseRefresh(content) {
        var m = /^[\t\n\f\r ]*(\d*)(\.[\d.]*)?/.exec(content);
        if (m[1] === '' && !m[2]) return null;
        var rest = content.slice(m[0].length);
        if (rest !== '' && !/^[\t\n\f\r ;,]/.test(rest)) return null;
        rest = rest.replace(/^[\t\n\f\r ]*[;,]?[\t\n\f\r ]*/, '').replace(/^url[\t\n\f\r ]*=[\t\n\f\r ]*/i, '');
        var quote = rest.charAt(0);
        if (quote === '"' || quote === "'") {
            rest = rest.slice(1);
            if (rest.indexOf(quote) >= 0) rest = rest.slice(0, rest.indexOf(quote));
        }
        return { seconds: m[1] === '' ? 0 : parseInt(m[1], 10), url: rest.replace(/[\t\n\f\r ]+$/, '') };
    }
    function refreshOnLoad() {
        var metas = g.document && g.document.getElementsByTagName ? g.document.getElementsByTagName('meta') : [];
        for (var i = 0; i < metas.length; i++) {
            var equiv = metas[i].getAttribute('http-equiv');
            if (!equiv || equiv.trim().toLowerCase() !== 'refresh') continue;
            // Scripting is on, so a `<noscript>`'s content is text in a
            // browser, not a meta: its refresh (a challenge page's way to
            // the no-JavaScript fallback) is not one.
            if (metas[i].closest('noscript')) continue;
            var refresh = parseRefresh(metas[i].getAttribute('content') || '');
            if (!refresh) continue;
            var target;
            try { target = new URL(refresh.url || hrefValue, g.document.baseURI || hrefValue); } catch (e) { return; }
            setTimeout(function () { requestNavigation(target, true, 'refresh'); }, Math.min(refresh.seconds, 2147483) * 1000);
            return;
        }
    }
    Object.defineProperty(loc, 'href', {
        get: function () { return hrefValue; },
        set: function (v) {
            if (syncing) { hrefValue = String(v); return; }
            var target;
            try { target = new URL(String(v), docBase()); } catch (e) { return; }
            go(target);
        },
        enumerable: true, configurable: true
    });
    // The hash setter (HTML §7.2.4) is the fragment navigation. Script could
    // assign `location.hash` and nothing happened until 2026-10-31.
    var hashValue = loc.hash || '';
    Object.defineProperty(loc, 'hash', {
        get: function () { return hashValue; },
        set: function (v) {
            if (syncing) { hashValue = String(v); return; }
            var target;
            try { target = new URL(hrefValue.split('#')[0] + '#' + String(v).replace(/^#/, '')); } catch (e) { return; }
            // The fragment already there (none reads as empty) is no
            // navigation: `location.hash = ''` on a URL without one stays put.
            var at = hrefValue.indexOf('#');
            if (target.hash.slice(1) === (at < 0 ? '' : hrefValue.slice(at + 1))) return;
            go(target);
        },
        enumerable: true, configurable: true
    });
    __rk.locationHashSync = function (hash) { hashValue = hash; };
    // Location's stringifier is its href (HTML §7.3). `new URL(path, location)`
    // and `String(location)` use it; without it the base is "[object Object]"
    // and the URL constructor throws Invalid URL.
    function locationString() { return hrefValue; }
    loc.toString = locationString;
    loc.valueOf = locationString;
    if (typeof Symbol === 'function') loc[Symbol.toPrimitive] = locationString;
    function setLocation(href) {
        var u = new URL(href);
        syncing = true;
        try {
            ['href', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin']
                .forEach(function (k) { loc[k] = u[k]; });
        } finally { syncing = false; }
        if (g.document && __rk.setDocState) __rk.setDocState(g.document, 'URL', u.href);
    }
    // `window.location = url` is the same request. Until this was an
    // accessor the assignment replaced the Location object with a string.
    try {
        Object.defineProperty(g, 'location', {
            get: function () { return loc; },
            set: function (v) { loc.href = String(v); },
            enumerable: true, configurable: true
        });
    } catch (e) {}
    // The engine's own write of a new document's URL.
    __rk.locationSync = function (href) {
        syncing = true;
        try { loc.href = href; } finally { syncing = false; }
    };
    // A new document: one entry, the current URL, no state.
    var listening = false;
    __rk.historyReset = function () {
        entries = [{ url: loc.href, state: null }];
        index = before = after = leaving = 0;
        drops++;
        placed = false;
        // Listened for once the document is bound: window's listeners
        // are not all in place when this file runs.
        if (!listening && g.document && g.addEventListener) {
            listening = true;
            g.addEventListener('load', refreshOnLoad);
        }
    };
    __rk.historyReset();

    // Where this document is in the tab's history (`HistoryPlace`). When it is
    // the page of an entry shown before, it has that entry's state, and the
    // entries around it that were the same document's are its own again.
    __rk.historyRestore = function (place) {
        before = place.before;
        after = place.after;
        placed = true;
        if (place.entries.length) {
            entries = place.entries.map(function (e) { return { url: e.url, state: e.state === null ? null : thaw(e.state) }; });
            index = place.at;
        }
    };
    function tell(what, entry) {
        if (!placed || !nav.history) return;
        var state = null;
        try { if (entry && entry.state !== null) state = freeze(entry.state); } catch (e) {}
        nav.history(what, entry ? entry.url : '', state);
    }
    function addEntry(entry) {
        entries.length = index + 1;
        entries.push(entry);
        index++;
        added++;
        after = 0;
        if (before + entries.length > MOST_ENTRIES) {
            if (before) before--;
            else { entries.shift(); index--; }
        }
        tell('push', entry);
    }

    // A state outlives its document as text: JSON for what JSON can say, else
    // a list of the state's objects that refer to each other by number.
    var toJSON = JSON.stringify, fromJSON = JSON.parse;
    var VIEWS = ['DataView', 'Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array',
        'Float32Array', 'Float64Array', 'BigInt64Array', 'BigUint64Array'].filter(function (n) { return typeof g[n] === 'function'; });
    function viewName(v) { return VIEWS.filter(function (n) { return v instanceof g[n]; })[0]; }
    function freeze(state) {
        var objects = [], seen = new Map();
        function put(v) {
            if (v === null || typeof v === 'string' || typeof v === 'boolean') return v;
            if (typeof v === 'number') return isFinite(v) && !(v === 0 && 1 / v < 0) ? v : ['n', v === 0 ? '-0' : String(v)];
            if (v === undefined) return ['u'];
            if (typeof v === 'bigint') return ['i', String(v)];
            if (!seen.has(v)) {
                var at = objects.length;
                seen.set(v, at);
                objects.push(null);
                objects[at] = shape(v);
            }
            return ['o', seen.get(v)];
        }
        function shape(v) {
            if (Array.isArray(v)) return ['array', v.length, Object.keys(v).map(function (k) { return [k, put(v[k])]; })];
            if (v instanceof Date) return ['date', put(v.getTime())];
            if (v instanceof RegExp) return ['regexp', v.source, v.flags];
            if (v instanceof Map) return ['map', Array.from(v, function (e) { return [put(e[0]), put(e[1])]; })];
            if (v instanceof Set) return ['set', Array.from(v, put)];
            if (v instanceof ArrayBuffer) return ['buffer', Array.from(new Uint8Array(v))];
            if (ArrayBuffer.isView(v)) return ['view', viewName(v), put(v.buffer), v.byteOffset, v instanceof DataView ? v.byteLength : v.length];
            if (v instanceof Error) return ['error', v.name, v.message, put(v.stack)];
            if (v instanceof Boolean || v instanceof Number || v instanceof String || v instanceof BigInt) return ['boxed', put(v.valueOf())];
            // A Blob's bytes are not kept.
            if (v instanceof Blob) return ['object', []];
            return ['object', Object.keys(v).map(function (k) { return [k, put(v[k])]; })];
        }
        var root = put(state);
        return toJSON([root, objects]);
    }
    function thaw(text) {
        var parts = fromJSON(text), objects = parts[1], made = [];
        function get(v) {
            if (!Array.isArray(v)) return v;
            switch (v[0]) {
                case 'n': return Number(v[1]);
                case 'u': return undefined;
                case 'i': return BigInt(v[1]);
            }
            return made[v[1]] || (made[v[1]] = make(v[1], objects[v[1]]));
        }
        function fill(out, pairs) {
            pairs.forEach(function (e) {
                Object.defineProperty(out, e[0], { value: get(e[1]), writable: true, enumerable: true, configurable: true });
            });
            return out;
        }
        function make(at, o) {
            switch (o[0]) {
                case 'date': return new Date(get(o[1]));
                case 'regexp': return new RegExp(o[1], o[2]);
                case 'buffer': return new Uint8Array(o[1]).buffer;
                case 'view': return new g[VIEWS[VIEWS.indexOf(o[1])]](get(o[2]), o[3], o[4]);
                case 'boxed': return Object(get(o[1]));
                case 'error':
                    var error = new (/^(Eval|Range|Reference|Syntax|Type|URI)Error$/.test(o[1]) ? g[o[1]] : Error)(o[2]);
                    try { error.stack = get(o[3]); } catch (e) {}
                    return error;
            }
            // These can hold themselves: known before they are filled.
            var out = made[at] = o[0] === 'array' ? new Array(o[1]) : o[0] === 'map' ? new Map() : o[0] === 'set' ? new Set() : {};
            if (o[0] === 'map') o[1].forEach(function (e) { out.set(get(e[0]), get(e[1])); });
            else if (o[0] === 'set') o[1].forEach(function (v) { out.add(get(v)); });
            else fill(out, o[0] === 'array' ? o[2] : o[1]);
            return out;
        }
        return get(parts[0]);
    }

    // "Can have its URL rewritten": same origin, and for a non-http(s) URL
    // only the fragment may change.
    function rewritable(doc, target) {
        if (doc.protocol !== target.protocol || doc.username !== target.username ||
            doc.password !== target.password || doc.host !== target.host) return false;
        if (doc.protocol === 'http:' || doc.protocol === 'https:') return true;
        return doc.pathname === target.pathname && doc.search === target.search;
    }
    function update(method, args, push) {
        if (args.length < 2) {
            throw new TypeError("Failed to execute '" + method + "' on 'History': 2 arguments required, but only " + args.length + ' present.');
        }
        var state = structuredClone(args[0]);
        var url = loc.href, raw = args[2];
        if (raw !== undefined && raw !== null) {
            var target;
            try { target = new URL(String(raw), docBase()); } catch (e) { target = null; }
            if (!target || !rewritable(new URL(loc.href), target)) {
                throw domError("Failed to execute '" + method + "' on 'History': A history state object with URL '" +
                    String(raw) + "' cannot be created in a document with origin '" + loc.origin + "'.", 'SecurityError');
            }
            url = target.href;
        }
        var entry = { url: url, state: state };
        if (push) {
            addEntry(entry);
        } else {
            entries[index] = entry;
            tell('replace', entry);
        }
        setLocation(url);
    }
    function inTab(at) { return before + at >= 0 && at < entries.length + after; }
    function isOwn(at) { return at >= 0 && at < entries.length; }
    // The page goes elsewhere after all (another address, a clicked link).
    __rk.historyStay = function () { drops++; leaving = 0; };
    // Traversal is queued. It counts from the entry the page is on now: one
    // added before it is taken (`<a href="#" onclick="history.back()">`) does
    // not move where it goes.
    function traverse(delta) {
        // WebIDL's `long`: `go()`, `go('x')` and `go(0.9)` are all 0, a reload.
        delta = delta | 0;
        if (delta === 0) return reload();
        var out = placed && inTab(index + delta) && !isOwn(index + delta);
        // An address asked for before it in this turn.
        if (out || (placed && isOwn(index + delta) && OPEN.active())) nav.withdraw();
        var addedThen = added, dropsThen = drops;
        if (out) leaving++;
        setTimeout(function () {
            if (out) {
                if (drops !== dropsThen) return;
                leaving--;
            }
            var by = delta - (added - addedThen), to = index + by;
            if (!by || !inTab(to)) return;
            // Another document's entry: the embedder loads it.
            if (!isOwn(to)) {
                if (placed) nav.step(by);
                return;
            }
            var oldURL = loc.href;
            index = to;
            tell(by);
            setLocation(entries[to].url);
            g.dispatchEvent(new PopStateEvent('popstate', { state: entries[to].state }));
            if (new URL(oldURL).hash !== loc.hash) {
                g.dispatchEvent(new HashChangeEvent('hashchange', { oldURL: oldURL, newURL: loc.href }));
            }
        }, 0);
    }

    // The engine followed a link to a fragment of this document (HTML
    // §7.4.2.3.3): a new entry, the new URL, then `hashchange`.
    // The same URL again adds no entry and hears no `hashchange`, but scrolls.
    __rk.fragmentNavigation = function (href) {
        var oldURL = loc.href;
        if (oldURL !== href) {
            addEntry({ url: href, state: null });
            setLocation(href);
        }
        __rk.scrollToLocationFragment();
        if (oldURL !== href) {
            g.dispatchEvent(new HashChangeEvent('hashchange', { oldURL: oldURL, newURL: loc.href }));
        }
    };
    // Scroll to what the URL's fragment names, if it has one (a URL ending in
    // a bare `#` has an empty one, whose `hash` reads as none).
    __rk.scrollToLocationFragment = function () {
        var at = loc.href.indexOf('#');
        if (at >= 0 && typeof __rk.scrollToFragment === 'function') __rk.scrollToFragment(loc.href.slice(at + 1));
    };

    // What script's `link.click()` does once no listener cancelled it: the
    // nearest link up from the target is followed. A fragment of this
    // document is the same navigation the engine makes for the user's
    // click; anything that opens elsewhere (target, download) is left. A
    // form control between the target and the link has the click's
    // activation itself, so the link is not followed.
    var OWN_ACTIVATION = /^(button|input|select|textarea)$/;
    __rk.followLink = function (el) {
        var a = el;
        while (a && !(a.nodeType === 1 && (a.localName === 'a' || a.localName === 'area') && a.hasAttribute('href'))) {
            if (a.nodeType === 1 && OWN_ACTIVATION.test(a.localName)) return;
            a = a.parentNode;
        }
        if (!a || a.hasAttribute('download')) return;
        var where = (a.getAttribute('target') || '').toLowerCase();
        // Another target is a new tab, which needs a user activation (WINDOW-OPEN).
        // A `_blank` link gives no opener unless `rel=opener`; a named target does,
        // unless `rel` says noopener or noreferrer (Chrome 148).
        if (where !== '' && !isSelfTarget(where)) {
            var opened;
            try { opened = new URL(a.getAttribute('href'), openBase()).href; } catch (e) { return; }
            var rel = (a.getAttribute('rel') || '').toLowerCase().split(/\s+/);
            var opener = rel.indexOf('noopener') < 0 && rel.indexOf('noreferrer') < 0 &&
                (where !== '_blank' || rel.indexOf('opener') >= 0);
            openTab(opened, opener, 'link');
            return;
        }
        // Against the document base URL: a `<base href>` counts (NAV-FORMS).
        var target;
        try { target = new URL(a.getAttribute('href'), (g.document && g.document.baseURI) || hrefValue); } catch (e) { return; }
        // The link's referrer policy: `rel=noreferrer` is no-referrer, else its `referrerpolicy` (an
        // invalid one leaves the page's). Chrome 148 (chrome-148.json `/link-noref`, `/link-nrp`).
        var linkRel = (a.getAttribute('rel') || '').toLowerCase().split(/\s+/);
        var policy = linkRel.indexOf('noreferrer') >= 0 ? 'no-referrer'
            : (a.getAttribute('referrerpolicy') || '').trim().toLowerCase();
        go(target, 'link', policy);
    };

    // ---- WINDOW-OPEN: window.open, and links and forms aimed at another tab.
    // The app opens each request as a focused tab (`Engine::take_open_requests`).
    // A popup needs transient user activation and spends it: one tab per click, and
    // none from a page's own script with no click behind it (Chrome 148,
    // tools/parity_oracle/window_open_cases.json).
    var OPEN = {
        activation: g.__rustkit_open_activation, active: g.__rustkit_open_active, request: g.__rustkit_open_request,
        retarget: g.__rustkit_open_retarget, withdraw: g.__rustkit_open_withdraw,
        blocked: g.__rustkit_open_blocked
    };
    ['__rustkit_open_activation', '__rustkit_open_active', '__rustkit_open_request', '__rustkit_open_retarget',
     '__rustkit_open_withdraw', '__rustkit_open_blocked'].forEach(function (k) { delete g[k]; });
    // The document base URL: `<base href>`, else the document's URL.
    function openBase() {
        var b = g.document && g.document.baseURI;
        return typeof b === 'string' && b ? b : hrefValue;
    }
    // `_self`, `_top` and `_parent` are this page (a top-level document's parent and
    // top are itself).
    function isSelfTarget(t) {
        t = String(t).toLowerCase();
        return t === '_self' || t === '_top' || t === '_parent';
    }
    // Ask for a tab: its request id, or null when there is no activation to spend
    // (the popup is blocked, and noted for the log).
    function openTab(href, opener, kind) {
        if (!OPEN.activation || !OPEN.activation()) {
            if (OPEN.blocked) OPEN.blocked(href);
            return null;
        }
        return OPEN.request(href, !!opener, kind);
    }
    // What `window.open` returns: the new tab's window as far as this page can reach
    // it. The app shows one page at a time, so the new tab replaces this page once the
    // app opens it; until then (this script turn) `location` changes where the tab
    // goes and `close()` withdraws it.
    // `name` is the target it was opened with: "" for `_blank` (Chrome 148).
    function openedWindow(id, href, name) {
        var closed = false, current = href;
        function retarget(v) {
            var u;
            try { u = new URL(String(v), openBase()).href; } catch (e) { return; }
            current = u;
            OPEN.retarget(id, u);
        }
        var where = {
            assign: function (v) { retarget(v); },
            replace: function (v) { retarget(v); },
            toString: function () { return current; }
        };
        Object.defineProperty(where, 'href', { get: function () { return current; }, set: retarget, enumerable: true });
        var w = {
            close: function () { if (!closed) { closed = true; OPEN.withdraw(id); } },
            focus: function () {},
            blur: function () {},
            postMessage: function () {},
            opener: g,
            name: name
        };
        Object.defineProperty(w, 'closed', { get: function () { return closed; }, enumerable: true });
        Object.defineProperty(w, 'location', { get: function () { return where; }, set: retarget, enumerable: true });
        w.self = w.window = w;
        return w;
    }
    g.open = function open(url, target, features) {
        var href;
        if (url === undefined || url === null || String(url) === '') href = 'about:blank';
        else {
            try { href = new URL(String(url), openBase()).href; } catch (e) {
                throw domError("Failed to execute 'open' on 'Window': Unable to open a window with invalid URL '" +
                    String(url) + "'.", 'SyntaxError');
            }
        }
        var name = target === undefined || target === null || String(target) === '' ? '_blank' : String(target);
        if (isSelfTarget(name)) {
            if (href !== 'about:blank') go(new URL(href), 'open');
            return g;
        }
        // HTML "parse a boolean feature": no value, "yes" or "true" is true; else the
        // value read as an integer, true when not 0 ("noopener=foo" is false: Chrome 148
        // keeps the opener and returns the handle).
        function booleanFeature(v) {
            if (v === undefined || v === '' || v === 'yes' || v === 'true') return true;
            var n = parseInt(v, 10);
            return !isNaN(n) && n !== 0;
        }
        // `noopener` and `noreferrer`: the tab has no opener and open() returns null.
        var noopener = false;
        String(features === undefined || features === null ? '' : features).toLowerCase().split(/[\s,]+/).forEach(function (f) {
            var kv = f.split('=');
            if ((kv[0] === 'noopener' || kv[0] === 'noreferrer') && booleanFeature(kv[1])) noopener = true;
        });
        var id = openTab(href, !noopener, 'open');
        return id === null || noopener ? null : openedWindow(id, href, name.toLowerCase() === '_blank' ? '' : name);
    };

    function History() { throw new TypeError('Illegal constructor'); }
    var hp = History.prototype;
    Object.defineProperty(hp, 'length', { get: function () { return before + entries.length + after; }, enumerable: true, configurable: true });
    Object.defineProperty(hp, 'state', { get: function () { return entries[index].state; }, enumerable: true, configurable: true });
    Object.defineProperty(hp, 'scrollRestoration', { value: 'auto', writable: true, enumerable: true, configurable: true });
    hp.pushState = function (state, title, url) { update('pushState', arguments, true); };
    hp.replaceState = function (state, title, url) { update('replaceState', arguments, false); };
    hp.back = function () { traverse(-1); };
    hp.forward = function () { traverse(1); };
    hp.go = function (delta) { traverse(delta); };
    Object.defineProperty(hp, Symbol.toStringTag, { value: 'History', configurable: true });
    Object.defineProperty(g, 'History', { value: History, writable: true, configurable: true });
    g.history = Object.create(hp);

    // ---- HTMLAnchorElement / HTMLAreaElement URL parts.
    // The href attribute parsed against the document URL, or null.
    function parsed(el) {
        var href = el.getAttribute('href');
        if (href === null) return null;
        try { return new URL(href, docBase()); } catch (e) { return null; }
    }
    var PARTS = ['protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash'];
    [g.HTMLAnchorElement, g.HTMLAreaElement].forEach(function (C) {
        if (typeof C !== 'function') return;
        var p = C.prototype;
        Object.defineProperty(p, 'href', {
            get: function () {
                var u = parsed(this);
                if (u) return u.href;
                var raw = this.getAttribute('href');
                return raw === null ? '' : raw;
            },
            set: function (v) { this.setAttribute('href', String(v)); },
            enumerable: true, configurable: true
        });
        Object.defineProperty(p, 'origin', {
            get: function () { var u = parsed(this); return u ? u.origin : ''; },
            enumerable: true, configurable: true
        });
        PARTS.forEach(function (k) {
            Object.defineProperty(p, k, {
                get: function () {
                    var u = parsed(this);
                    return u ? u[k] : (k === 'protocol' ? ':' : '');
                },
                // A part set on a missing or unparsable href is ignored.
                set: function (v) {
                    var u = parsed(this);
                    if (!u) return;
                    u[k] = v;
                    this.setAttribute('href', u.href);
                },
                enumerable: true, configurable: true
            });
        });
        p.toString = function () { return this.href; };
    });
})(globalThis);
