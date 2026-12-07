// Media Source Extensions (MEDIA-AVF Milestone 2, docs/design/MEDIA_AVF.md §4.2):
// MediaSource, SourceBuffer, SourceBufferList and navigator.mediaCapabilities.
//
// Types are answered by the engine (`__rk.mediaCall` op `mseType`, web_media.rs): yes
// only to what RustKit demuxes and decodes. A MediaSource stays closed until an element
// attaches it (the attach comes with the element's playback path); the coded-frame
// state machine is rustkit_media::mse.
(function (g) {
    'use strict';
    var call = __rk.mediaCall;
    var ET = g.EventTarget;
    var KEY = {};
    var STATE = new WeakMap();
    function dom(msg, name) { return new g.DOMException(msg, name); }
    function hide(o, name, v) { Object.defineProperty(o, name, { value: v, writable: true, configurable: true }); }
    function needArgs(n, want, iface, method) {
        if (n < want) {
            throw new TypeError("Failed to execute '" + method + "' on '" + iface + "': " + want +
                " argument" + (want > 1 ? 's' : '') + " required, but only " + n + " present.");
        }
    }
    function state(o, iface) {
        var s = STATE.get(o);
        if (!s) throw new TypeError('Illegal invocation');
        return s;
    }
    function supported(type) { return call(0, 0, 'mseType', String(type)) === true; }
    // on<type> handler attributes: each runs from a listener added at construction.
    function handlers(proto, types) {
        types.forEach(function (t) {
            Object.defineProperty(proto, 'on' + t, {
                get: function () { return state(this).on[t] || null; },
                set: function (h) { state(this).on[t] = typeof h === 'function' ? h : null; },
                enumerable: true, configurable: true
            });
        });
    }
    function wire(obj, st, types) {
        st.on = {};
        types.forEach(function (t) {
            obj.addEventListener(t, function (e) { var h = st.on[t]; if (h) h.call(obj, e); });
        });
    }
    function tag(C, name) {
        Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name });
        hide(g, name, C);
    }

    // ---- SourceBufferList (MSE §2.4)
    var LIST_EVENTS = ['addsourcebuffer', 'removesourcebuffer'];
    class SourceBufferList extends ET {
        constructor(key) {
            if (key !== KEY) throw new TypeError('Illegal constructor');
            super();
            var st = { items: [] };
            STATE.set(this, st);
            wire(this, st, LIST_EVENTS);
        }
        get length() { return state(this).items.length; }
    }
    handlers(SourceBufferList.prototype, LIST_EVENTS);
    tag(SourceBufferList, 'SourceBufferList');

    // ---- SourceBuffer (MSE §2.3); made only by addSourceBuffer.
    var SB_EVENTS = ['updatestart', 'update', 'updateend', 'error', 'abort'];
    class SourceBuffer extends ET {
        constructor(key) {
            if (key !== KEY) throw new TypeError('Illegal constructor');
            super();
            var st = { updating: false, mode: 'segments', offset: 0, windowStart: 0, windowEnd: Infinity };
            STATE.set(this, st);
            wire(this, st, SB_EVENTS);
        }
        get updating() { return state(this).updating; }
        get mode() { return state(this).mode; }
        get timestampOffset() { return state(this).offset; }
        get appendWindowStart() { return state(this).windowStart; }
        get appendWindowEnd() { return state(this).windowEnd; }
    }
    handlers(SourceBuffer.prototype, SB_EVENTS);
    tag(SourceBuffer, 'SourceBuffer');

    // ---- MediaSource (MSE §2.2)
    var MS_EVENTS = ['sourceopen', 'sourceended', 'sourceclose'];
    function notOpen(method) {
        return dom("Failed to execute '" + method + "' on 'MediaSource': The MediaSource's readyState is not 'open'.", 'InvalidStateError');
    }
    class MediaSource extends ET {
        constructor() {
            super();
            var st = { readyState: 'closed', duration: NaN, buffers: new SourceBufferList(KEY), active: new SourceBufferList(KEY) };
            STATE.set(this, st);
            wire(this, st, MS_EVENTS);
        }
        get readyState() { return state(this).readyState; }
        get sourceBuffers() { return state(this).buffers; }
        get activeSourceBuffers() { return state(this).active; }
        get duration() { return state(this).duration; }
        set duration(v) {
            var st = state(this);
            v = Number(v);
            if (v !== v || v < 0) {
                throw new TypeError("Failed to set the 'duration' property on 'MediaSource': The value provided (" + v + ") is negative or NaN.");
            }
            if (st.readyState !== 'open') {
                throw dom("Failed to set the 'duration' property on 'MediaSource': The MediaSource's readyState is not 'open'.", 'InvalidStateError');
            }
            st.duration = v;
        }
        addSourceBuffer(type) {
            var st = state(this);
            needArgs(arguments.length, 1, 'MediaSource', 'addSourceBuffer');
            type = String(type);
            if (type === '') throw new TypeError("Failed to execute 'addSourceBuffer' on 'MediaSource': The type provided is empty.");
            if (!supported(type)) {
                throw dom("Failed to execute 'addSourceBuffer' on 'MediaSource': The type provided ('" + type + "') is unsupported.", 'NotSupportedError');
            }
            if (st.readyState !== 'open') throw notOpen('addSourceBuffer');
            // Only an attached MediaSource opens; the attach is the next step.
            throw notOpen('addSourceBuffer');
        }
        removeSourceBuffer(sb) {
            var st = state(this);
            needArgs(arguments.length, 1, 'MediaSource', 'removeSourceBuffer');
            if (!(sb instanceof SourceBuffer)) {
                throw new TypeError("Failed to execute 'removeSourceBuffer' on 'MediaSource': parameter 1 is not of type 'SourceBuffer'.");
            }
            if (state(st.buffers).items.indexOf(sb) < 0) {
                throw dom("Failed to execute 'removeSourceBuffer' on 'MediaSource': The SourceBuffer provided is not contained in this MediaSource.", 'NotFoundError');
            }
        }
        endOfStream() {
            if (state(this).readyState !== 'open') throw notOpen('endOfStream');
        }
        setLiveSeekableRange(start, end) {
            needArgs(arguments.length, 2, 'MediaSource', 'setLiveSeekableRange');
            if (state(this).readyState !== 'open') throw notOpen('setLiveSeekableRange');
        }
        clearLiveSeekableRange() {
            if (state(this).readyState !== 'open') throw notOpen('clearLiveSeekableRange');
        }
        static isTypeSupported(type) {
            needArgs(arguments.length, 1, 'MediaSource', 'isTypeSupported');
            return supported(type);
        }
        // No MediaSource in workers: pages keep the main-thread path.
        static get canConstructInDedicatedWorker() { return false; }
    }
    handlers(MediaSource.prototype, MS_EVENTS);
    tag(MediaSource, 'MediaSource');

    // ---- navigator.mediaCapabilities (Media Capabilities §3), decodingInfo answered
    // from the same table: media-source from isTypeSupported, file from canPlayType.
    function MediaCapabilities(key) {
        if (key !== KEY) throw new TypeError('Illegal constructor');
    }
    MediaCapabilities.prototype.decodingInfo = function decodingInfo(config) {
        try {
            needArgs(arguments.length, 1, 'MediaCapabilities', 'decodingInfo');
            if (!config || typeof config !== 'object') {
                throw new TypeError("Failed to execute 'decodingInfo' on 'MediaCapabilities': The provided value is not of type 'MediaDecodingConfiguration'.");
            }
            var type = config.type;
            if (type !== 'file' && type !== 'media-source' && type !== 'webrtc') {
                throw new TypeError("Failed to execute 'decodingInfo' on 'MediaCapabilities': The provided value '" + type + "' is not a valid enum value of type MediaDecodingType.");
            }
            if (!config.video && !config.audio) {
                throw new TypeError("Failed to execute 'decodingInfo' on 'MediaCapabilities': The configuration dictionary has neither |video| nor |audio| specified.");
            }
            var ok = true;
            [config.video, config.audio].forEach(function (c) {
                if (!c) return;
                if (typeof c.contentType !== 'string' || c.contentType === '') {
                    throw new TypeError("Failed to execute 'decodingInfo' on 'MediaCapabilities': The contentType is not a valid MIME type.");
                }
                var yes = type === 'media-source' ? supported(c.contentType)
                    : type === 'file' ? call(0, 0, 'canPlayType', c.contentType) !== '' : false;
                ok = ok && yes;
            });
            var configuration = {};
            Object.keys(config).forEach(function (k) { configuration[k] = config[k]; });
            return Promise.resolve({ supported: ok, smooth: ok, powerEfficient: ok, configuration: configuration });
        } catch (e) {
            return Promise.reject(e);
        }
    };
    Object.defineProperty(MediaCapabilities.prototype, Symbol.toStringTag, { value: 'MediaCapabilities' });
    hide(g, 'MediaCapabilities', MediaCapabilities);
    var capabilities = new MediaCapabilities(KEY);
    var nav = g.navigator;
    if (nav) {
        var host = Object.getPrototypeOf(nav) && Object.getPrototypeOf(nav) !== Object.prototype ? Object.getPrototypeOf(nav) : nav;
        Object.defineProperty(host, 'mediaCapabilities', { get: function () { return capabilities; }, enumerable: true, configurable: true });
    }
})(globalThis);
