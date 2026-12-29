// EventSource (HTML §9.2 Server-Sent Events) surface over EventTarget.
(function (g) {
    if (typeof g.EventSource === 'function') return;
    var Base = typeof g.EventTarget === 'function' ? g.EventTarget : Object;

    function EventSource(url, eventSourceInitDict) {
        if (!(this instanceof EventSource)) {
            throw new TypeError("Failed to construct 'EventSource': Please use the 'new' operator.");
        }
        if (arguments.length < 1) {
            throw new TypeError("Failed to construct 'EventSource': 1 argument required, but only 0 present.");
        }
        if (Base !== Object) Base.call(this);
        var resolved = String(url);
        try {
            if (typeof g.URL === 'function') {
                var base = (g.location && g.location.href && g.location.href !== 'about:blank') ? g.location.href : undefined;
                resolved = base ? new g.URL(resolved, base).href : new g.URL(resolved).href;
            }
        } catch (e) {
            var D = g.DOMException;
            throw typeof D === 'function'
                ? new D("Failed to construct 'EventSource': Cannot open an EventSource to '" + resolved + "'. The URL is invalid.", 'SyntaxError')
                : new SyntaxError('Invalid EventSource URL');
        }
        this._url = resolved;
        this._withCredentials = Boolean(eventSourceInitDict && eventSourceInitDict.withCredentials);
        this._readyState = EventSource.CONNECTING;
        this.onopen = null;
        this.onmessage = null;
        this.onerror = null;
    }

    EventSource.CONNECTING = 0;
    EventSource.OPEN = 1;
    EventSource.CLOSED = 2;

    EventSource.prototype = Object.create(Base.prototype);
    EventSource.prototype.constructor = EventSource;
    EventSource.prototype.CONNECTING = 0;
    EventSource.prototype.OPEN = 1;
    EventSource.prototype.CLOSED = 2;

    Object.defineProperties(EventSource.prototype, {
        url: { get: function () { return this._url; }, enumerable: true, configurable: true },
        withCredentials: { get: function () { return this._withCredentials; }, enumerable: true, configurable: true },
        readyState: { get: function () { return this._readyState; }, enumerable: true, configurable: true }
    });

    EventSource.prototype.close = function close() {
        this._readyState = EventSource.CLOSED;
    };

    Object.defineProperty(EventSource.prototype, Symbol.toStringTag, { value: 'EventSource', configurable: true });
    Object.defineProperty(g, 'EventSource', { value: EventSource, writable: true, configurable: true, enumerable: false });
})(globalThis);
