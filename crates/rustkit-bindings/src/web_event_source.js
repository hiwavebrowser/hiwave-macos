// EventSource (HTML §9.2), the page side; event_streams.rs in the engine is the rest.
//
// The engine opens the connection under the page's FetchPolicy, parses the stream, and reconnects by
// itself (`retry`, `Last-Event-ID`); each thing that happened comes here as one task of its own. This
// file has no network access: `net.openStream` queues the request, `net.closeStream` ends it.
(function (g) {
    var net = __rk.net, EventTarget = g.EventTarget;
    if (!net || typeof EventTarget !== 'function' || typeof g.EventSource === 'function') return;
    // The built-ins used here, held from install: page script that replaces them later does not
    // reach the records.
    var uncurry = Function.prototype.bind.bind(Function.prototype.call);
    var construct = Reflect.construct, toString = String, URL = g.URL, DOMExc = g.DOMException, defineOwn = Object.defineProperty;
    var listen = uncurry(EventTarget.prototype.addEventListener);
    var make = __rk.make, trust = __rk.trust, dispatchTo = __rk.dispatchTo, reportError = __rk.reportError;
    var hrefOf = uncurry(Object.getOwnPropertyDescriptor(URL.prototype, 'href').get);
    var CONNECTING = 0, OPEN = 1, CLOSED = 2;

    var STATES = new WeakMap(), getState = uncurry(WeakMap.prototype.get), setState = uncurry(WeakMap.prototype.set);
    function state(self) {
        var s = getState(STATES, self);
        if (!s) throw new TypeError('Illegal invocation');
        return s;
    }
    function fire(target, event) {
        trust(event);
        try { dispatchTo(target, event); } catch (e) { try { reportError(e); } catch (_) {} }
    }

    function EventSource(url, init) {
        if (new.target === undefined) {
            throw new TypeError("Failed to construct 'EventSource': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
        }
        if (arguments.length < 1) {
            throw new TypeError("Failed to construct 'EventSource': 1 argument required, but only 0 present.");
        }
        url = toString(url);
        if (init !== undefined && init !== null && typeof init !== 'object' && typeof init !== 'function') {
            throw new TypeError("Failed to construct 'EventSource': The provided value is not of type 'EventSourceInit'.");
        }
        var withCredentials = init === undefined || init === null ? false : !!init.withCredentials;
        var href;
        try {
            href = hrefOf(new URL(url, g.document && g.document.baseURI ? g.document.baseURI : g.location.href));
        } catch (_) {
            throw new DOMExc("Failed to construct 'EventSource': Cannot open an EventSource to '" + url + "'. The URL is invalid.", 'SyntaxError');
        }
        var self = construct(EventTarget, [], new.target);
        var s = { url: href, withCredentials: withCredentials, readyState: CONNECTING, id: 0, on: { open: null, message: null, error: null }, reg: {} };
        setState(STATES, self, s);
        s.id = net.openStream({
            method: 'GET', url: href, headers: [['accept', 'text/event-stream'], ['cache-control', 'no-cache'], ['pragma', 'no-cache']],
            body_b64: null, mode: 'cors', credentials: withCredentials ? 'include' : 'same-origin',
            redirect: 'follow', destination: 'eventsource'
        }, function (item) {
            if (s.readyState === CLOSED) return;
            if (item.k === 'message') {
                fire(self, make('MessageEvent', item.type, { data: item.data, origin: item.origin, lastEventId: item.id }));
                return;
            }
            s.readyState = item.k === 'open' ? OPEN : item.k === 'reconnecting' ? CONNECTING : CLOSED;
            fire(self, make('Event', item.k === 'open' ? 'open' : 'error', {}));
        });
        return self;
    }
    Object.setPrototypeOf(EventSource.prototype, EventTarget.prototype);
    Object.setPrototypeOf(EventSource, EventTarget);
    defineOwn(EventSource, 'length', { value: 1, configurable: true });

    function getter(name, read) {
        defineOwn(EventSource.prototype, name, { get: read, configurable: true, enumerable: true });
    }
    getter('url', function () { return state(this).url; });
    getter('withCredentials', function () { return state(this).withCredentials; });
    getter('readyState', function () { return state(this).readyState; });
    ['open', 'message', 'error'].forEach(function (type) {
        defineOwn(EventSource.prototype, 'on' + type, {
            configurable: true, enumerable: true,
            get: function () { return state(this).on[type]; },
            set: function (fn) {
                var s = state(this), self = this;
                s.on[type] = typeof fn === 'function' || (fn !== null && typeof fn === 'object') ? fn : null;
                if (s.reg[type]) return;
                s.reg[type] = true;
                listen(self, type, function (event) {
                    var h = s.on[type];
                    if (typeof h === 'function') return h.call(self, event);
                });
            }
        });
    });
    [['CONNECTING', CONNECTING], ['OPEN', OPEN], ['CLOSED', CLOSED]].forEach(function (c) {
        defineOwn(EventSource, c[0], { value: c[1], enumerable: true });
        defineOwn(EventSource.prototype, c[0], { value: c[1], enumerable: true });
    });
    defineOwn(EventSource.prototype, 'close', {
        value: function close() {
            var s = state(this);
            if (s.readyState === CLOSED) return;
            s.readyState = CLOSED;
            net.closeStream(s.id);
        },
        writable: true, configurable: true, enumerable: true
    });
    defineOwn(EventSource.prototype, Symbol.toStringTag, { value: 'EventSource', configurable: true });
    defineOwn(g, 'EventSource', { value: EventSource, writable: true, configurable: true, enumerable: false });
})(globalThis);
