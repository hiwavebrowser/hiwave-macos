// Constraint validation (HTML §4.10.21): validity, validationMessage, willValidate, setCustomValidity,
// checkValidity and reportValidity on every listed element, and a form's own check and report, which a
// submission runs. Flags and messages are Chrome for Testing 148.0.7778.216's in en-US
// (docs/diagnostics/2026-12-21/form_validity_cft148.json, form_report_cft148.json).
//
// Reporting focuses the first invalid control that takes the focus and hands its message to the engine,
// which shows it at the control (validity_bubble.rs).
//
// Stated limit: the user's partly typed date or number is not seen here (`badInput` stays false).
(function (g) {
    var internals = g.__rkValidityInternals;
    delete g.__rkValidityInternals;
    if (!internals || typeof g.HTMLInputElement !== 'function') return;
    var F = __rk.formState, URL_ = g.URL, Regex = g.RegExp, D = g.Date;
    var focusOf = g.HTMLElement.prototype.focus, intoView = g.Element.prototype.scrollIntoView;
    var custom = new WeakMap();
    var own = new WeakMap(); // form-associated custom element -> what reads its message

    function getter(proto, name, fn) {
        Object.defineProperty(proto, name, { get: fn, configurable: true, enumerable: true });
    }
    function method(proto, name, fn) {
        Object.defineProperty(proto, name, { value: fn, writable: true, configurable: true, enumerable: true });
    }

    // ---- candidates (§4.10.21.1)
    function disabled(el) {
        if (el.hasAttribute('disabled')) return true;
        for (var child = el, p = el.parentNode; p; child = p, p = p.parentNode) {
            if (p.localName !== 'fieldset' || !p.hasAttribute('disabled')) continue;
            var legend = null;
            for (var c = p.firstChild; c && !legend; c = c.nextSibling) if (c.localName === 'legend') legend = c;
            if (child !== legend) return true;
        }
        return false;
    }
    var TEXTUAL = /^(text|search|url|tel|email|password)$/;
    var BARRED = /^(hidden|reset|button|image)$/;
    function candidate(el) {
        var n = el.localName;
        if (n === 'input' ? BARRED.test(el.type) || el.hasAttribute('readonly')
            : n === 'textarea' ? el.hasAttribute('readonly')
            : n === 'button' ? el.type !== 'submit' : n !== 'select') return false;
        return !disabled(el) && !el.closest('datalist');
    }

    // ---- numbers and dates: each type's value as a number, its step, and how a bound reads in a message
    // The page chooses these texts, of any length: a digit has one place to match, so no pattern goes back over them.
    var NUMBER = /^-?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?$/;
    function pad(n, w) { n = String(n); while (n.length < w) n = '0' + n; return n; }
    function utc(y, m, d) { var t = new D(0); t.setUTCFullYear(y, m, d); return t.getTime(); }
    function parseDay(s) {
        var m = /^(\d{4,6})-(\d\d)-(\d\d)$/.exec(s);
        if (!m || +m[1] < 1) return NaN;
        var t = utc(+m[1], m[2] - 1, +m[3]), d = new D(t);
        return d.getUTCMonth() === m[2] - 1 && d.getUTCDate() === +m[3] ? t : NaN;
    }
    function parseClock(s) {
        var m = /^(\d\d):(\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/.exec(s);
        if (!m || m[1] > 23 || m[2] > 59 || (m[3] || 0) > 59) return NaN;
        return ((+m[1] * 60 + +m[2]) * 60 + +(m[3] || 0)) * 1000 + +((m[4] || '') + '000').slice(0, 3);
    }
    // The Monday of ISO week 1 of `y`.
    function weekOne(y) {
        var t = utc(y, 0, 4);
        return t - ((new D(t).getUTCDay() + 6) % 7) * 864e5;
    }
    function showDay(t) {
        var d = new D(t);
        return pad(d.getUTCMonth() + 1, 2) + '/' + pad(d.getUTCDate(), 2) + '/' + pad(d.getUTCFullYear(), 4);
    }
    function showClock(t) {
        t = ((t % 864e5) + 864e5) % 864e5;
        var h = Math.floor(t / 36e5), s = Math.floor(t / 1000) % 60, ms = t % 1000;
        return (h % 12 || 12) + ':' + pad(Math.floor(t / 6e4) % 60, 2) +
            (s || ms ? ':' + pad(s, 2) + (ms ? '.' + pad(ms, 3) : '') : '') + (h < 12 ? ' AM' : ' PM');
    }
    var MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
    var KINDS = {
        number: {
            parse: function (s) { return NUMBER.test(s) ? Number(s) : NaN; }, step: 1, scale: 1, base: 0,
            show: function (n) { return String(Number(n.toPrecision(15))); },
            // A bound written with an exponent keeps it.
            bound: function (n, s) {
                var m = /^(-?)(\d*)(?:\.(\d*))?[eE]([-+]?\d+)$/.exec(s);
                if (!m) return this.show(n);
                var part = m[3] || '', digits = (m[2] + part).replace(/^0+(?=.)/, ''), e = +m[4] - part.length + digits.length - 1;
                return m[1] + digits[0] + (digits.length > 1 ? '.' + digits.slice(1) : '') + 'e' + (e < 0 ? '-' : '+') + Math.abs(e);
            }
        },
        date: { parse: parseDay, step: 1, scale: 864e5, base: 0, whole: true, show: showDay },
        time: { parse: parseClock, step: 60, scale: 1000, base: 0, show: showClock },
        'datetime-local': {
            parse: function (s) {
                var at = Math.max(s.lastIndexOf('T'), s.lastIndexOf(' '));
                return at < 0 ? NaN : parseDay(s.slice(0, at)) + parseClock(s.slice(at + 1));
            }, step: 60, scale: 1000, base: 0, show: function (t) { return showDay(t) + ', ' + showClock(t); }
        },
        month: {
            parse: function (s) {
                var m = /^(\d{4,6})-(\d\d)$/.exec(s);
                return m && +m[1] >= 1 && m[2] >= 1 && m[2] <= 12 ? (m[1] - 1970) * 12 + +m[2] - 1 : NaN;
            }, step: 1, scale: 1, base: 0, whole: true,
            show: function (n) { return MONTHS[((n % 12) + 12) % 12] + ' ' + pad(1970 + Math.floor(n / 12), 4); }
        },
        week: {
            parse: function (s) {
                var m = /^(\d{4,6})-W(\d\d)$/.exec(s);
                if (!m || +m[1] < 1 || m[2] < 1) return NaN;
                var t = weekOne(+m[1]) + (m[2] - 1) * 6048e5;
                return t < weekOne(+m[1] + 1) ? t : NaN;
            }, step: 1, scale: 6048e5, base: -2592e5, whole: true,
            show: function (t) {
                var y = new D(t + 2592e5).getUTCFullYear();
                return 'Week ' + pad(Math.round((t - weekOne(y)) / 6048e5) + 1, 2) + ', ' + pad(y, 4);
            }
        }
    };
    function rangeOf(el, kind, value) {
        function attr(name) { var v = el.getAttribute(name); return v === null ? NaN : kind.parse(v); }
        var min = attr('min'), max = attr('max'), r = { min: min, max: max, kind: kind };
        r.reversed = el.type === 'time' && min > max;
        r.under = r.reversed ? value > max && value < min : value < min;
        r.over = r.reversed ? r.under : value > max;
        var step = el.getAttribute('step'), any = step !== null && step.toLowerCase() === 'any';
        step = step !== null && NUMBER.test(step) && Number(step) > 0 ? Number(step) : kind.step;
        if (kind.whole) step = Math.max(1, Math.round(step));
        step *= kind.scale;
        var base = min === min ? min : attr('value');
        if (base !== base) base = kind.base;
        // The tolerance Chrome allows a step that has no exact binary value.
        var off = Math.abs(value - base), left = Math.abs(off - step * Math.round(off / step)), slack = step / 16777216;
        r.step = !any && value === value && off / 9007199254740992 <= step && left > slack && left < step - slack;
        if (r.step) {
            r.below = base + Math.floor((value - base) / step) * step;
            r.above = r.below + step;
        }
        return r;
    }

    // ---- email (§4.10.5.1.5), and which part of a bad one Chrome names
    var SPACE = '\t\n\f\r ';
    var LABEL = '[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?';
    var EMAIL = new Regex("^[a-z0-9.!#$%&'*+/=?^_`{|}~-]+@" + LABEL + '(?:\\.' + LABEL + ')*$', 'i');
    function emails(el, value) {
        return el.hasAttribute('multiple') ? value.split(',').map(trim) : [trim(value)];
    }
    function trim(s) {
        var from = 0, to = s.length;
        while (from < to && SPACE.indexOf(s[from]) >= 0) from++;
        while (to > from && SPACE.indexOf(s[to - 1]) >= 0) to--;
        return s.slice(from, to);
    }
    function emailMessage(bad) {
        if (bad === '') return 'Please enter a non-empty email address.';
        var at = bad.indexOf('@');
        if (at < 0) return "Please include an '@' in the email address. '" + bad + "' is missing an '@'.";
        var local = bad.slice(0, at), domain = bad.slice(at + 1), odd;
        if (!local) return "Please enter a part followed by '@'. '" + bad + "' is incomplete.";
        if (!domain) return "Please enter a part following '@'. '" + bad + "' is incomplete.";
        odd = /[^a-z0-9.!#$%&'*+/=?^_`{|}~-]/iu.exec(local);
        if (odd) return "A part followed by '@' should not contain the symbol '" + odd[0] + "'.";
        odd = /[^a-z0-9.-]/iu.exec(domain);
        if (odd) return "A part following '@' should not contain the symbol '" + odd[0] + "'.";
        if (/^\.|\.\.|\.$/.test(domain)) return "'.' is used at a wrong position in '" + domain + "'.";
        return 'Please enter an email address.';
    }
    function isUrl(s) { try { new URL_(s); return true; } catch (_) { return false; } }
    function patternOf(source) {
        try { new Regex(source, 'v'); return new Regex('^(?:' + source + ')$', 'v'); } catch (_) { return null; }
    }

    // ---- the state of a control: its flags, and the message of the first one that holds
    function count(n) { return n + (n === 1 ? ' character' : ' characters'); }
    function selectMissing(el) {
        var options = F.options(el), first = options.first, on = options.selected;
        if (!on.length) return true;
        var menu = !el.hasAttribute('multiple') && !(parseInt(el.getAttribute('size'), 10) > 1);
        return menu && on.length === 1 && on[0] === first && first.parentNode === el && first.value === '';
    }
    function stateOf(el) {
        var r = { valueMissing: false, typeMismatch: false, patternMismatch: false, tooLong: false, tooShort: false,
                  rangeUnderflow: false, rangeOverflow: false, stepMismatch: false, badInput: false,
                  customError: !!custom.get(el), valid: true };
        var name = el.localName, message = '';
        function fail(flag, text) {
            r[flag] = true;
            if (!message) message = text;
        }
        if (r.customError) message = custom.get(el);
        if (name === 'select') {
            if (el.hasAttribute('required') && selectMissing(el)) fail('valueMissing', 'Please select an item in the list.');
        } else if (name === 'input' || name === 'textarea') {
            var type = name === 'input' ? el.type : 'textarea', required = el.hasAttribute('required');
            var text = name === 'textarea' || TEXTUAL.test(type);
            if (type === 'checkbox') {
                if (required && !F.checked(el)) fail('valueMissing', 'Please check this box if you want to proceed.');
            } else if (type === 'radio') {
                var group = el.getAttribute('name') ? F.radios(el).concat(el) : [];
                if (group.some(function (o) { return o.hasAttribute('required'); }) && !group.some(F.checked)) {
                    fail('valueMissing', 'Please select one of these options.');
                }
            } else if (type === 'file') {
                if (required && !(el.files && el.files.length)) fail('valueMissing', 'Please select a file.');
            } else if (text || KINDS[type]) {
                var kind = KINDS[type], value = internals.value(el), number = kind ? kind.parse(value) : NaN;
                if (kind && number !== number) value = '';
                if (type === 'email' || type === 'url') value = trim(value);
                if (value === '') {
                    if (required && !el.hasAttribute('readonly') && !disabled(el)) fail('valueMissing', 'Please fill out this field.');
                } else if (kind) {
                    range(el, rangeOf(el, kind, number), fail);
                } else {
                    var list = type === 'email' ? emails(el, value) : [value], bad;
                    if (type === 'email' && (bad = list.filter(function (s) { return !EMAIL.test(s); })).length) {
                        fail('typeMismatch', emailMessage(bad[0]));
                    }
                    if (type === 'url' && !isUrl(value)) fail('typeMismatch', 'Please enter a URL.');
                    var source = name === 'input' ? el.getAttribute('pattern') : null, pattern = source !== null ? patternOf(source) : null;
                    if (pattern && list.some(function (s) { return !pattern.test(s); })) {
                        fail('patternMismatch', 'Please match the requested format.');
                    }
                    lengths(el, value, fail);
                }
            }
        }
        r.valid = !message;
        return { flags: r, message: message };
    }
    // Only what the user typed can be too long or too short, not a default or what script set.
    function lengths(el, value, fail) {
        var max = el.maxLength, min = el.minLength, n = value.length;
        if (!(max >= 0 && n > max) && !(min >= 0 && n < min)) return;
        if (!internals.userEdited(el)) return;
        if (max >= 0 && n > max) {
            fail('tooLong', 'Please shorten this text to ' + count(max) + ' or less (you are currently using ' + count(n) + ').');
        }
        if (min >= 0 && n < min) {
            fail('tooShort', 'Please lengthen this text to ' + count(min) + ' or more (you are currently using ' + count(n) + ').');
        }
    }
    function range(el, r, fail) {
        function show(which) { return (r.kind.bound || r.kind.show).call(r.kind, r[which], el.getAttribute(which)); }
        var day = r.kind !== KINDS.number, text = '';
        if (r.under || r.over) {
            if (r.reversed) text = 'Value must be between ' + show('min') + ' and ' + show('max') + '.';
            else if (r.min > r.max) text = 'Minimum value (' + show('min') + ') must be less than the maximum value (' + show('max') + ').';
            else if (r.min === r.max) text = 'Value must be ' + show('min') + '.';
            else if (r.under) text = 'Value must be ' + (day ? show('min') + ' or later.' : 'greater than or equal to ' + show('min') + '.');
            else text = 'Value must be ' + (day ? show('max') + ' or earlier.' : 'less than or equal to ' + show('max') + '.');
        }
        if (r.under) fail('rangeUnderflow', text);
        if (r.over) fail('rangeOverflow', text);
        if (!r.step) return;
        var below = r.kind.show(r.below), above = r.kind.show(r.above);
        fail('stepMismatch', 'Please enter a valid value. ' + (r.above > r.max
            ? 'The nearest valid value is ' + below + '.' : 'The two nearest valid values are ' + below + ' and ' + above + '.'));
    }

    // ---- checking and reporting (§4.10.21.2, §4.10.21.3)
    // The trusted `invalid` event; whether the page left the reporting to the browser.
    function invalid(el) {
        var e = __rk.make('Event', 'invalid', { cancelable: true });
        __rk.trust(e);
        return internals.dispatch(el, e);
    }
    function ok(el) { return !candidate(el) || stateOf(el).flags.valid; }
    function focused(el) {
        var root = el.getRootNode();
        return !!root && root.activeElement === el;
    }
    // Show `message` at the first of `els` that takes the focus.
    function show(els, messageOf) {
        for (var i = 0; i < els.length; i++) {
            var el = els[i];
            if (!el.isConnected || !__rk.isFocusable(el)) continue;
            if (!focused(el)) focusOf.call(el);
            if (!focused(el)) continue;
            var box = el.getBoundingClientRect();
            if (box.bottom > g.innerHeight || box.top < 0) intoView.call(el, { block: 'center' });
            // A focus listener may have made it valid.
            var message = messageOf(el);
            if (message) internals.report(el, message, el.localName === 'input' && stateOf(el).flags.patternMismatch ? el.title : '');
            return;
        }
    }
    function messageOf(el) { return candidate(el) ? stateOf(el).message : ''; }

    // One live ValidityState per control.
    var made = new WeakMap();
    function validityOf(el) {
        var v = made.get(el);
        if (!v) {
            v = __rk.makeValidity(Object.defineProperty({}, 'flags', { get: function () { return stateOf(el).flags; } }));
            made.set(el, v);
        }
        return v;
    }
    ['HTMLInputElement', 'HTMLTextAreaElement', 'HTMLSelectElement', 'HTMLButtonElement', 'HTMLOutputElement',
     'HTMLFieldSetElement', 'HTMLObjectElement'].forEach(function (name) {
        var P = typeof g[name] === 'function' ? g[name].prototype : null;
        if (!P) return;
        getter(P, 'willValidate', function () { return candidate(this); });
        getter(P, 'validity', function () { return validityOf(this); });
        getter(P, 'validationMessage', function () { return messageOf(this); });
        method(P, 'setCustomValidity', function setCustomValidity(message) {
            if (arguments.length < 1) {
                throw new TypeError("Failed to execute 'setCustomValidity' on '" + name + "': 1 argument required, but only 0 present.");
            }
            custom.set(this, String(message));
        });
        method(P, 'checkValidity', function checkValidity() {
            if (ok(this)) return true;
            invalid(this);
            return false;
        });
        method(P, 'reportValidity', function reportValidity() {
            if (ok(this)) return true;
            if (invalid(this)) show([this], messageOf);
            return false;
        });
    });

    __rk.validity = {
        // Every control of `list` that `counts` and is invalid when its turn comes (a listener before it may
        // have changed that) hears `invalid`; with `report`, the first one no listener answered for is shown.
        check: function (list, report, counts) {
            var wrong = 0;
            var open = list.filter(function (el) {
                if (!counts(el) || ok(el)) return false;
                wrong++;
                return invalid(el);
            });
            if (report) show(open, messageOf);
            return { ok: !wrong, shown: open.length > 0 };
        },
        // A form-associated custom element's own message, at `el`; `messageOf` answers with it.
        show: function (el, messageOf) {
            own.set(el, messageOf);
            show([el], messageOf);
        },
        // The message a control shows now, for the engine: '' once it is valid.
        message: function (el) { return (own.get(el) || messageOf)(el); }
    };
})(globalThis);
