// Form and document properties that script writes, not only reads:
// selectionStart / selectionEnd / selectionDirection and setRangeText on text
// controls (HTML §4.10.20), select.length (§4.10.7) and document.body
// (§3.1.3). Evaluated after the DOM wrappers and web_forms.js, whose getters
// and setSelectionRange it keeps.
(function (g) {
    var Input = g.HTMLInputElement && g.HTMLInputElement.prototype;
    var Area = g.HTMLTextAreaElement && g.HTMLTextAreaElement.prototype;
    var Select = g.HTMLSelectElement && g.HTMLSelectElement.prototype;
    var Doc = g.Document && g.Document.prototype;
    if (!Input || !Area || !Select || !Doc) return;
    var DOMException = g.DOMException;

    function setter(proto, name, set) {
        var d = Object.getOwnPropertyDescriptor(proto, name);
        Object.defineProperty(proto, name, { get: d.get, set: set, configurable: true, enumerable: true });
    }

    // ---- text selection
    var SELECTS = /^(text|search|url|tel|password)$/;
    [[Input, 'HTMLInputElement'], [Area, 'HTMLTextAreaElement']].forEach(function (pair) {
        var P = pair[0], owner = pair[1];
        var native = { range: P.setSelectionRange, select: P.select };
        ['selectionStart', 'selectionEnd', 'selectionDirection'].forEach(function (name) {
            native[name] = Object.getOwnPropertyDescriptor(P, name).get;
        });
        function selects(el) { return P === Area || SELECTS.test(el.type); }
        function need(el, what) {
            if (selects(el)) return;
            throw new DOMException("Failed to " + what + " '" + owner + "': The input element's type ('" + el.type +
                "') does not support selection.", 'InvalidStateError');
        }
        function direction(v) { v = String(v); return v === 'forward' || v === 'backward' ? v : 'none'; }
        function range(el, start, end, dir) { native.range.call(el, Math.min(start, end), end, dir); }
        ['selectionStart', 'selectionEnd', 'selectionDirection'].forEach(function (name) {
            Object.defineProperty(P, name, {
                get: function () { return selects(this) ? native[name].call(this) : null; },
                set: function (v) {
                    need(this, "set the '" + name + "' property on");
                    var start = native.selectionStart.call(this), end = native.selectionEnd.call(this);
                    var dir = native.selectionDirection.call(this);
                    if (name === 'selectionStart') { start = v >>> 0; end = Math.max(end, start); }
                    else if (name === 'selectionEnd') end = v >>> 0;
                    else dir = direction(v);
                    range(this, start, end, dir);
                },
                configurable: true, enumerable: true
            });
        });
        P.setSelectionRange = function setSelectionRange(start, end, dir) {
            if (arguments.length < 2) {
                throw new TypeError("Failed to execute 'setSelectionRange' on '" + owner + "': 2 arguments required, but only " + arguments.length + ' present.');
            }
            need(this, "execute 'setSelectionRange' on");
            range(this, start >>> 0, end >>> 0, direction(dir));
        };
        P.select = function select() { if (selects(this)) native.select.call(this); };
        P.setRangeText = function setRangeText(text, start, end, mode) {
            if (arguments.length === 0 || arguments.length === 2) {
                throw new TypeError("Failed to execute 'setRangeText' on '" + owner + "': " + (arguments.length ? 'Valid arities are: [1, 3, 4], but 2 arguments provided.' : '1 argument required, but only 0 present.'));
            }
            need(this, "execute 'setRangeText' on");
            var from = native.selectionStart.call(this), to = native.selectionEnd.call(this);
            text = String(text);
            start = arguments.length < 3 ? from : start >>> 0;
            end = arguments.length < 3 ? to : end >>> 0;
            mode = mode === undefined ? 'preserve' : String(mode);
            if (!/^(select|start|end|preserve)$/.test(mode)) {
                throw new TypeError("Failed to execute 'setRangeText' on '" + owner + "': The provided value '" + mode + "' is not a valid enum value of type SelectionMode.");
            }
            if (start > end) {
                throw new DOMException("Failed to execute 'setRangeText' on '" + owner + "': The provided start value (" + start + ') is larger than the provided end value (' + end + ').', 'IndexSizeError');
            }
            var value = this.value;
            start = Math.min(start, value.length);
            end = Math.min(end, value.length);
            this.value = value.slice(0, start) + text + value.slice(end);
            var after = start + text.length, delta = after - end;
            if (mode === 'select') { from = start; to = after; }
            else if (mode === 'start') from = to = start;
            else if (mode === 'end') from = to = after;
            else {
                from = from > end ? from + delta : from > start ? start : from;
                to = to > end ? to + delta : to > start ? after : to;
            }
            range(this, from, to, 'none');
        };
    });

    // ---- select.length: options are added at the end or taken from it.
    var MAX_OPTIONS = 100000;
    setter(Select, 'length', function (n) {
        n = n >>> 0;
        var options = this.options, have = options.length;
        if (n > have && n <= MAX_OPTIONS) {
            var add = this.ownerDocument.createDocumentFragment();
            for (; have < n; have++) add.appendChild(this.ownerDocument.createElement('option'));
            this.appendChild(add);
        } else if (n < have) {
            for (var i = have - 1; i >= n; i--) options[i].remove();
        }
    });

    // ---- document.body
    setter(Doc, 'body', function (v) {
        if (v !== null && v !== undefined && !(v instanceof g.HTMLElement)) {
            throw new TypeError("Failed to set the 'body' property on 'Document': Failed to convert value to 'HTMLElement'.");
        }
        function refuse(why) { throw new DOMException("Failed to set the 'body' property on 'Document': " + why, 'HierarchyRequestError'); }
        if (!v || !/^(body|frameset)$/.test(v.localName)) refuse("The new body element is of type '" + (v ? v.tagName : 'null') + "'. It must be either a 'BODY' or 'FRAMESET' element.");
        var old = this.body;
        if (old === v) return;
        if (old) old.parentNode.replaceChild(v, old);
        else if (this.documentElement) this.documentElement.appendChild(v);
        else refuse('No document element exists.');
    });
})(globalThis);
