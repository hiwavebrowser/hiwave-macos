// The global scope of a dedicated worker (STR-4). It runs in a JsRuntime of
// its own, on a thread of its own, and starts from nothing: no `window`, no
// `document`, no storage, none of the page's objects. Only what a worker
// scope has is defined here. The host supplies `__rk_worker_out`,
// `__rk_worker_close`, `__rk_worker_error` and `__rk_worker_fetch`.
(function (g) {
    'use strict';
    var out = g.__rk_worker_out, closeHost = g.__rk_worker_close, errorHost = g.__rk_worker_error, fetchHost = g.__rk_worker_fetch;
    var nowMs = g.__rustkit_now_ms;
    delete g.__rustkit_now_ms;
    // Held here; the worker's own script does not get them.
    delete g.__rk_worker_out; delete g.__rk_worker_close; delete g.__rk_worker_error; delete g.__rk_worker_fetch;
    // The structured clone helper (structured_clone.js, evaluated just before this): held here, not left on
    // the worker's global scope.
    var sc = g.__rk_sc;
    delete g.__rk_sc;
    var closing = false;

    function hide(name, value) {
        Object.defineProperty(g, name, { value: value, writable: true, configurable: true, enumerable: false });
    }
    function tag(C, name) {
        Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
        hide(name, C);
    }
    var uncurry = Function.prototype.bind.bind(Function.prototype.call);
    var getOf = uncurry(WeakMap.prototype.get), setOf = uncurry(WeakMap.prototype.set), hasOf = uncurry(WeakMap.prototype.has);

    var CODES = { IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5,
        NoModificationAllowedError: 7, NotFoundError: 8, NotSupportedError: 9, InUseAttributeError: 10,
        InvalidStateError: 11, SyntaxError: 12, InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15,
        TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20, URLMismatchError: 21,
        QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25 };
    Object.setPrototypeOf(CODES, null);
    class DOMException extends Error {
        constructor(message, name) {
            super(message === undefined ? '' : String(message));
            Object.defineProperty(this, 'name', { value: name === undefined ? 'Error' : String(name), configurable: true });
        }
        get code() { return CODES[this.name] || 0; }
    }
    tag(DOMException, 'DOMException');

    // ---- Event and EventTarget (DOM §2), without a tree: one target, one phase.
    var EV = new WeakMap(); // event -> { type, target, stop, stopNow, dispatching, trusted, canceled }
    class Event {
        constructor(type, init) {
            if (arguments.length < 1) throw new TypeError("Failed to construct 'Event': 1 argument required, but only 0 present.");
            init = init || {};
            setOf(EV, this, { type: String(type), target: null, stop: false, stopNow: false, dispatching: false,
                trusted: false, canceled: false, bubbles: !!init.bubbles, cancelable: !!init.cancelable, composed: !!init.composed, passive: false });
            Object.defineProperty(this, 'timeStamp', { value: nowMs(), enumerable: true });
            Object.defineProperty(this, 'isTrusted', { get: function () { return getOf(EV, this).trusted; }, enumerable: true });
        }
        get type() { return getOf(EV, this).type; }
        get target() { return getOf(EV, this).target; }
        get srcElement() { return getOf(EV, this).target; }
        get currentTarget() { var e = getOf(EV, this); return e.dispatching ? e.target : null; }
        get eventPhase() { return getOf(EV, this).dispatching ? 2 : 0; }
        get bubbles() { return getOf(EV, this).bubbles; }
        get cancelable() { return getOf(EV, this).cancelable; }
        get composed() { return getOf(EV, this).composed; }
        get defaultPrevented() { return getOf(EV, this).canceled; }
        get returnValue() { return !getOf(EV, this).canceled; }
        set returnValue(v) { if (!v) this.preventDefault(); }
        get cancelBubble() { return getOf(EV, this).stop; }
        set cancelBubble(v) { if (v) getOf(EV, this).stop = true; }
        composedPath() { var e = getOf(EV, this); return e.dispatching ? [e.target] : []; }
        preventDefault() { var e = getOf(EV, this); if (e.cancelable && !e.passive) e.canceled = true; }
        stopPropagation() { getOf(EV, this).stop = true; }
        stopImmediatePropagation() { var e = getOf(EV, this); e.stop = e.stopNow = true; }
        initEvent(type, bubbles, cancelable) {
            var e = getOf(EV, this);
            if (e.dispatching) return;
            e.type = String(type); e.bubbles = !!bubbles; e.cancelable = !!cancelable;
            e.target = null; e.stop = e.stopNow = e.canceled = e.trusted = false;
        }
    }
    [['NONE', 0], ['CAPTURING_PHASE', 1], ['AT_TARGET', 2], ['BUBBLING_PHASE', 3]].forEach(function (c) {
        Object.defineProperty(Event, c[0], { value: c[1], enumerable: true });
        Object.defineProperty(Event.prototype, c[0], { value: c[1], enumerable: true });
    });
    tag(Event, 'Event');
    // An event interface whose own fields are `[name, default, conversion]`.
    function eventInterface(name, fields) {
        var values = new WeakMap();
        var C = ({ [name]: class extends Event {
            constructor(type, init) {
                if (arguments.length < 1) throw new TypeError("Failed to construct '" + name + "': 1 argument required, but only 0 present.");
                super(type, init);
                var own = {};
                fields.forEach(function (f) {
                    var v = init === undefined || init === null ? undefined : init[f[0]];
                    own[f[0]] = v === undefined ? (typeof f[1] === 'function' ? f[1]() : f[1]) : f[2] ? f[2](v) : v;
                });
                setOf(values, this, own);
            }
        } })[name];
        fields.forEach(function (f) {
            Object.defineProperty(C.prototype, f[0], { get: function () { return getOf(values, this)[f[0]]; }, enumerable: true, configurable: true });
        });
        tag(C, name);
        return C;
    }
    var toInt = function (v) { return v >>> 0; };
    var MessageEvent = eventInterface('MessageEvent', [['data', null], ['origin', '', String], ['lastEventId', '', String], ['source', null],
        ['ports', function () { return Object.freeze([]); }, function (v) { return Object.freeze(Array.from(v)); }]]);
    var ErrorEvent = eventInterface('ErrorEvent', [['message', '', String], ['filename', '', String], ['lineno', 0, toInt], ['colno', 0, toInt], ['error', undefined]]);
    eventInterface('ProgressEvent', [['lengthComputable', false, Boolean], ['loaded', 0, Number], ['total', 0, Number]]);
    eventInterface('CloseEvent', [['wasClean', false, Boolean], ['code', 0, toInt], ['reason', '', String]]);
    eventInterface('CustomEvent', [['detail', null]]);
    eventInterface('PromiseRejectionEvent', [['promise', undefined], ['reason', undefined]]);

    var LISTENERS = new WeakMap();
    // A bare `addEventListener(...)` is the scope's.
    function targetOf(self) { return self === undefined || self === null ? g : self; }
    function listOf(target, type, make) {
        var all = getOf(LISTENERS, target);
        if (!all) { if (!make) return null; setOf(LISTENERS, target, all = Object.create(null)); }
        return all[type] || (make ? (all[type] = []) : null);
    }
    function capture(options) { return typeof options === 'object' && options !== null ? !!options.capture : !!options; }
    class EventTarget {
        addEventListener(type, callback, options) {
            var target = targetOf(this);
            if (arguments.length < 2) throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': 2 arguments required, but only " + arguments.length + ' present.');
            type = String(type);
            var o = typeof options === 'object' && options !== null ? options : {}, signal = o.signal, once = !!o.once, passive = !!o.passive, cap = capture(options);
            if (signal !== undefined && (signal === null || typeof signal !== 'object' || typeof signal.aborted !== 'boolean')) {
                throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': Failed to read the 'signal' property from 'AddEventListenerOptions': Failed to convert value to 'AbortSignal'.");
            }
            if (callback === null || callback === undefined) return;
            if (typeof callback !== 'function' && typeof callback !== 'object') {
                throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': parameter 2 is not of type 'Object'.");
            }
            if (signal && signal.aborted) return;
            var list = listOf(target, type, true);
            for (var i = 0; i < list.length; i++) if (list[i].cb === callback && list[i].capture === cap) return;
            var entry = { cb: callback, capture: cap, once: once, passive: passive, removed: false };
            list.push(entry);
            if (signal) signal.addEventListener('abort', function () { remove(target, type, entry); });
        }
        removeEventListener(type, callback, options) {
            var target = targetOf(this), list = listOf(target, String(type), false), cap = capture(options);
            for (var i = 0; list && i < list.length; i++) {
                if (list[i].cb === callback && list[i].capture === cap) return remove(target, String(type), list[i]);
            }
        }
        dispatchEvent(event) {
            if (!hasOf(EV, event)) throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.");
            if (getOf(EV, event).dispatching) throw new DOMException("Failed to execute 'dispatchEvent' on 'EventTarget': The event is already being dispatched.", 'InvalidStateError');
            getOf(EV, event).trusted = false;
            return dispatchTo(targetOf(this), event);
        }
    }
    tag(EventTarget, 'EventTarget');
    function remove(target, type, entry) {
        var list = listOf(target, type, false), i = list ? list.indexOf(entry) : -1;
        entry.removed = true;
        if (i >= 0) list.splice(i, 1);
    }
    function dispatchTo(target, event) {
        var e = getOf(EV, event);
        e.target = target;
        e.dispatching = true;
        // In the order they were added, capturing or not, and a stop outlives its dispatch: Chrome 148 on a
        // target outside a tree (worker_scope_cft148.json, `target`).
        var list = (listOf(target, e.type, false) || []).slice();
        for (var i = 0; i < list.length && !e.stopNow; i++) {
            var l = list[i];
            if (l.removed) continue;
            if (l.once) remove(target, e.type, l);
            e.passive = l.passive;
            try {
                if (typeof l.cb === 'function') l.cb.call(target, event);
                else l.cb.handleEvent(event);
            } catch (error) { reportError(error, e.type === 'error' && target === g); }
            e.passive = false;
        }
        e.dispatching = false;
        return !e.canceled;
    }
    // `on<type>`: a listener registered when first assigned, so its order against addEventListener calls is
    // the order of the calls.
    function handlers(proto, types) {
        types.forEach(function (type) {
            var on = new WeakMap();
            Object.defineProperty(proto, 'on' + type, {
                configurable: true,
                enumerable: true,
                get: function () { var h = getOf(on, targetOf(this)); return h ? h.fn : null; },
                set: function (fn) {
                    var target = targetOf(this), h = getOf(on, target);
                    fn = typeof fn === 'function' || (typeof fn === 'object' && fn !== null) ? fn : null;
                    if (h) { h.fn = fn; return; }
                    h = { fn: fn };
                    setOf(on, target, h);
                    target.addEventListener(type, function (event) {
                        if (typeof h.fn !== 'function') return;
                        // The scope's onerror takes the error's parts; true handles it (HTML §8.1.8.1).
                        if (type === 'error' && target === g && event instanceof ErrorEvent) {
                            if (h.fn.call(target, event.message, event.filename, event.lineno, event.colno, event.error) === true) event.preventDefault();
                        } else if (h.fn.call(target, event) === false) event.preventDefault();
                    });
                }
            });
        });
    }
    // The engine's own events, for the scripts shared with the page (they hold the host object).
    __rk.make = function (name, type, init) { return new CTORS[name](type, init); };
    __rk.trust = function (event) { getOf(EV, event).trusted = true; return event; };
    __rk.dispatchTo = dispatchTo;
    __rk.isDispatching = function (event) { return hasOf(EV, event) && getOf(EV, event).dispatching; };
    __rk.reportError = function (e) { reportError(e); };
    __rk.unsupported = function () {};
    var CTORS = { Event: Event, MessageEvent: MessageEvent, ErrorEvent: ErrorEvent };
    Object.setPrototypeOf(CTORS, null);
    function fire(event) { return dispatchTo(g, __rk.trust(event)); }

    // ---- The scope's interfaces (HTML §10.2). The global object is a DedicatedWorkerGlobalScope.
    function illegal() { throw new TypeError('Illegal constructor'); }
    class WorkerGlobalScope extends EventTarget { constructor() { illegal(); } }
    class DedicatedWorkerGlobalScope extends WorkerGlobalScope {}
    class WorkerLocation { constructor() { illegal(); } toString() { return this.href; } }
    class WorkerNavigator { constructor() { illegal(); } }
    tag(WorkerGlobalScope, 'WorkerGlobalScope');
    tag(DedicatedWorkerGlobalScope, 'DedicatedWorkerGlobalScope');
    tag(WorkerLocation, 'WorkerLocation');
    tag(WorkerNavigator, 'WorkerNavigator');
    handlers(WorkerGlobalScope.prototype, ['error', 'languagechange', 'rejectionhandled', 'unhandledrejection']);
    handlers(DedicatedWorkerGlobalScope.prototype, ['message', 'messageerror']);
    Object.setPrototypeOf(g, DedicatedWorkerGlobalScope.prototype);

    // ---- performance (High Resolution Time, User Timing), from the worker's own start.
    var origin = Date.now(), entries = [];
    function entry(name, kind, start, duration, detail) {
        var e = { name: String(name), entryType: kind, startTime: start, duration: duration, detail: detail === undefined ? null : detail };
        entries.push(e);
        return e;
    }
    function markTime(at) {
        if (typeof at === 'number') return at;
        for (var i = entries.length - 1; i >= 0; i--) if (entries[i].entryType === 'mark' && entries[i].name === String(at)) return entries[i].startTime;
        throw new DOMException("Failed to execute 'measure' on 'Performance': The mark '" + at + "' does not exist.", 'SyntaxError');
    }
    function without(kind, name) { entries = entries.filter(function (e) { return e.entryType !== kind || (name !== undefined && e.name !== String(name)); }); }
    class Performance extends EventTarget {
        constructor() { illegal(); }
        get timeOrigin() { return origin; }
        now() { return nowMs(); }
        mark(name, options) { return entry(name, 'mark', options && options.startTime !== undefined ? Number(options.startTime) : nowMs(), 0, options && options.detail); }
        measure(name, start, end) {
            var o = start !== null && typeof start === 'object' ? start : { start: start, end: end };
            var from = o.start === undefined ? 0 : markTime(o.start), to = o.end === undefined ? nowMs() : markTime(o.end);
            if (o.duration !== undefined) { if (o.start === undefined) from = to - o.duration; else to = from + o.duration; }
            return entry(name, 'measure', from, to - from, o.detail);
        }
        clearMarks(name) { without('mark', name); }
        clearMeasures(name) { without('measure', name); }
        clearResourceTimings() {}
        setResourceTimingBufferSize() {}
        getEntries() { return entries.slice(); }
        getEntriesByType(kind) { return entries.filter(function (e) { return e.entryType === kind; }); }
        getEntriesByName(name, kind) { return entries.filter(function (e) { return e.name === name && (kind === undefined || e.entryType === kind); }); }
        toJSON() { return { timeOrigin: origin }; }
    }
    tag(Performance, 'Performance');
    hide('performance', Object.create(Performance.prototype));

    // An uncaught error: an `error` event on the scope first, and if no
    // handler cancels it, an `error` event on the Worker object in the page.
    function reportError(e, inHandler) {
        var msg = 'Uncaught ' + (e && typeof e === 'object' && e.name !== undefined ? e.name + ': ' + e.message : String(e));
        var href = g.location ? g.location.href : '';
        var ev = new ErrorEvent('error', { message: msg, filename: href, lineno: 0, colno: 0, error: e, cancelable: true });
        // An error in an `error` handler does not run the handlers again.
        if (!inHandler) fire(ev);
        if (!ev.defaultPrevented) errorHost(JSON.stringify({ m: msg, f: href, l: 0, c: 0 }));
    }

    // Timers run on the worker thread's own clock; the host sleeps until
    // `__rk_worker_next` says one is due and calls `__rk_worker_run_due`.
    var timers = [], seq = 1, nextId = 1;
    function schedule(cb, delay, args, every) {
        delay = Number(delay);
        if (!(delay > 0)) delay = 0;
        if (every && delay < 1) delay = 1;
        var id = nextId++;
        timers.push({ id: id, due: Date.now() + delay, seq: seq++, every: every ? delay : 0, cb: cb, args: args });
        return id;
    }
    function clearTimer(id) {
        for (var i = 0; i < timers.length; i++) if (timers[i].id === id) { timers.splice(i, 1); return; }
    }
    hide('setTimeout', function setTimeout(cb, delay) { return schedule(cb, delay, [].slice.call(arguments, 2), false); });
    hide('setInterval', function setInterval(cb, delay) { return schedule(cb, delay, [].slice.call(arguments, 2), true); });
    hide('clearTimeout', clearTimer);
    hide('clearInterval', clearTimer);
    hide('queueMicrotask', function queueMicrotask(cb) {
        if (typeof cb !== 'function') throw new TypeError("Failed to execute 'queueMicrotask' on 'WorkerGlobalScope': The callback provided as parameter 1 is not a function.");
        Promise.resolve().then(function () { try { cb(); } catch (e) { reportError(e); } });
    });
    hide('__rk_worker_next', function () {
        if (closing || !timers.length) return -1;
        var due = timers[0].due;
        for (var i = 1; i < timers.length; i++) if (timers[i].due < due) due = timers[i].due;
        return Math.max(0, due - Date.now());
    });
    hide('__rk_worker_run_due', function () {
        for (var guard = 0; guard < 1000 && !closing; guard++) {
            var n = Date.now(), best = -1;
            for (var i = 0; i < timers.length; i++) {
                var t = timers[i];
                if (t.due > n) continue;
                if (best < 0 || t.due < timers[best].due || (t.due === timers[best].due && t.seq < timers[best].seq)) best = i;
            }
            if (best < 0) return;
            var timer = timers[best];
            if (timer.every) {
                // Counted from its due time, so a late start does not reorder it
                // against other timers; one over a second behind is not caught up.
                timer.due += timer.every;
                if (timer.due < n - 1000) timer.due = n + timer.every;
                timer.seq = seq++;
            } else timers.splice(best, 1);
            try {
                if (typeof timer.cb === 'function') timer.cb.apply(g, timer.args);
                else (0, eval)(String(timer.cb));
            } catch (e) { reportError(e); }
        }
    });
    hide('__rk_worker_run', function (source) {
        try { (0, eval)(source); } catch (e) { reportError(e); }
    });

    hide('self', g);
    hide('name', '');
    hide('postMessage', function postMessage(message, transfer) {
        if (arguments.length < 1) throw new TypeError("Failed to execute 'postMessage' on 'DedicatedWorkerGlobalScope': 1 argument required, but only 0 present.");
        if (closing) return;
        out(sc.serialize(message, transfer, 'DedicatedWorkerGlobalScope'));
    });
    hide('close', function close() { closing = true; closeHost(); });
    // Synchronous: the worker thread waits while the page fetches the
    // scripts under its own fetch policy. Every script must load before
    // the first one runs.
    hide('reportError', function (e) {
        if (arguments.length < 1) throw new TypeError("Failed to execute 'reportError' on 'WorkerGlobalScope': 1 argument required, but only 0 present.");
        reportError(e);
    });
    hide('importScripts', function importScripts() {
        var urls = [].map.call(arguments, String);
        if (!urls.length || closing) return;
        var raw = fetchHost(JSON.stringify(urls)), res = raw ? JSON.parse(raw) : null;
        for (var i = 0; i < urls.length; i++) {
            if (!res || !res[i] || !res[i].ok) {
                throw new DOMException("Failed to execute 'importScripts' on 'WorkerGlobalScope': The script at '" + urls[i] + "' failed to load.", 'NetworkError');
            }
        }
        for (var j = 0; j < res.length; j++) (0, eval)(res[j].src);
    });
    hide('__rk_worker_setup', function (name, locJson) {
        g.name = String(name);
        var loc = JSON.parse(locJson), ua = loc.ua || '';
        // `ua` and `langs` carry the page's identity for `navigator`; WorkerLocation has no such members.
        var langs = Object.freeze(Array.isArray(loc.langs) && loc.langs.length ? loc.langs : ['en-US']);
        delete loc.ua;
        delete loc.langs;
        hide('origin', loc.origin);
        hide('isSecureContext', loc.secure === true);
        delete loc.secure;
        hide('location', Object.setPrototypeOf(loc, WorkerLocation.prototype));
        hide('navigator', Object.setPrototypeOf({ userAgent: ua, appVersion: ua.replace(/^Mozilla\//, ''), hardwareConcurrency: 1,
            onLine: true, language: langs[0], languages: langs }, WorkerNavigator.prototype));
    });
    hide('__rk_worker_dispatch', function (json) {
        if (closing) return;
        var data;
        try { data = sc.deserialize(json); } catch (_) { fire(new MessageEvent('messageerror')); return; }
        fire(new MessageEvent('message', { data: data }));
    });
})(globalThis);
