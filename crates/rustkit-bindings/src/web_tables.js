// Tables from script (HTML §4.9): a table's caption and sections, rows and
// cells and the methods that add and remove them, and the reflected
// attributes of tables and cells. The rules for each are pinned by
// tables_chrome148.json. Evaluated after web_reflect.js.
(function (g) {
    function P(name) { var C = g[name]; return C && C.prototype; }
    var Table = P('HTMLTableElement'), Section = P('HTMLTableSectionElement'), Row = P('HTMLTableRowElement'), Cell = P('HTMLTableCellElement');
    if (!Table || !Section || !Row || !Cell) return;
    var DOMException = g.DOMException, HTML = 'http://www.w3.org/1999/xhtml';
    function def(proto, name, get, set) {
        Object.defineProperty(proto, name, { get: get, set: set, configurable: true, enumerable: true });
    }
    function method(proto, name, fn) {
        Object.defineProperty(proto, name, { value: fn, writable: true, configurable: true, enumerable: true });
    }
    function strings(proto, list, empty) {
        list.forEach(function (p) {
            var prop = p[0] || p, attr = p[1] || p;
            if (typeof p === 'string') { prop = p; attr = p.toLowerCase(); }
            def(proto, prop, function () { var v = this.getAttribute(attr); return v === null ? '' : v; },
                function (v) { this.setAttribute(attr, v === null && empty.indexOf(prop) >= 0 ? '' : String(v)); });
        });
    }
    var ALIGN = ['align', ['ch', 'char'], ['chOff', 'charoff'], 'vAlign'];
    strings(Table, ['align', 'border', 'frame', 'rules', 'summary', 'width', 'bgColor', 'cellPadding', 'cellSpacing'], ['bgColor', 'cellPadding', 'cellSpacing']);
    strings(Section, ALIGN, []);
    strings(Row, ALIGN.concat('bgColor'), ['bgColor']);
    strings(Cell, ALIGN.concat('headers', 'width', 'height', 'bgColor', 'abbr', 'axis'), ['bgColor']);
    def(Cell, 'noWrap', function () { return this.hasAttribute('nowrap'); }, function (v) { this.toggleAttribute('nowrap', !!v); });
    def(Cell, 'scope', function () {
        var v = (this.getAttribute('scope') || '').toLowerCase();
        return /^(row|col|rowgroup|colgroup)$/.test(v) ? v : '';
    }, function (v) { this.setAttribute('scope', String(v)); });
    // Clamped to a range, 1 when absent or not a number.
    function span(prop, attr, min, max) {
        def(Cell, prop, function () {
            var m = /^[\t\n\f\r ]*\+?([0-9]+)/.exec(this.getAttribute(attr) || '');
            return m ? Math.min(Math.max(Number(m[1]), min), max) : 1;
        }, function (v) { v = v >>> 0; this.setAttribute(attr, String(v > 2147483647 ? 1 : v)); });
    }
    span('colSpan', 'colspan', 1, 1000);
    span('rowSpan', 'rowspan', 0, 65534);

    // ---- the parts of a table
    function is(n, names) { return n.nodeType === 1 && n.namespaceURI === HTML && names.indexOf(n.localName) >= 0; }
    function kids(n, names) {
        var out = [];
        for (var c = n.firstChild; c; c = c.nextSibling) if (is(c, names)) out.push(c);
        return out;
    }
    function first(n, name) { return kids(n, [name])[0] || null; }
    // A live HTMLCollection of what `list` answers, one per element.
    function live(proto, prop, list) {
        var kept = new WeakMap();
        def(proto, prop, function () {
            var el = this, made = kept.get(el);
            if (made) return made;
            function named(k) {
                if (typeof k !== 'string' || k === '') return undefined;
                return list(el).filter(function (e) { return e.id === k || e.getAttribute('name') === k; })[0];
            }
            function indexed(k) { return typeof k === 'string' && /^(0|[1-9]\d*)$/.test(k); }
            var target = Object.create(g.HTMLCollection.prototype);
            made = new Proxy(target, {
                get: function (t, k) {
                    if (indexed(k)) return list(el)[k];
                    if (k === 'length') return list(el).length;
                    if (k === 'item') return function item(i) { return list(el)[i >>> 0] || null; };
                    if (k === 'namedItem') return function namedItem(n) { return named(String(n)) || null; };
                    if (k === Symbol.iterator) return function values() { return list(el)[Symbol.iterator](); };
                    return k in t ? t[k] : named(k);
                },
                has: function (t, k) { return indexed(k) ? Number(k) < list(el).length : k in t || named(k) !== undefined; },
                ownKeys: function (t) { return list(el).map(function (_, i) { return String(i); }).concat(Reflect.ownKeys(t)); },
                getOwnPropertyDescriptor: function (t, k) {
                    var v = indexed(k) ? list(el)[k] : undefined;
                    return v ? { value: v, configurable: true, enumerable: true, writable: false } : Reflect.getOwnPropertyDescriptor(t, k);
                }
            });
            kept.set(el, made);
            return made;
        });
    }
    // A table's rows: the head's, then the body's and its own, then the foot's.
    function rowsOf(table) {
        var head = [], body = [], foot = [];
        kids(table, ['thead', 'tbody', 'tfoot', 'tr']).forEach(function (c) {
            if (c.localName === 'tr') return body.push(c);
            var to = c.localName === 'thead' ? head : c.localName === 'tfoot' ? foot : body;
            to.push.apply(to, kids(c, ['tr']));
        });
        return head.concat(body, foot);
    }
    function sectionRows(s) { return kids(s, ['tr']); }
    function cellsOf(r) { return kids(r, ['td', 'th']); }
    live(Table, 'rows', rowsOf);
    live(Table, 'tBodies', function (t) { return kids(t, ['tbody']); });
    live(Section, 'rows', sectionRows);
    live(Row, 'cells', cellsOf);
    def(Row, 'rowIndex', function () {
        var p = this.parentNode;
        if (p && p.nodeType === 1 && /^(thead|tbody|tfoot)$/.test(p.localName)) p = p.parentNode;
        return p && p.localName === 'table' ? rowsOf(p).indexOf(this) : -1;
    });
    def(Row, 'sectionRowIndex', function () {
        var p = this.parentNode;
        if (!p || p.nodeType !== 1) return -1;
        return p.localName === 'table' ? rowsOf(p).indexOf(this) : /^(thead|tbody|tfoot)$/.test(p.localName) ? sectionRows(p).indexOf(this) : -1;
    });
    def(Cell, 'cellIndex', function () {
        var p = this.parentNode;
        return p && p.localName === 'tr' ? cellsOf(p).indexOf(this) : -1;
    });

    // ---- caption, tHead, tFoot
    function make(el, name) { return el.ownerDocument.createElement(name); }
    // A thead goes after the caption and column groups, a caption first and
    // a tfoot last.
    function place(table, part, name) {
        var before = null;
        if (name === 'caption') before = table.firstChild;
        else if (name === 'thead') {
            before = table.firstChild;
            while (before && !(before.nodeType === 1 && !is(before, ['caption', 'colgroup']))) before = before.nextSibling;
        }
        table.insertBefore(part, before);
        return part;
    }
    [['caption', 'caption', 'HTMLTableCaptionElement', 'Caption'], ['tHead', 'thead', 'HTMLTableSectionElement', 'THead'], ['tFoot', 'tfoot', 'HTMLTableSectionElement', 'TFoot']].forEach(function (p) {
        var prop = p[0], name = p[1], type = p[2];
        def(Table, prop, function () { return first(this, name); }, function (v) {
            if (v !== null && v !== undefined && !(g[type] && v instanceof g[type])) {
                throw new TypeError("Failed to set the '" + prop + "' property on 'HTMLTableElement': Failed to convert value to '" + type + "'.");
            }
            if (v && v.localName !== name) {
                throw new DOMException("Failed to set the '" + prop + "' property on 'HTMLTableElement': Not a " + name + ' element.', 'HierarchyRequestError');
            }
            var old = first(this, name);
            if (old) old.remove();
            if (v) place(this, v, name);
        });
        method(Table, 'create' + p[3], function () { return first(this, name) || place(this, make(this, name), name); });
        method(Table, 'delete' + p[3], function () { var old = first(this, name); if (old) old.remove(); });
    });
    method(Table, 'createTBody', function createTBody() {
        var bodies = kids(this, ['tbody']), last = bodies[bodies.length - 1];
        return this.insertBefore(make(this, 'tbody'), last ? last.nextSibling : null);
    });

    // ---- rows and cells
    function index(i, count, what, adding) {
        if (i < -1 || (adding ? i > count : i >= count)) {
            throw new DOMException("Failed to execute '" + what + "': The index provided (" + i + ') is outside the range [-1, ' + count + (adding ? '].' : ').'), 'IndexSizeError');
        }
    }
    function need(args, what) {
        if (!args.length) throw new TypeError("Failed to execute '" + what + "': 1 argument required, but only 0 present.");
        return args[0] | 0;
    }
    method(Table, 'insertRow', function insertRow(i) {
        i = i === undefined ? -1 : i | 0;
        var rows = rowsOf(this), row = make(this, 'tr');
        index(i, rows.length, "insertRow' on 'HTMLTableElement", true);
        if (rows.length) {
            var end = i === -1 || i === rows.length, at = end ? rows[rows.length - 1] : rows[i];
            return at.parentNode.insertBefore(row, end ? at.nextSibling : at);
        }
        var bodies = kids(this, ['tbody']);
        return (bodies[bodies.length - 1] || this.appendChild(make(this, 'tbody'))).appendChild(row);
    });
    function remover(proto, name, owner, list) {
        method(proto, name, function (i) {
            var what = name + "' on '" + owner;
            i = need(arguments, what);
            var all = list(this);
            if (i === -1 && !all.length) return;
            index(i, all.length, what, false);
            all[i === -1 ? all.length - 1 : i].remove();
        });
    }
    function inserter(proto, name, owner, list, tag) {
        method(proto, name, function (i) {
            i = i === undefined ? -1 : i | 0;
            var all = list(this);
            index(i, all.length, name + "' on '" + owner, true);
            return this.insertBefore(make(this, tag), i === -1 ? null : all[i] || null);
        });
    }
    remover(Table, 'deleteRow', 'HTMLTableElement', rowsOf);
    remover(Section, 'deleteRow', 'HTMLTableSectionElement', sectionRows);
    remover(Row, 'deleteCell', 'HTMLTableRowElement', cellsOf);
    inserter(Section, 'insertRow', 'HTMLTableSectionElement', sectionRows, 'tr');
    inserter(Row, 'insertCell', 'HTMLTableRowElement', cellsOf, 'td');
})(globalThis);
