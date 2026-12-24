// document.fonts, FontFace and FontFaceSetLoadEvent (CSS Font Loading), over the engine's faces
// (web_font_loading.rs): the engine says which rules the sheets declare, fetches and checks the
// files, and lays text out with what is in the set. The answers are Chrome 148's
// (tests/font_loading_chrome148.json in rustkit-engine).
//
// Differences: only the first source of a list that has a url() is tried and local() finds
// nothing, as for `@font-face`; a rule's own face cannot be changed from script; the metric
// overrides are not there because the engine does not apply them.
(function (g) {
    var host = g.__rustkit_fonts, document = g.document, EventTarget = g.EventTarget;
    try { delete g.__rustkit_fonts; } catch (_) {}
    if (typeof host !== 'function' || !document || typeof EventTarget !== 'function') return;
    var parse = JSON.parse, stringify = JSON.stringify, base64 = __rk.base64Encode, later = g.setTimeout;
    var Exc = g.DOMException, Event = g.Event, U8 = Uint8Array, isView = ArrayBuffer.isView, tagOf = Object.prototype.toString;
    var P = Promise, resolved = P.resolve.bind(P), rejected = P.reject.bind(P), all = P.all.bind(P);

    // A question's answer, null when there is none. `how`: 'read', 'change' or ''.
    function ask(question, how) {
        var answer = host(stringify(question), how || '');
        return typeof answer === 'string' ? parse(answer) : null;
    }
    function define(o, name, d) { d.configurable = true; Object.defineProperty(o, name, d); }
    function getter(o, name, get, set) { define(o, name, { get: get, set: set, enumerable: true }); }
    function method(o, name, fn) { define(o, name, { value: fn, writable: true, enumerable: true }); }
    function syntaxError(message) { return new Exc(message, 'SyntaxError'); }

    // ---- FontFace
    // attribute -> [descriptor, initial value]
    var ATTRS = {
        family: ['font-family', ''], style: ['font-style', 'normal'], weight: ['font-weight', 'normal'],
        stretch: ['font-stretch', 'normal'], unicodeRange: ['unicode-range', 'U+0-10FFFF'],
        variant: ['font-variant', 'normal'], featureSettings: ['font-feature-settings', 'normal'],
        variationSettings: ['font-variation-settings', 'normal'], display: ['font-display', 'auto']
    };
    var NAMES = Object.keys(ATTRS);
    // FontFace -> { id, rule, member, status, error, text (by attribute), source, loaded }
    var STATES = new WeakMap(), BY_ID = new Map();
    function state(face) {
        var s = STATES.get(face);
        if (!s) throw new TypeError('Illegal invocation');
        return s;
    }
    function track(face, s) {
        STATES.set(face, s);
        if (s.id) BY_ID.set(s.id, face);
        return face;
    }
    function descriptors(s) {
        return NAMES.filter(function (n) { return s.text[n] !== ATTRS[n][1]; })
            .map(function (n) { return [ATTRS[n][0], s.text[n]]; })
            .concat([['src', s.source]]);
    }
    function takes(name, value) {
        var answer = ask({ op: 'takes', descriptors: [[ATTRS[name][0], value]] });
        return answer === null || answer[0];
    }
    // A range is written as the engine reads it; the rest as given.
    function written(name, value) {
        if (name !== 'unicodeRange') return value;
        return value.split(',').map(function (r) {
            r = r.trim().toUpperCase();
            if (r.indexOf('?') >= 0) r = r.replace(/\?/g, '0') + '-' + r.slice(2).replace(/\?/g, 'F');
            return r.replace(/(\+|-)0+(?=[0-9A-F])/g, '$1');
        }).join(', ');
    }

    var FontFace = function FontFace(family, source) {
        if (!new.target) throw new TypeError("Failed to construct 'FontFace': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
        if (arguments.length < 2) throw new TypeError("Failed to construct 'FontFace': 2 arguments required, but only " + arguments.length + ' present.');
        var given = arguments[2] || {}, s = { id: 0, rule: false, member: false, status: 'unloaded', error: null, text: {}, source: '', loaded: null };
        var tag = tagOf.call(source), bytes = null;
        if (isView(source)) bytes = new U8(source.buffer, source.byteOffset, source.byteLength);
        else if (tag === '[object ArrayBuffer]') bytes = new U8(source);
        else s.source = String(source);
        NAMES.forEach(function (n) { s.text[n] = ATTRS[n][1]; });
        family = String(family);
        s.text.family = /^-?[A-Za-z_\u0080-\uffff][\w\u0080-\uffff-]*$/.test(family) || /^["']/.test(family) ? family : stringify(family);
        track(this, s);
        function fail(error) { s.status = 'error'; s.error = error; }
        for (var i = 0; i < NAMES.length; i++) {
            var n = NAMES[i];
            if (n === 'family' || given[n] === undefined) continue;
            var value = String(given[n]);
            if (!takes(n, value)) return fail(syntaxError("Failed to set '" + value + "' as a property value."));
            s.text[n] = written(n, value);
        }
        var parsed = bytes !== null ? null : ask({ op: 'takes', descriptors: [['src', s.source]] });
        if (parsed && !parsed[0]) return fail(syntaxError("The source provided ('" + s.source + "') could not be parsed as a value list."));
        s.id = ask({ op: 'make', descriptors: descriptors(s), file: bytes === null ? null : base64(bytes) }) || 0;
        if (s.id) BY_ID.set(s.id, this);
        if (bytes === null) return;
        if (s.id) s.status = 'loaded';
        else fail(syntaxError('Invalid font data in ArrayBuffer.'));
    };
    var FP = FontFace.prototype;
    define(FP, Symbol.toStringTag, { value: 'FontFace' });
    NAMES.forEach(function (n) {
        getter(FP, n, function () { return state(this).text[n]; }, function (value) {
            var s = state(this);
            value = String(value);
            if (s.rule) return;
            if (!takes(n, value)) throw syntaxError("Failed to set the '" + n + "' property on 'FontFace': Failed to set '" + value + "' as a property value.");
            s.text[n] = written(n, value);
            if (s.id) ask({ op: 'describe', id: s.id, descriptors: descriptors(s) }, s.member ? 'change' : '');
        });
    });
    getter(FP, 'status', function () {
        var s = state(this);
        if (s.status === 'unloaded' || s.status === 'loading') peek();
        return s.status;
    });
    // `loaded` is made when something reads it: a failure nobody asked about is not reported.
    function loaded(face, s) {
        if (!s.loaded) {
            var d = s.loaded = {};
            d.promise = new P(function (resolve, reject) { d.resolve = resolve; d.reject = reject; });
            if (s.status === 'loaded') d.resolve(face);
            if (s.status === 'error') d.reject(s.error);
        }
        return s.loaded.promise;
    }
    getter(FP, 'loaded', function () { return loaded(this, state(this)); });
    function load(face) {
        var s = state(face);
        if (s.status === 'unloaded') {
            var states = s.id ? ask({ op: 'load', ids: [s.id] }) : null;
            if (states) apply(states);
            else becomes(face, s, 'error');
        }
        return loaded(face, s);
    }
    method(FP, 'load', function () {
        try { return load(this); } catch (e) { return rejected(e); }
    });

    // The engine says a face's file is asked for, here or lost.
    function becomes(face, s, status) {
        if (s.status === status || s.status === 'loaded' || s.status === 'error') return;
        if (s.status === 'unloaded') {
            if (status === 'unloaded') return;
            s.status = 'loading';
            if (s.member) startLoading(face);
            if (status === 'loading') return;
        }
        if (status === 'unloaded') return;
        s.status = status;
        if (status === 'error') s.error = new Exc('A network error occurred.', 'NetworkError');
        if (s.loaded) {
            if (status === 'loaded') s.loaded.resolve(face);
            else s.loaded.reject(s.error);
        }
        if (s.member) endLoading(face, status);
    }
    function apply(states) {
        var unseen = false;
        states.forEach(function (pair) {
            var face = BY_ID.get(pair[0]);
            if (face) becomes(face, STATES.get(face), pair[1]);
            else unseen = unseen || pair[1] !== 'unloaded';
        });
        return unseen;
    }
    function peek() {
        var states = ask({ op: 'load', ids: [] });
        if (states && apply(states) && set) refresh('');
    }

    // ---- document.fonts: made when first read
    var set = null, rules = [], added = [];
    var loading = [], done = [], failed = [], ready = null, events = [], handlers = Object.create(null);
    var SP = Object.create(EventTarget.prototype);
    define(SP, Symbol.toStringTag, { value: 'FontFaceSet' });

    // A listener's events, in tasks of their own.
    function queue(fn) {
        if (events.push(fn) === 1) later(flush, 0);
    }
    function flush() {
        var due = events;
        events = [];
        due.forEach(function (fn) { fn(); });
    }
    function fire(type, faces) { set.dispatchEvent(new LoadEvent(type, { fontfaces: faces })); }
    function renewReady() {
        var d = ready = { open: true };
        d.promise = new P(function (resolve) { d.resolve = resolve; });
    }
    function startLoading(face) {
        if (loading.push(face) > 1) return;
        if (!ready || !ready.open) renewReady();
        queue(function () { fire('loading', []); });
    }
    function endLoading(face, status) {
        var i = loading.indexOf(face);
        if (i < 0) return;
        loading.splice(i, 1);
        if (status === 'loaded') done.push(face);
        if (status === 'error') failed.push(face);
        if (loading.length > 0) return;
        var here = done, lost = failed;
        done = [];
        failed = [];
        queue(function () {
            fire('loadingdone', here);
            if (lost.length > 0) fire('loadingerror', lost);
            if (loading.length > 0 || !ready.open) return;
            ready.open = false;
            ready.resolve(set);
        });
    }
    function join(face, s) {
        s.member = true;
        if (s.status === 'loading') startLoading(face);
    }
    function leave(face, s) {
        s.member = false;
        endLoading(face, '');
    }
    // The rules' faces as the engine has them now.
    function refresh(how) {
        var now = ask({ op: 'rules' }, how);
        if (!now) return;
        var before = rules;
        rules = now.map(function (rule) {
            var face = BY_ID.get(rule.id);
            if (!face) {
                var text = {};
                NAMES.forEach(function (n) { text[n] = rule[n] === undefined ? ATTRS[n][1] : rule[n]; });
                var known = rule.status === 'loaded' || rule.status === 'error' ? rule.status : 'unloaded';
                var error = known === 'error' ? new Exc('A network error occurred.', 'NetworkError') : null;
                face = track(Object.create(FP), { id: rule.id, rule: true, member: true, status: known, error: error, text: text, source: '', loaded: null });
            }
            becomes(face, STATES.get(face), rule.status);
            return face;
        });
        before.forEach(function (face) {
            if (rules.indexOf(face) >= 0) return;
            leave(face, STATES.get(face));
            BY_ID.delete(STATES.get(face).id);
        });
    }
    function members() {
        refresh('read');
        return rules.concat(added);
    }
    function self(o, name) {
        if (o !== set) throw new TypeError("Failed to execute '" + name + "' on 'FontFaceSet': Illegal invocation");
        return o;
    }
    function faceArg(name, args) {
        if (args.length < 1) throw new TypeError("Failed to execute '" + name + "' on 'FontFaceSet': 1 argument required, but only 0 present.");
        if (!STATES.has(args[0])) throw new TypeError("Failed to execute '" + name + "' on 'FontFaceSet': parameter 1 is not of type 'FontFace'.");
        return args[0];
    }

    method(SP, 'add', function add() {
        var face = faceArg('add', arguments), s = state(face);
        self(this, 'add');
        if (s.rule || s.member) return this;
        added.push(face);
        if (s.id) ask({ op: 'member', id: s.id, on: true }, 'change');
        join(face, s);
        return this;
    });
    function remove(face) {
        var i = added.indexOf(face), s = state(face);
        if (i < 0) return false;
        added.splice(i, 1);
        if (s.id) ask({ op: 'member', id: s.id, on: false }, 'change');
        leave(face, s);
        return true;
    }
    method(SP, 'delete', function () {
        var face = faceArg('delete', arguments);
        self(this, 'delete');
        return remove(face);
    });
    define(SP.delete, 'name', { value: 'delete' });
    method(SP, 'clear', function clear() { self(this, 'clear'); added.slice().forEach(remove); });
    method(SP, 'has', function has() {
        var face = faceArg('has', arguments);
        self(this, 'has');
        return members().indexOf(face) >= 0;
    });
    getter(SP, 'size', function () { self(this, 'size'); return members().length; });
    method(SP, 'forEach', function forEach(cb, thisArg) {
        self(this, 'forEach');
        members().forEach(function (face) { cb.call(thisArg, face, face, set); });
    });
    method(SP, 'values', function values() { self(this, 'values'); return members()[Symbol.iterator](); });
    method(SP, 'keys', function keys() { self(this, 'keys'); return members()[Symbol.iterator](); });
    method(SP, 'entries', function entries() {
        self(this, 'entries');
        return members().map(function (face) { return [face, face]; })[Symbol.iterator]();
    });
    define(SP, Symbol.iterator, { value: SP.values, writable: true });

    // The faces a `font` value and a text would be drawn from; null for no `font` value.
    function find(name, args) {
        if (args.length < 1) throw new TypeError("Failed to execute '" + name + "' on 'FontFaceSet': 1 argument required, but only 0 present.");
        refresh('read');
        var ids = ask({ op: 'find', font: String(args[0]), text: args[1] === undefined ? ' ' : String(args[1]) });
        return ids && ids.map(function (id) { return BY_ID.get(id); }).filter(Boolean);
    }
    function unresolved(font) { return "Could not resolve '" + font + "' as a font."; }
    method(SP, 'check', function check(font) {
        self(this, 'check');
        var faces = find('check', arguments);
        if (!faces) throw syntaxError("Failed to execute 'check' on 'FontFaceSet': " + unresolved(font));
        return faces.every(function (face) { return face.status === 'loaded'; });
    });
    method(SP, 'load', function (font) {
        try {
            self(this, 'load');
            var faces = find('load', arguments);
            return faces ? all(faces.map(load)) : rejected(syntaxError(unresolved(font)));
        } catch (e) {
            return rejected(e);
        }
    });
    define(SP.load, 'name', { value: 'load' });
    getter(SP, 'status', function () { self(this, 'status'); peek(); return loading.length > 0 ? 'loading' : 'loaded'; });
    getter(SP, 'ready', function () { self(this, 'ready'); peek(); return ready.promise; });
    ['loading', 'loadingdone', 'loadingerror'].forEach(function (type) {
        // An on<type> attribute is a listener in the place it was first set.
        getter(SP, 'on' + type, function () { return handlers[type] || null; }, function (fn) {
            var had = type in handlers;
            handlers[type] = typeof fn === 'function' ? fn : null;
            if (!had) this.addEventListener(type, function (e) { if (handlers[type]) handlers[type].call(set, e); });
        });
    });

    var LoadEvent = function FontFaceSetLoadEvent(type, init) {
        if (!new.target) throw new TypeError("Failed to construct 'FontFaceSetLoadEvent': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
        if (arguments.length < 1) throw new TypeError("Failed to construct 'FontFaceSetLoadEvent': 1 argument required, but only 0 present.");
        var event = Reflect.construct(Event, [type, init], new.target);
        var faces = Object.freeze(Array.from((init && init.fontfaces) || []));
        define(event, 'fontfaces', { value: faces, enumerable: true });
        return event;
    };
    LoadEvent.prototype = Object.create(Event.prototype, { constructor: { value: LoadEvent, writable: true, configurable: true } });
    Object.setPrototypeOf(LoadEvent, Event);
    define(LoadEvent.prototype, Symbol.toStringTag, { value: 'FontFaceSetLoadEvent' });

    define(g, 'FontFace', { value: FontFace, writable: true, enumerable: false });
    define(g, 'FontFaceSetLoadEvent', { value: LoadEvent, writable: true, enumerable: false });
    getter(g.Document.prototype, 'fonts', function () {
        if (this !== document) return undefined;
        if (!set) {
            var made = Reflect.construct(EventTarget, []);
            set = Object.setPrototypeOf(made, SP);
            ready = { open: false, promise: resolved(set) };
            refresh('read');
        }
        return set;
    });

    // The engine, when files were asked for, came or were lost (`DomBindings::deliver_font_states`).
    __rk.fontStates = function (states) {
        flush();
        if (apply(parse(states)) && set) refresh('');
    };
})(globalThis);
