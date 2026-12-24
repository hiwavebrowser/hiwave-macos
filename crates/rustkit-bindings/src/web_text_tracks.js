// Text tracks of media elements (HTML §4.8.11.11, WebVTT §4): `textTracks`, `addTextTrack`,
// TextTrack, its cues, and their events as the playback position passes them. For scripts that
// read or draw cues themselves (players, hls.js): nothing is painted here, and `<track>` elements
// are not loaded. Answers are Chrome 148's (docs/diagnostics/2026-12-23/text_tracks_cft148.json).
(function (g) {
    'use strict';
    var ET = g.EventTarget, KEY = {}, STATE = new WeakMap(), LISTS = new WeakMap();
    var post = g.setTimeout, unpost = g.clearTimeout;
    var media = g.HTMLMediaElement.prototype;
    function hide(o, name, v) { Object.defineProperty(o, name, { value: v, writable: true, configurable: true }); }
    function expose(C, name) {
        Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
        hide(g, name, C);
    }
    function state(o) {
        var s = STATE.get(o);
        if (!s) throw new TypeError('Illegal invocation');
        return s;
    }
    function init(o, s, types) {
        s.on = {};
        STATE.set(o, s);
        types.forEach(function (t) {
            o.addEventListener(t, function (e) { var h = s.on[t]; if (h) h.call(o, e); });
        });
    }
    function handlers(C, types) {
        types.forEach(function (t) {
            Object.defineProperty(C.prototype, 'on' + t, {
                get: function () { return state(this).on[t] || null; },
                set: function (h) { state(this).on[t] = typeof h === 'function' ? h : null; },
                enumerable: true, configurable: true
            });
        });
    }
    function reads(C, names) {
        names.forEach(function (k) {
            Object.defineProperty(C.prototype, k, { get: function () { return state(this)[k]; }, enumerable: true, configurable: true });
        });
    }
    // The list's [0], [1], … as own properties.
    function index(list, items) {
        for (var i = 0; i < items.length; i++) {
            Object.defineProperty(list, i, { value: items[i], enumerable: true, configurable: true });
        }
        for (; Object.prototype.hasOwnProperty.call(list, i); i++) delete list[i];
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
            init(this, { track: null, id: '', start: start, end: end, pause: false, text: text, active: false }, CUE_EVENTS);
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
        if (s.track) { arrange(state(s.track)); march(state(s.track).media, false); }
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
            STATE.set(this, { items: [] });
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
    function fill(list, items) { state(list).items = items; index(list, items); }

    // ---- tracks
    var KINDS = ['subtitles', 'captions', 'descriptions', 'chapters', 'metadata'], MODES = ['disabled', 'hidden', 'showing'];
    class TextTrack extends ET {
        constructor(key, el, kind, label, language) {
            if (key !== KEY) illegal('TextTrack');
            super();
            init(this, {
                media: el, kind: kind, label: label, language: language, id: '',
                mode: 'hidden', all: new TextTrackCueList(KEY), now: new TextTrackCueList(KEY), added: 0
            }, ['cuechange']);
        }
        get mode() { return state(this).mode; }
        set mode(v) {
            var s = state(this);
            v = String(v);
            if (MODES.indexOf(v) < 0 || v === s.mode) return;
            s.mode = v;
            if (v === 'disabled') {
                state(s.all).items.forEach(function (c) { state(c).active = false; });
                fill(s.now, []);
            }
            changed(s.media);
            march(s.media, false);
        }
        get cues() { var s = state(this); return s.mode === 'disabled' ? null : s.all; }
        get activeCues() { var s = state(this); return s.mode === 'disabled' ? null : s.now; }
        addCue(cue) {
            args(arguments.length, 1, 'TextTrack', 'addCue');
            if (!(cue instanceof TextTrackCue)) throw new TypeError("Failed to execute 'addCue' on 'TextTrack': parameter 1 is not of type 'TextTrackCue'.");
            var s = state(this), c = state(cue);
            if (c.track) c.track.removeCue(cue);
            c.track = this;
            c.order = s.added++;
            state(s.all).items.push(cue);
            arrange(s);
            march(s.media, false);
        }
        removeCue(cue) {
            args(arguments.length, 1, 'TextTrack', 'removeCue');
            if (!(cue instanceof TextTrackCue)) throw new TypeError("Failed to execute 'removeCue' on 'TextTrack': parameter 1 is not of type 'TextTrackCue'.");
            var s = state(this), c = state(cue);
            if (c.track !== this) throw new g.DOMException("Failed to execute 'removeCue' on 'TextTrack': The specified cue is not listed in the TextTrack's list of cues.", 'NotFoundError');
            c.track = null;
            c.active = false;
            function others(x) { return x !== cue; }
            fill(s.all, state(s.all).items.filter(others));
            fill(s.now, state(s.now).items.filter(others));
        }
    }
    reads(TextTrack, ['kind', 'label', 'language', 'id']);
    handlers(TextTrack, ['cuechange']);
    expose(TextTrack, 'TextTrack');
    function arrange(s) {
        fill(s.all, state(s.all).items.sort(function (a, b) {
            a = state(a); b = state(b);
            return a.start - b.start || (b.end === a.end ? 0 : b.end - a.end) || a.order - b.order;
        }));
    }

    var LIST_EVENTS = ['change', 'addtrack', 'removetrack'];
    class TextTrackList extends ET {
        constructor(key) {
            if (key !== KEY) illegal('TextTrackList');
            super();
            init(this, { items: [], begun: false, last: NaN, timer: 0 }, LIST_EVENTS);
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
        post(function () { listOf(el).dispatchEvent(new g.Event('change')); }, 0);
    }

    // HTML §4.8.11.8 "time marches on", for the element's cues: which are active now, and their events.
    // `playing`: time passed by playback since the last call, so a cue it jumped over still counts.
    function march(el, playing) {
        var list = LISTS.get(el);
        if (!list) return;
        var s = state(list), t = el.currentTime, from = s.last, next = Infinity, out = [];
        s.last = t;
        // No cue is active while the element still shows its poster: until the first play or seek.
        s.begun = s.begun || !el.paused || t > 0;
        if (el.readyState < 1 || !s.begun) return;
        var order = 0;
        s.items.forEach(function (track) {
            var ts = state(track), now = [], moved = false;
            if (ts.mode === 'disabled') return;
            state(ts.all).items.forEach(function (cue) {
                var c = state(cue), on = c.start <= t && t < c.end, missed = playing && !on && !c.active && c.start >= from && c.end <= t;
                order++;
                if (on) now.push(cue);
                if (c.start > t) next = Math.min(next, c.start);
                if (on) next = Math.min(next, c.end);
                if (on !== c.active || missed) {
                    moved = true;
                    if (on || missed) out.push([c.start, order, cue, 'enter']);
                    if (!on) out.push([Math.max(c.start, c.end), order, cue, 'exit']);
                    if (!on && c.pause && playing) el.pause();
                }
                c.active = on;
            });
            fill(ts.now, now);
            if (moved) out.push([Infinity, order, track, 'cuechange']);
        });
        out.sort(function (a, b) { return (a[0] === b[0] ? 0 : a[0] - b[0]) || a[1] - b[1]; });
        if (out.length) post(function () { out.forEach(function (e) { e[2].dispatchEvent(new g.Event(e[3])); }); }, 0);
        unpost(s.timer);
        if (!el.paused && next < Infinity && el.playbackRate > 0) {
            s.timer = post(function () { march(el, true); }, Math.min(1000, Math.max(4, (next - t) * 1000 / el.playbackRate)));
        }
    }

    Object.defineProperty(media, 'textTracks', { get: function () { return listOf(this); }, enumerable: true, configurable: true });
    media.addTextTrack = function addTextTrack(kind, label, language) {
        args(arguments.length, 1, 'HTMLMediaElement', 'addTextTrack');
        kind = String(kind);
        if (KINDS.indexOf(kind) < 0) {
            throw new TypeError("Failed to execute 'addTextTrack' on 'HTMLMediaElement': The provided value '" + kind + "' is not a valid enum value of type TextTrackKind.");
        }
        var list = listOf(this), s = state(list), el = this;
        var track = new TextTrack(KEY, this, kind, label === undefined ? '' : String(label), language === undefined ? '' : String(language));
        if (!s.items.length) {
            ['timeupdate', 'playing', 'seeked', 'pause', 'ended', 'emptied', 'ratechange'].forEach(function (type) {
                el.addEventListener(type, function () {
                    if (type === 'seeked') s.begun = true;
                    if (type === 'emptied') s.begun = false;
                    march(el, type === 'timeupdate' && !el.seeking && !el.paused);
                });
            });
        }
        s.items.push(track);
        index(list, s.items);
        post(function () { list.dispatchEvent(new TrackEvent('addtrack', { track: track })); }, 0);
        changed(this);
        return track;
    };
})(globalThis);
