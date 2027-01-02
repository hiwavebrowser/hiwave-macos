// document.fonts and FontFace (CSS Font Loading 3), the page side; web_fonts.rs is the host side.
//
// The set holds a FontFace for each @font-face rule of the document, in the cascade's order, then the
// faces script added. This file fetches nothing and matches nothing: the host says which rules there are
// and where each is in its loading, which faces a `font` shorthand uses, and takes what script asks to
// have loaded. The engine's own fetch is the only one.
//
// Orders and texts are Chrome 148's (docs/diagnostics/2027-01-02/document_fonts/cft148.json): `load()`
// leaves the set `loading` at once, `loading` is fired before a promise of `load()` settles, the promise
// settles while the set is still `loading`, and then, as a task of its own, the set is `loaded`,
// `loadingdone` and (after it) `loadingerror` are fired and `ready` resolves.
//
// Honest limits: a FontFace made by script is kept by the set and matched by `load()` and `check()` as a
// rule's face is, but is not fetched or used for text (its `load()` resolves); the rule's descriptors are read back as the engine holds them (a weight written
// `bold` reads `700`); until the engine's first turn after a load the set holds no rule's face yet, and
// `load()` and `ready` wait for that turn.
(function (g) {
    var document = g.document, ask = g.__rustkit_fonts;
    delete g.__rustkit_fonts;
    if (!document || !g.Document || __rk.fonts || typeof ask !== 'function') return;
    var D = g.Document.prototype;
    if (Object.prototype.hasOwnProperty.call(D, 'fonts')) return;
    var parse = JSON.parse, stringify = JSON.stringify, Promise = g.Promise, toText = String;
    var hasOwn = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
    var EVENTS = ['loading', 'loadingdone', 'loadingerror'];

    function failure(name, message) {
        return typeof g.DOMException === 'function' ? new g.DOMException(message, name) : new Error(message);
    }
    function quiet(promise) { promise.then(undefined, function () {}); return promise; }

    // ---- FontFace
    var records = new WeakMap();
    function setUp(face, fields, id) {
        face.family = fields.family; face.style = fields.style; face.weight = fields.weight;
        face.stretch = fields.stretch; face.unicodeRange = fields.unicodeRange; face.variant = 'normal';
        face.featureSettings = 'normal'; face.display = fields.display; face.status = 'unloaded';
        var record = { id: id, resolve: null, reject: null };
        face.loaded = quiet(new Promise(function (resolve, reject) { record.resolve = resolve; record.reject = reject; }));
        records.set(face, record);
        return face;
    }
    var FontFace = function FontFace(family, source, descriptors) {
        if (!(this instanceof FontFace)) throw new TypeError("Failed to construct 'FontFace': Please use the 'new' operator.");
        if (arguments.length < 2) throw new TypeError("Failed to construct 'FontFace': 2 arguments required, but only " + arguments.length + " present.");
        var d = descriptors || {};
        function given(name, otherwise) { return d[name] === undefined ? otherwise : toText(d[name]); }
        setUp(this, {
            family: toText(family), style: given('style', 'normal'), weight: given('weight', 'normal'),
            stretch: given('stretch', 'normal'), unicodeRange: given('unicodeRange', 'U+0-10FFFF'), display: given('display', 'auto')
        }, 0);
        this.variant = given('variant', 'normal');
        this.featureSettings = given('featureSettings', 'normal');
    };
    FontFace.prototype.load = function load() {
        var record = records.get(this);
        if (!record) throw new TypeError('Illegal invocation');
        if (record.id === 0) {
            // Made by script: not fetched (see the limits above).
            if (this.status !== 'loaded') { this.status = 'loaded'; record.resolve(this); }
        } else if (this.status === 'unloaded') {
            refresh();
            if (this.status === 'unloaded') { begin(this); ask('load', stringify([record.id])); }
        }
        return this.loaded;
    };
    Object.defineProperty(FontFace.prototype, Symbol.toStringTag, { value: 'FontFace', configurable: true });
    if (typeof g.FontFace !== 'function') {
        Object.defineProperty(g, 'FontFace', { value: FontFace, writable: true, configurable: true, enumerable: false });
    }

    // ---- the set
    var P = Object.create(g.EventTarget ? g.EventTarget.prototype : Object.prototype);
    Object.defineProperty(P, Symbol.toStringTag, { value: 'FontFaceSet', configurable: true });
    var set = Object.create(P);
    var ruled = [], byId = Object.create(null), added = [];
    var seen = '', status = 'loaded', ready = Promise.resolve(set), readyResolve = null;
    var loading = [], done = [], failed = [], announce = false, waiting = [], early = [];
    var listeners = Object.create(null), handlers = Object.create(null);

    function everyFace() { return ruled.concat(added); }
    function begin(face) {
        face.status = 'loading';
        if (loading.indexOf(face) < 0) loading.push(face);
        if (status !== 'loading') {
            status = 'loading';
            announce = true;
            // A `ready` that is still waiting (asked before the first publish) is the one to keep.
            if (!readyResolve) ready = new Promise(function (resolve) { readyResolve = resolve; });
        }
    }
    function settle(face, word) {
        var record = records.get(face), i = loading.indexOf(face);
        if (face.status === word) return;
        face.status = word;
        if (word === 'loaded') record.resolve(face); else record.reject(failure('NetworkError', 'A network error occurred.'));
        if (i >= 0) { loading.splice(i, 1); (word === 'loaded' ? done : failed).push(face); }
    }
    // What the host has published, when it is not what was read last.
    function refresh() {
        var now = ask('generation');
        if (now === seen || now === 'none') return;
        seen = now;
        var rows = parse(ask('faces')), next = [], ids = Object.create(null);
        for (var i = 0; i < rows.length; i++) {
            var row = rows[i], id = row[0], face = byId[id];
            if (!face) {
                face = byId[id] = setUp(Object.create(FontFace.prototype),
                    { family: row[1], style: row[2], weight: row[3], stretch: row[4], unicodeRange: row[5], display: row[6] }, id);
            }
            ids[id] = true;
            next.push(face);
            var word = row[7];
            if (word === 'loading') { if (face.status === 'unloaded') begin(face); }
            else if (word === 'loaded' || word === 'error') settle(face, word);
            // `unloaded` from the host while script has asked for the face: the host has yet to take the request.
        }
        for (var old in byId) {
            if (!ids[old]) {
                // The rule is gone: its face leaves the set, and a load of it that was under way is over.
                if (byId[old].status === 'loading') settle(byId[old], 'error');
                delete byId[old];
            }
        }
        ruled = next;
    }
    function fire(type, faces) {
        var event;
        try { event = new g.Event(type); } catch (_) { event = { type: type }; }
        try { Object.defineProperty(event, 'fontfaces', { value: faces, enumerable: true, configurable: true }); } catch (_) { event.fontfaces = faces; }
        try { Object.defineProperty(event, 'target', { value: set, configurable: true }); } catch (_) {}
        var list = (listeners[type] || []).slice(), handler = handlers[type];
        if (typeof handler === 'function') list.unshift(handler);
        for (var i = 0; i < list.length; i++) {
            try { typeof list[i] === 'function' ? list[i].call(set, event) : list[i].handleEvent(event); }
            catch (e) { if (__rk.reportError) __rk.reportError(e); }
        }
    }
    function answer(wait) {
        for (var i = 0; i < wait.faces.length; i++) if (wait.faces[i].status === 'loading') return false;
        for (var j = 0; j < wait.faces.length; j++) {
            if (wait.faces[j].status === 'error') { wait.reject(failure('NetworkError', 'A network error occurred.')); return true; }
        }
        wait.resolve(wait.faces);
        return true;
    }
    // The faces a shorthand uses for a text; throws the SyntaxError of a shorthand that is not one.
    function matched(font, text, what) {
        refresh();
        var mine = added.map(function (f) { return [f.family, f.style, f.weight, f.stretch, f.unicodeRange]; });
        var found = ask('match', toText(font), stringify([text === undefined ? ' ' : toText(text), mine]));
        if (found === '!') {
            throw failure('SyntaxError', "Failed to execute '" + what + "' on 'FontFaceSet': Could not resolve '" + toText(font) + "' as a font.");
        }
        // A rule's face by its number; one script added by its place, counted down from -1.
        var ids = parse(found), faces = [];
        for (var i = 0; i < ids.length; i++) {
            var face = ids[i] < 0 ? mine.length && added[-ids[i] - 1] : byId[ids[i]];
            if (face && faces.indexOf(face) < 0) faces.push(face);
        }
        return faces;
    }
    function loadNow(font, text) {
        var faces = matched(font, text, 'load'), wanted = [];
        for (var i = 0; i < faces.length; i++) {
            if (faces[i].status !== 'unloaded') continue;
            // One script made is not the engine's to fetch: its own load() answers.
            if (records.get(faces[i]).id === 0) faces[i].load();
            else { begin(faces[i]); wanted.push(records.get(faces[i]).id); }
        }
        if (wanted.length) ask('load', stringify(wanted));
        return new Promise(function (resolve, reject) {
            var wait = { faces: faces, resolve: resolve, reject: reject };
            if (!answer(wait)) waiting.push(wait);
        });
    }

    function member(name, fn) { Object.defineProperty(P, name, { value: fn, writable: true, configurable: true, enumerable: true }); }
    function read(name, fn) { Object.defineProperty(P, name, { get: fn, configurable: true, enumerable: true }); }
    read('size', function () { refresh(); return ruled.length + added.length; });
    read('status', function () { refresh(); return status; });
    read('ready', function () {
        refresh();
        // Before the engine has said which rules the document has, and which of them it is fetching: wait for
        // that, and for those.
        if (!readyResolve && ask('generation') === '0') ready = new Promise(function (resolve) { readyResolve = resolve; });
        return ready;
    });
    member('add', function add(face) {
        if (!records.get(face)) throw new TypeError("Failed to execute 'add' on 'FontFaceSet': parameter 1 is not of type 'FontFace'.");
        refresh();
        if (ruled.indexOf(face) < 0 && added.indexOf(face) < 0) added.push(face);
        return this;
    });
    // A face of a rule is the rule's: only what script added can be taken out.
    member('delete', function (face) { var i = added.indexOf(face); if (i < 0) return false; added.splice(i, 1); return true; });
    member('clear', function clear() { added.length = 0; });
    member('has', function has(face) { refresh(); return ruled.indexOf(face) >= 0 || added.indexOf(face) >= 0; });
    member('forEach', function forEach(cb, thisArg) { refresh(); everyFace().forEach(function (f) { cb.call(thisArg, f, f, set); }); });
    member('values', function values() { refresh(); return everyFace()[Symbol.iterator](); });
    member('keys', function keys() { refresh(); return everyFace()[Symbol.iterator](); });
    member('entries', function entries() { refresh(); return everyFace().map(function (f) { return [f, f]; })[Symbol.iterator](); });
    Object.defineProperty(P, Symbol.iterator, { value: P.values, writable: true, configurable: true });
    member('check', function check(font, text) {
        var faces = matched(font, text, 'check');
        for (var i = 0; i < faces.length; i++) if (faces[i].status !== 'loaded') return false;
        return true;
    });
    member('load', function load(font, text) {
        // Before the engine has said which rules the document has, the answer waits for it.
        if (ask('generation') === '0') {
            return new Promise(function (resolve, reject) { early.push({ font: font, text: text, resolve: resolve, reject: reject }); });
        }
        try { return loadNow(font, text); } catch (e) { return Promise.reject(e); }
    });
    member('addEventListener', function (type, cb) {
        if (cb == null) return;
        type = toText(type);
        var list = listeners[type] || (listeners[type] = []);
        if (list.indexOf(cb) < 0) list.push(cb);
    });
    member('removeEventListener', function (type, cb) {
        var list = listeners[toText(type)], i = list ? list.indexOf(cb) : -1;
        if (i >= 0) list.splice(i, 1);
    });
    EVENTS.forEach(function (type) {
        Object.defineProperty(P, 'on' + type, {
            get: function () { return hasOwn(handlers, type) ? handlers[type] : null; },
            set: function (fn) { handlers[type] = typeof fn === 'function' ? fn : null; },
            configurable: true, enumerable: true
        });
    });
    Object.defineProperty(D, 'fonts', { get: function () { return set; }, configurable: true, enumerable: true });

    // ---- what the host calls, each as a turn of its own
    __rk.fonts = {
        // The host published: `loading` goes out first, then the promises of `load()` settle.
        sync: function () {
            refresh();
            if (early.length && ask('generation') !== '0') {
                var calls = early; early = [];
                calls.forEach(function (call) {
                    try { loadNow(call.font, call.text).then(call.resolve, call.reject); } catch (e) { call.reject(e); }
                });
            }
            if (announce) { announce = false; fire('loading', []); }
            waiting = waiting.filter(function (wait) { return !answer(wait); });
        },
        // After those promises' reactions ran: the set is loaded again.
        finish: function () {
            if (loading.length) return;
            var resolve = readyResolve;
            readyResolve = null;
            if (status === 'loading') {
                if (announce) { announce = false; fire('loading', []); }
                var loaded = done, errors = failed;
                done = []; failed = [];
                status = 'loaded';
                fire('loadingdone', loaded);
                if (errors.length) fire('loadingerror', errors);
            }
            if (resolve) resolve(set);
        }
    };
})(globalThis);
