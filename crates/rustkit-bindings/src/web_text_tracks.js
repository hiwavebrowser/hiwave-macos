// Text tracks of media elements (HTML §4.8.11.11, WebVTT §4): `textTracks`, `addTextTrack`,
// TextTrack, its cues, and their events as the playback position passes them. For scripts that
// read or draw cues themselves (players, hls.js): nothing is painted here, and `<track>` elements
// are not loaded. Answers are Chrome 148's (docs/diagnostics/2026-12-23/text_tracks_cft148.json).
(function (g) {
    'use strict';
    var ET = g.EventTarget, KEY = {}, STATE = new WeakMap(), LISTS = new WeakMap();
    var post = g.setTimeout, unpost = g.clearTimeout;
    var media = g.HTMLMediaElement.prototype, listen = ET.prototype.addEventListener, unlisten = ET.prototype.removeEventListener;
    var dispatch = ET.prototype.dispatchEvent, readyState = Object.getOwnPropertyDescriptor(media, 'readyState').get;
    function hide(o, name, v) { Object.defineProperty(o, name, { value: v, writable: true, configurable: true }); }
    function expose(C, name) {
        Object.getOwnPropertyNames(C.prototype).forEach(function (k) {
            if (k !== 'constructor') Object.defineProperty(C.prototype, k, { enumerable: true });
        });
        Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
        hide(g, name, C);
    }
    function state(o) {
        var s = STATE.get(o);
        if (!s) throw new TypeError('Illegal invocation');
        return s;
    }
    // The engine's own event: trusted, like every event here.
    function fire(o, type, track) {
        var e = __rk.make('Event', type);
        if (track) { Object.setPrototypeOf(e, TrackEvent.prototype); STATE.set(e, { track: track }); }
        dispatch.call(o, __rk.trust(e));
    }
    function init(o, s) { s.on = {}; STATE.set(o, s); }
    // `on…` takes its place among the listeners when it is first set (HTML §8.1.8.1).
    function handlers(C, types) {
        types.forEach(function (t) {
            Object.defineProperty(C.prototype, 'on' + t, {
                get: function () { var h = state(this).on[t]; return h ? h.fn : null; },
                set: function (fn) {
                    var o = this, on = state(o).on, h = on[t];
                    if (typeof fn !== 'function') {
                        if (h) unlisten.call(o, t, h.run);
                        on[t] = null;
                    } else if (h) {
                        h.fn = fn;
                    } else {
                        h = on[t] = { fn: fn, run: function (e) { h.fn.call(o, e); } };
                        listen.call(o, t, h.run);
                    }
                },
                enumerable: true, configurable: true
            });
        });
    }
    function reads(C, names) {
        names.forEach(function (k) {
            Object.defineProperty(C.prototype, k, { get: function () { return state(this)[k]; }, enumerable: true, configurable: true });
        });
    }
    // The list's [0], [1], … as own properties. Each reads its place in `items`, so a cue put in or
    // taken out anywhere adds or removes only the last one.
    var AT = [];
    function at(i) {
        return AT[i] || (AT[i] = { get: function () { return state(this).items[i]; }, enumerable: true, configurable: true });
    }
    function resize(list) {
        var s = state(list), n = s.items.length;
        for (; s.shown < n; s.shown++) Object.defineProperty(list, s.shown, at(s.shown));
        while (s.shown > n) delete list[--s.shown];
    }
    function illegal(name) { throw new TypeError("Failed to construct '" + name + "': Illegal constructor"); }
    function args(n, want, iface, method) {
        if (n < want) {
            throw new TypeError("Failed to execute '" + method + "' on '" + iface + "': " + want + ' argument' +
                (want > 1 ? 's' : '') + ' required, but only ' + n + ' present.');
        }
    }
    function iterable(C) { hide(C.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]); }

    class TrackEvent extends g.Event {
        constructor(type, dict) {
            super(type, dict);
            STATE.set(this, { track: dict && dict.track || null });
        }
    }
    reads(TrackEvent, ['track']);
    expose(TrackEvent, 'TrackEvent');

    // ---- cues
    var CUE_EVENTS = ['enter', 'exit'];
    function finite(v, name) {
        v = Number(v);
        if (!isFinite(v)) throw new TypeError("Failed to set the '" + name + "' property on 'TextTrackCue': The provided double value is non-finite.");
        return v;
    }
    class TextTrackCue extends ET {
        constructor(key, start, end, text) {
            if (key !== KEY) illegal('TextTrackCue');
            super();
            init(this, { track: null, id: '', start: start, end: end, pause: false, text: text, active: false });
        }
        get id() { return state(this).id; }
        set id(v) { state(this).id = String(v); }
        get startTime() { return state(this).start; }
        set startTime(v) { retime(this, 'start', finite(v, 'startTime')); }
        get endTime() { return state(this).end; }
        set endTime(v) { retime(this, 'end', finite(v, 'endTime')); }
        get pauseOnExit() { return state(this).pause; }
        set pauseOnExit(v) { state(this).pause = !!v; }
    }
    reads(TextTrackCue, ['track']);
    handlers(TextTrackCue, CUE_EVENTS);
    expose(TextTrackCue, 'TextTrackCue');
    function retime(cue, k, v) {
        var s = state(cue);
        if (s[k] === v) return;
        s[k] = v;
        if (!s.track) return;
        // As if taken out and put back (Chrome 148): one that is active now enters again.
        var ts = state(s.track);
        take(ts, cue);
        place(ts, cue);
    }

    var SETTINGS = {
        vertical: ['', 'rl', 'lr'], align: ['start', 'center', 'end', 'left', 'right']
    };
    class VTTCue extends TextTrackCue {
        constructor(start, end, text) {
            if (arguments.length < 3) throw new TypeError("Failed to construct 'VTTCue': 3 arguments required, but only " + arguments.length + ' present.');
            start = Number(start);
            end = Number(end);
            if (!isFinite(start) || !isFinite(end)) {
                throw new TypeError("Failed to construct 'VTTCue': The provided double value is non-finite.");
            }
            super(KEY, start, end, String(text));
            var s = state(this);
            s.vertical = ''; s.align = 'center';
            s.snapToLines = true; s.line = 'auto'; s.position = 'auto'; s.size = 100;
        }
        get text() { return state(this).text; }
        set text(v) { state(this).text = String(v); }
        get snapToLines() { return state(this).snapToLines; }
        set snapToLines(v) { state(this).snapToLines = !!v; }
        get line() { return state(this).line; }
        set line(v) { state(this).line = v === 'auto' ? v : number(v, 'line'); }
        get position() { return state(this).position; }
        set position(v) { state(this).position = v === 'auto' ? v : percent(v, 'position'); }
        get size() { return state(this).size; }
        set size(v) { state(this).size = percent(v, 'size'); }
        getCueAsHTML() { return cueText(state(this).text); }
    }
    Object.keys(SETTINGS).forEach(function (k) {
        Object.defineProperty(VTTCue.prototype, k, {
            get: function () { return state(this)[k]; },
            set: function (v) { v = String(v); if (SETTINGS[k].indexOf(v) >= 0) state(this)[k] = v; },
            enumerable: true, configurable: true
        });
    });
    expose(VTTCue, 'VTTCue');
    Object.defineProperty(VTTCue, 'length', { value: 3, configurable: true });
    function number(v, name) {
        v = Number(v);
        if (!isFinite(v)) throw new TypeError("Failed to set the '" + name + "' property on 'VTTCue': The provided double value is non-finite.");
        return v;
    }
    function percent(v, name) {
        v = number(v, name);
        if (v < 0 || v > 100) {
            throw new g.DOMException("Failed to set the '" + name + "' property on 'VTTCue': The value provided (" + v + ') is outside the range [0, 100].', 'IndexSizeError');
        }
        return v;
    }

    // WebVTT §6.4 cue text parsing and §6.5 DOM construction: text, b i u c ruby rt v lang.
    var TAGS = { b: 'b', i: 'i', u: 'u', ruby: 'ruby', rt: 'rt', c: 'span', v: 'span', lang: 'span' };
    var CHARS = { amp: '&', lt: '<', gt: '>', nbsp: '\u00a0', lrm: '\u200e', rlm: '\u200f' };
    function cueText(text) {
        var doc = g.document, root = doc.createDocumentFragment(), at = root, open = [];
        var part = /<([^>]*)(?:>|$)|([^<]+)/g, m;
        function plain(s) { return s.replace(/&(amp|lt|gt|nbsp|lrm|rlm);/g, function (_, n) { return CHARS[n]; }); }
        while ((m = part.exec(text))) {
            if (m[2] !== undefined) { at.appendChild(doc.createTextNode(plain(m[2]))); continue; }
            var tag = m[1];
            if (tag[0] === '/') {
                var name = tag.slice(1), top = open[open.length - 1];
                if (top === name) { open.pop(); at = at.parentNode; }
                else if (name === 'ruby' && top === 'rt') { open.length -= 2; at = at.parentNode.parentNode; }
                continue;
            }
            // A timestamp is a processing instruction in Chrome; documents here have none yet, so it is left out.
            var t = /^([a-z]*)((?:\.[^\s.]*)*)(?:\s+([^]*))?$/.exec(tag);
            if (!t || !TAGS.hasOwnProperty(t[1]) || (t[1] === 'rt' && open[open.length - 1] !== 'ruby')) continue;
            var el = doc.createElement(TAGS[t[1]]), classes = t[2].split('.').filter(Boolean).join(' ');
            var note = plain((t[3] || '').trim().replace(/\s+/g, ' '));
            if (t[1] === 'v') el.title = note;
            if (classes) el.className = classes;
            if (t[1] === 'lang') el.lang = note;
            at.appendChild(el);
            at = el;
            open.push(t[1]);
        }
        return root;
    }

    class TextTrackCueList {
        constructor(key) {
            if (key !== KEY) illegal('TextTrackCueList');
            STATE.set(this, { items: [], shown: 0 });
        }
        get length() { return state(this).items.length; }
        getCueById(id) {
            args(arguments.length, 1, 'TextTrackCueList', 'getCueById');
            id = String(id);
            return id && state(this).items.find(function (c) { return c.id === id; }) || null;
        }
    }
    iterable(TextTrackCueList);
    expose(TextTrackCueList, 'TextTrackCueList');
    function fill(list, items) { state(list).items = items; resize(list); }

    // ---- tracks
    var KINDS = ['subtitles', 'captions', 'descriptions', 'chapters', 'metadata'], MODES = ['disabled', 'hidden', 'showing'];
    class TextTrack extends ET {
        constructor(key, el, kind, label, language) {
            if (key !== KEY) illegal('TextTrack');
            super();
            init(this, {
                media: el, kind: kind, label: label, language: language, id: '',
                mode: 'hidden', all: new TextTrackCueList(KEY), now: new TextTrackCueList(KEY), added: 0
            });
        }
        get mode() { return state(this).mode; }
        set mode(v) {
            var s = state(this);
            v = String(v);
            if (MODES.indexOf(v) < 0 || v === s.mode) return;
            s.mode = v;
            if (v === 'disabled') rest(s);
            changed(s.media);
            march(s.media);
        }
        get cues() { var s = state(this); return s.mode === 'disabled' ? null : s.all; }
        get activeCues() {
            var s = state(this);
            if (s.media.readyState < 1) march(s.media);
            return s.mode === 'disabled' ? null : s.now;
        }
        addCue(cue) {
            args(arguments.length, 1, 'TextTrack', 'addCue');
            if (!(cue instanceof TextTrackCue)) throw new TypeError("Failed to execute 'addCue' on 'TextTrack': parameter 1 is not of type 'TextTrackCue'.");
            var s = state(this), c = state(cue);
            if (c.track) c.track.removeCue(cue);
            c.track = this;
            c.order = s.added++;
            place(s, cue);
        }
        removeCue(cue) {
            args(arguments.length, 1, 'TextTrack', 'removeCue');
            if (!(cue instanceof TextTrackCue)) throw new TypeError("Failed to execute 'removeCue' on 'TextTrack': parameter 1 is not of type 'TextTrackCue'.");
            var s = state(this), c = state(cue);
            if (c.track !== this) throw new g.DOMException("Failed to execute 'removeCue' on 'TextTrack': The specified cue is not listed in the TextTrack's list of cues.", 'NotFoundError');
            c.track = null;
            take(s, cue);
        }
    }
    reads(TextTrack, ['kind', 'label', 'language', 'id']);
    handlers(TextTrack, ['cuechange']);
    expose(TextTrack, 'TextTrack');
    function take(s, cue) {
        state(cue).active = false;
        [s.all, s.now].forEach(function (list) {
            var items = state(list).items, i = items.indexOf(cue);
            if (i >= 0) { items.splice(i, 1); resize(list); }
        });
    }
    function rest(s) {
        state(s.now).items.forEach(function (c) { state(c).active = false; });
        fill(s.now, []);
    }
    function before(a, b) {
        a = state(a); b = state(b);
        return (a.start - b.start || b.end - a.end || a.order - b.order) < 0;
    }
    // Puts a cue at its place in the track's list; the clock looks at it only if it is active, or is
    // the next to start.
    function place(s, cue) {
        var items = state(s.all).items, lo = 0, hi = items.length, c = state(cue);
        while (lo < hi) {
            var mid = lo + hi >> 1;
            if (before(items[mid], cue)) lo = mid + 1; else hi = mid;
        }
        items.splice(lo, 0, cue);
        resize(s.all);
        var el = s.media, t = el.currentTime, list = state(listOf(el));
        if (c.start <= t && t < c.end) march(el);
        else if (c.start > t && c.start < list.next && s.mode !== 'disabled') wake(el, list, t, c.start);
    }

    var LIST_EVENTS = ['change', 'addtrack', 'removetrack'];
    class TextTrackList extends ET {
        constructor(key) {
            if (key !== KEY) illegal('TextTrackList');
            super();
            // `begun`: the element has left its poster. `jumped`: a seek or a new source since the last
            // step. `next`: when the clock looks again (-Infinity: not by itself). `gone`: load() was called.
            init(this, { items: [], shown: 0, begun: false, jumped: true, gone: false, last: NaN, next: -Infinity, timer: 0 });
        }
        get length() { return state(this).items.length; }
        getTrackById(id) {
            args(arguments.length, 1, 'TextTrackList', 'getTrackById');
            id = String(id);
            return state(this).items.find(function (t) { return t.id === id; }) || null;
        }
    }
    iterable(TextTrackList);
    handlers(TextTrackList, LIST_EVENTS);
    expose(TextTrackList, 'TextTrackList');
    function listOf(el) {
        var list = LISTS.get(el);
        if (!list) LISTS.set(el, list = new TextTrackList(KEY));
        return list;
    }
    function changed(el) {
        __rk.queueTask(function () { fire(listOf(el), 'change'); });
    }
    function wake(el, s, t, next) {
        unpost(s.timer);
        s.next = el.paused || !(el.playbackRate > 0) ? -Infinity : next;
        if (isFinite(s.next)) {
            s.timer = post(function () { march(el); }, Math.min(1000, Math.max(4, (next - t) * 1000 / el.playbackRate)));
        }
    }

    // HTML §4.8.11.8 "time marches on", for the element's cues: which are active now, and their events.
    // A cue that playback ran over between two steps still counts; one that a seek jumped over does not.
    // Without a source no cue is active, and none gets an event for that.
    function march(el) {
        var list = LISTS.get(el);
        if (!list) return;
        var s = state(list), t = el.currentTime, from = s.last, played = !s.jumped, next = Infinity, out = [];
        var live = el.readyState > 0 && !s.gone;
        // No cue is active while the element still shows its poster: until the first play or seek.
        if (live) s.begun = s.begun || !el.paused || t > 0;
        // A seek counts when it ends.
        if (!s.begun || (live && el.seeking)) { s.next = -Infinity; return; }
        if (!live) {
            s.items.forEach(function (track) { rest(state(track)); });
            s.begun = false;
            s.jumped = true;
            return;
        }
        s.last = t;
        s.jumped = false;
        var order = 0;
        s.items.forEach(function (track) {
            var ts = state(track), now = [], moved = false;
            if (ts.mode === 'disabled') return;
            state(ts.all).items.forEach(function (cue) {
                var c = state(cue), on = c.start <= t && t < c.end;
                var missed = played && !on && !c.active && c.start > from && c.start <= t && c.end <= t;
                order++;
                if (on) now.push(cue);
                if (c.start > t) next = Math.min(next, c.start);
                if (on) next = Math.min(next, c.end);
                if (on !== c.active || missed) {
                    moved = true;
                    if (on || missed) out.push([c.start, order, cue, 'enter']);
                    if (!on) out.push([Math.max(c.start, c.end), order, cue, 'exit']);
                    if (!on && c.pause && played) el.pause();
                }
                c.active = on;
            });
            fill(ts.now, now);
            if (moved) out.push([Infinity, order, track, 'cuechange']);
        });
        out.sort(function (a, b) { return (a[0] === b[0] ? 0 : a[0] - b[0]) || a[1] - b[1]; });
        // Tasks, not timers: a hidden page's timer alignment does not hold them (VT2).
        if (out.length) __rk.queueTask(function () { out.forEach(function (e) { fire(e[2], e[3]); }); });
        wake(el, s, t, next);
    }

    Object.defineProperty(media, 'textTracks', { get: function () { readyState.call(this); return listOf(this); }, enumerable: true, configurable: true });
    media.addTextTrack = function addTextTrack(kind, label, language) {
        args(arguments.length, 1, 'HTMLMediaElement', 'addTextTrack');
        readyState.call(this);
        kind = String(kind);
        if (KINDS.indexOf(kind) < 0) {
            throw new TypeError("Failed to execute 'addTextTrack' on 'HTMLMediaElement': The provided value '" + kind + "' is not a valid enum value of type TextTrackKind.");
        }
        var list = listOf(this), s = state(list), el = this;
        var track = new TextTrack(KEY, this, kind, label === undefined ? '' : String(label), language === undefined ? '' : String(language));
        if (!s.items.length) {
            ['timeupdate', 'playing', 'seeking', 'seeked', 'pause', 'ended', 'emptied', 'ratechange'].forEach(function (type) {
                listen.call(el, type, function () {
                    if (type === 'seeking') s.jumped = true;
                    if (type === 'seeked') s.begun = true;
                    if (type === 'emptied') s.gone = false;
                    march(el);
                });
            });
        }
        s.items.push(track);
        resize(list);
        __rk.queueTask(function () { fire(list, 'addtrack', track); });
        changed(this);
        return track;
    };
    // load() drops the old source at once; the element's own state follows at the engine's next turn.
    var load = media.load;
    media.load = ({ load() {
        load.call(this);
        var list = LISTS.get(this), s = list && state(list);
        if (s && s.begun && this.readyState > 0) { s.gone = true; march(this); }
    } }).load;
})(globalThis);
