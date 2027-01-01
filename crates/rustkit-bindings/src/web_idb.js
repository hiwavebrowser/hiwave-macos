// IndexedDB 3.0 (in-memory per-realm implementation over EventTarget + __rk.queueTask).
(function (g) {
    if (g.indexedDB !== undefined) return;
    var ET = typeof g.EventTarget === 'function' ? g.EventTarget : Object;
    var Ev = typeof g.Event === 'function' ? g.Event : function (t) { this.type = t; };
    var queueTask = (typeof __rk === 'object' && __rk && typeof __rk.queueTask === 'function')
        ? __rk.queueTask
        : function (fn) { return g.setTimeout(fn, 0); };

    function domErr(msg, name) {
        var D = g.DOMException;
        if (typeof D === 'function') return new D(msg, name);
        var e = new Error(msg); e.name = name; return e;
    }
    function tag(ctor, name) {
        Object.defineProperty(ctor.prototype, Symbol.toStringTag, { value: name, configurable: true });
    }
    function inherit(Sub, Super) {
        Sub.prototype = Object.create(Super.prototype);
        Sub.prototype.constructor = Sub;
    }
    function makeStringList(arr) {
        var list = arr.slice();
        list.contains = function (s) { return list.indexOf(String(s)) >= 0; };
        list.item = function (i) { return (i >= 0 && i < list.length) ? list[i] : null; };
        return list;
    }
    function keyRank(k) {
        if (typeof k === 'number') return 1;
        if (k instanceof Date) return 2;
        if (typeof k === 'string') return 3;
        if (k instanceof ArrayBuffer || ArrayBuffer.isView(k)) return 4;
        if (Array.isArray(k)) return 5;
        return 0;
    }
    function compareKeys(a, b) {
        var ra = keyRank(a), rb = keyRank(b);
        if (!ra || !rb) throw domErr('The parameter is not a valid key.', 'DataError');
        if (ra !== rb) return ra < rb ? -1 : 1;
        if (ra === 1) {
            if (isNaN(a) || isNaN(b)) throw domErr('The parameter is not a valid key.', 'DataError');
            return a < b ? -1 : a > b ? 1 : 0;
        }
        if (ra === 2) {
            var ta = a.getTime(), tb = b.getTime();
            if (isNaN(ta) || isNaN(tb)) throw domErr('The parameter is not a valid key.', 'DataError');
            return ta < tb ? -1 : ta > tb ? 1 : 0;
        }
        if (ra === 3) return a < b ? -1 : a > b ? 1 : 0;
        if (ra === 4) {
            var ba = a instanceof ArrayBuffer ? new Uint8Array(a) : new Uint8Array(a.buffer, a.byteOffset, a.byteLength);
            var bb = b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
            var n = Math.min(ba.length, bb.length);
            for (var i = 0; i < n; i++) if (ba[i] !== bb[i]) return ba[i] < bb[i] ? -1 : 1;
            return ba.length < bb.length ? -1 : ba.length > bb.length ? 1 : 0;
        }
        var m = Math.min(a.length, b.length);
        for (var j = 0; j < m; j++) {
            var c = compareKeys(a[j], b[j]);
            if (c !== 0) return c;
        }
        return a.length < b.length ? -1 : a.length > b.length ? 1 : 0;
    }
    function cloneVal(v) {
        if (typeof g.structuredClone === 'function') {
            try { return g.structuredClone(v); } catch (_) {}
        }
        if (v === null || typeof v !== 'object') return v;
        if (v instanceof Date) return new Date(v.getTime());
        if (v instanceof ArrayBuffer) return v.slice(0);
        if (ArrayBuffer.isView(v)) return new v.constructor(v.buffer.slice(v.byteOffset, v.byteOffset + v.byteLength));
        if (Array.isArray(v)) return v.map(cloneVal);
        var out = {};
        var ks = Object.keys(v);
        for (var i = 0; i < ks.length; i++) out[ks[i]] = cloneVal(v[ks[i]]);
        return out;
    }
    function extractPath(obj, path) {
        if (path == null) return undefined;
        if (Array.isArray(path)) {
            var res = [];
            for (var i = 0; i < path.length; i++) {
                var p = extractPath(obj, path[i]);
                if (p === undefined) return undefined;
                res.push(p);
            }
            return res;
        }
        if (path === '') return obj;
        var parts = String(path).split('.'), cur = obj;
        for (var j = 0; j < parts.length; j++) {
            if (cur == null || typeof cur !== 'object') return undefined;
            cur = cur[parts[j]];
        }
        return cur;
    }
    function setPath(obj, path, val) {
        if (typeof path !== 'string' || !path || obj == null || typeof obj !== 'object') return;
        var parts = path.split('.'), cur = obj;
        for (var i = 0; i < parts.length - 1; i++) {
            if (cur[parts[i]] == null || typeof cur[parts[i]] !== 'object') cur[parts[i]] = {};
            cur = cur[parts[i]];
        }
        cur[parts[parts.length - 1]] = val;
    }
    function fireEvent(target, type, init) {
        var ev;
        if (type === 'upgradeneeded' || type === 'versionchange' || type === 'blocked') {
            ev = new IDBVersionChangeEvent(type, init);
        } else {
            ev = new Ev(type, init);
        }
        try { Object.defineProperty(ev, 'target', { value: target, configurable: true }); } catch (_) {}
        var handler = target['on' + type];
        if (typeof handler === 'function') {
            try { handler.call(target, ev); } catch (_) {}
        }
        if (typeof target.dispatchEvent === 'function') {
            try { target.dispatchEvent(ev); } catch (_) {}
        }
        return ev;
    }

    function IDBVersionChangeEvent(type, init) {
        Ev.call(this, type, init);
        this.oldVersion = init && init.oldVersion != null ? Number(init.oldVersion) : 0;
        this.newVersion = init && init.newVersion !== undefined ? (init.newVersion === null ? null : Number(init.newVersion)) : null;
    }
    inherit(IDBVersionChangeEvent, Ev);
    tag(IDBVersionChangeEvent, 'IDBVersionChangeEvent');

    function IDBKeyRange(lower, upper, lowerOpen, upperOpen) {
        this.lower = lower;
        this.upper = upper;
        this.lowerOpen = !!lowerOpen;
        this.upperOpen = !!upperOpen;
    }
    IDBKeyRange.only = function only(v) { compareKeys(v, v); return new IDBKeyRange(v, v, false, false); };
    IDBKeyRange.lowerBound = function lowerBound(l, open) { compareKeys(l, l); return new IDBKeyRange(l, undefined, !!open, true); };
    IDBKeyRange.upperBound = function upperBound(u, open) { compareKeys(u, u); return new IDBKeyRange(undefined, u, true, !!open); };
    IDBKeyRange.bound = function bound(l, u, lOpen, uOpen) {
        var c = compareKeys(l, u);
        if (c > 0 || (c === 0 && (lOpen || uOpen))) throw domErr('The lower key is greater than the upper key.', 'DataError');
        return new IDBKeyRange(l, u, !!lOpen, !!uOpen);
    };
    IDBKeyRange.prototype.includes = function includes(k) {
        compareKeys(k, k);
        if (this.lower !== undefined) {
            var cl = compareKeys(k, this.lower);
            if (cl < 0 || (cl === 0 && this.lowerOpen)) return false;
        }
        if (this.upper !== undefined) {
            var cu = compareKeys(k, this.upper);
            if (cu > 0 || (cu === 0 && this.upperOpen)) return false;
        }
        return true;
    };
    tag(IDBKeyRange, 'IDBKeyRange');

    function matchesQuery(k, q) {
        if (q === undefined || q === null) return true;
        if (q instanceof IDBKeyRange) return q.includes(k);
        return compareKeys(k, q) === 0;
    }

    function IDBRequest(source, tx) {
        if (ET !== Object) ET.call(this);
        this.source = source || null;
        this.transaction = tx || null;
        this.readyState = 'pending';
        this.result = undefined;
        this.error = null;
        this.onsuccess = null;
        this.onerror = null;
    }
    inherit(IDBRequest, ET);
    tag(IDBRequest, 'IDBRequest');

    function IDBOpenDBRequest() {
        IDBRequest.call(this, null, null);
        this.onblocked = null;
        this.onupgradeneeded = null;
    }
    inherit(IDBOpenDBRequest, IDBRequest);
    tag(IDBOpenDBRequest, 'IDBOpenDBRequest');

    function IDBCursor(source, req, entries, idx, direction, withValue) {
        this.source = source;
        this.direction = direction || 'next';
        this._req = req;
        this._entries = entries;
        this._idx = idx;
        this._withValue = withValue;
        this._sync();
    }
    IDBCursor.prototype._sync = function () {
        var e = this._entries[this._idx];
        this.key = e ? e.key : undefined;
        this.primaryKey = e ? e.primaryKey : undefined;
        if (this._withValue) this.value = e ? cloneVal(e.value) : undefined;
    };
    IDBCursor.prototype.continue = function (targetKey) {
        var self = this;
        self._idx++;
        if (targetKey !== undefined) {
            var rev = self.direction === 'prev' || self.direction === 'prevunique';
            while (self._idx < self._entries.length) {
                var c = compareKeys(self._entries[self._idx].key, targetKey);
                if (rev ? c <= 0 : c >= 0) break;
                self._idx++;
            }
        }
        self._req.readyState = 'pending';
        queueTask(function () {
            self._req.readyState = 'done';
            if (self._idx < self._entries.length) {
                self._sync();
                self._req.result = self;
            } else {
                self._req.result = null;
            }
            fireEvent(self._req, 'success');
        });
    };
    IDBCursor.prototype.advance = function (count) {
        count = Number(count);
        if (!(count > 0)) throw new TypeError('count must be > 0');
        this._idx += count - 1;
        this.continue();
    };
    IDBCursor.prototype.update = function (val) {
        var store = this.source._store || this.source;
        return store.put(val, store.keyPath != null ? undefined : this.primaryKey);
    };
    IDBCursor.prototype.delete = function () {
        var store = this.source._store || this.source;
        return store.delete(this.primaryKey);
    };
    tag(IDBCursor, 'IDBCursor');
    function IDBCursorWithValue() { IDBCursor.apply(this, arguments); }
    inherit(IDBCursorWithValue, IDBCursor);
    tag(IDBCursorWithValue, 'IDBCursorWithValue');

    function buildEntries(storeData, indexDef, query, direction) {
        var list = [];
        for (var i = 0; i < storeData.records.length; i++) {
            var rec = storeData.records[i];
            if (!indexDef) {
                if (matchesQuery(rec.key, query)) list.push({ key: rec.key, primaryKey: rec.key, value: rec.value });
            } else {
                var ik = extractPath(rec.value, indexDef.keyPath);
                if (ik === undefined) continue;
                var keys = (indexDef.multiEntry && Array.isArray(ik)) ? ik : [ik];
                for (var j = 0; j < keys.length; j++) {
                    if (keyRank(keys[j]) && matchesQuery(keys[j], query)) {
                        list.push({ key: keys[j], primaryKey: rec.key, value: rec.value });
                    }
                }
            }
        }
        var rev = direction === 'prev' || direction === 'prevunique';
        list.sort(function (a, b) {
            var c = compareKeys(a.key, b.key);
            if (c === 0) c = compareKeys(a.primaryKey, b.primaryKey);
            return rev ? -c : c;
        });
        if (direction === 'nextunique' || direction === 'prevunique') {
            var dedup = [];
            for (var k = 0; k < list.length; k++) {
                if (dedup.length === 0 || compareKeys(dedup[dedup.length - 1].key, list[k].key) !== 0) {
                    dedup.push(list[k]);
                }
            }
            list = dedup;
        }
        return list;
    }

    function IDBIndex(store, def) {
        this.objectStore = store;
        this._store = store;
        this._def = def;
        this.name = def.name;
        this.keyPath = def.keyPath;
        this.multiEntry = !!def.multiEntry;
        this.unique = !!def.unique;
    }
    IDBIndex.prototype.get = function (q) {
        var self = this;
        return self.objectStore.transaction._enqueue(self, function () {
            var e = buildEntries(self.objectStore._data, self._def, q, 'next');
            return e.length ? cloneVal(e[0].value) : undefined;
        });
    };
    IDBIndex.prototype.getKey = function (q) {
        var self = this;
        return self.objectStore.transaction._enqueue(self, function () {
            var e = buildEntries(self.objectStore._data, self._def, q, 'next');
            return e.length ? e[0].primaryKey : undefined;
        });
    };
    IDBIndex.prototype.getAll = function (q, count) {
        var self = this;
        return self.objectStore.transaction._enqueue(self, function () {
            var e = buildEntries(self.objectStore._data, self._def, q, 'next');
            if (count !== undefined) e = e.slice(0, Number(count));
            return e.map(function (x) { return cloneVal(x.value); });
        });
    };
    IDBIndex.prototype.getAllKeys = function (q, count) {
        var self = this;
        return self.objectStore.transaction._enqueue(self, function () {
            var e = buildEntries(self.objectStore._data, self._def, q, 'next');
            if (count !== undefined) e = e.slice(0, Number(count));
            return e.map(function (x) { return x.primaryKey; });
        });
    };
    IDBIndex.prototype.count = function (q) {
        var self = this;
        return self.objectStore.transaction._enqueue(self, function () {
            return buildEntries(self.objectStore._data, self._def, q, 'next').length;
        });
    };
    IDBIndex.prototype.openCursor = function (q, dir) {
        var self = this;
        return self.objectStore.transaction._enqueue(self, function (req) {
            var e = buildEntries(self.objectStore._data, self._def, q, dir || 'next');
            return e.length ? new IDBCursorWithValue(self, req, e, 0, dir || 'next', true) : null;
        });
    };
    IDBIndex.prototype.openKeyCursor = function (q, dir) {
        var self = this;
        return self.objectStore.transaction._enqueue(self, function (req) {
            var e = buildEntries(self.objectStore._data, self._def, q, dir || 'next');
            return e.length ? new IDBCursor(self, req, e, 0, dir || 'next', false) : null;
        });
    };
    tag(IDBIndex, 'IDBIndex');

    function IDBObjectStore(tx, data) {
        this.transaction = tx;
        this._data = data;
        this.name = data.name;
        this.keyPath = data.keyPath;
        this.autoIncrement = !!data.autoIncrement;
    }
    Object.defineProperty(IDBObjectStore.prototype, 'indexNames', {
        get: function () { return makeStringList(Object.keys(this._data.indexes)); },
        enumerable: true, configurable: true
    });
    IDBObjectStore.prototype._write = function (val, key, noOverwrite) {
        var self = this;
        if (self.transaction.mode === 'readonly') throw domErr('The transaction is read-only.', 'ReadOnlyError');
        return self.transaction._enqueue(self, function () {
            var cloned = cloneVal(val);
            var k = key;
            if (self.keyPath != null) {
                if (key !== undefined) throw domErr('Object store uses in-line keys.', 'DataError');
                k = extractPath(cloned, self.keyPath);
                if (k === undefined && self.autoIncrement) {
                    k = self._data.nextKey++;
                    setPath(cloned, self.keyPath, k);
                }
            } else if (k === undefined && self.autoIncrement) {
                k = self._data.nextKey++;
            }
            if (k === undefined || !keyRank(k)) throw domErr('Evaluating the object store key path did not yield a value.', 'DataError');
            if (self.autoIncrement && typeof k === 'number' && k >= self._data.nextKey) {
                self._data.nextKey = Math.floor(k) + 1;
            }
            var recs = self._data.records;
            for (var i = 0; i < recs.length; i++) {
                if (compareKeys(recs[i].key, k) === 0) {
                    if (noOverwrite) throw domErr('Key already exists in the object store.', 'ConstraintError');
                    recs[i].value = cloned;
                    return k;
                }
            }
            recs.push({ key: k, value: cloned });
            return k;
        });
    };
    IDBObjectStore.prototype.put = function (v, k) { return this._write(v, k, false); };
    IDBObjectStore.prototype.add = function (v, k) { return this._write(v, k, true); };
    IDBObjectStore.prototype.get = function (q) {
        var self = this;
        return self.transaction._enqueue(self, function () {
            var e = buildEntries(self._data, null, q, 'next');
            return e.length ? cloneVal(e[0].value) : undefined;
        });
    };
    IDBObjectStore.prototype.getKey = function (q) {
        var self = this;
        return self.transaction._enqueue(self, function () {
            var e = buildEntries(self._data, null, q, 'next');
            return e.length ? e[0].primaryKey : undefined;
        });
    };
    IDBObjectStore.prototype.getAll = function (q, count) {
        var self = this;
        return self.transaction._enqueue(self, function () {
            var e = buildEntries(self._data, null, q, 'next');
            if (count !== undefined) e = e.slice(0, Number(count));
            return e.map(function (x) { return cloneVal(x.value); });
        });
    };
    IDBObjectStore.prototype.getAllKeys = function (q, count) {
        var self = this;
        return self.transaction._enqueue(self, function () {
            var e = buildEntries(self._data, null, q, 'next');
            if (count !== undefined) e = e.slice(0, Number(count));
            return e.map(function (x) { return x.primaryKey; });
        });
    };
    IDBObjectStore.prototype.delete = function (q) {
        var self = this;
        if (self.transaction.mode === 'readonly') throw domErr('The transaction is read-only.', 'ReadOnlyError');
        return self.transaction._enqueue(self, function () {
            self._data.records = self._data.records.filter(function (rec) { return !matchesQuery(rec.key, q); });
            return undefined;
        });
    };
    IDBObjectStore.prototype.clear = function () {
        var self = this;
        if (self.transaction.mode === 'readonly') throw domErr('The transaction is read-only.', 'ReadOnlyError');
        return self.transaction._enqueue(self, function () {
            self._data.records = [];
            return undefined;
        });
    };
    IDBObjectStore.prototype.count = function (q) {
        var self = this;
        return self.transaction._enqueue(self, function () {
            return buildEntries(self._data, null, q, 'next').length;
        });
    };
    IDBObjectStore.prototype.openCursor = function (q, dir) {
        var self = this;
        return self.transaction._enqueue(self, function (req) {
            var e = buildEntries(self._data, null, q, dir || 'next');
            return e.length ? new IDBCursorWithValue(self, req, e, 0, dir || 'next', true) : null;
        });
    };
    IDBObjectStore.prototype.openKeyCursor = function (q, dir) {
        var self = this;
        return self.transaction._enqueue(self, function (req) {
            var e = buildEntries(self._data, null, q, dir || 'next');
            return e.length ? new IDBCursor(self, req, e, 0, dir || 'next', false) : null;
        });
    };
    IDBObjectStore.prototype.createIndex = function (name, keyPath, opts) {
        if (this.transaction.mode !== 'versionchange') throw domErr('Not in a versionchange transaction.', 'InvalidStateError');
        name = String(name);
        if (this._data.indexes[name]) throw domErr('Index already exists.', 'ConstraintError');
        var def = { name: name, keyPath: keyPath, unique: !!(opts && opts.unique), multiEntry: !!(opts && opts.multiEntry) };
        this._data.indexes[name] = def;
        return new IDBIndex(this, def);
    };
    IDBObjectStore.prototype.deleteIndex = function (name) {
        if (this.transaction.mode !== 'versionchange') throw domErr('Not in a versionchange transaction.', 'InvalidStateError');
        name = String(name);
        if (!this._data.indexes[name]) throw domErr('Index not found.', 'NotFoundError');
        delete this._data.indexes[name];
    };
    IDBObjectStore.prototype.index = function (name) {
        var def = this._data.indexes[String(name)];
        if (!def) throw domErr('Index not found.', 'NotFoundError');
        return new IDBIndex(this, def);
    };
    tag(IDBObjectStore, 'IDBObjectStore');

    function IDBTransaction(db, storeNames, mode) {
        if (ET !== Object) ET.call(this);
        this.db = db;
        this.mode = mode || 'readonly';
        this.durability = 'default';
        this.error = null;
        this.onabort = null;
        this.oncomplete = null;
        this.onerror = null;
        this._stores = storeNames.slice();
        this._pending = 0;
        this._aborted = false;
        this._completed = false;
        this._finishScheduled = false;
        if (this.mode !== 'versionchange') this._scheduleComplete();
    }
    inherit(IDBTransaction, ET);
    Object.defineProperty(IDBTransaction.prototype, 'objectStoreNames', {
        get: function () { return makeStringList(this._stores); },
        enumerable: true, configurable: true
    });
    IDBTransaction.prototype._scheduleComplete = function () {
        var self = this;
        if (self._finishScheduled || self._aborted || self._completed) return;
        self._finishScheduled = true;
        queueTask(function () {
            self._finishScheduled = false;
            if (self._aborted || self._completed || self._pending > 0) return;
            self._completed = true;
            fireEvent(self, 'complete');
        });
    };
    IDBTransaction.prototype._enqueue = function (source, fn) {
        var self = this;
        var req = new IDBRequest(source, self);
        self._pending++;
        queueTask(function () {
            self._pending--;
            if (self._aborted) {
                req.readyState = 'done';
                req.error = domErr('Transaction aborted.', 'AbortError');
                fireEvent(req, 'error');
                return;
            }
            try {
                req.result = fn(req);
                req.readyState = 'done';
                fireEvent(req, 'success');
            } catch (e) {
                req.readyState = 'done';
                req.error = e;
                self.error = e;
                fireEvent(req, 'error');
            }
            if (self.mode !== 'versionchange' && self._pending === 0) self._scheduleComplete();
        });
        return req;
    };
    IDBTransaction.prototype.objectStore = function (name) {
        name = String(name);
        if (this._stores.indexOf(name) < 0 && this.mode !== 'versionchange') {
            throw domErr('Object store not in transaction scope.', 'NotFoundError');
        }
        var data = this.db._record.stores[name];
        if (!data) throw domErr('Object store not found.', 'NotFoundError');
        return new IDBObjectStore(this, data);
    };
    IDBTransaction.prototype.abort = function () {
        if (this._completed || this._aborted) return;
        this._aborted = true;
        var self = this;
        queueTask(function () { fireEvent(self, 'abort'); });
    };
    IDBTransaction.prototype.commit = function () {
        this._scheduleComplete();
    };
    tag(IDBTransaction, 'IDBTransaction');

    function IDBDatabase(record) {
        if (ET !== Object) ET.call(this);
        this._record = record;
        this._closed = false;
        this._upgradeTx = null;
        this.onabort = null;
        this.onclose = null;
        this.onerror = null;
        this.onversionchange = null;
    }
    inherit(IDBDatabase, ET);
    Object.defineProperties(IDBDatabase.prototype, {
        name: { get: function () { return this._record.name; }, enumerable: true, configurable: true },
        version: { get: function () { return this._record.version; }, enumerable: true, configurable: true },
        objectStoreNames: {
            get: function () { return makeStringList(Object.keys(this._record.stores)); },
            enumerable: true, configurable: true
        }
    });
    IDBDatabase.prototype.createObjectStore = function (name, opts) {
        if (!this._upgradeTx) throw domErr('Not running a versionchange transaction.', 'InvalidStateError');
        name = String(name);
        if (this._record.stores[name]) throw domErr('Object store already exists.', 'ConstraintError');
        var data = {
            name: name,
            keyPath: opts && opts.keyPath !== undefined ? opts.keyPath : null,
            autoIncrement: !!(opts && opts.autoIncrement),
            nextKey: 1,
            records: [],
            indexes: Object.create(null)
        };
        this._record.stores[name] = data;
        if (this._upgradeTx._stores.indexOf(name) < 0) this._upgradeTx._stores.push(name);
        return new IDBObjectStore(this._upgradeTx, data);
    };
    IDBDatabase.prototype.deleteObjectStore = function (name) {
        if (!this._upgradeTx) throw domErr('Not running a versionchange transaction.', 'InvalidStateError');
        name = String(name);
        if (!this._record.stores[name]) throw domErr('Object store not found.', 'NotFoundError');
        delete this._record.stores[name];
    };
    IDBDatabase.prototype.transaction = function (storeNames, mode) {
        var names = typeof storeNames === 'string' ? [storeNames] : Array.prototype.slice.call(storeNames || []);
        if (names.length === 0) throw domErr('The storeNames parameter was empty.', 'InvalidAccessError');
        for (var i = 0; i < names.length; i++) {
            if (!this._record.stores[String(names[i])]) throw domErr('One of the specified object stores was not found.', 'NotFoundError');
        }
        return new IDBTransaction(this, names.map(String), mode || 'readonly');
    };
    IDBDatabase.prototype.close = function () { this._closed = true; };
    tag(IDBDatabase, 'IDBDatabase');

    var dbs = Object.create(null);
    function IDBFactory() { throw new TypeError('Illegal constructor'); }
    // A document with an origin like no other has no databases.
    function ofAnOrigin() {
        if (__rk.opaque) throw domErr('access to the Indexed Database API is denied in this context.', 'SecurityError');
    }
    IDBFactory.prototype.open = function open(name, version) {
        name = String(name);
        ofAnOrigin();
        var hasVer = version !== undefined;
        var ver = hasVer ? Number(version) : undefined;
        if (hasVer && (!isFinite(ver) || ver < 1 || Math.floor(ver) !== ver)) {
            throw new TypeError('Version must be a positive integer.');
        }
        var req = new IDBOpenDBRequest();
        queueTask(function () {
            var rec = dbs[name];
            var oldVer = rec ? rec.version : 0;
            var targetVer = hasVer ? ver : (rec ? rec.version : 1);
            if (rec && hasVer && targetVer < oldVer) {
                req.readyState = 'done';
                req.error = domErr('The requested version is less than the existing version.', 'VersionError');
                fireEvent(req, 'error');
                return;
            }
            if (!rec) {
                rec = { name: name, version: targetVer, stores: Object.create(null) };
                dbs[name] = rec;
            }
            var db = new IDBDatabase(rec);
            if (targetVer > oldVer) {
                rec.version = targetVer;
                var tx = new IDBTransaction(db, Object.keys(rec.stores), 'versionchange');
                db._upgradeTx = tx;
                req.result = db;
                req.transaction = tx;
                req.readyState = 'done';
                fireEvent(req, 'upgradeneeded', { oldVersion: oldVer, newVersion: targetVer });
                queueTask(function finishUpgrade() {
                    if (tx._pending > 0) { queueTask(finishUpgrade); return; }
                    db._upgradeTx = null;
                    tx._completed = true;
                    fireEvent(tx, 'complete');
                    req.transaction = null;
                    fireEvent(req, 'success');
                });
            } else {
                req.result = db;
                req.readyState = 'done';
                fireEvent(req, 'success');
            }
        });
        return req;
    };
    IDBFactory.prototype.deleteDatabase = function deleteDatabase(name) {
        name = String(name);
        ofAnOrigin();
        var req = new IDBOpenDBRequest();
        queueTask(function () {
            var oldVer = dbs[name] ? dbs[name].version : 0;
            delete dbs[name];
            req.result = undefined;
            req.readyState = 'done';
            fireEvent(req, 'success', { oldVersion: oldVer, newVersion: null });
        });
        return req;
    };
    IDBFactory.prototype.databases = function databases() {
        try { ofAnOrigin(); } catch (e) { return Promise.reject(e); }
        var out = [];
        for (var k in dbs) out.push({ name: dbs[k].name, version: dbs[k].version });
        return Promise.resolve(out);
    };
    IDBFactory.prototype.cmp = function cmp(a, b) { return compareKeys(a, b); };
    tag(IDBFactory, 'IDBFactory');

    var factory = Object.create(IDBFactory.prototype);
    var exports = {
        IDBFactory: IDBFactory, IDBDatabase: IDBDatabase, IDBTransaction: IDBTransaction,
        IDBObjectStore: IDBObjectStore, IDBIndex: IDBIndex, IDBRequest: IDBRequest,
        IDBOpenDBRequest: IDBOpenDBRequest, IDBKeyRange: IDBKeyRange, IDBCursor: IDBCursor,
        IDBCursorWithValue: IDBCursorWithValue, IDBVersionChangeEvent: IDBVersionChangeEvent
    };
    for (var k in exports) {
        if (g[k] === undefined) {
            Object.defineProperty(g, k, { value: exports[k], writable: true, configurable: true, enumerable: false });
        }
    }
    Object.defineProperty(g, 'indexedDB', { value: factory, writable: true, configurable: true, enumerable: true });
})(globalThis);
