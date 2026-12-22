// The rest of an input's, select's and textarea's reflected attributes, and
// what the typed values read and write: valueAsNumber, valueAsDate, stepUp
// and stepDown (HTML §4.10.5). Evaluated after web_forms.js. The rules for
// each are pinned by input_attributes_chrome148.json.
(function (g) {
    function P(name) { var C = g[name]; return C && C.prototype; }
    var Input = P('HTMLInputElement'), Select = P('HTMLSelectElement'), Area = P('HTMLTextAreaElement');
    if (!Input || !Select || !Area) return;
    var DOMException = g.DOMException;
    function def(proto, name, get, set) {
        Object.defineProperty(proto, name, { get: get, set: set, configurable: true, enumerable: true });
    }
    function str(proto, prop, attr) {
        def(proto, prop, function () { var v = this.getAttribute(attr); return v === null ? '' : v; },
            function (v) { this.setAttribute(attr, String(v)); });
    }
    // HTML §2.4.4.2 "rules for parsing non-negative integers", `long` range.
    function whole(v) {
        var m = /^[\t\n\f\r ]*\+?([0-9]+)/.exec(v === null ? '' : v), n = m ? Number(m[1]) : NaN;
        return n <= 2147483647 ? n : NaN;
    }
    function method(proto, name, fn) {
        Object.defineProperty(proto, name, { value: fn, writable: true, configurable: true, enumerable: true });
    }

    ['min', 'max', 'step', 'pattern', 'accept', 'alt', 'align'].forEach(function (n) { str(Input, n, n); });
    str(Input, 'dirName', 'dirname');
    str(Input, 'useMap', 'usemap');
    str(Area, 'dirName', 'dirname');
    str(Area, 'wrap', 'wrap');
    def(Input, 'multiple', function () { return this.hasAttribute('multiple'); },
        function (v) { this.toggleAttribute('multiple', !!v); });
    def(Input, 'src', function () {
        var v = this.getAttribute('src');
        if (v === null || v === '') return '';
        try { return new g.URL(v, this.baseURI).href; } catch (e) { return v; }
    }, function (v) { this.setAttribute('src', String(v)); });
    def(Select, 'size', function () { return whole(this.getAttribute('size')) || 0; },
        function (v) { v = v >>> 0; this.setAttribute('size', String(v > 2147483647 ? 0 : v)); });
    // An image button's size on the page; any other input has none.
    ['width', 'height'].forEach(function (n) {
        def(Input, n, function () {
            if (this.type !== 'image') return 0;
            var box = this.isConnected ? this.getBoundingClientRect()[n] : 0;
            return Math.round(box) || (this.isConnected ? 0 : whole(this.getAttribute(n)) || 0);
        }, function (v) { v = v >>> 0; this.setAttribute(n, String(v > 2147483647 ? 0 : v)); });
    });

    // ---- autocomplete: the attribute's autofill detail tokens when they are
    // valid ones, in lower case, else '' (HTML §4.10.18.7.2).
    var FIELDS = ('name honorific-prefix given-name additional-name family-name honorific-suffix nickname username ' +
        'new-password current-password one-time-code organization-title organization street-address address-line1 ' +
        'address-line2 address-line3 address-level4 address-level3 address-level2 address-level1 country country-name ' +
        'postal-code cc-name cc-given-name cc-additional-name cc-family-name cc-number cc-exp cc-exp-month cc-exp-year ' +
        'cc-csc cc-type transaction-currency transaction-amount language bday bday-day bday-month bday-year sex url photo').split(' ');
    var CONTACT_FIELDS = ('tel tel-country-code tel-national tel-area-code tel-local tel-local-prefix tel-local-suffix ' +
        'tel-extension email impp').split(' ');
    function autocomplete(el) {
        var v = el.getAttribute('autocomplete');
        var tokens = v === null ? [] : v.toLowerCase().split(/[\t\n\f\r ]+/).filter(Boolean);
        if (!tokens.length) return '';
        if (tokens.length === 1 && (tokens[0] === 'on' || tokens[0] === 'off')) {
            return el.localName === 'input' && el.type === 'hidden' ? '' : tokens[0];
        }
        var rest = tokens.slice();
        if (rest[rest.length - 1] === 'webauthn') {
            rest.pop();
            if (!rest.length) return el.localName === 'select' ? '' : 'webauthn';
        }
        var field = rest.pop(), contact = CONTACT_FIELDS.indexOf(field) >= 0;
        if (!contact && FIELDS.indexOf(field) < 0) return '';
        if (contact && /^(home|work|mobile|fax|pager)$/.test(rest[rest.length - 1])) rest.pop();
        if (/^(shipping|billing)$/.test(rest[rest.length - 1])) rest.pop();
        if (rest.length && /^section-/.test(rest[rest.length - 1])) rest.pop();
        return rest.length ? '' : tokens.join(' ');
    }
    [Input, Select, Area].forEach(function (C) {
        def(C, 'autocomplete', function () { return autocomplete(this); }, function (v) { this.setAttribute('autocomplete', String(v)); });
    });

    // ---- typed values: each type's value as a number, and back. Dates are
    // milliseconds from 1970 in UTC; a month is a number of months.
    var DAY = 86400000, WEEK = 7 * DAY;
    function pad(n, w) { n = String(n); while (n.length < w) n = '0' + n; return n; }
    function utc(y, m, d) { var t = new Date(0); t.setUTCFullYear(y, m, d); return t.getTime(); }
    function date(v) {
        var m = /^(\d{4,})-(\d\d)-(\d\d)$/.exec(v);
        if (!m || +m[1] < 1) return NaN;
        var t = utc(+m[1], m[2] - 1, +m[3]), d = new Date(t);
        return d.getUTCMonth() === m[2] - 1 && d.getUTCDate() === +m[3] ? t : NaN;
    }
    function time(v) {
        var m = /^(\d\d):(\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/.exec(v);
        if (!m || m[1] > 23 || m[2] > 59 || m[3] > 59) return NaN;
        return ((+m[1] * 60 + +m[2]) * 60 + +(m[3] || 0)) * 1000 + +((m[4] || '0') + '00').slice(0, 3);
    }
    function dateText(t) { var d = new Date(t); return pad(d.getUTCFullYear(), 4) + '-' + pad(d.getUTCMonth() + 1, 2) + '-' + pad(d.getUTCDate(), 2); }
    function timeText(t) {
        t = ((t % DAY) + DAY) % DAY;
        var ms = Math.floor(t) % 1000, s = Math.floor(t / 1000) % 60;
        return pad(Math.floor(t / 3600000), 2) + ':' + pad(Math.floor(t / 60000) % 60, 2) +
            (s || ms ? ':' + pad(s, 2) + (ms ? '.' + pad(ms, 3) : '') : '');
    }
    // The Monday of ISO week 1 of a year.
    function firstMonday(y) { var t = utc(y, 0, 4); return t - ((new Date(t).getUTCDay() + 6) % 7) * DAY; }
    function number(v) { return /^-?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(v) ? Number(v) : NaN; }
    var KINDS = {
        number: { read: number, write: String, scale: 1, step: 1 },
        range: { read: number, write: String, scale: 1, step: 1 },
        date: { read: date, write: dateText, scale: DAY, step: 1, dated: true, least: -62135596800000 },
        time: { read: time, write: timeText, scale: 1000, step: 60, dated: true },
        'datetime-local': {
            read: function (v) { var m = /^([^T ]+)[T ](.+)$/.exec(v); return m ? date(m[1]) + time(m[2]) : NaN; },
            write: function (t) { return dateText(t) + 'T' + timeText(t); }, scale: 1000, step: 60, least: -62135596800000
        },
        month: {
            read: function (v) { var m = /^(\d{4,})-(\d\d)$/.exec(v); return m && +m[1] > 0 && m[2] >= 1 && m[2] <= 12 ? (m[1] - 1970) * 12 + (m[2] - 1) : NaN; },
            write: function (n) { n = Math.floor(n); var y = 1970 + Math.floor(n / 12); return pad(y, 4) + '-' + pad(((n % 12) + 12) % 12 + 1, 2); },
            scale: 1, step: 1, least: -23628,
            toDate: function (n) { return utc(1970 + Math.floor(n / 12), ((n % 12) + 12) % 12, 1); },
            fromDate: function (t) { var d = new Date(t); return (d.getUTCFullYear() - 1970) * 12 + d.getUTCMonth(); }, dated: true
        },
        week: {
            read: function (v) {
                var m = /^(\d{4,})-W(\d\d)$/.exec(v);
                if (!m || +m[1] < 1 || +m[2] < 1) return NaN;
                var t = firstMonday(+m[1]) + (m[2] - 1) * WEEK;
                return t < firstMonday(+m[1] + 1) ? t : NaN;
            },
            write: function (t) {
                var monday = t - (((new Date(t).getUTCDay() + 6) % 7) * DAY), y = new Date(monday + 3 * DAY).getUTCFullYear();
                return pad(y, 4) + '-W' + pad(Math.floor((monday - firstMonday(y)) / WEEK) + 1, 2);
            },
            scale: WEEK, step: 1, dated: true, base: -259200000, least: -62135596800000
        }
    };
    Object.setPrototypeOf(KINDS, null);
    var MAX_DATE = 8.64e15;
    function kindOf(el) { return KINDS[el.type] || null; }
    function current(el, kind) { return kind.read(el.value); }
    function writable(kind, n) {
        return kind.write === String || (Math.abs(n) <= MAX_DATE && !(n < kind.least));
    }
    function invalid(el, what) {
        return new DOMException("Failed to " + what + " 'HTMLInputElement': This input element does not support " +
            (/Date/.test(what) ? 'Date' : 'Number') + ' values.', 'InvalidStateError');
    }
    def(Input, 'valueAsNumber', function () {
        var kind = kindOf(this);
        return kind ? current(this, kind) : NaN;
    }, function (v) {
        v = Number(v);
        if (v === Infinity || v === -Infinity) {
            throw new TypeError("Failed to set the 'valueAsNumber' property on 'HTMLInputElement': The value provided is infinite.");
        }
        var kind = kindOf(this);
        if (!kind) throw invalid(this, "set the 'valueAsNumber' property on");
        this.value = v === v && writable(kind, v) ? kind.write(v) : '';
    });
    def(Input, 'valueAsDate', function () {
        var kind = kindOf(this), n = kind && kind.dated ? current(this, kind) : NaN;
        return n === n ? new Date(kind.toDate ? kind.toDate(n) : n) : null;
    }, function (v) {
        if (v !== null && v !== undefined && !(v instanceof Date)) {
            throw new TypeError("Failed to set the 'valueAsDate' property on 'HTMLInputElement': The provided value is not a Date.");
        }
        var kind = kindOf(this);
        if (!kind || !kind.dated) throw invalid(this, "set the 'valueAsDate' property on");
        var t = v ? v.getTime() : NaN;
        if (t === t && kind.fromDate) t = kind.fromDate(t);
        this.value = t === t && writable(kind, t) ? kind.write(t) : '';
    });

    // ---- stepUp / stepDown (HTML §4.10.5.4)
    function decimals(s) { var m = /\.(\d+)/.exec(s); return m ? m[1].length : 0; }
    function step(el, by, name) {
        var kind = kindOf(el);
        var raw = el.getAttribute('step');
        if (!kind || (raw !== null && raw.toLowerCase() === 'any')) {
            throw new DOMException("Failed to execute '" + name + "' on 'HTMLInputElement': This form element " +
                (kind ? 'does not have an allowed value step.' : 'is not steppable.'), 'InvalidStateError');
        }
        var size = raw === null ? NaN : number(raw);
        size = (size > 0 ? size : kind.step) * kind.scale;
        var min = kind.read(el.getAttribute('min') || ''), max = kind.read(el.getAttribute('max') || '');
        if (el.type === 'range') { if (min !== min) min = 0; if (max !== max) max = 100; }
        if (min > max) return;
        var base = min === min ? min : kind.read(el.getAttribute('value') || '');
        if (base !== base) base = kind.base || 0;
        var was = current(el, kind), n = was === was ? was : 0;
        var places = kind.write === String ? Math.max(decimals(String(size)), decimals(String(base)), decimals(String(n))) : 0;
        function tidy(x) { return places ? Number(x.toFixed(Math.min(places, 20))) : kind.write === String ? x : Math.round(x); }
        var at = (n - base) / size, near = Math.round(at);
        if (Math.abs(at - near) > 1e-9) {
            n = tidy(base + (by < 0 ? Math.floor(at) : Math.ceil(at)) * size);
            by -= by < 0 ? -1 : 1;
        }
        n = tidy(n + by * size);
        if (min === min && n < min) n = min;
        if (max === max && n > max) n = tidy(base + Math.floor((max - base) / size) * size);
        // Never the other way from where it was.
        if (was === was && (name === 'stepUp' ? n < was : n > was)) return;
        if (writable(kind, n)) el.value = kind.write(n);
    }
    method(Input, 'stepUp', function stepUp(n) { step(this, n === undefined ? 1 : n | 0, 'stepUp'); });
    method(Input, 'stepDown', function stepDown(n) { step(this, n === undefined ? -1 : -(n | 0), 'stepDown'); });
})(globalThis);
