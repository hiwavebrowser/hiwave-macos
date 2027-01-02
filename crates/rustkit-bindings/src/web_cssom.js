// The script-visible CSSOM (CSSOM §6, CSS Conditional §8, CSSOM §9):
// document.styleSheets, <style>.sheet / <link rel=stylesheet>.sheet,
// a constructable CSSStyleSheet, CSSRuleList / CSSStyleRule and the rule's
// style declaration, document.adoptedStyleSheets, CSS.supports and CSS.escape.
//
// Pure JS over the DOM bindings. A <style>'s sheet is parsed from the
// element's text and reparsed when that text changes. insertRule, deleteRule
// and rule edits write back into the <style>'s text, which is what the
// engine's style pipeline reads on the next relayout: that is how CSS-in-JS
// libraries (emotion, styled-components) inject styles.
//
// Constructed sheets adopted by the document or a shadow root are published
// to the engine (`__rk.setAdoptedStyles`) and applied on the next layout,
// after that tree's `<style>` and `<link>` sheets. `disabled` is honoured
// at publish time (an empty string) and a `media` list wraps the rules in
// `@media`. A later `replaceSync`, `insertRule`, `deleteRule`, declaration
// edit, `disabled` or `media.mediaText` change republishes every root that
// adopted the sheet, and so does a change to the observable
// `adoptedStyleSheets` list itself (`push`, `splice`, `length = 0`). A
// `<link>`'s sheet is parsed from the text of the sheet it loaded, which
// the engine publishes once the sheet has arrived (`__rk.linkSheet`); until
// then it has no rules, and another origin's sheet throws a SecurityError
// on `cssRules` (no CORS request is made for it). A rule edit on a link's
// sheet stays in the sheet object (it does not reach the cascade);
// @media, @supports, @container, @layer, @scope and @starting-style have rules
// of their own that script can read and edit; the other at-rules (@font-face,
// @keyframes, ...) are CSSRule objects with their text only. CSS.supports
// checks property names against the list the engine applies and validates
// values only for display and position.
(function (g) {
    var document = g.document;
    if (!document || !g.Document || !g.HTMLStyleElement) return;

    function domError(message, name) { return new g.DOMException(message, name); }
    function illegal() { throw new TypeError('Illegal constructor'); }
    function iface(name, ctor, parent) {
        ctor = ctor || function () { throw new TypeError("Failed to construct '" + name + "': Illegal constructor"); };
        Object.defineProperty(ctor, 'name', { value: name });
        if (parent) Object.setPrototypeOf(ctor.prototype, parent.prototype);
        Object.defineProperty(ctor.prototype, Symbol.toStringTag, { value: name, configurable: true });
        Object.defineProperty(g, name, { value: ctor, writable: true, configurable: true, enumerable: false });
        return ctor;
    }
    function getter(o, name, get, set) {
        Object.defineProperty(o, name, { get: get, set: set, configurable: true, enumerable: true });
    }

    // ---- Lexing: comments out; split at a top-level character, skipping
    // strings, escapes and anything nested in (), [] or {}.
    function stripComments(s) {
        if (s.indexOf('/*') < 0) return s;
        var out = [], from = 0, q = null;   // whole pieces: `out += c` copies all of `out` each time
        for (var i = 0; i < s.length; i++) {
            var c = s[i];
            if (c === '\\') { i++; continue; }
            if (q) { if (c === q) q = null; continue; }
            if (c === '"' || c === "'") { q = c; continue; }
            if (c === '/' && s[i + 1] === '*') {
                out.push(s.slice(from, i));
                var e = s.indexOf('*/', i + 2);
                from = e < 0 ? s.length : e + 2;
                i = from - 1;
            }
        }
        out.push(s.slice(from));
        return out.join('');
    }
    function splitTop(s, sep) {
        var parts = [], depth = 0, q = null, start = 0;
        for (var i = 0; i < s.length; i++) {
            var c = s[i];
            if (c === '\\') { i++; continue; }
            if (q) { if (c === q) q = null; continue; }
            if (c === '"' || c === "'") q = c;
            else if (c === '(' || c === '[' || c === '{') depth++;
            else if ((c === ')' || c === ']' || c === '}') && depth > 0) depth--;
            else if (c === sep && depth === 0) { parts.push(s.slice(start, i)); start = i + 1; }
        }
        parts.push(s.slice(start));
        return parts;
    }
    // Top-level rules as raw text: `prelude { block }` or `@statement;`. What the end of the text leaves open (a block,
    // a bracket, a string, a statement) ends with it, as the parser has it: each rule stands for itself and may be
    // followed by another. `open` on the list: the text as it is may not. With `all`, a lone `;` is kept.
    var CLOSES = { '(': ')', '[': ']', '{': '}' };
    function splitRules(css, all) {
        var s = stripComments(css), rules = [], open = [], q = null, start = 0, i = 0;
        for (; i < s.length; i++) {
            var c = s[i];
            if (c === '\\') { i++; continue; }
            if (q) { if (c === q) q = null; continue; }
            if (c === '"' || c === "'") q = c;
            else if (c === '{' || c === '(' || c === '[') open.push(CLOSES[c]);
            else if (open.length && c === open[open.length - 1]) {
                open.pop();
                if (c === '}' && !open.length) { rules.push(s.slice(start, i + 1)); start = i + 1; }
            } else if (c === ';' && !open.length) { rules.push(s.slice(start, i + 1)); start = i + 1; }
        }
        var rest = s.slice(start), left = rest.trim();
        if (left) {
            rest = (i > s.length ? rest + '\\' : rest) + (q || '') + open.reverse().join('');
            rules.push(open.length || left[0] !== '@' ? rest : rest + ';');
        }
        rules = rules.map(function (r) { return r.trim(); });
        var lone = rules[rules.length - 1] === ';';   // what follows it is read as one rule with it
        rules = rules.filter(function (r) { return r && (all || r !== ';'); });
        rules.open = !!left || lone || (s !== css && css.lastIndexOf('/*') > css.lastIndexOf('*/'));
        return rules;
    }
    // A style rule's block: the text of its own declarations, and the rest from its first nested rule on.
    function splitBlock(text) {
        var depth = 0, q = null, start = 0;
        for (var i = 0; i < text.length; i++) {
            var c = text[i];
            if (c === '\\') { i++; continue; }
            if (q) { if (c === q) q = null; continue; }
            if (c === '"' || c === "'") q = c;
            else if (c === '{' && depth === 0 && !/^\s*--[^:{]*:/.test(text.slice(start, i))) return [text.slice(0, start), text.slice(start)];
            else if (c === '(' || c === '[' || c === '{') depth++;
            else if ((c === ')' || c === ']' || c === '}') && depth > 0) depth--;
            else if (c === ';' && depth === 0) start = i + 1;
        }
        return [text, ''];
    }
    function parseDecls(text) {
        var out = [];
        splitTop(text, ';').forEach(function (d) {
            var i = d.indexOf(':');
            if (i < 0) return;
            var name = d.slice(0, i).trim(), value = d.slice(i + 1).trim(), important = false;
            if (!name) return;
            var written = name.slice(0, 2) === '--' ? name : name.toLowerCase();
            name = __rk.cssCanonicalName(written);
            var m = /!\s*important$/i.exec(value);
            if (m) { important = true; value = value.slice(0, m.index).trimEnd(); }
            setDecl(out, name, __rk.cssAliasValue(written, value), important);
        });
        return out;
    }
    function setDecl(list, name, value, important) {
        for (var i = 0; i < list.length; i++) {
            if (list[i].name === name) { list[i].value = value; list[i].important = important; return; }
        }
        list.push({ name: name, value: value, important: important });
    }

    // ---- CSSStyleDeclaration for a rule (camelCase access through a Proxy,
    // as for element.style).
    var DECLS = Symbol('rustkit.cssom.decls'), RULE = Symbol('rustkit.cssom.rule');
    function cssName(p) {
        if (p === 'cssFloat') return 'float';
        if (p.slice(0, 2) === '--') return p;
        return p.replace(/^webkit(?=[A-Z])/, 'Webkit').replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); });
    }
    var Decl = g.CSSStyleDeclaration;
    function RuleStyle() { illegal(); }
    RuleStyle.prototype = Object.create(Decl ? Decl.prototype : Object.prototype);
    function findDecl(st, name) {
        name = String(name);
        if (name.slice(0, 2) !== '--') name = __rk.cssCanonicalName(name.toLowerCase());
        var ds = st[DECLS];
        for (var i = 0; i < ds.length; i++) if (ds[i].name === name) return ds[i];
        return null;
    }
    function touched(st) { var r = st[RULE]; r._raw = null; edited(r); }
    var declMethods = {
        getPropertyValue: function (n) { var d = findDecl(this, n); return d ? d.value : ''; },
        getPropertyPriority: function (n) { var d = findDecl(this, n); return d && d.important ? 'important' : ''; },
        setProperty: function (n, v, prio) {
            n = cssName(String(n));
            if (v == null || String(v) === '') return this.removeProperty(n);
            if (n.slice(0, 2) !== '--') n = n.toLowerCase();
            setDecl(this[DECLS], __rk.cssCanonicalName(n), __rk.cssAliasValue(n, String(v).trim()),
                String(prio || '').toLowerCase() === 'important');
            touched(this);
        },
        removeProperty: function (n) {
            var d = findDecl(this, n);
            if (!d) return '';
            this[DECLS].splice(this[DECLS].indexOf(d), 1);
            touched(this);
            return d.value;
        },
        item: function (i) { var ds = this[DECLS]; i = i >>> 0; return i < ds.length ? ds[i].name : ''; }
    };
    Object.keys(declMethods).forEach(function (k) { RuleStyle.prototype[k] = declMethods[k]; });
    getter(RuleStyle.prototype, 'length', function () { return this[DECLS].length; });
    getter(RuleStyle.prototype, 'parentRule', function () { return this[RULE]; });
    getter(RuleStyle.prototype, 'cssText', function () {
        return this[DECLS].map(function (d) {
            return d.name + ': ' + d.value + (d.important ? ' !important' : '') + ';';
        }).join(' ');
    }, function (v) { this[DECLS].length = 0; [].push.apply(this[DECLS], parseDecls(String(v))); touched(this); });
    function makeStyle(rule, decls) {
        var target = Object.create(RuleStyle.prototype), st;
        Object.defineProperty(target, DECLS, { value: decls });
        Object.defineProperty(target, RULE, { value: rule });
        var h = __rk.styleTraps({
            get: function (t, p) {
                if (typeof p !== 'string' || (p in t && !h.named(t, p))) return Reflect.get(t, p, st);
                if (/^\d+$/.test(p)) return t.item(Number(p)) || undefined;
                return t.getPropertyValue(cssName(p));
            },
            set: function (t, p, v) {
                if (typeof p !== 'string' || (p in t && !h.named(t, p))) return Reflect.set(t, p, v, st);
                t.setProperty(cssName(p), v);
                return true;
            }
        }, function (t) { return t[DECLS].length; }, function (t, i) { return t[DECLS][i].name; });
        st = new Proxy(target, h);
        return st;
    }

    // ---- Rules
    var CSSRule = iface('CSSRule');
    var CSSStyleRule = iface('CSSStyleRule', null, CSSRule);
    var TYPES = { STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5,
                  PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, NAMESPACE_RULE: 10, SUPPORTS_RULE: 12 };
    Object.keys(TYPES).forEach(function (k) { CSSRule[k] = CSSRule.prototype[k] = TYPES[k]; });
    var AT_TYPES = { charset: 2, 'import': 3, media: 4, 'font-face': 5, page: 6, keyframes: 7, namespace: 10, supports: 12 };
    Object.setPrototypeOf(AT_TYPES, null);
    getter(CSSRule.prototype, 'cssText', function () { return this._raw; });
    getter(CSSRule.prototype, 'type', function () { return this._type; });
    getter(CSSRule.prototype, 'parentStyleSheet', function () { return sheetOf(this); });
    getter(CSSRule.prototype, 'parentRule', function () { return this._parent || null; });
    getter(CSSStyleRule.prototype, 'selectorText', function () { return this._selector; }, function (v) {
        // Consume whole strings and escapes before collapsing CSS whitespace. A comment not closed runs to the end.
        var tokens = /"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*'|\\(?:[\da-fA-F]{1,6}[\t\n\f\r ]?|[\s\S])|\/\*[\s\S]*?(?:\*\/|$)|[\t\n\f\r ]+|./g;
        var text = [], last = '', space = false, comment = false;
        for (var token of String(v).match(tokens) || []) {
            if (token.slice(0, 2) === '/*') { comment = true; continue; }
            if (/^[\t\n\f\r ]/.test(token)) { space = true; continue; }
            // A comment ends a token. Do not join two name tokens into one.
            if (comment && !space && last && /[\w-]/.test(last) && /^[\w-]/.test(token)) return;
            if (space && last) text.push(' ');
            text.push(token);
            last = token[token.length - 1];
            space = false;
            comment = false;
        }
        v = text.join('');
        if (!v || /[{};]/.test(v)) return;
        this._selector = v; this._raw = null; edited(this);
    });
    getter(CSSStyleRule.prototype, 'style', function () { return this._style; }, function (v) { this._style.cssText = v; });
    getter(CSSStyleRule.prototype, 'cssText', function () {
        var body = this._style.cssText;
        return this._selector + ' {' + (body ? ' ' + body + ' ' : ' ') + '}';
    });
    // The text a rule writes back to its <style>: its source until edited. An edited style rule keeps the rules
    // nested in it as they were written.
    function sourceOf(r) {
        if (r._raw !== null) return r._src;
        return r._nested ? r._selector + ' {' + r._style.cssText + ' ' + r._nested + '}' : r.cssText;
    }

    // The sheet a rule is in, through the rules around it.
    function sheetOf(r) { while (r._parent) r = r._parent; return r._sheet || null; }
    // A rule's text changed: the rules around it are written again from theirs, then the sheet.
    function edited(r) {
        for (var up = r._parent; up; up = up._parent) rewrite(up);
        changed(sheetOf(r));
    }

    // Whether script may insert the rule: at-rules by the names there are (a sheet's own text keeps any).
    var KNOWN = /^@(-\w+-)?(import|namespace|media|supports|container|layer|scope|starting-style|font-face|page|keyframes|property|counter-style|font-feature-values|font-palette-values|view-transition|position-try|function)(?![-\w])/i;
    function knownRule(raw) { return raw[0] !== '@' || KNOWN.test(raw); }

    // One raw rule -> a rule object, or null when it is not a rule.
    function parseRule(raw, sheet, parent) {
        var r;
        if (raw[0] === '@') {
            var name = (/^@([-\w]+)/.exec(raw) || [])[1];
            if (!name) return null;
            name = name.toLowerCase().replace(/^-\w+-(?=keyframes)/, '');
            var blocked = raw[raw.length - 1] === '}', group = GROUPS[name];
            if (group && !blocked && name !== 'layer') return null;
            r = Object.create((group ? blocked ? group : CSSLayerStatementRule : CSSRule).prototype);
            r._type = AT_TYPES[name] || 0;
            r._raw = raw;
        } else {
            var open = bracket(raw, 0, '{');
            if (open <= 0 || raw[raw.length - 1] !== '}') return null;
            var sel = raw.slice(0, open).trim().replace(/\s+/g, ' ');
            if (!sel) return null;
            r = Object.create(CSSStyleRule.prototype);
            r._type = 1;
            r._selector = sel;
            r._raw = undefined;
            var block = splitBlock(raw.slice(open + 1, -1));
            r._nested = block[1];
            r._style = makeStyle(r, parseDecls(block[0]));
        }
        r._src = raw;
        r._sheet = sheet;
        r._parent = parent || null;
        return r;
    }
    function parseSheet(text, sheet, skipImport) {
        var out = [], raws = splitRules(text);
        sheet._open = raws.open;
        raws.forEach(function (raw) {
            var r = parseRule(raw, sheet);
            if (r && !(skipImport && r._type === 3)) out.push(r);
        });
        return out;
    }

    // ---- Lists
    var CSSRuleList = iface('CSSRuleList');
    var StyleSheetList = iface('StyleSheetList');
    [CSSRuleList, StyleSheetList].forEach(function (C) {
        C.prototype.item = function (i) { return this[i >>> 0] || null; };
        C.prototype[Symbol.iterator] = Array.prototype.values;
    });
    function fill(list, items, from) {
        for (var i = from || 0; i < Math.max(list.length || 0, items.length); i++) {
            if (i < items.length && list[i] === items[i]) continue;
            if (i < items.length) Object.defineProperty(list, i, { value: items[i], configurable: true, enumerable: true });
            else delete list[i];
        }
        Object.defineProperty(list, 'length', { value: items.length, configurable: true });
        return list;
    }

    // ---- Media lists (CSSOM §4.4): `read` gives the list's text, `write` takes a new one.
    var MediaList = iface('MediaList');
    function mediaText(v) { return v == null ? '' : String(__rk.mediaSerialize(String(v))); }
    function mediaOf(o, read, write) {
        var l = o._mediaList;
        if (!l) {
            l = o._mediaList = Object.create(MediaList.prototype);
            Object.defineProperty(l, '_read', { value: read });
            Object.defineProperty(l, '_write', { value: write });
        }
        return fill(l, queries(l));
    }
    function queries(l) { var text = l._read(); return text ? splitTop(text, ',').map(function (q) { return q.trim(); }) : []; }
    function setQueries(l, text) { l._write(mediaText(text)); fill(l, queries(l)); }
    getter(MediaList.prototype, 'mediaText', function () { return this._read(); }, function (v) { setQueries(this, v); });
    MediaList.prototype.toString = function () { return this._read(); };
    MediaList.prototype.item = function (i) { var q = queries(this)[i >>> 0]; return q === undefined ? null : q; };
    MediaList.prototype.appendMedium = function (q) {
        var all = queries(this);
        q = mediaText(q);
        if (all.indexOf(q) < 0) setQueries(this, all.concat(q).join(', '));
    };
    MediaList.prototype.deleteMedium = function (q) {
        var all = queries(this), at = all.indexOf(mediaText(q));
        if (at < 0) throw domError("Failed to execute 'deleteMedium' on 'MediaList': Failed to delete '" + q + "'.", 'NotFoundError');
        all.splice(at, 1);
        setQueries(this, all.join(', '));
    };

    // ---- Grouping rules (CSSOM §6.4.5, CSS Conditional 3 §7): a prelude, and a block with rules of its own, which
    // are parsed when they are first asked for. An edit writes the rule's text again, and then its sheet's.
    var CSSGroupingRule = iface('CSSGroupingRule', null, CSSRule);
    var CSSConditionRule = iface('CSSConditionRule', null, CSSGroupingRule);
    var CSSLayerStatementRule = iface('CSSLayerStatementRule', null, CSSRule);
    var GROUPS = Object.setPrototypeOf({
        media: iface('CSSMediaRule', null, CSSConditionRule),
        supports: iface('CSSSupportsRule', null, CSSConditionRule),
        container: iface('CSSContainerRule', null, CSSConditionRule),
        layer: iface('CSSLayerBlockRule', null, CSSGroupingRule),
        scope: iface('CSSScopeRule', null, CSSGroupingRule),
        'starting-style': iface('CSSStartingStyleRule', null, CSSGroupingRule)
    }, null);
    // Where the bracket at or after `from` is, or ends: `find` is '{' for a block's start, null for the end of the
    // bracket open at `from`. -1 when there is none. A closer that closes nothing is passed by.
    function bracket(s, from, find) {
        var depth = 0, q = null;
        for (var i = from; i < s.length; i++) {
            var c = s[i];
            if (c === '\\') { i++; continue; }
            if (q) { if (c === q) q = null; continue; }
            if (c === '"' || c === "'") q = c;
            else if (c === find && depth === 0) return i;
            else if (c === '(' || c === '[' || c === '{') depth++;
            else if ((c === ')' || c === ']' || c === '}') && depth > 0 && --depth === 0 && !find) return i;
        }
        return -1;
    }
    // A group with `_prelude`, `_rules` and `_list`. Reading changes no text.
    function opened(r) {
        if (r._rules) return r;
        var src = r._src, start = bracket(src, 0, '{');
        r._name = /^@([-\w]+)/.exec(src)[1].toLowerCase();
        r._prelude = src.slice(r._name.length + 1, start < 0 ? src.length : start).trim();
        r._rules = [];
        splitRules(start < 0 ? '' : src.slice(start + 1, -1)).forEach(function (raw) {
            var inner = parseRule(raw, null, r);
            if (inner && !/^@(import|charset|namespace)\b/i.test(raw)) r._rules.push(inner);
        });
        r._list = fill(Object.create(CSSRuleList.prototype), r._rules);
        return r;
    }
    function rewrite(r) {
        r._src = '@' + r._name + ' ' + r._prelude + ' {\n' + r._rules.map(sourceOf).join('\n') + '\n}';
        r._rewritten = true;
        fill(r._list, r._rules);
    }
    function groupError(method, text, name) {
        return domError("Failed to execute '" + method + "' on 'CSSGroupingRule': " + text, name);
    }
    function wantsArgument(method, n) {
        if (n < 1) throw new TypeError("Failed to execute '" + method + "' on 'CSSGroupingRule': 1 argument required, but only 0 present.");
    }
    CSSGroupingRule.prototype.insertRule = function insertRule(rule) {
        wantsArgument('insertRule', arguments.length);
        var all = opened(this)._rules, index = arguments[1] >>> 0;
        if (index > all.length) {
            throw groupError('insertRule', 'the index ' + index + ' must be less than or equal to the length of the rule list.', 'IndexSizeError');
        }
        var raws = splitRules(String(rule), true), at = raws.length === 1 && /^@(import|namespace)\b/i.exec(raws[0]);
        if (at) throw groupError('insertRule', "'@" + at[1].toLowerCase() + "' rules cannot be inserted inside a group rule.", 'HierarchyRequestError');
        var r = raws.length === 1 && knownRule(raws[0]) ? parseRule(raws[0], null, this) : null;
        if (!r) throw groupError('insertRule', "the rule '" + rule + "' is invalid and cannot be parsed.", 'SyntaxError');
        all.splice(index, 0, r);
        if (index === all.length - 1 && this._rewritten) {
            // The CSS-in-JS path: the rule goes behind the others in this rule's text, which was written from them.
            this._src = this._src.slice(0, -1) + r._src + '\n}';
            fill(this._list, all, index);
        } else {
            rewrite(this);
        }
        edited(this);
        return index;
    };
    CSSGroupingRule.prototype.deleteRule = function deleteRule(index) {
        wantsArgument('deleteRule', arguments.length);
        var all = opened(this)._rules;
        index = index >>> 0;
        if (index >= all.length) {
            throw groupError('deleteRule', 'the index ' + index + ' is greated than the length of the rule list.', 'IndexSizeError');
        }
        all.splice(index, 1)[0]._parent = null;
        rewrite(this);
        edited(this);
    };
    getter(CSSGroupingRule.prototype, 'cssRules', function () { return opened(this)._list; });
    // The prelude as Chrome writes it: a media query serialized, a condition as it was written.
    function groupHead(r) {
        if (opened(r)._name === 'media') return mediaText(r._prelude);
        if (r._name !== 'container') return r._prelude;
        var c = containerParts(r);
        return c.name + (c.name && c.query ? ' ' : '') + c.query;
    }
    function containerParts(r) {
        var text = opened(r)._prelude, m = /^(?!(?:not|and|or)\b)((?:[-\w\u0080-\uffff]|\\.)+)(?:\s+|$)/i.exec(text);
        var query = m ? text.slice(m[0].length) : text, written = query && mediaText(query);
        return { name: m ? m[1] : '', query: written === 'not all' ? query : written };
    }
    getter(CSSGroupingRule.prototype, 'cssText', function () {
        var head = groupHead(this), gap = this._name === 'media' || head ? ' ' : '';
        return '@' + this._name + gap + head + ' {\n' + this._rules.map(function (r) { return '  ' + r.cssText + '\n'; }).join('') + '}';
    });
    getter(CSSConditionRule.prototype, 'conditionText', function () { return groupHead(this); });
    getter(GROUPS.media.prototype, 'media', function () {
        var r = opened(this);
        return mediaOf(r, function () { return mediaText(r._prelude); }, function (text) { r._prelude = text; rewrite(r); edited(r); });
    }, function (v) { this.media.mediaText = v; });
    getter(GROUPS.container.prototype, 'containerName', function () { return containerParts(this).name; });
    getter(GROUPS.container.prototype, 'containerQuery', function () { return containerParts(this).query; });
    getter(GROUPS.layer.prototype, 'name', function () { return opened(this)._prelude; });
    function layerNames(r) { return splitTop(r._src.slice(6).replace(/;$/, ''), ',').map(function (n) { return n.trim(); }); }
    getter(CSSLayerStatementRule.prototype, 'nameList', function () {
        return this._names || (this._names = Object.freeze(layerNames(this)));
    });
    getter(CSSLayerStatementRule.prototype, 'cssText', function () { return '@layer ' + layerNames(this).join(', ') + ';'; });
    // `(start) to (end)`, either of them absent: the selector without its brackets, or null.
    function scopePart(r, end) {
        var text = opened(r)._prelude, close = text[0] === '(' ? bracket(text, 0, null) : -1;
        if (!end) return close < 0 ? null : text.slice(1, close).trim();
        var m = /^\s*to\s*\(([\s\S]*)\)$/i.exec(text.slice(close + 1));
        return m ? m[1].trim() : null;
    }
    getter(GROUPS.scope.prototype, 'start', function () { return scopePart(this, false); });
    getter(GROUPS.scope.prototype, 'end', function () { return scopePart(this, true); });

    // ---- Sheets
    var StyleSheet = g.StyleSheet || iface('StyleSheet');
    var constructing = false;
    var CSSStyleSheet = iface('CSSStyleSheet', function CSSStyleSheet(options) {
        if (!(this instanceof CSSStyleSheet)) throw new TypeError("Constructor CSSStyleSheet requires 'new'");
        init(this, null, true);
        options = options || {};
        this._media = options.media == null ? '' : String(options.media);
        this.disabled = !!options.disabled;
    }, StyleSheet);
    function init(sheet, owner, constructed) {
        sheet._owner = owner;
        sheet._constructed = constructed;
        sheet._rules = [];
        sheet._text = '';
        sheet._list = Object.create(CSSRuleList.prototype);
        fill(sheet._list, []);
        sheet.disabled = false;
        return sheet;
    }
    function sheetFor(el) {
        var s = Object.create(CSSStyleSheet.prototype);
        init(s, el, false);
        s._text = null;
        return s;
    }
    function isStyle(o) { return o && o._owner && o._owner.localName === 'style'; }
    function isLink(o) { return o && o._owner && o._owner.localName === 'link'; }
    // Another origin's link sheet: its rules are not script's to read
    // (CSSOM §6.1 origin-clean flag; Chrome's messages).
    function readable(sheet, what) {
        if (sheet._crossOrigin) {
            throw domError(what === 'cssRules' || what === 'rules'
                ? "Failed to read the '" + what + "' property from 'CSSStyleSheet': Cannot access rules"
                : "Failed to execute '" + what + "' on 'CSSStyleSheet': Cannot access StyleSheet to " + what, 'SecurityError');
        }
        return sheet;
    }
    // A wrapper the element no longer owns (a style's children changed,
    // a link's sheet was replaced, or the owner or its ancestor moved).
    // Chromium makes a new CSSStyleSheet then; the old object keeps its
    // rules, owns no node, and its disabled flag and rule edits reach
    // nothing. Marked the first time anyone asks, so a wrapper held across
    // the change is inert even before `.sheet` is read again.
    function stale(sheet) {
        if (!isStyle(sheet) && !isLink(sheet)) return false;
        if (!sheet._detached && sheet._gen !== sheetGeneration(sheet._owner)) sheet._detached = true;
        return !!sheet._detached;
    }
    // A <style>'s rules follow its text: reparse when script changed it.
    // A stale wrapper keeps the rules it had.
    function sync(sheet, deferLinkRules) {
        if (isStyle(sheet) && !stale(sheet)) {
            var text = sheet._owner.textContent || '';
            if (text !== sheet._text) { sheet._text = text; sheet._rules = parseSheet(text, sheet, false); fill(sheet._list, sheet._rules); }
        } else if (isLink(sheet) && !stale(sheet) && typeof __rk.linkSheet === 'function') {
            // A <link>'s rules follow the sheet it loaded: reparse when the
            // engine published another (a new href, a late arrival).
            var serial = __rk.linkSheet(sheet._owner, false);
            if (serial !== sheet._serial) {
                var loaded = serial ? __rk.linkSheet(sheet._owner, true) : null;
                sheet._serial = serial;
                sheet._crossOrigin = !!serial && loaded === null;
                sheet._text = loaded;
                sheet._parsePending = true;
            }
        }
        // Listing sheets and toggling disabled do not need the parsed rules.
        // A later first read can be on an already detached wrapper.
        if (sheet._parsePending && !deferLinkRules) {
            sheet._rules = sheet._text ? parseSheet(sheet._text, sheet, false) : [];
            sheet._parsePending = false;
            fill(sheet._list, sheet._rules);
        }
        return sheet;
    }
    // After a rule edit: write the rules back into the <style>'s text. A
    // stale wrapper's edit stays in the wrapper.
    function changed(sheet) {
        if (!sheet) return;
        if (isStyle(sheet) && !stale(sheet)) { write(sheet, sheet._rules.map(sourceOf).join('\n')); sheet._open = false; }
        fill(sheet._list, sheet._rules);
        refreshAdopted(sheet);
    }
    function write(sheet, text) {
        sheet._text = text;
        sheet._owner.textContent = text;
        // A CSSOM edit keeps the sheet (and its disabled flag) although the
        // engine sees new text: rebind the sheet to the element's new
        // generation and tell the engine the flag is for it.
        sheet._gen = sheetGeneration(sheet._owner);
        if (sheet._disabled) publishDisabled(sheet);
    }
    // Which sheet a <style> owns now: the engine's number changes whenever
    // the element's children change or it is inserted or removed (CSSOM
    // "update a style block" makes a new, enabled sheet each time).
    function sheetGeneration(el) {
        return typeof __rk.sheetGeneration === 'function' ? __rk.sheetGeneration(el) : 0;
    }
    // An owned sheet's disabled flag goes to the engine, which leaves it
    // out of the cascade for as long as it is the one the element owns.
    function publishDisabled(sheet) {
        if ((isStyle(sheet) || isLink(sheet)) && typeof __rk.setSheetDisabled === 'function') {
            __rk.setSheetDisabled(sheet._owner, !!sheet._disabled);
        }
    }
    function checkIndex(sheet, index, max) {
        if (index > max) throw domError("Failed to execute on 'CSSStyleSheet': The index provided (" + index +
            ') is larger than the maximum index (' + max + ').', 'IndexSizeError');
    }
    var sheetMethods = {
        insertRule: function (rule, index) {
            readable(sync(this), 'insertRule');
            index = index === undefined ? 0 : index >>> 0;
            checkIndex(this, index, this._rules.length);
            var raws = splitRules(String(rule), true), r = raws.length === 1 && knownRule(raws[0]) ? parseRule(raws[0], this) : null;
            if (!r) throw domError("Failed to execute 'insertRule' on 'CSSStyleSheet': Failed to parse the rule '" + rule + "'.", 'SyntaxError');
            if (r._type === 3 && this._constructed) throw domError("Can't insert @import rules into a constructed stylesheet.", 'SyntaxError');
            var atEnd = index === this._rules.length;
            this._rules.splice(index, 0, r);
            if (isStyle(this) && atEnd && !this._open && !stale(this)) {
                // The CSS-in-JS path: append the rule to the element's text, which leaves nothing open.
                write(this, this._text + (this._text ? '\n' : '') + r._src);
                fill(this._list, this._rules, index);
            } else {
                changed(this);
            }
            return index;
        },
        deleteRule: function (index) {
            readable(sync(this), 'deleteRule');
            index = index >>> 0;
            checkIndex(this, index, this._rules.length - 1);
            this._rules.splice(index, 1)[0]._sheet = null;
            changed(this);
        },
        replaceSync: function (text) {
            if (!this._constructed) throw domError("Can't call replaceSync on non-constructed CSSStyleSheets.", 'NotAllowedError');
            this._rules = parseSheet(String(text), this, true);
            fill(this._list, this._rules);
            refreshAdopted(this);
        },
        replace: function (text) {
            try { this.replaceSync(text); } catch (e) { return Promise.reject(e); }
            return Promise.resolve(this);
        }
    };
    Object.keys(sheetMethods).forEach(function (k) { CSSStyleSheet.prototype[k] = sheetMethods[k]; });
    getter(CSSStyleSheet.prototype, 'cssRules', function () { return readable(sync(this), 'cssRules')._list; });
    getter(CSSStyleSheet.prototype, 'rules', function () { return readable(sync(this), 'rules')._list; });
    getter(CSSStyleSheet.prototype, 'ownerRule', function () { return null; });
    getter(StyleSheet.prototype, 'type', function () { return 'text/css'; });
    getter(StyleSheet.prototype, 'ownerNode', function () { return stale(this) ? null : (this._owner || null); });
    getter(StyleSheet.prototype, 'parentStyleSheet', function () { return null; });
    getter(StyleSheet.prototype, 'href', function () {
        var o = this._owner;
        if (!o || o.localName !== 'link') return null;
        try { return String(new g.URL(o.getAttribute('href') || '', g.location.href)); } catch (e) { return o.getAttribute('href'); }
    });
    getter(StyleSheet.prototype, 'title', function () { return this._owner ? this._owner.getAttribute('title') : null; });
    // A constructed sheet's media list: setting mediaText republishes every
    // root that adopted the sheet (sheetCss wraps the rules in @media). An
    // owned sheet's follows its element's `media`; a write to it is ignored.
    getter(StyleSheet.prototype, 'media', function () {
        var sheet = this, owner = this._owner;
        return mediaOf(this, function () {
            return owner ? mediaText(owner.getAttribute('media')) : sheet._media || '';
        }, function (text) {
            if (owner) return;
            sheet._media = text;
            refreshAdopted(sheet);
        });
    }, function (v) { this.media.mediaText = v; });
    // `disabled` republishes a constructed sheet's adopters. An owned
    // sheet's flag goes to the engine for the current generation.
    Object.defineProperty(StyleSheet.prototype, 'disabled', {
        get: function () { return !!this._disabled; },
        set: function (v) {
            var was = !!this._disabled;
            this._disabled = !!v;
            if (was === this._disabled) return;
            if (isStyle(this) || isLink(this)) {
                // A wrapper the element no longer owns keeps its own flag;
                // the element's current sheet is untouched (Chromium).
                if (stale(this)) return;
                sync(this, true);
                publishDisabled(this);
            }
            refreshAdopted(this);
        },
        configurable: true
    });

    // ---- <style>.sheet, <link rel=stylesheet>.sheet, document.styleSheets
    var sheets = new WeakMap();
    function isSheetLink(el) {
        return el.localName === 'link' && el.hasAttribute('href') &&
            /(^|\s)stylesheet(\s|$)/i.test(el.getAttribute('rel') || '');
    }
    function ownSheet(el) {
        if (!el.isConnected || (el.localName === 'link' && !isSheetLink(el))) return null;
        var generation = sheetGeneration(el);
        if (generation === null) return null; // future markup or a link awaiting reattachment
        var s = sheets.get(el);
        // New children in a <style>, or a move of it or an ancestor, make a
        // new sheet (CSSOM "update a style block"), enabled, a new object;
        // the old wrapper is detached with the rules it had (Chromium; the
        // identity pin in web_cssom_tests follows this).
        if (el.localName === 'style' && !/^(text\/css)?$/i.test(el.getAttribute('type') || '')) return null;
        if (s && stale(s)) s = null;
        if (!s) {
            s = sheetFor(el);
            s._gen = generation;
            // Keep this sheet's rules and origin restrictions if a later
            // href change detaches it before anyone reads cssRules.
            sync(s, true);
            sheets.set(el, s);
        }
        return s;
    }
    getter(g.HTMLStyleElement.prototype, 'sheet', function () { return ownSheet(this); });
    if (g.HTMLLinkElement) getter(g.HTMLLinkElement.prototype, 'sheet', function () { return ownSheet(this); });
    getter(g.Document.prototype, 'styleSheets', function () {
        var els = [].slice.call(this.getElementsByTagName('style'));
        var links = [].filter.call(this.getElementsByTagName('link'), isSheetLink);
        if (links.length) {
            els = els.concat(links).sort(function (a, b) {
                return a.compareDocumentPosition(b) & 4 ? -1 : 1;
            });
        }
        return fill(Object.create(StyleSheetList.prototype), els.map(ownSheet).filter(Boolean));
    });
    // Document and ShadowRoot share one list. web_shadow.js installs a
    // placeholder on ShadowRoot first; this replaces it so both validate
    // constructed sheets and publish their text.
    // Per document or shadow root: the backing array, the observable list
    // script sees (one object for the root's lifetime, as in Chrome), and
    // the sheets it was last linked to.
    var adopted = new WeakMap();
    // Per constructed sheet: the roots that adopt it (a Set: adopting the
    // same sheet on n roots is O(n), not O(n^2)). The roots are held
    // strongly while they adopt the sheet.
    var adopters = new WeakMap();
    function sheetCss(sheet) {
        if (!sheet || sheet.disabled) return '';
        if (sheet._cachedCss != null) return sheet._cachedCss;
        var css = (sheet._rules || []).map(sourceOf).join('\n');
        // A constructed sheet's media list applies like a <style media>.
        sheet._cachedCss = sheet._media ? '@media ' + sheet._media + ' {\n' + css + '\n}' : css;
        return sheet._cachedCss;
    }
    function publishAdopted(node) {
        var entry = adopted.get(node);
        var list = entry ? entry.raw : [];
        var texts = [];
        for (var i = 0; i < list.length; i++) if (list[i] instanceof CSSStyleSheet) texts.push(sheetCss(list[i]));
        if (typeof __rk.setAdoptedStyles === 'function') __rk.setAdoptedStyles(node, JSON.stringify(texts));
    }
    function checkAdoptable(s) {
        if (!(s instanceof CSSStyleSheet)) throw new TypeError("Failed to set 'adoptedStyleSheets': element is not a CSSStyleSheet.");
        if (!s._constructed) throw domError("Can't adopt non-constructed stylesheets.", 'NotAllowedError');
    }
    // Re-link the root to the sheets now in its list, then publish. A
    // splice moves elements one index write at a time, so the list can
    // briefly hold holes: only sheets are linked.
    function relink(node, entry) {
        var before = entry.linked, now = [];
        for (var i = 0; i < entry.raw.length; i++) {
            var s = entry.raw[i];
            if (s instanceof CSSStyleSheet && now.indexOf(s) < 0) now.push(s);
        }
        for (var b = 0; b < before.length; b++) {
            if (now.indexOf(before[b]) < 0) { var gone = adopters.get(before[b]); if (gone) gone.delete(node); }
        }
        for (var n = 0; n < now.length; n++) {
            var nodes = adopters.get(now[n]);
            if (!nodes) { nodes = new Set(); adopters.set(now[n], nodes); }
            nodes.add(node);
        }
        entry.linked = now;
        publishAdopted(node);
    }
    function entryFor(node) {
        var entry = adopted.get(node);
        if (!entry) { entry = { raw: [], linked: [], list: null }; adopted.set(node, entry); }
        return entry;
    }
    // An ObservableArray (CSSOM §6.3): index writes are validated, and any
    // change (push, splice, length = 0) re-links and republishes. Made on
    // the first read, so a root whose list is only ever assigned (Lit) pays
    // for no proxy.
    function observedList(node) {
        var entry = entryFor(node);
        if (entry.list) return entry.list;
        entry.list = new Proxy(entry.raw, {
            set: function (t, k, v) {
                if (typeof k === 'string' && k !== 'length' && String(k >>> 0) === k) checkAdoptable(v);
                t[k] = v;
                relink(node, entry);
                return true;
            },
            deleteProperty: function (t, k) {
                delete t[k];
                relink(node, entry);
                return true;
            }
        });
        return entry.list;
    }
    function setAdopted(node, v) {
        if (v == null || typeof v[Symbol.iterator] !== 'function') throw new TypeError('adoptedStyleSheets must be an array');
        var list = Array.from(v);
        for (var i = 0; i < list.length; i++) checkAdoptable(list[i]);
        var entry = entryFor(node);
        entry.raw.length = 0;
        for (var j = 0; j < list.length; j++) entry.raw.push(list[j]);
        relink(node, entry);
    }
    function refreshAdopted(sheet) {
        if (!sheet) return;
        sheet._cachedCss = null;
        if (!sheet._constructed) return;
        var nodes = adopters.get(sheet);
        if (!nodes) return;
        nodes.forEach(publishAdopted);
    }
    function adoptedGetter() {
        return observedList(this);
    }
    getter(g.Document.prototype, 'adoptedStyleSheets', adoptedGetter, function (v) { setAdopted(this, v); });
    if (g.ShadowRoot) getter(g.ShadowRoot.prototype, 'adoptedStyleSheets', adoptedGetter, function (v) { setAdopted(this, v); });

    // ---- CSS namespace: supports() and escape()
    // The properties the engine parses: the one list `in` on a style declaration answers from
    // (STYLE-IN, PARSED_CSS in dom/js/06_inline_style.js).
    var parsedCssProperty = __rk.parsedCssProperty;
    // Mirrors rustkit-css parse_display.
    function displayOk(v) {
        if (/^(block|inline|inline-block|flex|inline-flex|grid|inline-grid|none)$/.test(v)) return true;
        var outer = 0, inner = '', item = false, parts = v.split(/\s+/);
        for (var i = 0; i < parts.length; i++) {
            var t = parts[i];
            if ((t === 'block' || t === 'inline') && !outer) outer = 1;
            else if (/^(flow|flow-root|flex|grid)$/.test(t) && !inner) inner = t;
            else if (t === 'list-item' && !item) item = true;
            else return false;
        }
        return !item || !inner || inner === 'flow' || inner === 'flow-root';
    }
    // A size: a non-negative length or percentage, a sizing keyword or a function; `auto` for a size
    // and a min size, `none` for a max size (Chrome: CSS.supports('inline-size', 'red') is false).
    var SIZE_FN = /^(calc|min|max|clamp|fit-content|var|env)\(/;
    var SIZE_LEN = /^(0|\+?(\d+(?:\.\d+)?|\.\d+)(e[+-]?\d+)?(px|em|rem|%|ex|ch|lh|rlh|vw|vh|vi|vb|vmin|vmax|[sld]v[whib]|[sld]vmin|[sld]vmax|cq[whib]|cqmin|cqmax|cm|mm|q|in|pt|pc))$/;
    function sizeOk(kind) {
        return function (v) {
            if (SIZE_LEN.test(v) || SIZE_FN.test(v)) return true;
            if (/^(min-content|max-content|fit-content|stretch|-webkit-fill-available)$/.test(v)) return true;
            return kind === 'max' ? v === 'none' : v === 'auto';
        };
    }
    var VALUES = Object.setPrototypeOf({
        'inline-size': sizeOk(''), 'block-size': sizeOk(''),
        'min-inline-size': sizeOk('min'), 'min-block-size': sizeOk('min'),
        'max-inline-size': sizeOk('max'), 'max-block-size': sizeOk('max'),
        display: displayOk,
        'white-space': function (v) {
            if (/^(normal|pre|pre-wrap|pre-line)$/.test(v)) return true;
            var parts = v.split(/[ \t\n\r\f]+/), wrap = /^(wrap|nowrap)$/, spaces = /^(collapse|preserve|preserve-breaks|break-spaces)$/;
            if (parts.length === 1) return wrap.test(v) || spaces.test(v);
            return parts.length === 2 && (wrap.test(parts[0]) && spaces.test(parts[1]) || spaces.test(parts[0]) && wrap.test(parts[1]));
        },
        'text-wrap-mode': function (v) { return /^(wrap|nowrap)$/.test(v); },
        'text-wrap': function (v) { return /^(wrap|nowrap)$/.test(v); },
        'white-space-collapse': function (v) { return /^(collapse|preserve|preserve-breaks|break-spaces)$/.test(v); },
        'font-variation-settings': function (v) {
            return v === 'normal' ||
                /^("[ -~]{4}"|'[ -~]{4}')\s*(calc\(.*\)|[+-]?(\d+|\d*\.\d+)(e[+-]?\d+)?)(\s*,\s*("[ -~]{4}"|'[ -~]{4}')\s*(calc\(.*\)|[+-]?(\d+|\d*\.\d+)(e[+-]?\d+)?))*$/.test(v);
        },
        'font-optical-sizing': function (v) { return /^(auto|none)$/.test(v); },
        position: function (v) { return /^(static|relative|absolute|fixed|sticky)$/.test(v); }
    }, null);
    function balanced(v) {
        var depth = 0, q = null;
        for (var i = 0; i < v.length; i++) {
            var c = v[i];
            if (q) { if (c === '\\') i++; else if (c === q) q = null; continue; }
            if (c === '"' || c === "'") q = c;
            else if (c === '(' || c === '[') depth++;
            else if (c === ')' || c === ']') { if (--depth < 0) return false; }
            else if (c === ';' || c === '{' || c === '}' || c === '!') return false;
        }
        return depth === 0 && !q;
    }
    function supportsDecl(prop, value) {
        prop = String(prop).trim();
        value = String(value).trim();
        if (prop.slice(0, 2) === '--') return prop.length > 2 && balanced(value);
        prop = __rk.cssCanonicalName(prop.toLowerCase());
        if (!parsedCssProperty(prop) || !value || !balanced(value)) return false;
        value = value.toLowerCase();
        if (/^(inherit|initial|unset|revert|revert-layer)$/.test(value)) return true;
        // Known only at computed-value time, so any property takes them; iOS 11's `constant()` Chrome
        // never took (Chrome 148, as @supports in rustkit-cssparser: tools/parity_oracle/css_env_cases.json).
        if (value.indexOf('var(') >= 0 || value.indexOf('env(') >= 0) return true;
        if (value.indexOf('constant(') >= 0) return false;
        return VALUES[prop] ? VALUES[prop](value) : true;
    }
    // <supports-condition>: not X | X (and X)* | X (or X)*, X in parentheses
    // or selector(...). Answers null when the text does not parse.
    function condition(s) {
        s = s.trim();
        var m = /^not\s+([\s\S]*)$/i.exec(s);
        if (m) { var v = inParens(m[1].trim()); return v === null ? null : !v; }
        var parts = [], ops = [], depth = 0, start = 0, q = null;
        for (var i = 0; i < s.length; i++) {
            var c = s[i];
            if (q) { if (c === '\\') i++; else if (c === q) q = null; continue; }
            if (c === '"' || c === "'") q = c;
            else if (c === '(') depth++;
            else if (c === ')') depth--;
            else if (depth === 0 && /\s/.test(c)) {
                var at = i, word;
                while (at < s.length && /\s/.test(s[at])) at++;
                word = /^(and|or)\s/i.exec(s.slice(at, at + 4));
                if (!word) { i = at - 1; continue; }
                parts.push(s.slice(start, i)); ops.push(word[1].toLowerCase());
                at += word[0].length;
                while (at < s.length && /\s/.test(s[at])) at++;
                i = at - 1; start = at;
            }
        }
        parts.push(s.slice(start));
        if (ops.some(function (o) { return o !== ops[0]; })) return null;
        var vals = parts.map(function (p) { return inParens(p.trim()); });
        if (vals.indexOf(null) >= 0) return null;
        return ops[0] === 'or' ? vals.indexOf(true) >= 0 : vals.indexOf(false) < 0;
    }
    function inParens(s) {
        var m = /^selector\(([\s\S]*)\)$/i.exec(s);
        if (m) {
            if (!m[1].trim()) return null;
            try { document.querySelector(m[1]); return true; } catch (e) { return false; }
        }
        if (s[0] !== '(' || s[s.length - 1] !== ')' || !balanced(s.replace(/!/g, ''))) return null;
        var inner = s.slice(1, -1).trim();
        if (/^(\(|not\s)/i.test(inner)) return condition(inner);
        var colon = inner.indexOf(':');
        if (colon > 0 && /^-*[a-zA-Z][-\w]*$/.test(inner.slice(0, colon).trim())) {
            return supportsDecl(inner.slice(0, colon), inner.slice(colon + 1));
        }
        return false;   // <general-enclosed>: valid, but not supported
    }
    // A condition's parentheses nest at most SUPPORTS_MAX_NESTING deep here; deeper is false.
    // condition() and inParens() call each other once per level, and an answer must never be an
    // exception. (Chrome 148 answers true to 10000 levels of `(display: block)`; no page asks that.)
    var SUPPORTS_MAX_NESTING = 100;
    function nestingDepth(v) {
        var depth = 0, deepest = 0, q = null;
        for (var i = 0; i < v.length; i++) {
            var c = v[i];
            if (q) { if (c === '\\') i++; else if (c === q) q = null; continue; }
            if (c === '"' || c === "'") q = c;
            else if (c === '(') { if (++depth > deepest) deepest = depth; }
            else if (c === ')') depth--;
        }
        return deepest;
    }
    function supports(a, b) {
        if (arguments.length >= 2) return supportsDecl(a, b);
        // `(a: b)and (c: d)` needs no space behind the bracket.
        var s = String(a).replace(/\)(?=(and|or)\s)/gi, ') ');
        if (nestingDepth(s) > SUPPORTS_MAX_NESTING) return false;
        var v = condition(s);
        if (v === null) v = condition('(' + s + ')');
        return v === true;
    }
    // CSSOM §2.1 serialize an identifier.
    function escape(value) {
        var s = String(value), out = '';
        for (var i = 0; i < s.length; i++) {
            var c = s.charCodeAt(i), ch = s[i];
            if (c === 0) out += '�';
            else if ((c >= 1 && c <= 0x1f) || c === 0x7f ||
                     (c >= 0x30 && c <= 0x39 && (i === 0 || (i === 1 && s.charCodeAt(0) === 0x2d)))) {
                out += '\\' + c.toString(16) + ' ';
            } else if (i === 0 && c === 0x2d && s.length === 1) out += '\\' + ch;
            else if (c >= 0x80 || c === 0x2d || c === 0x5f || (c >= 0x30 && c <= 0x39) ||
                     (c >= 0x41 && c <= 0x5a) || (c >= 0x61 && c <= 0x7a)) out += ch;
            else out += '\\' + ch;
        }
        return out;
    }
    if (!g.CSS) {
        var CSS = {};
        Object.defineProperty(CSS, Symbol.toStringTag, { value: 'CSS', configurable: true });
        Object.defineProperty(g, 'CSS', { value: CSS, writable: true, configurable: true, enumerable: false });
    }
    g.CSS.supports = supports;
    g.CSS.escape = escape;
    // css-properties-values-api-1 §3.1: the descriptor is checked natively
    // (name, syntax, initialValue against the syntax); a name registers once.
    g.CSS.registerProperty = function registerProperty(definition) {
        if (definition === null || typeof definition !== 'object') {
            throw new TypeError("Failed to execute 'registerProperty' on 'CSS': parameter 1 is not of type 'PropertyDefinition'.");
        }
        if (!('name' in definition)) {
            throw new TypeError("Failed to execute 'registerProperty' on 'CSS': required member name is undefined.");
        }
        if (!('inherits' in definition)) {
            throw new TypeError("Failed to execute 'registerProperty' on 'CSS': required member inherits is undefined.");
        }
        var name = String(definition.name);
        var syntax = definition.syntax === undefined ? '*' : String(definition.syntax);
        var initial = definition.initialValue === undefined ? undefined : String(definition.initialValue);
        var err = typeof __rk.registerProperty === 'function'
            ? __rk.registerProperty(name, syntax, !!definition.inherits, initial) : '';
        if (err) {
            var messages = {
                SyntaxError: "Failed to execute 'registerProperty' on 'CSS': The name provided is not a valid custom property name, or the syntax or initial value is not valid.",
                InvalidModificationError: "Failed to execute 'registerProperty' on 'CSS': The name provided has already been registered."
            };
            throw domError(messages[err] || err, err);
        }
    };
})(globalThis);
