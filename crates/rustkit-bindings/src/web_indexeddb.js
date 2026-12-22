// IndexedDB (https://w3c.github.io/IndexedDB/) over the engine's host (rustkit-idb service.rs):
// `raw(op, json)` answers one JSON request synchronously; this file keeps the object model, the
// events and the transaction lifecycle. A request runs when its transaction reaches it, one per
// task, so each success handler and its microtasks finish before the next request's event.
(function (g) {
    'use strict';
    var raw = g.__rustkit_idb;
    delete g.__rustkit_idb;
    var sc = __rk.sc, HOOKS = __rk.domHooks;
    if (typeof raw !== 'function' || !sc) return;
    var jsonParse = JSON.parse, jsonStringify = JSON.stringify, isArray = Array.isArray;
    var defineProp = Object.defineProperty, objCreate = Object.create, setTimeout_ = g.setTimeout;
    var EventTarget = g.EventTarget, Event = g.Event, DOMException = g.DOMException;
    var Promise_ = Promise;

    // Rust strings cannot hold a lone surrogate: one crosses as MARK + 4 hex digits (as web storage does).
    var MARK = '􏿿', SURROGATE = /[\uD800-\uDFFF]/;
    function enc(s) {
        if (typeof s !== 'string' || !SURROGATE.test(s)) return s;
        var out = '';
        for (var i = 0; i < s.length; i++) {
            var c = s.charCodeAt(i), d = s.charCodeAt(i + 1);
            if (c >= 0xD800 && c <= 0xDBFF && d >= 0xDC00 && d <= 0xDFFF) {
                var pair = s.charAt(i) + s.charAt(i + 1);
                out += pair === MARK ? MARK + MARK : pair;
                i++;
            } else if (c >= 0xD800 && c <= 0xDFFF) {
                out += MARK + ('000' + c.toString(16)).slice(-4);
            } else {
                out += s.charAt(i);
            }
        }
        return out;
    }
    function dec(s) {
        if (typeof s !== 'string' || s.indexOf(MARK) < 0) return s;
        var out = '';
        for (var i = 0; i < s.length; i++) {
            if (s.substr(i, 2) !== MARK) { out += s.charAt(i); continue; }
            if (s.substr(i + 2, 2) === MARK) { out += MARK; i += 3; continue; }
            out += String.fromCharCode(parseInt(s.substr(i + 2, 4), 16));
            i += 5;
        }
        return out;
    }
    function call(op, args) {
        var answer = raw(op, jsonStringify(args || {}));
        return typeof answer === 'string' ? jsonParse(answer) : { e: 'UnknownError', m: 'no answer' };
    }
    function dex(name, message) { return new DOMException(message || name, name); }
    function fail(answer) { return dex(answer.e, answer.m); }
    function task(fn) { setTimeout_(fn, 0); }
    function micro(fn) { Promise_.resolve().then(fn); }

    // ---- Keys: JS values <-> the host's tagged form.
    var HEX = [];
    for (var h = 0; h < 256; h++) HEX.push((h < 16 ? '0' : '') + h.toString(16));
    function bytesHex(view) {
        var out = new Array(view.length);
        for (var i = 0; i < view.length; i++) out[i] = HEX[view[i]];
        return out.join('');
    }
    function isBufferSource(v) {
        return v instanceof ArrayBuffer || ArrayBuffer.isView(v);
    }
    function bytesOf(v) {
        if (v instanceof ArrayBuffer) return new Uint8Array(v);
        return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
    }
    // https://w3c.github.io/IndexedDB/#convert-value-to-key: null for an invalid key.
    function toKey(v, seen) {
        if (typeof v === 'number') return v !== v ? null : ['n', v === 0 ? '0' : String(v)];
        if (typeof v === 'string') {
            var units = '';
            for (var i = 0; i < v.length; i++) units += ('000' + v.charCodeAt(i).toString(16)).slice(-4);
            return ['s', units];
        }
        if (v instanceof Date) {
            var t = v.getTime();
            return t !== t ? null : ['d', t === 0 ? '0' : String(t)];
        }
        if (v !== null && typeof v === 'object' && isBufferSource(v)) {
            try { return ['b', bytesHex(bytesOf(v))]; } catch (_) { return null; }
        }
        if (isArray(v)) {
            seen = seen || [];
            if (seen.indexOf(v) >= 0) return null;
            seen.push(v);
            var items = [];
            for (var j = 0; j < v.length; j++) {
                if (!Object.prototype.hasOwnProperty.call(v, j)) return null;
                var k = toKey(v[j], seen);
                if (k === null) return null;
                items.push(k);
            }
            seen.pop();
            return ['a', items];
        }
        return null;
    }
    function fromKey(k) {
        switch (k[0]) {
            case 'n': return Number(k[1]);
            case 'd': return new Date(Number(k[1]));
            case 's':
                var s = '';
                for (var i = 0; i < k[1].length; i += 4) s += String.fromCharCode(parseInt(k[1].substr(i, 4), 16));
                return s;
            case 'b':
                var bytes = new Uint8Array(k[1].length / 2);
                for (var j = 0; j < bytes.length; j++) bytes[j] = parseInt(k[1].substr(j * 2, 2), 16);
                return bytes.buffer;
            case 'a': return k[1].map(fromKey);
        }
        return undefined;
    }
    var ORDER = { n: 0, d: 1, s: 2, b: 3, a: 4 };
    function cmpKeys(a, b) {
        if (a[0] !== b[0]) return ORDER[a[0]] < ORDER[b[0]] ? -1 : 1;
        if (a[0] === 'n' || a[0] === 'd') {
            var x = Number(a[1]), y = Number(b[1]);
            return x < y ? -1 : x > y ? 1 : 0;
        }
        if (a[0] === 'a') {
            for (var i = 0; i < a[1].length && i < b[1].length; i++) {
                var c = cmpKeys(a[1][i], b[1][i]);
                if (c) return c;
            }
            return a[1].length - b[1].length < 0 ? -1 : a[1].length > b[1].length ? 1 : 0;
        }
        // Fixed-width hex per code unit (or byte): string order is unit order, a prefix first.
        return a[1] < b[1] ? -1 : a[1] > b[1] ? 1 : 0;
    }
    function mustKey(v) {
        var k = toKey(v);
        if (k === null) throw dex('DataError', 'The parameter is not a valid key.');
        return k;
    }

    // ---- Key paths.
    var IDENT = /^[$A-Z_a-zª-￿][$0-9A-Z_a-zª-￿‌‍]*$/;
    function validPathString(p) {
        if (p === '') return true;
        var parts = p.split('.');
        for (var i = 0; i < parts.length; i++) if (!IDENT.test(parts[i])) return false;
        return true;
    }
    function validKeyPath(kp) {
        if (typeof kp === 'string') return validPathString(kp);
        if (isArray(kp)) {
            if (kp.length === 0) return false;
            for (var i = 0; i < kp.length; i++) if (typeof kp[i] !== 'string' || !validPathString(kp[i])) return false;
            return true;
        }
        return false;
    }
    function normKeyPath(kp) {
        if (kp === null || kp === undefined) return null;
        if (isArray(kp)) kp = kp.map(String); else if (typeof kp !== 'string') kp = String(kp);
        if (!validKeyPath(kp)) throw dex('SyntaxError', 'The keyPath argument contains an invalid key path.');
        return kp;
    }
    var NONE = {};
    function evalPath(value, path) {
        if (path === '') return value;
        var parts = path.split('.');
        for (var i = 0; i < parts.length; i++) {
            var p = parts[i];
            if (typeof value === 'string' && p === 'length') { value = value.length; continue; }
            if (isArray(value) && p === 'length') { value = value.length; continue; }
            if (value === null || typeof value !== 'object') return NONE;
            if (!Object.prototype.hasOwnProperty.call(value, p) && !(typeof g.Blob === 'function' && value instanceof g.Blob)) return NONE;
            value = value[p];
            if (value === undefined) return NONE;
        }
        return value;
    }
    // The key a key path gives for `value`: a wire key, null for none or invalid.
    function keyAt(value, kp, multi) {
        if (isArray(kp)) {
            var items = [];
            for (var i = 0; i < kp.length; i++) {
                var v = evalPath(value, kp[i]);
                if (v === NONE) return null;
                var k = toKey(v);
                if (k === null) return null;
                items.push(k);
            }
            return ['a', items];
        }
        var w = evalPath(value, kp);
        if (w === NONE) return null;
        if (multi && isArray(w)) {
            var keys = [];
            for (var j = 0; j < w.length; j++) {
                var e = toKey(w[j]);
                if (e === null) continue;
                var dup = false;
                for (var x = 0; x < keys.length; x++) if (cmpKeys(keys[x], e) === 0) { dup = true; break; }
                if (!dup) keys.push(e);
            }
            return ['multi', keys];
        }
        return toKey(w);
    }
    function indexKeysOf(meta, value) {
        var out = [];
        Object.keys(meta.indexes).forEach(function (name) {
            var ix = meta.indexes[name];
            var k = keyAt(value, ix.keyPath, ix.multiEntry);
            if (k === null) return;
            out.push([ix.id, k[0] === 'multi' ? k[1] : [k]]);
        });
        return out;
    }
    // Whether a generated key can be put at `kp` in `value`.
    function canInject(value, kp) {
        var parts = kp.split('.');
        for (var i = 0; i < parts.length - 1; i++) {
            if (value === null || typeof value !== 'object') return false;
            if (!Object.prototype.hasOwnProperty.call(value, parts[i])) return true;
            value = value[parts[i]];
        }
        return value !== null && typeof value === 'object';
    }
    function inject(value, kp, key) {
        var parts = kp.split('.');
        for (var i = 0; i < parts.length - 1; i++) {
            if (!Object.prototype.hasOwnProperty.call(value, parts[i])) value[parts[i]] = {};
            value = value[parts[i]];
        }
        value[parts[parts.length - 1]] = key;
    }

    // ---- Interfaces. Each object's state lives in S; page script cannot reach it.
    var S = new WeakMap(), PARENT = new WeakMap();
    if (HOOKS) {
        var before = HOOKS.plainParent;
        HOOKS.plainParent = function (n, ev) { return PARENT.has(n) ? PARENT.get(n) : before ? before(n, ev) : null; };
    }
    function st(self, C) {
        var s = S.get(self);
        if (!s || (C && !(self instanceof C))) throw new TypeError('Illegal invocation');
        return s;
    }
    function iface(name, parent, fn) {
        var C = fn || function () { throw new TypeError('Illegal constructor'); };
        defineProp(C, 'name', { value: name });
        if (parent) Object.setPrototypeOf(C.prototype, parent.prototype);
        defineProp(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
        defineProp(g, name, { value: C, writable: true, configurable: true, enumerable: false });
        return C;
    }
    function make(C, state, eventTarget) {
        var o = eventTarget ? Reflect.construct(EventTarget, [], C) : objCreate(C.prototype);
        S.set(o, state);
        return o;
    }
    function getter(C, name, fn) {
        defineProp(C.prototype, name, { get: fn, enumerable: true, configurable: true });
    }
    function method(C, name, fn) {
        defineProp(C.prototype, name, { value: fn, writable: true, enumerable: true, configurable: true });
    }
    function handlers(C, names) {
        names.forEach(function (type) {
            var slot = 'on' + type;
            defineProp(C.prototype, slot, {
                get: function () { var s = st(this); return (s.on && s.on[type]) || null; },
                set: function (f) {
                    var s = st(this), self = this;
                    s.on = s.on || {};
                    if (!s.wired || !s.wired[type]) {
                        s.wired = s.wired || {};
                        s.wired[type] = true;
                        EventTarget.prototype.addEventListener.call(self, type, function (e) {
                            var h = s.on[type];
                            if (typeof h === 'function') return h.call(self, e);
                        });
                    }
                    s.on[type] = typeof f === 'function' ? f : null;
                },
                enumerable: true, configurable: true
            });
        });
    }
    function fire(target, type, opts, extra) {
        var e = new Event(type, opts || {});
        if (extra) Object.keys(extra).forEach(function (k) { defineProp(e, k, { value: extra[k], enumerable: true, configurable: true }); });
        if (extra && extra.__proto) { Object.setPrototypeOf(e, extra.__proto); delete e.__proto; }
        return target.dispatchEvent(e);
    }
    function versionEvent(target, type, oldVersion, newVersion) {
        var e = new Event(type);
        Object.setPrototypeOf(e, IDBVersionChangeEvent.prototype);
        defineProp(e, 'oldVersion', { value: oldVersion, enumerable: true, configurable: true });
        defineProp(e, 'newVersion', { value: newVersion, enumerable: true, configurable: true });
        return target.dispatchEvent(e);
    }

    function StringList(names) {
        var list = objCreate(DOMStringList.prototype);
        names = names.slice().sort(function (a, b) { return a < b ? -1 : a > b ? 1 : 0; });
        for (var i = 0; i < names.length; i++) defineProp(list, i, { value: names[i], enumerable: true });
        S.set(list, { names: names });
        return list;
    }
    var DOMStringList = g.DOMStringList || iface('DOMStringList', null);
    if (!Object.getOwnPropertyDescriptor(DOMStringList.prototype, 'contains')) {
        getter(DOMStringList, 'length', function () { return st(this).names.length; });
        method(DOMStringList, 'item', function (i) { var n = st(this).names[i >>> 0]; return n === undefined ? null : n; });
        method(DOMStringList, 'contains', function (s) { return st(this).names.indexOf(String(s)) >= 0; });
        defineProp(DOMStringList.prototype, Symbol.iterator, { value: function () { return st(this).names.slice()[Symbol.iterator](); }, configurable: true });
    }

    var IDBVersionChangeEvent = iface('IDBVersionChangeEvent', Event, function IDBVersionChangeEvent(type, init) {
        if (!new.target) throw new TypeError("Failed to construct 'IDBVersionChangeEvent': Please use the 'new' operator.");
        if (arguments.length < 1) throw new TypeError("Failed to construct 'IDBVersionChangeEvent': 1 argument required, but only 0 present.");
        var e = new Event(type, init);
        Object.setPrototypeOf(e, new.target.prototype);
        defineProp(e, 'oldVersion', { value: init && init.oldVersion !== undefined ? Number(init.oldVersion) : 0, enumerable: true, configurable: true });
        defineProp(e, 'newVersion', { value: init && init.newVersion !== undefined && init.newVersion !== null ? Number(init.newVersion) : null, enumerable: true, configurable: true });
        return e;
    });

    // ---- IDBKeyRange.
    var IDBKeyRange = iface('IDBKeyRange', null);
    function makeRange(lower, upper, lo, uo) {
        if (lower && upper) {
            var c = cmpKeys(lower, upper);
            if (c > 0 || (c === 0 && (lo || uo))) throw dex('DataError', 'The lower key is greater than the upper key.');
        }
        return make(IDBKeyRange, { l: lower, u: upper, lo: !!lo, uo: !!uo });
    }
    defineProp(IDBKeyRange, 'only', { value: function only(v) { var k = mustKey(v); return makeRange(k, k, false, false); }, writable: true, configurable: true });
    defineProp(IDBKeyRange, 'lowerBound', { value: function lowerBound(v, open) { return makeRange(mustKey(v), null, open, false); }, writable: true, configurable: true });
    defineProp(IDBKeyRange, 'upperBound', { value: function upperBound(v, open) { return makeRange(null, mustKey(v), false, open); }, writable: true, configurable: true });
    defineProp(IDBKeyRange, 'bound', { value: function bound(a, b, lo, uo) { return makeRange(mustKey(a), mustKey(b), lo, uo); }, writable: true, configurable: true });
    getter(IDBKeyRange, 'lower', function () { var s = st(this, IDBKeyRange); return s.l ? fromKey(s.l) : undefined; });
    getter(IDBKeyRange, 'upper', function () { var s = st(this, IDBKeyRange); return s.u ? fromKey(s.u) : undefined; });
    getter(IDBKeyRange, 'lowerOpen', function () { return st(this, IDBKeyRange).lo; });
    getter(IDBKeyRange, 'upperOpen', function () { return st(this, IDBKeyRange).uo; });
    function inRange(r, k) {
        if (r.l) { var a = cmpKeys(k, r.l); if (a < 0 || (a === 0 && r.lo)) return false; }
        if (r.u) { var b = cmpKeys(k, r.u); if (b > 0 || (b === 0 && r.uo)) return false; }
        return true;
    }
    method(IDBKeyRange, 'includes', function includes(v) { return inRange(st(this, IDBKeyRange), mustKey(v)); });
    // A query argument as a wire range: null for "everything" (when allowed).
    function toRange(q, nullOk) {
        if (q === undefined || q === null) {
            if (nullOk) return null;
            throw dex('DataError', 'No key or key range specified.');
        }
        if (q instanceof IDBKeyRange) { var s = st(q); return { l: s.l, u: s.u, lo: s.lo, uo: s.uo }; }
        var k = mustKey(q);
        return { l: k, u: k, lo: false, uo: false };
    }

    // ---- Requests.
    var IDBRequest = iface('IDBRequest', EventTarget);
    var IDBOpenDBRequest = iface('IDBOpenDBRequest', IDBRequest);
    function newRequest(C, source, txn) {
        var r = make(C || IDBRequest, { ready: 'pending', result: undefined, error: null, source: source || null, txn: txn || null }, true);
        if (txn) PARENT.set(r, txn.obj);
        return r;
    }
    getter(IDBRequest, 'result', function () {
        var s = st(this);
        if (s.ready !== 'done') throw dex('InvalidStateError', 'The request has not finished.');
        return s.result;
    });
    getter(IDBRequest, 'error', function () {
        var s = st(this);
        if (s.ready !== 'done') throw dex('InvalidStateError', 'The request has not finished.');
        return s.error;
    });
    getter(IDBRequest, 'source', function () { return st(this).source; });
    getter(IDBRequest, 'transaction', function () { var t = st(this).txn; return t ? t.obj : null; });
    getter(IDBRequest, 'readyState', function () { return st(this).ready; });
    handlers(IDBRequest, ['success', 'error']);
    handlers(IDBOpenDBRequest, ['blocked', 'upgradeneeded']);

    // ---- Transactions.
    var IDBTransaction = iface('IDBTransaction', EventTarget);
    var waiting = [];
    function newTxn(D, id, mode, scope, started) {
        var T = { id: id, db: D, mode: mode, scope: scope, state: 'active', started: !!started, queue: [], busy: false,
            error: null, stores: {}, finished: false, commitRequested: false };
        T.obj = make(IDBTransaction, T, true);
        PARENT.set(T.obj, D.obj);
        D.txns.push(T);
        task(function () { if (T.state === 'active') T.state = 'inactive'; pump(T); });
        if (!T.started) { waiting.push(T); tryStart(); }
        return T;
    }
    var polling = false;
    function tryStart() {
        for (var i = 0; i < waiting.length; i++) {
            var T = waiting[i];
            if (T.finished) { waiting.splice(i--, 1); continue; }
            var a = call('start', { txn: T.id });
            if (a.e) { waiting.splice(i--, 1); abortTxn(T, fail(a)); continue; }
            if (a.running) { waiting.splice(i--, 1); T.started = true; pumpLater(T); }
        }
        if (waiting.length && !polling) {
            polling = true;
            setTimeout_(function () { polling = false; tryStart(); }, 4);
        }
    }
    function pumpLater(T) { task(function () { pump(T); }); }
    function deactivateSoon(T) { micro(function () { micro(function () { if (T.state === 'active') T.state = 'inactive'; pump(T); }); }); }
    // Run the next request, or commit when nothing is left and no script can add one.
    function pump(T) {
        if (T.finished || !T.started || T.busy) return;
        if (T.queue.length) {
            var R = T.queue.shift();
            T.busy = true;
            var out;
            try { out = R.run(); } catch (e) { out = { error: e instanceof DOMException ? e : dex('UnknownError', String(e)) }; }
            task(function () {
                T.busy = false;
                if (T.finished) return;
                deliver(T, R, out);
                pump(T);
            });
            return;
        }
        if (T.state !== 'active' || T.commitRequested) commitTxn(T);
    }
    function deliver(T, R, out) {
        if (R.internal) {
            if (out.error) abortTxn(T, out.error);
            return;
        }
        var s = st(R.req);
        s.ready = 'done';
        if (R.after) R.after(out);
        T.state = 'active';
        if (out.error) {
            s.result = undefined;
            s.error = out.error;
            var go = fire(R.req, 'error', { bubbles: true, cancelable: true });
            T.state = 'inactive';
            if (go && !T.finished) { abortTxn(T, out.error); return; }
        } else {
            s.result = out.result;
            s.error = null;
            fire(R.req, 'success');
        }
        if (T.state !== 'finished') deactivateSoon(T);
    }
    function queue(T, req, run, after) {
        if (req) { var s = st(req); s.ready = 'pending'; }
        T.queue.push({ req: req, run: run, after: after });
        if (!T.busy) pumpLater(T);
        return req;
    }
    function commitTxn(T) {
        if (T.finished) return;
        T.finished = true;
        T.state = 'finished';
        var a = call('commit', { txn: T.id });
        if (a.e) { T.finished = false; abortTxn(T, fail(a)); return; }
        removeTxn(T);
        task(function () {
            fire(T.obj, 'complete');
            if (T.onDone) T.onDone(true);
            closeIfDone(T.db);
            tryStart();
        });
    }
    function abortTxn(T, error) {
        if (T.finished && T.state === 'finished' && T.aborted) return;
        T.finished = true;
        T.aborted = true;
        T.state = 'finished';
        T.error = error || null;
        call('abort', { txn: T.id });
        removeTxn(T);
        if (T.mode === 'versionchange') restoreSchema(T);
        var pending = T.queue;
        T.queue = [];
        task(function () {
            pending.forEach(function (R) {
                if (!R.req) return;
                var s = st(R.req);
                s.ready = 'done';
                s.result = undefined;
                s.error = dex('AbortError', 'The transaction was aborted, so the request cannot be fulfilled.');
                fire(R.req, 'error', { bubbles: true, cancelable: true });
            });
            fire(T.obj, 'abort', { bubbles: true });
            if (T.onDone) T.onDone(false);
            closeIfDone(T.db);
            tryStart();
        });
    }
    function removeTxn(T) {
        var i = T.db.txns.indexOf(T);
        if (i >= 0) T.db.txns.splice(i, 1);
    }
    function live(T) {
        if (T.state !== 'active') throw dex('TransactionInactiveError', 'The transaction is not active.');
    }
    getter(IDBTransaction, 'objectStoreNames', function () {
        var T = st(this);
        if (T.mode === 'versionchange') return StringList(Object.keys(T.db.stores));
        return StringList(T.scope);
    });
    getter(IDBTransaction, 'mode', function () { return st(this).mode; });
    getter(IDBTransaction, 'durability', function () { return st(this).durability || 'default'; });
    getter(IDBTransaction, 'db', function () { return st(this).db.obj; });
    getter(IDBTransaction, 'error', function () { return st(this).error; });
    method(IDBTransaction, 'objectStore', function objectStore(name) {
        var T = st(this, IDBTransaction);
        if (arguments.length < 1) throw new TypeError("Failed to execute 'objectStore' on 'IDBTransaction': 1 argument required, but only 0 present.");
        name = String(name);
        if (T.finished) throw dex('InvalidStateError', 'The transaction has finished.');
        var meta = T.db.stores[name];
        if (!meta || (T.mode !== 'versionchange' && T.scope.indexOf(name) < 0)) throw dex('NotFoundError', 'The specified object store was not found.');
        return storeObject(T, meta);
    });
    method(IDBTransaction, 'abort', function abort() {
        var T = st(this, IDBTransaction);
        if (T.finished) throw dex('InvalidStateError', 'The transaction has finished.');
        abortTxn(T, null);
    });
    method(IDBTransaction, 'commit', function commit() {
        var T = st(this, IDBTransaction);
        if (T.finished) throw dex('InvalidStateError', 'The transaction has finished.');
        live(T);
        T.commitRequested = true;
        T.state = 'inactive';
        pumpLater(T);
    });
    handlers(IDBTransaction, ['abort', 'complete', 'error']);

    // ---- Connections.
    var IDBDatabase = iface('IDBDatabase', EventTarget);
    var connections = {};
    function schemaOf(answer) {
        var stores = {};
        (answer.stores || []).forEach(function (s) {
            var meta = { id: s.id, name: dec(s.name), keyPath: s.keyPath === null || s.keyPath === undefined ? null : jsonParse(dec(s.keyPath)),
                autoIncrement: !!s.autoIncrement, indexes: {}, deleted: false };
            (s.indexes || []).forEach(function (i) {
                meta.indexes[dec(i.name)] = { id: i.id, name: dec(i.name), keyPath: jsonParse(dec(i.keyPath)), unique: !!i.unique, multiEntry: !!i.multiEntry, store: meta, deleted: false };
            });
            stores[meta.name] = meta;
        });
        return stores;
    }
    function newDb(conn, name, version, stores) {
        var D = { conn: conn, name: name, version: version, stores: stores, txns: [], closePending: false, closed: false };
        D.obj = make(IDBDatabase, D, true);
        connections[conn] = D;
        return D;
    }
    function closeIfDone(D) {
        if (D.closePending && !D.closed && D.txns.length === 0) {
            D.closed = true;
            delete connections[D.conn];
            call('close', { conn: D.conn });
        }
    }
    getter(IDBDatabase, 'name', function () { return st(this).name; });
    getter(IDBDatabase, 'version', function () { return st(this).version; });
    getter(IDBDatabase, 'objectStoreNames', function () { return StringList(Object.keys(st(this).stores)); });
    function upgradeTxn(D) {
        for (var i = 0; i < D.txns.length; i++) if (D.txns[i].mode === 'versionchange') return D.txns[i];
        return null;
    }
    function inUpgrade(D, what) {
        var T = upgradeTxn(D);
        if (!T) throw dex('InvalidStateError', "Failed to execute '" + what + "' on 'IDBDatabase': The database is not running a version change transaction.");
        live(T);
        return T;
    }
    method(IDBDatabase, 'createObjectStore', function createObjectStore(name, options) {
        var D = st(this, IDBDatabase);
        if (arguments.length < 1) throw new TypeError("Failed to execute 'createObjectStore' on 'IDBDatabase': 1 argument required, but only 0 present.");
        name = String(name);
        var T = inUpgrade(D, 'createObjectStore');
        options = options || {};
        var kp = normKeyPath(options.keyPath === undefined ? null : options.keyPath);
        var auto = !!options.autoIncrement;
        if (D.stores[name]) throw dex('ConstraintError', 'An object store with the specified name already exists.');
        if (auto && (kp === '' || isArray(kp))) throw dex('InvalidAccessError', 'The autoIncrement option was set but the keyPath option was empty or an array.');
        var a = call('createStore', { txn: T.id, name: enc(name), keyPath: kp === null ? null : enc(jsonStringify(kp)), autoIncrement: auto });
        if (a.e) throw fail(a);
        var meta = { id: a.id, name: name, keyPath: kp, autoIncrement: auto, indexes: {}, deleted: false };
        D.stores[name] = meta;
        return storeObject(T, meta);
    });
    method(IDBDatabase, 'deleteObjectStore', function deleteObjectStore(name) {
        var D = st(this, IDBDatabase);
        if (arguments.length < 1) throw new TypeError("Failed to execute 'deleteObjectStore' on 'IDBDatabase': 1 argument required, but only 0 present.");
        name = String(name);
        var T = inUpgrade(D, 'deleteObjectStore');
        var meta = D.stores[name];
        if (!meta) throw dex('NotFoundError', 'The specified object store was not found.');
        var a = call('deleteStore', { txn: T.id, store: meta.id });
        if (a.e) throw fail(a);
        meta.deleted = true;
        Object.keys(meta.indexes).forEach(function (n) { meta.indexes[n].deleted = true; });
        delete D.stores[name];
    });
    method(IDBDatabase, 'transaction', function transaction(names, mode, options) {
        var D = st(this, IDBDatabase);
        if (arguments.length < 1) throw new TypeError("Failed to execute 'transaction' on 'IDBDatabase': 1 argument required, but only 0 present.");
        if (upgradeTxn(D) && !upgradeTxn(D).finished) throw dex('InvalidStateError', 'A version change transaction is running.');
        if (D.closePending) throw dex('InvalidStateError', 'The database connection is closing.');
        var list = typeof names === 'string' ? [names] : (names && typeof names[Symbol.iterator] === 'function' ? Array.from(names, String) : [String(names)]);
        var scope = [];
        list.forEach(function (n) {
            if (!D.stores[n]) throw dex('NotFoundError', 'One of the specified object stores was not found.');
            if (scope.indexOf(n) < 0) scope.push(n);
        });
        if (mode === undefined) mode = 'readonly';
        mode = String(mode);
        if (mode !== 'readonly' && mode !== 'readwrite') throw new TypeError("Failed to execute 'transaction' on 'IDBDatabase': The provided value '" + mode + "' is not a valid enum value of type IDBTransactionMode.");
        if (scope.length === 0) throw dex('InvalidAccessError', 'The storeNames parameter was empty.');
        var a = call('txn', { conn: D.conn, mode: mode, scope: scope.map(enc) });
        if (a.e) throw fail(a);
        var T = newTxn(D, a.txn, mode, scope.sort(), false);
        if (options && options.durability) T.durability = String(options.durability);
        return T.obj;
    });
    method(IDBDatabase, 'close', function close() {
        var D = st(this, IDBDatabase);
        D.closePending = true;
        closeIfDone(D);
    });
    handlers(IDBDatabase, ['abort', 'close', 'error', 'versionchange']);

    // ---- Object stores and indexes.
    var IDBObjectStore = iface('IDBObjectStore', null);
    var IDBIndex = iface('IDBIndex', null);
    function storeObject(T, meta) {
        if (T.stores[meta.name] && st(T.stores[meta.name]).meta === meta) return T.stores[meta.name];
        var o = make(IDBObjectStore, { T: T, meta: meta, indexObjs: {} });
        T.stores[meta.name] = o;
        return o;
    }
    function storeOk(s, write) {
        if (s.meta.deleted) throw dex('InvalidStateError', 'The object store has been deleted.');
        if (s.T.finished || s.T.state !== 'active') throw dex('TransactionInactiveError', 'The transaction is not active.');
        if (write && s.T.mode === 'readonly') throw dex('ReadOnlyError', 'The transaction is read-only.');
    }
    getter(IDBObjectStore, 'name', function () { return st(this).meta.name; });
    defineProp(IDBObjectStore.prototype, 'name', {
        get: function () { return st(this).meta.name; },
        set: function (name) {
            var s = st(this, IDBObjectStore);
            name = String(name);
            if (s.T.mode !== 'versionchange') throw dex('InvalidStateError', 'Not in a version change transaction.');
            storeOk(s, true);
            if (name === s.meta.name) return;
            var D = s.T.db;
            if (D.stores[name]) throw dex('ConstraintError', 'An object store with the specified name already exists.');
            var a = call('renameStore', { txn: s.T.id, store: s.meta.id, name: enc(name) });
            if (a.e) throw fail(a);
            delete D.stores[s.meta.name];
            delete s.T.stores[s.meta.name];
            s.meta.name = name;
            D.stores[name] = s.meta;
            s.T.stores[name] = this;
        },
        enumerable: true, configurable: true
    });
    getter(IDBObjectStore, 'keyPath', function () { var kp = st(this).meta.keyPath; return isArray(kp) ? kp.slice() : kp; });
    getter(IDBObjectStore, 'indexNames', function () { return StringList(Object.keys(st(this).meta.indexes)); });
    getter(IDBObjectStore, 'transaction', function () { return st(this).T.obj; });
    getter(IDBObjectStore, 'autoIncrement', function () { return st(this).meta.autoIncrement; });
    function clone(value) {
        var text = sc.serialize(value, undefined, 'IDBObjectStore');
        return { text: text, copy: sc.deserialize(text) };
    }
    function store(self, noOverwrite, value, key, keyGiven) {
        var s = st(self, IDBObjectStore), meta = s.meta, T = s.T;
        storeOk(s, true);
        var wire = null;
        if (meta.keyPath !== null && keyGiven) throw dex('DataError', 'The object store uses in-line keys and the key parameter was provided.');
        if (meta.keyPath === null && !keyGiven && !meta.autoIncrement) throw dex('DataError', 'The object store uses out-of-line keys and has no key generator and the key parameter was not provided.');
        if (keyGiven) wire = mustKey(key);
        var c = clone(value);
        if (meta.keyPath !== null) {
            wire = keyAt(c.copy, meta.keyPath, false);
            if (wire === null) {
                var evaluated = isArray(meta.keyPath) ? NONE : evalPath(c.copy, meta.keyPath);
                if (!meta.autoIncrement || evaluated !== NONE) throw dex('DataError', 'Evaluating the object store\'s key path did not yield a value.');
                if (!canInject(c.copy, meta.keyPath)) throw dex('DataError', 'A generated key could not be inserted into the value.');
            }
        }
        var req = newRequest(IDBRequest, self, T);
        return queue(T, req, function () {
            var k = wire, explicit = wire !== null, text = c.text;
            if (meta.deleted) return { error: dex('InvalidStateError', 'The object store has been deleted.') };
            if (k === null) {
                var a = call('nextKey', { txn: T.id, store: meta.id });
                if (a.e) return { error: fail(a) };
                k = ['n', String(a.key)];
                if (meta.keyPath !== null) { inject(c.copy, meta.keyPath, a.key); text = sc.serialize(c.copy); }
            }
            var put = call('put', { txn: T.id, store: meta.id, key: k, value: enc(text), indexKeys: indexKeysOf(meta, c.copy),
                noOverwrite: noOverwrite, bump: explicit && meta.autoIncrement && k[0] === 'n' });
            if (put.e) return { error: fail(put) };
            return { result: fromKey(k) };
        });
    }
    method(IDBObjectStore, 'put', function put(value, key) {
        if (arguments.length < 1) throw new TypeError("Failed to execute 'put' on 'IDBObjectStore': 1 argument required, but only 0 present.");
        return store(this, false, value, key, arguments.length > 1 && key !== undefined);
    });
    method(IDBObjectStore, 'add', function add(value, key) {
        if (arguments.length < 1) throw new TypeError("Failed to execute 'add' on 'IDBObjectStore': 1 argument required, but only 0 present.");
        return store(this, true, value, key, arguments.length > 1 && key !== undefined);
    });
    function value(text) { return sc.deserialize(dec(text)); }
    function storeRead(self, write, fn) {
        var s = st(self);
        storeOk(s, write);
        var req = newRequest(IDBRequest, self, s.T);
        return queue(s.T, req, function () {
            if (s.meta.deleted) return { error: dex('InvalidStateError', 'The object store has been deleted.') };
            return fn(s.T, s.meta);
        });
    }
    function answer(a, fn) { return a.e ? { error: fail(a) } : { result: fn(a) }; }
    function countArg(count) {
        if (count === undefined) return undefined;
        count = Number(count);
        if (!(count >= 0 && count <= 4294967295)) throw new TypeError('The count is out of range.');
        return Math.floor(count);
    }
    function getAllArgs(q, count) {
        // getAll(options) (IndexedDB 3): a dictionary with query, count, direction.
        if (q !== null && typeof q === 'object' && !(q instanceof IDBKeyRange) && toKey(q) === null && !isArray(q) && !isBufferSource(q) && !(q instanceof Date)) {
            return { range: toRange(q.query, true), count: countArg(q.count), dir: q.direction ? String(q.direction) : 'next' };
        }
        return { range: toRange(q, true), count: countArg(count), dir: 'next' };
    }
    method(IDBObjectStore, 'get', function get(q) {
        if (arguments.length < 1) throw new TypeError("Failed to execute 'get' on 'IDBObjectStore': 1 argument required, but only 0 present.");
        var range = toRange(q, false);
        return storeRead(this, false, function (T, meta) {
            return answer(call('get', { txn: T.id, store: meta.id, range: range }), function (a) { return a.v === undefined ? undefined : value(a.v); });
        });
    });
    method(IDBObjectStore, 'getKey', function getKey(q) {
        if (arguments.length < 1) throw new TypeError("Failed to execute 'getKey' on 'IDBObjectStore': 1 argument required, but only 0 present.");
        var range = toRange(q, false);
        return storeRead(this, false, function (T, meta) {
            return answer(call('get', { txn: T.id, store: meta.id, range: range }), function (a) { return a.k ? fromKey(a.k) : undefined; });
        });
    });
    function getAllOf(keys) {
        return function (q, count) {
            var args = getAllArgs(q, count);
            return storeRead(this, false, function (T, meta) {
                return answer(call('getAll', { txn: T.id, store: meta.id, range: args.range, count: args.count, dir: args.dir }), function (a) {
                    return a.r.map(function (row) { return keys ? fromKey(row[0]) : value(row[1]); });
                });
            });
        };
    }
    method(IDBObjectStore, 'getAll', getAllOf(false));
    method(IDBObjectStore, 'getAllKeys', getAllOf(true));
    method(IDBObjectStore, 'count', function count(q) {
        var range = toRange(q, true);
        return storeRead(this, false, function (T, meta) {
            return answer(call('count', { txn: T.id, store: meta.id, range: range }), function (a) { return a.n; });
        });
    });
    method(IDBObjectStore, 'delete', function delete_(q) {
        if (arguments.length < 1) throw new TypeError("Failed to execute 'delete' on 'IDBObjectStore': 1 argument required, but only 0 present.");
        var s = st(this, IDBObjectStore);
        storeOk(s, true);
        var range = toRange(q, false);
        return storeRead(this, true, function (T, meta) {
            return answer(call('delete', { txn: T.id, store: meta.id, range: range }), function () { return undefined; });
        });
    });
    method(IDBObjectStore, 'clear', function clear() {
        return storeRead(this, true, function (T, meta) {
            return answer(call('clear', { txn: T.id, store: meta.id }), function () { return undefined; });
        });
    });
    method(IDBObjectStore, 'index', function index(name) {
        var s = st(this, IDBObjectStore);
        if (arguments.length < 1) throw new TypeError("Failed to execute 'index' on 'IDBObjectStore': 1 argument required, but only 0 present.");
        name = String(name);
        if (s.meta.deleted) throw dex('InvalidStateError', 'The object store has been deleted.');
        if (s.T.finished) throw dex('InvalidStateError', 'The transaction has finished.');
        var ix = s.meta.indexes[name];
        if (!ix) throw dex('NotFoundError', 'The specified index was not found.');
        if (s.indexObjs[name] && st(s.indexObjs[name]).ix === ix) return s.indexObjs[name];
        var o = make(IDBIndex, { ix: ix, store: this, T: s.T });
        s.indexObjs[name] = o;
        return o;
    });
    method(IDBObjectStore, 'createIndex', function createIndex(name, keyPath, options) {
        var s = st(this, IDBObjectStore), T = s.T, meta = s.meta;
        if (arguments.length < 2) throw new TypeError("Failed to execute 'createIndex' on 'IDBObjectStore': 2 arguments required, but only " + arguments.length + ' present.');
        name = String(name);
        if (T.mode !== 'versionchange') throw dex('InvalidStateError', 'Not in a version change transaction.');
        if (meta.deleted) throw dex('InvalidStateError', 'The object store has been deleted.');
        live(T);
        if (meta.indexes[name]) throw dex('ConstraintError', 'An index with the specified name already exists.');
        var kp = normKeyPath(keyPath);
        options = options || {};
        var unique = !!options.unique, multi = !!options.multiEntry;
        if (multi && isArray(kp)) throw dex('InvalidAccessError', 'The keyPath argument was an array and the multiEntry option is true.');
        var a = call('createIndex', { txn: T.id, store: meta.id, name: enc(name), keyPath: enc(jsonStringify(kp)), unique: unique, multiEntry: multi });
        if (a.e) throw fail(a);
        var ix = { id: a.id, name: name, keyPath: kp, unique: unique, multiEntry: multi, store: meta, deleted: false };
        meta.indexes[name] = ix;
        // Fill it from the records already stored, in order with the transaction's requests.
        T.queue.push({ internal: true, run: function () {
            if (ix.deleted) return {};
            var all = call('getAll', { txn: T.id, store: meta.id, range: null });
            if (all.e) return { error: fail(all) };
            var entries = [];
            all.r.forEach(function (row) {
                var k = keyAt(value(row[1]), kp, multi);
                if (k === null) return;
                (k[0] === 'multi' ? k[1] : [k]).forEach(function (one) { entries.push([one, row[0]]); });
            });
            var added = call('addIndexEntries', { txn: T.id, index: ix.id, entries: entries });
            return added.e ? { error: fail(added) } : {};
        } });
        if (!T.busy) pumpLater(T);
        return this.index(name);
    });
    method(IDBObjectStore, 'deleteIndex', function deleteIndex(name) {
        var s = st(this, IDBObjectStore), T = s.T;
        name = String(name);
        if (T.mode !== 'versionchange') throw dex('InvalidStateError', 'Not in a version change transaction.');
        if (s.meta.deleted) throw dex('InvalidStateError', 'The object store has been deleted.');
        live(T);
        var ix = s.meta.indexes[name];
        if (!ix) throw dex('NotFoundError', 'The specified index was not found.');
        var a = call('deleteIndex', { txn: T.id, index: ix.id });
        if (a.e) throw fail(a);
        ix.deleted = true;
        delete s.meta.indexes[name];
        delete s.indexObjs[name];
    });

    function indexOk(s) {
        if (s.ix.deleted || s.ix.store.deleted) throw dex('InvalidStateError', 'The index or its object store has been deleted.');
        if (s.T.finished || s.T.state !== 'active') throw dex('TransactionInactiveError', 'The transaction is not active.');
    }
    defineProp(IDBIndex.prototype, 'name', {
        get: function () { return st(this).ix.name; },
        set: function (name) {
            var s = st(this, IDBIndex);
            name = String(name);
            if (s.T.mode !== 'versionchange') throw dex('InvalidStateError', 'Not in a version change transaction.');
            indexOk(s);
            if (name === s.ix.name) return;
            var meta = s.ix.store;
            if (meta.indexes[name]) throw dex('ConstraintError', 'An index with the specified name already exists.');
            var a = call('renameIndex', { txn: s.T.id, index: s.ix.id, name: enc(name) });
            if (a.e) throw fail(a);
            delete meta.indexes[s.ix.name];
            var objs = st(s.store).indexObjs;
            delete objs[s.ix.name];
            s.ix.name = name;
            meta.indexes[name] = s.ix;
            objs[name] = this;
        },
        enumerable: true, configurable: true
    });
    getter(IDBIndex, 'objectStore', function () { return st(this).store; });
    getter(IDBIndex, 'keyPath', function () { var kp = st(this).ix.keyPath; return isArray(kp) ? kp.slice() : kp; });
    getter(IDBIndex, 'multiEntry', function () { return st(this).ix.multiEntry; });
    getter(IDBIndex, 'unique', function () { return st(this).ix.unique; });
    function indexRead(self, fn) {
        var s = st(self, IDBIndex);
        indexOk(s);
        var req = newRequest(IDBRequest, self, s.T);
        return queue(s.T, req, function () {
            if (s.ix.deleted) return { error: dex('InvalidStateError', 'The index has been deleted.') };
            return fn(s.T, s.ix);
        });
    }
    method(IDBIndex, 'get', function get(q) {
        var range = toRange(q, false);
        return indexRead(this, function (T, ix) {
            return answer(call('iget', { txn: T.id, index: ix.id, range: range }), function (a) { return a.v === undefined ? undefined : value(a.v); });
        });
    });
    method(IDBIndex, 'getKey', function getKey(q) {
        var range = toRange(q, false);
        return indexRead(this, function (T, ix) {
            return answer(call('iget', { txn: T.id, index: ix.id, range: range }), function (a) { return a.p ? fromKey(a.p) : undefined; });
        });
    });
    function indexAllOf(keys) {
        return function (q, count) {
            var args = getAllArgs(q, count);
            return indexRead(this, function (T, ix) {
                return answer(call('igetAll', { txn: T.id, index: ix.id, range: args.range, count: args.count, dir: args.dir }), function (a) {
                    return a.r.map(function (row) { return keys ? fromKey(row[1]) : value(row[2]); });
                });
            });
        };
    }
    method(IDBIndex, 'getAll', indexAllOf(false));
    method(IDBIndex, 'getAllKeys', indexAllOf(true));
    method(IDBIndex, 'count', function count(q) {
        var range = toRange(q, true);
        return indexRead(this, function (T, ix) {
            return answer(call('icount', { txn: T.id, index: ix.id, range: range }), function (a) { return a.n; });
        });
    });

    // ---- Cursors.
    var IDBCursor = iface('IDBCursor', null);
    var IDBCursorWithValue = iface('IDBCursorWithValue', IDBCursor);
    var DIRECTIONS = ['next', 'nextunique', 'prev', 'prevunique'];
    function openCursor(self, isIndex, withValue, q, dir) {
        var s = st(self);
        if (isIndex) indexOk(s); else storeOk(s, false);
        var range = toRange(q, true);
        dir = dir === undefined ? 'next' : String(dir);
        if (DIRECTIONS.indexOf(dir) < 0) throw new TypeError("The provided value '" + dir + "' is not a valid enum value of type IDBCursorDirection.");
        var req = newRequest(IDBRequest, self, s.T);
        var C = { source: self, isIndex: isIndex, withValue: withValue, range: range, dir: dir, T: s.T, req: req,
            key: undefined, primary: undefined, value: undefined, gotValue: false, done: false,
            target: isIndex ? s.ix : s.meta };
        C.obj = make(withValue ? IDBCursorWithValue : IDBCursor, C);
        queue(s.T, req, function () { return step(C, null, 1); }, function (out) { settle(C, out); });
        return req;
    }
    // Move: `pos` is where the walk resumes from (null: the range's start), `n` records on.
    function step(C, pos, n, range) {
        var args = { txn: C.T.id, range: range || C.range, dir: C.dir, count: n };
        if (C.isIndex) { args.index = C.target.id; if (pos) { args.after = pos[0]; args.afterP = pos[1]; } }
        else { args.store = C.target.id; if (pos) args.after = pos[0]; }
        var a = call(C.isIndex ? 'istep' : 'step', args);
        if (a.e) return { error: fail(a) };
        if (!a.k) return { result: null, end: true };
        return { result: C.obj, rec: a };
    }
    function settle(C, out) {
        if (out.error) return;
        if (out.end) { C.done = true; C.key = C.primary = C.value = undefined; C.gotValue = false; return; }
        C.key = out.rec.k;
        C.primary = out.rec.p;
        C.value = C.withValue ? value(out.rec.v) : undefined;
        C.gotValue = true;
    }
    getter(IDBCursor, 'source', function () { return st(this).source; });
    getter(IDBCursor, 'direction', function () { return st(this).dir; });
    getter(IDBCursor, 'key', function () { var C = st(this); return C.key === undefined ? undefined : fromKey(C.key); });
    getter(IDBCursor, 'primaryKey', function () { var C = st(this); return C.primary === undefined ? undefined : fromKey(C.primary); });
    getter(IDBCursor, 'request', function () { return st(this).req; });
    getter(IDBCursorWithValue, 'value', function () { return st(this).value; });
    function cursorOk(C) {
        if (C.target.deleted || (C.isIndex && C.target.store.deleted)) throw dex('InvalidStateError', 'The cursor\'s source has been deleted.');
        if (C.T.finished || C.T.state !== 'active') throw dex('TransactionInactiveError', 'The transaction is not active.');
    }
    function again(C, run) {
        C.gotValue = false;
        queue(C.T, C.req, run, function (out) { settle(C, out); });
    }
    function forward(C) { return C.dir === 'next' || C.dir === 'nextunique'; }
    method(IDBCursor, 'advance', function advance(count) {
        var C = st(this, IDBCursor);
        count = Number(count);
        if (!(count >= 1 && count <= 4294967295) || count !== count) throw new TypeError("Failed to execute 'advance' on 'IDBCursor': A count argument with value 0 (zero) was supplied, must be greater than 0.");
        cursorOk(C);
        if (!C.gotValue) throw dex('InvalidStateError', 'The cursor is being iterated or has iterated past its end.');
        var pos = [C.key, C.primary];
        again(C, function () { return step(C, pos, Math.floor(count)); });
    });
    method(IDBCursor, 'continue', function continue_(key) {
        var C = st(this, IDBCursor);
        cursorOk(C);
        if (!C.gotValue) throw dex('InvalidStateError', 'The cursor is being iterated or has iterated past its end.');
        var pos = [C.key, C.primary];
        if (key === undefined) { again(C, function () { return step(C, pos, 1); }); return; }
        var k = mustKey(key), c = cmpKeys(k, C.key);
        if (forward(C) ? c <= 0 : c >= 0) throw dex('DataError', 'The parameter is less than or equal to this cursor\'s position.');
        var r = C.range || { l: null, u: null, lo: false, uo: false };
        var narrowed = forward(C) ? { l: k, lo: false, u: r.u, uo: r.uo } : { l: r.l, lo: r.lo, u: k, uo: false };
        again(C, function () { return step(C, null, 1, narrowed); });
    });
    method(IDBCursor, 'continuePrimaryKey', function continuePrimaryKey(key, primaryKey) {
        var C = st(this, IDBCursor);
        cursorOk(C);
        if (!C.isIndex) throw dex('InvalidAccessError', 'The cursor\'s source is not an index.');
        if (C.dir !== 'next' && C.dir !== 'prev') throw dex('InvalidAccessError', 'The cursor\'s direction is not "next" or "prev".');
        if (!C.gotValue) throw dex('InvalidStateError', 'The cursor is being iterated or has iterated past its end.');
        var k = mustKey(key), p = mustKey(primaryKey), c = cmpKeys(k, C.key);
        var fwd = forward(C);
        if ((fwd && (c < 0 || (c === 0 && cmpKeys(p, C.primary) <= 0))) || (!fwd && (c > 0 || (c === 0 && cmpKeys(p, C.primary) >= 0)))) {
            throw dex('DataError', 'The parameters are not past this cursor\'s position.');
        }
        again(C, function () {
            // The first record at (key, >= primaryKey) going forward (<= going back), else on past key.
            var same = call('igetAll', { txn: C.T.id, index: C.target.id, range: { l: k, u: k, lo: false, uo: false }, dir: fwd ? 'next' : 'prev' });
            if (same.e) return { error: fail(same) };
            if (C.range && !inRange(C.range, k)) same.r = [];
            for (var i = 0; i < same.r.length; i++) {
                var d = cmpKeys(same.r[i][1], p);
                if (fwd ? d >= 0 : d <= 0) return { result: C.obj, rec: { k: same.r[i][0], p: same.r[i][1], v: same.r[i][2] } };
            }
            var r = C.range || { l: null, u: null, lo: false, uo: false };
            return step(C, null, 1, fwd ? { l: k, lo: true, u: r.u, uo: r.uo } : { l: r.l, lo: r.lo, u: k, uo: true });
        });
    });
    method(IDBCursor, 'update', function update(v) {
        var C = st(this, IDBCursor);
        cursorOk(C);
        if (C.T.mode === 'readonly') throw dex('ReadOnlyError', 'The transaction is read-only.');
        if (!C.gotValue || !C.withValue) throw dex('InvalidStateError', 'The cursor is being iterated or has iterated past its end.');
        var meta = C.isIndex ? C.target.store : C.target;
        var storeObj = storeObject(C.T, meta);
        if (meta.keyPath !== null) {
            var copy = clone(v).copy, k = keyAt(copy, meta.keyPath, false);
            if (k === null || cmpKeys(k, C.primary) !== 0) throw dex('DataError', 'The effective object store of this cursor uses in-line keys and evaluating the key path of the value parameter results in a different value than the cursor\'s effective key.');
            var req = store(storeObj, false, v, undefined, false);
            st(req).source = this;
            return req;
        }
        var r2 = store(storeObj, false, v, fromKey(C.primary), true);
        st(r2).source = this;
        return r2;
    });
    method(IDBCursor, 'delete', function delete_() {
        var C = st(this, IDBCursor);
        cursorOk(C);
        if (C.T.mode === 'readonly') throw dex('ReadOnlyError', 'The transaction is read-only.');
        if (!C.gotValue || !C.withValue) throw dex('InvalidStateError', 'The cursor is being iterated or has iterated past its end.');
        var meta = C.isIndex ? C.target.store : C.target, primary = C.primary;
        var req = newRequest(IDBRequest, this, C.T);
        return queue(C.T, req, function () {
            return answer(call('delete', { txn: C.T.id, store: meta.id, range: { l: primary, u: primary, lo: false, uo: false } }), function () { return undefined; });
        });
    });
    method(IDBObjectStore, 'openCursor', function openCursor_(q, dir) { return openCursor(this, false, true, q, dir); });
    method(IDBObjectStore, 'openKeyCursor', function openKeyCursor(q, dir) { return openCursor(this, false, false, q, dir); });
    method(IDBIndex, 'openCursor', function openCursor_(q, dir) { return openCursor(this, true, true, q, dir); });
    method(IDBIndex, 'openKeyCursor', function openKeyCursor(q, dir) { return openCursor(this, true, false, q, dir); });

    // ---- The factory.
    var IDBFactory = iface('IDBFactory', null);
    function snapshot(D) {
        var copy = {};
        Object.keys(D.stores).forEach(function (n) {
            var m = D.stores[n], ix = {};
            Object.keys(m.indexes).forEach(function (i) { ix[i] = m.indexes[i]; });
            copy[n] = { meta: m, name: m.name, indexes: ix, deleted: m.deleted };
        });
        return copy;
    }
    function restoreSchema(T) {
        var D = T.db, snap = T.snapshot;
        if (!snap) return;
        // Stores made in the upgrade go; the others come back with their old names and indexes.
        Object.keys(D.stores).forEach(function (n) {
            var m = D.stores[n];
            var kept = Object.keys(snap).some(function (k) { return snap[k].meta === m; });
            if (!kept) { m.deleted = true; Object.keys(m.indexes).forEach(function (i) { m.indexes[i].deleted = true; }); }
        });
        D.stores = {};
        Object.keys(snap).forEach(function (n) {
            var e = snap[n];
            e.meta.name = e.name;
            e.meta.deleted = e.deleted;
            Object.keys(e.meta.indexes).forEach(function (i) { if (!e.indexes[i]) e.meta.indexes[i].deleted = true; });
            e.meta.indexes = e.indexes;
            Object.keys(e.indexes).forEach(function (i) { e.indexes[i].name = i; e.indexes[i].deleted = false; });
            D.stores[n] = e.meta;
        });
        D.version = T.oldVersion;
    }
    // Ask the other connections to close; `blocked` once if they have not by the next task.
    function sendVersionChange(state, blockers, oldVersion, newVersion) {
        blockers.forEach(function (conn) {
            var D = connections[conn];
            if (!D || D.closePending || state.sent[conn]) return;
            state.sent[conn] = true;
            versionEvent(D.obj, 'versionchange', oldVersion, newVersion);
        });
    }
    function runOpen(req, name, version) {
        var R = st(req), state = { sent: {}, blockedFired: false };
        function attempt() {
            var a = call('open', { name: enc(name), version: version === undefined ? null : version });
            if (a.e) return settleOpen(req, a);
            if (a.wait) return setTimeout_(attempt, 4);
            if (a.blocked) {
                sendVersionChange(state, a.blocked, a.old, a.version);
                return task(function () {
                    var b = call('open', { name: enc(name), version: version === undefined ? null : version, probe: true });
                    if (b.blocked && !state.blockedFired) {
                        var still = b.blocked.some(function (c) { return !connections[c] || !connections[c].closePending; });
                        if (still) { state.blockedFired = true; versionEvent(req, 'blocked', a.old, a.version); }
                    }
                    if (b.blocked) return setTimeout_(attempt, 4);
                    // `b` opened it: carry on with that answer.
                    finishOpen(req, name, b);
                });
            }
            finishOpen(req, name, a);
        }
        attempt();
    }
    function settleOpen(req, a) {
        var R = st(req);
        R.ready = 'done';
        R.result = undefined;
        R.error = fail(a);
        fire(req, 'error', { bubbles: true, cancelable: true });
    }
    function finishOpen(req, name, a) {
        if (a.e) return settleOpen(req, a);
        var R = st(req);
        var D = newDb(a.conn, name, a.version, schemaOf(a));
        if (a.txn === undefined) {
            R.ready = 'done';
            R.result = D.obj;
            fire(req, 'success');
            return;
        }
        D.version = a.version;
        var T = newTxn(D, a.txn, 'versionchange', Object.keys(D.stores), true);
        T.oldVersion = a.old;
        T.snapshot = snapshot(D);
        R.txn = T;
        R.ready = 'done';
        R.result = D.obj;
        PARENT.set(req, null);
        T.onDone = function (committed) {
            R.txn = null;
            if (committed && !D.closePending) {
                fire(req, 'success');
                return;
            }
            if (committed && D.closePending) {
                R.result = undefined;
                R.error = dex('AbortError', 'The connection was closed.');
                fire(req, 'error', { bubbles: true, cancelable: true });
                return;
            }
            D.closePending = true;
            closeIfDone(D);
            R.result = undefined;
            R.error = dex('AbortError', 'The upgrade transaction was aborted.');
            fire(req, 'error', { bubbles: true, cancelable: true });
        };
        T.state = 'active';
        versionEvent(req, 'upgradeneeded', a.old, a.version);
        deactivateSoon(T);
    }
    function versionArg(version) {
        if (version === undefined) return undefined;
        var n = Number(version);
        if (!(n >= 1) || n > 9007199254740991 || n !== n) throw new TypeError("Failed to execute 'open' on 'IDBFactory': Value is outside the 'unsigned long long' value range.");
        return Math.floor(n);
    }
    method(IDBFactory, 'open', function open(name, version) {
        st(this, IDBFactory);
        if (arguments.length < 1) throw new TypeError("Failed to execute 'open' on 'IDBFactory': 1 argument required, but only 0 present.");
        name = String(name);
        version = versionArg(version);
        var req = newRequest(IDBOpenDBRequest, null, null);
        task(function () { runOpen(req, name, version); });
        return req;
    });
    method(IDBFactory, 'deleteDatabase', function deleteDatabase(name) {
        st(this, IDBFactory);
        if (arguments.length < 1) throw new TypeError("Failed to execute 'deleteDatabase' on 'IDBFactory': 1 argument required, but only 0 present.");
        name = String(name);
        var req = newRequest(IDBOpenDBRequest, null, null), state = { sent: {}, blockedFired: false };
        function attempt() {
            var a = call('deleteDatabase', { name: enc(name) });
            if (a.e) return settleOpen(req, a);
            if (a.wait) return setTimeout_(attempt, 4);
            if (a.blocked) {
                sendVersionChange(state, a.blocked, 0, null);
                return task(function () {
                    var still = a.blocked.some(function (c) { return !connections[c] || !connections[c].closePending; });
                    if (still && !state.blockedFired) { state.blockedFired = true; versionEvent(req, 'blocked', 0, null); }
                    setTimeout_(attempt, 4);
                });
            }
            var R = st(req);
            R.ready = 'done';
            R.result = undefined;
            versionEvent(req, 'success', a.old, null);
        }
        task(attempt);
        return req;
    });
    method(IDBFactory, 'cmp', function cmp(a, b) {
        if (arguments.length < 2) throw new TypeError("Failed to execute 'cmp' on 'IDBFactory': 2 arguments required, but only " + arguments.length + ' present.');
        return cmpKeys(mustKey(a), mustKey(b));
    });
    method(IDBFactory, 'databases', function databases() {
        var a = call('databases', {});
        if (a.e) return Promise_.reject(fail(a));
        return Promise_.resolve(a.list.map(function (d) { return { name: dec(d.name), version: d.version }; }));
    });
    var factory = make(IDBFactory, {});
    defineProp(g, 'indexedDB', { get: function () { return factory; }, enumerable: true, configurable: true });
})(globalThis);
