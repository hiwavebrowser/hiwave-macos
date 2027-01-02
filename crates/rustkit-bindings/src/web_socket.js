// WebSocket (the WebSockets Standard), the page side; web_sockets.rs in the engine is the rest.
//
// This file has no network access: the host queues what the page asks for (web_socket.rs) and the engine
// opens the connection under the page's FetchPolicy. What happens on it comes back through
// `__rk.ws.deliver`, a task each. Texts and orders are Chrome 148's (websocket_cft148.json), except that
// a connection the page's CSP refuses is still CONNECTING until its `error` is fired.
(function (g) {
    var EventTarget = g.EventTarget, ask = g.__rustkit_ws;
    delete g.__rustkit_ws;
    if (__rk.ws || typeof ask !== 'function' || typeof EventTarget !== 'function') return;
    // The built-ins used here, held from install: page script that replaces them later does not
    // reach the records.
    var uncurry = Function.prototype.bind.bind(Function.prototype.call);
    var construct = Reflect.construct, toString = String, number = Number, URL = g.URL, DOMExc = g.DOMException, Blob = g.Blob;
    var defineOwn = Object.defineProperty, create = Object.create, isView = ArrayBuffer.isView, U8 = Uint8Array, round = Math.round, iterator = Symbol.iterator;
    var listen = uncurry(EventTarget.prototype.addEventListener), wellFormed = uncurry(String.prototype.toWellFormed);
    var code16 = uncurry(String.prototype.charCodeAt), upper = uncurry(String.prototype.toUpperCase), hex = uncurry(Number.prototype.toString);
    var slice = uncurry(String.prototype.slice), test = uncurry(RegExp.prototype.test), bufferSize = uncurry(Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get);
    function viewPart(name) { return uncurry(Object.getOwnPropertyDescriptor(DataView.prototype, name).get); }
    var viewBuffer = viewPart('buffer'), viewOffset = viewPart('byteOffset'), viewLength = viewPart('byteLength');
    function urlPart(name) { return uncurry(Object.getOwnPropertyDescriptor(URL.prototype, name).get); }
    var hrefOf = urlPart('href'), protocolOf = urlPart('protocol'), hostOf = urlPart('host'), hostnameOf = urlPart('hostname');
    var make = __rk.make, trust = __rk.trust, dispatchTo = __rk.dispatchTo, reportError = __rk.reportError;
    var takeBytes = __rk.takeBytes, binaryDecode = __rk.binaryDecode, blobRecord = __rk.blobRecord;
    var CONNECTING = 0, OPEN = 1, CLOSING = 2, CLOSED = 3;
    var TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/, LOOPBACK = /^(127(\.\d+){3}|\[::1\]|(.*\.)?localhost\.?)$/i;

    // Hosts on the user's own network, by their name alone: Chrome 148 makes the socket and then fails it (here
    // the network side refuses it), where for any other host the constructor throws.
    var PRIVATE = /^(10\.|192\.168\.|169\.254\.|172\.(1[6-9]|2\d|3[01])\.)[\d.]+$|^\[(f[cd]..|fe[89ab].):|\.local\.?$/i;

    // The sockets that are not over, by the host's id: an open one is heard whether the page still holds it or not.
    var live = create(null);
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
    function fail(message, name) { throw new DOMExc("Failed to construct 'WebSocket': " + message, name || 'SyntaxError'); }
    function shown(protocol) {
        var out = '';
        for (var i = 0; i < protocol.length; i++) {
            var c = code16(protocol, i);
            out += c >= 0x20 && c < 0x7f ? protocol[i] : '\\u' + slice('000' + upper(hex(c, 16)), -4);
        }
        return out;
    }
    function protocolList(value) {
        var list = [];
        if (value === undefined) return list;
        if (value !== null && (typeof value === 'object' || typeof value === 'function') && value[iterator] !== undefined && value[iterator] !== null) {
            for (var p of value) list[list.length] = toString(p);
        } else {
            list[0] = toString(value);
        }
        return list;
    }

    function WebSocket(url, protocols) {
        if (new.target === undefined) {
            throw new TypeError("Failed to construct 'WebSocket': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
        }
        if (arguments.length < 1) {
            throw new TypeError("Failed to construct 'WebSocket': 1 argument required, but only 0 present.");
        }
        url = wellFormed(toString(url));
        var asked = protocolList(protocols), base = g.document && g.document.baseURI ? g.document.baseURI : g.location.href, parsed;
        try { parsed = new URL(url, base); } catch (_) { fail("The URL '" + url + "' is invalid."); }
        var href = hrefOf(parsed), scheme = protocolOf(parsed);
        if (scheme === 'http:') { href = 'ws' + slice(href, 4); scheme = 'ws:'; }
        if (scheme === 'https:') { href = 'wss' + slice(href, 5); scheme = 'wss:'; }
        if (scheme !== 'ws:' && scheme !== 'wss:') {
            fail("The URL's scheme must be either 'http', 'https', 'ws', or 'wss'. '" + slice(scheme, 0, -1) + "' is not allowed.");
        }
        for (var h = 0; h < href.length; h++) {
            if (href[h] === '#') fail("The URL contains a fragment identifier ('" + slice(href, h + 1) + "'). Fragment identifiers are not allowed in WebSocket URLs.");
        }
        if (scheme === 'ws:' && g.location.protocol === 'https:' && !test(LOOPBACK, hostnameOf(parsed)) && !test(PRIVATE, hostnameOf(parsed))) {
            fail('An insecure WebSocket connection may not be initiated from a page loaded over HTTPS.', 'SecurityError');
        }
        var seen = create(null), joined = '';
        for (var i = 0; i < asked.length; i++) {
            if (!test(TOKEN, asked[i])) fail("The subprotocol '" + shown(asked[i]) + "' is invalid.");
        }
        for (i = 0; i < asked.length; i++) {
            if (seen[asked[i]]) fail("The subprotocol '" + asked[i] + "' is duplicated.");
            seen[asked[i]] = true;
            joined += (i ? ',' : '') + asked[i];
        }
        var self = construct(EventTarget, [], new.target);
        var s = {
            self: self, url: href, origin: scheme + '//' + hostOf(parsed), readyState: CONNECTING, protocol: '', buffered: 0, binaryType: 'blob',
            // Closed by the page before it opened: whatever the connection says, that is a failure.
            early: false, id: 0, on: { open: null, message: null, error: null, close: null }, reg: {}
        };
        setState(STATES, self, s);
        s.id = ask('open', 0, href, joined);
        live[s.id] = s;
        return self;
    }
    Object.setPrototypeOf(WebSocket.prototype, EventTarget.prototype);
    Object.setPrototypeOf(WebSocket, EventTarget);
    defineOwn(WebSocket, 'length', { value: 1, configurable: true });
    defineOwn(WebSocket, 'prototype', { writable: false });

    function getter(name, read, write) {
        defineOwn(WebSocket.prototype, name, { get: read, set: write, configurable: true, enumerable: true });
    }
    function handler(type) {
        getter('on' + type, function () { return state(this).on[type]; }, function (fn) {
            var s = state(this), self = this;
            s.on[type] = typeof fn === 'function' || (fn !== null && typeof fn === 'object') ? fn : null;
            if (s.reg[type]) return;
            s.reg[type] = true;
            listen(self, type, function (event) {
                var h = s.on[type];
                if (typeof h === 'function') return h.call(self, event);
            });
        });
    }
    getter('url', function () { return state(this).url; });
    getter('readyState', function () { return state(this).readyState; });
    getter('bufferedAmount', function () { return state(this).buffered; });
    handler('open');
    handler('error');
    handler('close');
    // None is offered to a server, so none is ever in use.
    getter('extensions', function () { state(this); return ''; });
    getter('protocol', function () { return state(this).protocol; });
    handler('message');
    getter('binaryType', function () { return state(this).binaryType; }, function (type) {
        var s = state(this);
        type = toString(type);
        if (type === 'blob' || type === 'arraybuffer') s.binaryType = type;
    });
    function constants(target) {
        [['CONNECTING', CONNECTING], ['OPEN', OPEN], ['CLOSING', CLOSING], ['CLOSED', CLOSED]].forEach(function (c) {
            defineOwn(target, c[0], { value: c[1], enumerable: true });
        });
    }
    constants(WebSocket);
    constants(WebSocket.prototype);

    defineOwn(WebSocket.prototype, 'close', {
        value: function close() {
            var s = state(this), code = -1, reason = '';
            if (arguments.length > 1 && arguments[1] !== undefined) reason = wellFormed(toString(arguments[1]));
            if (arguments.length > 0 && (arguments[0] !== undefined || (arguments.length > 1 && arguments[1] !== undefined))) {
                code = number(arguments[0]);
                code = code > 0 ? round(code < 65535 ? code : 65535) : 0;
                if (code !== 1000 && (code < 3000 || code > 4999)) {
                    throw new DOMExc("Failed to execute 'close' on 'WebSocket': The close code must be either 1000, or between 3000 and 4999. " + code + ' is neither.', 'InvalidAccessError');
                }
                if (ask('measure', 0, reason, '') > 123) {
                    throw new DOMExc("Failed to execute 'close' on 'WebSocket': The close reason must not be greater than 123 UTF-8 bytes.", 'SyntaxError');
                }
            }
            if (s.readyState >= CLOSING) return;
            s.early = s.readyState === CONNECTING;
            s.readyState = CLOSING;
            ask('close', s.id, code, reason);
        },
        writable: true, configurable: true, enumerable: true
    });
    defineOwn(WebSocket.prototype, 'send', {
        value: function send(data) {
            var s = state(this), op = 'bytes', payload;
            if (arguments.length < 1) throw new TypeError("Failed to execute 'send' on 'WebSocket': 1 argument required, but only 0 present.");
            if (typeof data === 'symbol') throw new TypeError("Failed to execute 'send' on 'WebSocket': Cannot convert a Symbol value to a string");
            if (data !== null && typeof data === 'object') {
                var record = blobRecord ? blobRecord(data) : null;
                if (record) payload = record.bytes;
                else if (isView(data)) {
                    // The host reads typed arrays; a DataView goes as one.
                    try { payload = new U8(viewBuffer(data), viewOffset(data), viewLength(data)); } catch (_) { payload = data; }
                }
                else { try { bufferSize(data); payload = data; } catch (_) {} }
            }
            if (payload !== undefined) payload = binaryDecode(payload);
            else { op = 'text'; payload = wellFormed(toString(data)); }
            if (s.readyState === CONNECTING) {
                throw new DOMExc("Failed to execute 'send' on 'WebSocket': Still in CONNECTING state.", 'InvalidStateError');
            }
            if (s.readyState !== OPEN) {
                // It goes nowhere, and counts for good.
                s.buffered += ask(op === 'text' ? 'measure' : 'measure-bytes', 0, payload, '');
                return;
            }
            var size = ask(op, s.id, payload, '');
            if (size < 0) {
                // More than the page may have waiting: the standard closes the connection.
                size = -size;
                s.readyState = CLOSING;
            }
            s.buffered += size;
        },
        writable: true, configurable: true, enumerable: true
    });
    defineOwn(WebSocket.prototype, Symbol.toStringTag, { value: 'WebSocket', configurable: true });
    defineOwn(g, 'WebSocket', { value: WebSocket, writable: true, configurable: true, enumerable: false });

    var bridge = create(null);
    bridge.deliver = function (id, kind, a, b, c, d) {
        var s = live[id];
        if (!s) return false;
        if (kind === 'sent') {
            s.buffered -= number(a);
        } else if (kind === 'open') {
            if (s.readyState !== CONNECTING) {
                // Closed meanwhile. Said again: a close from a turn in the middle of the load may not have
                // found the connection, which is the load's until it ends.
                ask('close', s.id, -1, '');
                return true;
            }
            s.readyState = OPEN;
            s.protocol = a;
            fire(s.self, make('Event', 'open', {}));
        } else if (kind === 'text' || kind === 'bytes') {
            var data = a;
            if (kind === 'bytes') {
                // Taken whether it is heard or not.
                data = takeBytes(number(a));
                if (s.binaryType === 'blob') data = new Blob([new U8(data)]);
            }
            if (s.readyState !== OPEN) return true;
            fire(s.self, make('MessageEvent', 'message', { data: data, origin: s.origin }));
        } else if (kind === 'closing') {
            if (s.readyState === OPEN) s.readyState = CLOSING;
        } else {
            delete live[id];
            s.readyState = CLOSED;
            var failed = s.early || kind === 'blocked' || d === '1';
            if (failed) fire(s.self, make('Event', 'error', {}));
            if (kind === 'blocked') return true;
            fire(s.self, make('CloseEvent', 'close', s.early ? { wasClean: false, code: 1006, reason: '' } : { wasClean: c === '1', code: number(a), reason: b }));
        }
        return true;
    };
    __rk.ws = bridge;
})(globalThis);
