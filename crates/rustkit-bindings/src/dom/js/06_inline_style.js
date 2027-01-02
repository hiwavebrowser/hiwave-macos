    // style: a CSSStyleDeclaration over the style attribute, one per
    // element. Reads parse the attribute; writes reserialize it, so the
    // cascade sees them through the attribute (and the write marks Style).
    var CSSStyleDeclaration = iface('CSSStyleDeclaration');
    var OWNER = Symbol('rustkit.styleOwner');
    // The attribute is a declaration list (CH2.E27): only a top-level `;`
    // ends a declaration, not one inside a string, a ()/[]/{} block, an
    // unquoted url( token (one token to its first unescaped `)`, with no
    // string, comment or block inside: `url(a/*b)`, `url(it's)`) or a
    // comment; `\;` is text. Comments drop out. At the end a custom property
    // keeps its text as written; any other declaration gets its open url,
    // string and blocks closed. rustkit_cssparser::split_declaration_list is
    // the Rust copy of this rule; both run declaration_list_cases.json.
    function splitDecls(text) {
        var out = [], cur = '', closers = [], quote = null, openUrl = false, i = 0, c, j;
        var pairs = objCreate(null);
        pairs['('] = ')'; pairs['['] = ']'; pairs['{'] = '}';
        while (i < text.length) {
            c = text.charAt(i++);
            if (c === '\\') { cur += c + text.charAt(i++); continue; }
            if (quote) { if (c === quote) quote = null; cur += c; continue; }
            if (c === '/' && text.charAt(i) === '*') {
                var end = text.indexOf('*/', i + 1);
                i = end < 0 ? text.length : end + 2;
                cur += ' ';
                continue;
            }
            if (c === '(' && /(^|[^\w\-\\\u0080-￿])url$/i.test(cur)) {
                cur += c;
                for (j = i; j < text.length && /\s/.test(text.charAt(j)); j++) {}
                if (text.charAt(j) === '"' || text.charAt(j) === "'") { closers.push(')'); continue; }
                openUrl = true;
                while (i < text.length) {
                    c = text.charAt(i++);
                    cur += c;
                    if (c === '\\') cur += text.charAt(i++);
                    else if (c === ')') { openUrl = false; break; }
                }
                continue;
            }
            if (c === '"' || c === "'") quote = c;
            else if (pairs[c]) closers.push(pairs[c]);
            else if (closers.length && c === closers[closers.length - 1]) closers.pop();
            else if (c === ';' && !closers.length) { out.push(cur); cur = ''; continue; }
            cur += c;
        }
        if (!/^\s*--/.test(cur)) {
            if (openUrl) cur += ')';
            if (quote) cur += quote;
            while (closers.length) cur += closers.pop();
        }
        out.push(cur);
        return out;
    }
    // A value holding a bad url (CSS Syntax 3 §4.3.6: an unquoted url with a
    // quote, `(`, inner whitespace, a control character or a broken escape in
    // it) is invalid for every property, so the declaration is not in the
    // block (CH2.E29: Chromium's `el.style.length` leaves it out and the
    // earlier value stands). The same rule as `rustkit_css::mask::parse_css_url`.
    //
    // The value is read as the CSS tokenizer reads it (SEC-STYLE-URL): a
    // function name is an identifier with its escapes decoded (`\75rl(` is
    // `url(`), strings and comments are skipped, an identifier after `#` or
    // `@`, or one that starts with a digit, is not a function name, and
    // whitespace is CSS whitespace. Pinned against Chrome 148 in
    // style_value_url_tests.rs. Every built-in it uses is taken now, so page
    // script cannot change the answer.
    //
    // Only a `url(` or an escape can make a value bad, so a value with
    // neither (almost every value a page writes) is answered by one search.
    var urlLower = uncurry(String.prototype.toLowerCase), urlIndexOf = uncurry(String.prototype.indexOf);
    var urlCode = uncurry(String.prototype.charCodeAt);
    // A property name or priority as the declaration methods compare it, with the same taken built-ins.
    var cssTrim = uncurry(String.prototype.trim), toDOMString = String;
    function writtenName(name) {
        name = cssTrim(toDOMString(name));
        return urlCode(name, 0) === 45 && urlCode(name, 1) === 45 ? name : urlLower(name);
    }
    function propertyName(name) { return canonicalName(writtenName(name)); }
    // Property names Chromium reads as another property, resolved where a name enters the CSSOM (the
    // Rust copy, rustkit_cssparser::property_alias, does it for the cascade; css_alias_tests.rs holds
    // the two together). `-webkit-<name>` is `<name>` for the first list.
    var CSS_ALIASES = objCreate(null), cssAliasList, cssAt;
    cssAliasList = ('align-content align-items align-self animation animation-delay animation-direction ' +
        'animation-duration animation-fill-mode animation-iteration-count animation-name ' +
        'animation-play-state animation-timing-function app-region appearance backface-visibility ' +
        'background-clip background-origin background-size border-bottom-left-radius ' +
        'border-bottom-right-radius border-radius border-top-left-radius border-top-right-radius ' +
        'box-shadow box-sizing clip-path column-count column-gap column-rule column-rule-color ' +
        'column-rule-style column-rule-width column-span column-width columns filter flex flex-basis ' +
        'flex-direction flex-flow flex-grow flex-shrink flex-wrap font-feature-settings ' +
        'hyphenate-character justify-content mask mask-clip mask-composite mask-image mask-origin ' +
        'mask-position mask-repeat mask-size opacity order perspective perspective-origin ' +
        'print-color-adjust shape-image-threshold shape-margin shape-outside text-emphasis ' +
        'text-emphasis-color text-emphasis-position text-emphasis-style text-size-adjust transform ' +
        'transform-origin transform-style transition transition-delay transition-duration ' +
        'transition-property transition-timing-function user-select').split(' ');
    for (cssAt = 0; cssAt < cssAliasList.length; cssAt++) CSS_ALIASES['-webkit-' + cssAliasList[cssAt]] = cssAliasList[cssAt];
    // The names are those in Blink `core/css/css_properties.json5`, BSD-3-Clause; see THIRD_PARTY_NOTICES.md.
    cssAliasList = ('-epub-caption-side caption-side -epub-text-combine -webkit-text-combine -epub-text-emphasis ' +
        'text-emphasis -epub-text-emphasis-color text-emphasis-color -epub-text-emphasis-style ' +
        'text-emphasis-style -epub-text-orientation -webkit-text-orientation -epub-text-transform ' +
        'text-transform -epub-word-break word-break -epub-writing-mode -webkit-writing-mode ' +
        '-webkit-border-after border-block-end -webkit-border-after-color border-block-end-color ' +
        '-webkit-border-after-style border-block-end-style -webkit-border-after-width ' +
        'border-block-end-width -webkit-border-before border-block-start -webkit-border-before-color ' +
        'border-block-start-color -webkit-border-before-style border-block-start-style ' +
        '-webkit-border-before-width border-block-start-width -webkit-border-end border-inline-end ' +
        '-webkit-border-end-color border-inline-end-color -webkit-border-end-style ' +
        'border-inline-end-style -webkit-border-end-width border-inline-end-width -webkit-border-start ' +
        'border-inline-start -webkit-border-start-color border-inline-start-color ' +
        '-webkit-border-start-style border-inline-start-style -webkit-border-start-width ' +
        'border-inline-start-width -webkit-column-break-after break-after -webkit-column-break-before ' +
        'break-before -webkit-column-break-inside break-inside -webkit-logical-height block-size ' +
        '-webkit-logical-width inline-size -webkit-margin-after margin-block-end -webkit-margin-before ' +
        'margin-block-start -webkit-margin-end margin-inline-end -webkit-margin-start ' +
        'margin-inline-start -webkit-max-logical-height max-block-size -webkit-max-logical-width ' +
        'max-inline-size -webkit-min-logical-height min-block-size -webkit-min-logical-width ' +
        'min-inline-size -webkit-padding-after padding-block-end -webkit-padding-before ' +
        'padding-block-start -webkit-padding-end padding-inline-end -webkit-padding-start ' +
        'padding-inline-start grid-column-gap column-gap grid-gap gap grid-row-gap row-gap ' +
        'page-break-after break-after page-break-before break-before page-break-inside break-inside ' +
        'word-wrap overflow-wrap').split(' ');
    for (cssAt = 0; cssAt < cssAliasList.length; cssAt += 2) CSS_ALIASES[cssAliasList[cssAt]] = cssAliasList[cssAt + 1];
    function canonicalName(name) {
        var target = CSS_ALIASES[name];
        return target === undefined ? name : target;
    }
    __rk.cssCanonicalName = canonicalName;
    __rk.cssAliasCount = Object.keys(CSS_ALIASES).length;
    // The value of a declaration written as `name` (lowercase), as the real property reads it: three
    // aliases keep an older grammar (rustkit_cssparser::alias_value is the Rust copy).
    function aliasValue(name, value) {
        var radius = name === '-webkit-border-radius';
        if (!radius && name !== '-webkit-background-size' && name !== '-webkit-perspective') return value;
        if (urlIndexOf(value, 'var(') >= 0) return value;
        if (name === '-webkit-perspective') return value !== '' && isFinite(+value) ? value + 'px' : value;
        var depth = 0, second = -1, i, c, was = 32;
        for (i = 0; i < value.length; i++) {
            c = urlCode(value, i);
            if (depth === 0 && (c === 44 || c === 47)) return value;
            if (depth === 0 && cssSpace(was) && !cssSpace(c) && i > 0) {
                if (second >= 0) return value;
                second = i;
            }
            if (c === 40) depth++; else if (c === 41) depth--;
            was = depth === 0 || c !== 32 ? c : 0;
        }
        if (radius) return second < 0 ? value : cssTrimValue(cssSlice(value, 0, second)) + ' / ' + cssSlice(value, second);
        c = urlCode(value, 0);
        return second < 0 && ((c >= 48 && c <= 57) || c === 46 || c === 43 || c === 45 || urlIndexOf(value, '(') >= 0) ? value + ' ' + value : value;
    }
    __rk.cssAliasValue = aliasValue;
    function cssNewline(c) { return c === 10 || c === 13 || c === 12; }
    function cssSpace(c) { return c === 32 || c === 9 || cssNewline(c); }
    // A value without its leading and trailing CSS whitespace (space, tab, newlines; not NBSP or the other
    // characters JavaScript's trim takes, which CSS reads as name characters).
    var cssSlice = uncurry(String.prototype.slice);
    function cssTrimValue(v) {
        var a = 0, b = v.length;
        while (a < b && cssSpace(urlCode(v, a))) a++;
        while (b > a && cssSpace(urlCode(v, b - 1))) b--;
        return a === 0 && b === v.length ? v : cssSlice(v, a, b);
    }
    function hexValue(c) {
        if (c >= 48 && c <= 57) return c - 48;
        if (c >= 65 && c <= 70) return c - 55;
        if (c >= 97 && c <= 102) return c - 87;
        return -1;
    }
    function identCode(c) {
        return (c >= 97 && c <= 122) || (c >= 65 && c <= 90) || (c >= 48 && c <= 57) || c === 95 || c === 45 || c >= 128;
    }
    // A backslash at `i` starts an escape unless a newline follows it.
    function validEscape(value, i) {
        return urlCode(value, i) === 92 && !(i + 1 < value.length && cssNewline(urlCode(value, i + 1)));
    }
    // The index just past the escape whose backslash is at `i` (§4.3.7: up to six hex digits and one
    // whitespace, or one other character).
    function escapeEnd(value, i) {
        var n = value.length, j = i + 1, k;
        if (j >= n) return j;
        if (hexValue(urlCode(value, j)) < 0) return j + 1;
        for (k = 0; k < 6 && j < n && hexValue(urlCode(value, j)) >= 0; k++) j++;
        if (j + 1 < n && urlCode(value, j) === 13 && urlCode(value, j + 1) === 10) return j + 2;
        if (j < n && cssSpace(urlCode(value, j))) return j + 1;
        return j;
    }
    // Characters the engine's url reader (`rustkit_css::mask::parse_css_url`: Rust's `char::is_whitespace` and
    // `is_control`) refuses in an unquoted url although CSS does not (NUL reads as U+FFFD, NBSP is a url
    // character): refused here too while the engine does, so a value kept here is one the engine reads alike.
    function engineRefusesInUrl(c) {
        return c === 0 || (c >= 0x7f && c <= 0x9f) || c === 0xa0 || c === 0x1680 || (c >= 0x2000 && c <= 0x200a) ||
            c === 0x2028 || c === 0x2029 || c === 0x202f || c === 0x205f || c === 0x3000;
    }
    function hasBadUrl(value) {
        if (urlIndexOf(urlLower(value), 'url(') < 0 && urlIndexOf(value, '\\') < 0) return false;
        var n = value.length, i = 0, c, q, h, k, cp, prev = -1;
        while (i < n) {
            c = urlCode(value, i);
            if (c === 34 || c === 39) {
                // A string: to its closing quote; a backslash takes the next character.
                for (i++; i < n; i++) {
                    q = urlCode(value, i);
                    if (q === 92) { i++; continue; }
                    if (q === c || cssNewline(q)) break;
                }
                prev = c; i++;
                continue;
            }
            if (c === 47 && i + 1 < n && urlCode(value, i + 1) === 42) {
                k = urlIndexOf(value, '*/', i + 2);
                i = k < 0 ? n : k + 2;
                prev = 32;
                continue;
            }
            if (!identCode(c) && !validEscape(value, i)) { prev = c; i++; continue; }
            // An identifier run, decoded: its length and its first three code points (plain variables, not an
            // array page script could reach through Array.prototype).
            var count = 0, c0 = -1, c1 = -1, c2 = -1;
            while (i < n) {
                c = urlCode(value, i);
                if (identCode(c)) { cp = c; i++; }
                else if (validEscape(value, i)) {
                    i++;
                    if (i >= n) { cp = 0xfffd; }
                    else if (hexValue(urlCode(value, i)) >= 0) {
                        cp = 0;
                        for (k = 0; k < 6 && i < n && (h = hexValue(urlCode(value, i))) >= 0; k++, i++) cp = cp * 16 + h;
                        if (i < n && urlCode(value, i) === 13 && i + 1 < n && urlCode(value, i + 1) === 10) i += 2;
                        else if (i < n && cssSpace(urlCode(value, i))) i++;
                        if (cp === 0 || (cp >= 0xd800 && cp <= 0xdfff) || cp > 0x10ffff) cp = 0xfffd;
                    } else { cp = urlCode(value, i); i++; }
                } else break;
                if (count === 0) c0 = cp; else if (count === 1) c1 = cp; else if (count === 2) c2 = cp;
                count++;
            }
            var isUrl = count === 3 && prev !== 35 && prev !== 64 &&
                (c0 === 117 || c0 === 85) && (c1 === 114 || c1 === 82) && (c2 === 108 || c2 === 76) &&
                i < n && urlCode(value, i) === 40;
            prev = 97;
            if (!isUrl) continue;
            // The url's contents (§4.3.6), after `(` and any whitespace.
            for (i++; i < n && cssSpace(urlCode(value, i)); i++) {}
            // A quoted url is a function with a string: the string rule above reads it.
            if (i < n && (urlCode(value, i) === 34 || urlCode(value, i) === 39)) continue;
            for (; i < n; i++) {
                c = urlCode(value, i);
                if (c === 41) break;
                if (cssSpace(c)) {
                    for (k = i; k < n && cssSpace(urlCode(value, k)); k++) {}
                    // Whitespace is allowed only before the closing `)` (or the end).
                    if (k < n && urlCode(value, k) !== 41) return true;
                    i = k - 1;
                    continue;
                }
                if (c === 34 || c === 39 || c === 40 || c <= 8 || c === 11 || (c >= 14 && c <= 31) || c === 127) return true;
                if (engineRefusesInUrl(c)) return true;
                if (c === 92) {
                    if (!validEscape(value, i)) return true;
                    i = escapeEnd(value, i) - 1;
                }
            }
            i++;
            prev = 41;
        }
        return false;
    }
    // How many times an inline style attribute's text has been parsed (`__rk.inlineStyleParses`): the
    // measure behind MotionMark's Multiply, which reads and writes thousands of inline properties a frame.
    var inlineStyleParses = 0;
    __rk.inlineStyleParses = function () { return inlineStyleParses; };
    // Each element's declarations as last parsed, with the attribute text they were parsed from: a read
    // of unchanged text needs no parse. Keyed by the text itself, so a script's setAttribute (or anything
    // else that changes the attribute) is read afresh. Readers see the kept declarations' fields; writers
    // work on copies, and a write keeps its own copy.
    //
    // This state outlives a call, so it is made only of what page script cannot reach or change: lists and
    // declarations inherit from nothing, are filled by assignment with an explicit count, and hold only
    // strings and booleans; the built-ins on these paths are taken now. A parse (the older code below, which
    // reads built-ins as it goes) is kept only while those built-ins are still the ones this script
    // started with, and only when it produced plain strings: each field of its output is read once, and
    // the value checked is the value kept. A parse that page script disturbed in a way that check does not
    // see (an index accessor on Array.prototype, say) still yields plain strings, kept until the text
    // changes.
    var parsedStyles = new WeakMap(), mapDelete = uncurry(WeakMap.prototype.delete);
    var ownKey = uncurry(Object.prototype.hasOwnProperty), strCode = uncurry(String.prototype.charCodeAt);
    var strLower = uncurry(String.prototype.toLowerCase), fromCode = String.fromCharCode;
    var ownDescriptor = Object.getOwnPropertyDescriptor;
    var PARSER_BUILTINS = [
        [Array.prototype, 'filter'], [Array.prototype, 'forEach'], [Array.prototype, 'push'], [Array.prototype, 'pop'],
        [String.prototype, 'charAt'], [String.prototype, 'substr'], [String.prototype, 'slice'],
        [String.prototype, 'indexOf'], [String.prototype, 'trim'], [String.prototype, 'toLowerCase'],
        [String.prototype, 'replace'], [RegExp.prototype, 'test'], [RegExp.prototype, 'exec']
    ];
    var PARSER_ORIGINALS = [];
    for (var pb = 0; pb < PARSER_BUILTINS.length; pb++) {
        PARSER_ORIGINALS[pb] = ownDescriptor(PARSER_BUILTINS[pb][0], PARSER_BUILTINS[pb][1]).value;
    }
    // Whether the parser's built-ins are as they were: an own data property holding the original. A
    // descriptor read runs no page code.
    function parserPristine() {
        for (var i = 0; i < PARSER_BUILTINS.length; i++) {
            var d = ownDescriptor(PARSER_BUILTINS[i][0], PARSER_BUILTINS[i][1]);
            if (!d || !ownKey(d, 'value') || d.value !== PARSER_ORIGINALS[i]) return false;
        }
        return true;
    }
    function newList() {
        var l = objCreate(null);
        l.n = 0;
        return l;
    }
    function newDecl(name, value, important) {
        var d = objCreate(null);
        d.name = name; d.value = value; d.important = important;
        return d;
    }
    function listAdd(l, d) {
        l[l.n] = d;
        l.n = l.n + 1;
    }
    // The parser's output as a private list. `clean` is false when an entry was not plain strings and a
    // boolean (the parse is then not kept).
    function fromParse(out) {
        var l = newList(), n = out.length, clean = typeof n === 'number';
        for (var i = 0; clean && i < n; i++) {
            // Each field is read once: what is checked is what is kept.
            var x = out[i], name, value, important;
            if (x !== null && typeof x === 'object') { name = x.name; value = x.value; important = x.important; }
            if (typeof name === 'string' && typeof value === 'string' && typeof important === 'boolean') {
                listAdd(l, newDecl(name, value, important));
            } else {
                clean = false;
            }
        }
        l.clean = clean;
        return l;
    }
    function copyList(src) {
        var l = newList();
        for (var i = 0; i < src.n; i++) listAdd(l, newDecl(src[i].name, src[i].value, src[i].important));
        return l;
    }
    function exactOf(l) {
        for (var i = 0; i < l.n; i++) {
            if (!nameRoundTrips(l[i].name) || !roundTrips(l[i].value)) return false;
        }
        return true;
    }
    function keep(el, text, list, exact) {
        var e = objCreate(null);
        e.text = text; e.list = list; e.exact = exact;
        mapSet(parsedStyles, el, e);
    }
    // The kept declarations, for reading only.
    function keptDecls(st) {
        var el = st[OWNER], raw = el.getAttribute('style'), text = raw == null ? '' : raw;
        // An attribute read that answers something other than a string (page script's own getAttribute) is
        // parsed as its text and nothing is kept.
        var keepable = typeof text === 'string';
        if (!keepable) text = '' + text;
        var kept = mapGet(parsedStyles, el);
        if (keepable && kept && kept.text === text) return kept.list;
        var list = fromParse(parseDecls(text));
        if (keepable && list.clean && parserPristine()) keep(el, text, list, exactOf(list));
        else mapDelete(parsedStyles, el);
        return list;
    }
    // A copy, for a caller that changes it.
    function decls(st) {
        return copyList(keptDecls(st));
    }
    function declNamed(st, name) {
        var list = keptDecls(st);
        for (var i = 0; i < list.n; i++) if (list[i].name === name) return list[i];
        return null;
    }
    function parseDecls(text) {
        var out = [];
        inlineStyleParses++;
        splitDecls(text).forEach(function (d) {
            var i = d.indexOf(':');
            if (i < 0) return;
            var written = writtenName(d.slice(0, i)), name = canonicalName(written), value = cssTrimValue(d.slice(i + 1));
            var important = /!\s*important$/i.test(value);
            if (important) value = value.replace(/\s*!\s*important$/i, '');
            if (!name || !value) return;
            if (hasBadUrl(value)) return;
            value = aliasValue(written, value);
            out = out.filter(function (x) { return x.name !== name; });
            out.push({ name: name, value: value, important: important });
        });
        return out;
    }
    // A declaration whose serialization reads back as itself: a plain property name (an identifier or a
    // custom property), and a value with no quote, escape, `;`, `!`, brace, comment or control character
    // whose parentheses and brackets nest and close in order (`rotate(9deg)`, `hsla(…)`). Anything else
    // is parsed again on the next read, which is always right. Character codes, not patterns.
    function isLowerAlpha(c) { return c >= 97 && c <= 122; }
    function isDigit(c) { return c >= 48 && c <= 57; }
    function nameRoundTrips(name) {
        var n = name.length, i = 0;
        if (n === 0) return false;
        if (n >= 2 && strCode(name, 0) === 45 && strCode(name, 1) === 45) {
            if (n === 2) return false;
            for (i = 2; i < n; i++) {
                var k = strCode(name, i);
                if (!isLowerAlpha(k) && !(k >= 65 && k <= 90) && !isDigit(k) && k !== 45 && k !== 95) return false;
            }
            return true;
        }
        if (strCode(name, 0) === 45) i = 1;
        if (i >= n || !isLowerAlpha(strCode(name, i))) return false;
        for (i = i + 1; i < n; i++) {
            var c = strCode(name, i);
            if (!isLowerAlpha(c) && !isDigit(c) && c !== 45) return false;
        }
        return true;
    }
    function roundTrips(value) {
        // The open brackets, entries 0..depth-1.
        var open = objCreate(null), depth = 0, prev = -1;
        for (var i = 0; i < value.length; i++) {
            var c = strCode(value, i);
            // " ' \ ; ! { } and control characters
            if (c === 34 || c === 39 || c === 92 || c === 59 || c === 33 || c === 123 || c === 125 || c < 32 || c === 127) return false;
            // `/*` and `*/`
            if ((prev === 47 && c === 42) || (prev === 42 && c === 47)) return false;
            if (c === 40) open[depth++] = 41;
            else if (c === 91) open[depth++] = 93;
            else if (c === 41 || c === 93) { if (depth === 0 || open[--depth] !== c) return false; }
            prev = c;
        }
        return depth === 0;
    }
    function serializeDecls(ds) {
        var text = '';
        for (var i = 0; i < ds.n; i++) {
            var d = ds[i];
            text += (i ? ' ' : '') + d.name + ': ' + d.value + (d.important ? ' !important' : '') + ';';
        }
        return text;
    }
    // `ds` is a private list the caller made and drops: it is written, and kept under the text written when
    // every declaration in it reads back as itself, so the next read of that text needs no parse. If the
    // write itself changes the attribute again (a custom element's attributeChangedCallback), the text no
    // longer matches and the next read parses.
    function storeDecls(st, ds) {
        var el = st[OWNER], text = serializeDecls(ds), exact = exactOf(ds);
        el.setAttribute('style', text);
        if (exact) keep(el, text, ds, true);
        else mapDelete(parsedStyles, el);
    }
    // `backgroundColor` -> `background-color`, each name converted once (a null-prototype table: no
    // inherited key answers, and page script cannot reach it). The conversion reads character codes.
    var cssNames = objCreate(null), cssNameCount = 0;
    function cssName(prop) {
        if (ownKey(cssNames, prop)) return cssNames[prop];
        var name = cssNameOf(prop);
        if (cssNameCount < 4096) { cssNames[prop] = name; cssNameCount++; }
        return name;
    }
    function cssNameOf(prop) {
        if (prop === 'cssFloat') return 'float';
        if (strCode(prop, 0) === 45 && strCode(prop, 1) === 45) return prop;
        var out = '', dash = false, i;
        for (i = 0; i < prop.length; i++) if (strCode(prop, i) === 45) { dash = true; break; }
        if (dash) return strLower(prop);
        for (i = 0; i < prop.length; i++) {
            var c = strCode(prop, i);
            out += c >= 65 && c <= 90 ? '-' + fromCode(c + 32) : fromCode(c);
        }
        // `webkitX` -> `-webkit-x` (and moz, ms).
        var prefixes = ['webkit-', 'moz-', 'ms-'];
        for (i = 0; i < prefixes.length; i++) {
            var pre = prefixes[i], match = out.length > pre.length;
            for (var j = 0; match && j < pre.length; j++) if (strCode(out, j) !== strCode(pre, j)) match = false;
            if (match) return '-' + out;
        }
        return out;
    }
    // NATIVE-SETPROPERTY: inline style reads and writes are one host call each (`inline_style.rs`, the
    // same results as the JavaScript copy here, which interprets ~6,800 opcodes per write). Only what
    // runs page code stays here: the arguments' string conversions, and a MutationObserver's or a
    // custom element's hook around a write that changed the attribute, made as `putPlain` makes them.
    // `__rk.styleNative(false)` puts the JavaScript copy back, for the cross-check tests.
    var styleNative = true, styleString = String;
    __rk.styleNative = function (on) { styleNative = on === true; };
    function styleRead(st, op, arg) {
        var s = slotOf(st[OWNER]), r = N.styleRead(s.gen, s.id, op, arg);
        return r === -1 ? (op === 'length' ? 0 : '') : r;
    }
    function styleWrite(el, op, name, value, priority) {
        var s = slotOf(el);
        var m = (domVersion++, HOOKS.mutation) && HOOKS.mutation.data(el, 'setAttr', 'style');
        var ar = HOOKS.attrs && HOOKS.watched.style === true && HOOKS.attrs(el, 'setAttr', 'style', true);
        var r = N.styleWrite(gen, s.gen === gen ? s.id : -1, op, name, value, priority);
        if (r === -1) throw new DOMException("Failed to execute 'setAttribute'.", 'NotFoundError');
        // `set` answers whether it wrote; `remove` the value the property had, written when it had one.
        if (r === true || (op === 'remove' && r !== '')) {
            if (m) m();
            if (ar) ar();
        }
        return r;
    }
    var styleMethods = {
        getPropertyValue: function (name) {
            if (styleNative) return styleRead(this, 'value', styleString(name));
            var d = declNamed(this, propertyName(name));
            return d ? d.value : '';
        },
        getPropertyPriority: function (name) {
            if (styleNative) return styleRead(this, 'priority', styleString(name));
            var d = declNamed(this, propertyName(name));
            return d && d.important ? 'important' : '';
        },
        setProperty: function (name, value, priority) {
            if (styleNative) {
                styleWrite(this[OWNER], 'set', styleString(name), value == null ? '' : styleString(value), styleString(priority || ''));
                return;
            }
            var written = writtenName(name);
            name = canonicalName(written);
            value = value == null ? '' : aliasValue(written, cssTrimValue(toDOMString(value)));
            // Plain strings from here on: what is serialised is what is kept and checked.
            if (typeof name !== 'string') name = '' + name;
            if (typeof value !== 'string') value = '' + value;
            if (value === '') { this.removeProperty(name); return; }
            // An invalid value changes nothing (the attribute is not rewritten).
            if (hasBadUrl(value)) return;
            var important = urlLower(toDOMString(priority || '')) === 'important';
            // The same declaration again changes nothing: the attribute is
            // not rewritten (Blink's set-property returns "did not change"),
            // so a geometry read after it lays nothing out (LAT7).
            var same = declNamed(this, name);
            if (same && same.value === value && same.important === important) return;
            var ds = decls(this), d = null;
            for (var i = 0; i < ds.n; i++) if (ds[i].name === name) { d = ds[i]; break; }
            if (d) { d.value = value; d.important = important; }
            else listAdd(ds, newDecl(name, value, important));
            storeDecls(this, ds);
        },
        removeProperty: function (name) {
            if (styleNative) return styleWrite(this[OWNER], 'remove', styleString(name), '', '');
            name = propertyName(name);
            if (typeof name !== 'string') name = '' + name;
            var ds = decls(this), old = this.getPropertyValue(name), kept = newList();
            for (var i = 0; i < ds.n; i++) if (ds[i].name !== name) listAdd(kept, ds[i]);
            if (kept.n !== ds.n) storeDecls(this, kept);
            return old;
        },
        item: function (i) {
            if (styleNative) return styleRead(this, 'item', i >>> 0);
            var ds = keptDecls(this); i = i >>> 0; return i < ds.n ? ds[i].name : '';
        }
    };
    Object.keys(styleMethods).forEach(function (k) { CSSStyleDeclaration.prototype[k] = styleMethods[k]; });
    // `cssFloat` is the one property name on the prototype (CSSOM §6.7.1, as in Chromium); an element's
    // declaration has no parent rule (a rule's declaration overrides it).
    getter(CSSStyleDeclaration.prototype, 'parentRule', function () { return null; });
    accessor(CSSStyleDeclaration.prototype, 'cssFloat', function () { return this.getPropertyValue('float'); },
        function (v) { this.setProperty('float', v == null ? '' : String(v)); });
    getter(CSSStyleDeclaration.prototype, 'length', function () {
        return styleNative ? styleRead(this, 'length', 0) : keptDecls(this).n;
    });
    accessor(CSSStyleDeclaration.prototype, 'cssText', function () {
        if (styleNative) return styleRead(this, 'text', '');
        return this[OWNER].getAttribute('style') ? serializeDecls(keptDecls(this)) : '';
    }, function (v) { this[OWNER].setAttribute('style', v == null ? '' : String(v)); });
    // STYLE-IN: the CSS properties the engine parses, as dashed names: an arm in
    // apply_style_property or logical_to_physical (rustkit-engine), read as the CSS census reads them.
    // scripts/tests/test_css_parsed_properties.py keeps the list equal to those arms that are CSS
    // properties in the pinned Chromium, less the ones parsed but not drawn (NOT_DRAWN there): a yes
    // would send a site down a path it then cannot see. CSS.supports reads it too (`__rk.parsedCssProperty`).
    // A property the engine drops is not here: `'x' in el.style` is how pages test for a feature.
    var PARSED_LIST =
        '-webkit-appearance -webkit-background-clip -webkit-box-align -webkit-box-direction -webkit-box-flex ' +
        '-webkit-box-ordinal-group -webkit-box-orient -webkit-box-pack -webkit-clip-path -webkit-filter ' +
        '-webkit-font-smoothing -webkit-line-clamp -webkit-text-fill-color align-content align-items ' +
        'align-self animation animation-delay animation-direction animation-duration animation-fill-mode ' +
        'animation-iteration-count animation-name animation-play-state animation-timing-function appearance ' +
        'aspect-ratio backdrop-filter background background-clip background-color background-image ' +
        'background-origin background-position background-position-x background-position-y ' +
        'background-repeat background-size block-size border ' +
        'border-block border-block-color border-block-end border-block-end-color border-block-end-style ' +
        'border-block-end-width border-block-start border-block-start-color border-block-start-style ' +
        'border-block-start-width border-block-style border-block-width border-bottom border-bottom-color ' +
        'border-bottom-left-radius border-bottom-right-radius border-bottom-style border-bottom-width ' +
        'border-collapse border-color border-end-end-radius border-end-start-radius border-inline ' +
        'border-inline-color border-inline-end border-inline-end-color border-inline-end-style ' +
        'border-inline-end-width border-inline-start border-inline-start-color border-inline-start-style ' +
        'border-inline-start-width border-inline-style border-inline-width border-left border-left-color ' +
        'border-left-style border-left-width border-radius border-right border-right-color ' +
        'border-right-style border-right-width border-spacing border-start-end-radius ' +
        'border-start-start-radius border-style border-top border-top-color border-top-left-radius ' +
        'border-top-right-radius border-top-style border-top-width border-width bottom box-shadow box-sizing ' +
        'clear clip clip-path color column-count column-gap container container-name container-type content ' +
        'counter-increment counter-reset counter-set cursor display fill fill-opacity fill-rule filter flex flex-basis flex-direction flex-flow flex-grow ' +
        'flex-shrink flex-wrap float font font-family font-optical-sizing font-size font-stretch font-style ' +
        'font-variation-settings font-weight gap grid-area ' +
        'grid-auto-columns grid-auto-flow grid-auto-rows grid-column grid-column-end grid-column-start ' +
        'grid-gap grid-row grid-row-end grid-row-start grid-template grid-template-areas ' +
        'grid-template-columns grid-template-rows height inline-size inset inset-block inset-block-end ' +
        'inset-block-start inset-inline inset-inline-end inset-inline-start isolation justify-content ' +
        'justify-items justify-self left letter-spacing line-break line-height list-style ' +
        'list-style-image list-style-position list-style-type margin margin-block ' +
        'margin-block-end margin-block-start margin-bottom margin-inline margin-inline-end ' +
        'margin-inline-start margin-left margin-right margin-top max-block-size max-height max-inline-size ' +
        'max-width min-block-size min-height min-inline-size min-width object-fit object-position opacity ' +
        'order outline outline-color outline-offset outline-style outline-width overflow overflow-wrap ' +
        'overflow-x overflow-y padding padding-block padding-block-end padding-block-start padding-bottom ' +
        'padding-inline padding-inline-end padding-inline-start padding-left padding-right padding-top ' +
        'place-content place-items place-self pointer-events position quotes right rotate row-gap scale ' +
        'scrollbar-color scrollbar-width stop-color stop-opacity stroke stroke-linecap stroke-linejoin ' +
        'stroke-opacity stroke-width text-align text-decoration text-decoration-color text-decoration-line ' +
        'text-decoration-style text-decoration-thickness text-overflow text-rendering text-transform text-wrap text-wrap-mode top transform transform-origin ' +
        'transition transition-delay transition-duration transition-property transition-timing-function ' +
        'translate vertical-align visibility white-space white-space-collapse width will-change word-break word-spacing word-wrap ' +
        'z-index';
    // Each IDL attribute name of a listed property (CSSOM §6.7.1) -> its dashed name: the camel-cased
    // attribute (`backgroundColor`, `WebkitLineClamp`), the webkit-cased one (`webkitLineClamp`), the
    // dashed one (`background-color`) and `cssFloat`. As in Chromium they are own properties of each
    // declaration (its Proxy's has / getOwnPropertyDescriptor / ownKeys traps, `styleTraps`), listed
    // camel- or webkit-cased; only `cssFloat` is on the prototype. Built on first use, not per realm.
    var PARSED_CSS = null, STYLE_NAMES = null, STYLE_OWN = null;
    // Built on a page's first style access, so with character loops and built-ins taken at startup: a
    // regex here would overwrite the page's RegExp.$1, and a page may have replaced split or sort.
    function styleTables() {
        if (STYLE_NAMES !== null) return;
        var parsed = objCreate(null), names = objCreate(null), own = [], n = 0, i, c, d = '';
        function add(d) {
            var camel = '', up = false, i, c;
            for (i = 0; i < d.length; i++) {
                c = strCode(d, i);
                if (c === 45) { up = true; continue; }                  // '-'
                camel += fromCode(up && c >= 97 && c <= 122 ? c - 32 : c);
                up = false;
            }
            parsed[d] = true;
            names[camel] = d;                                           // `-webkit-x` gives `WebkitX`
            if (strCode(d, 0) === 45) names[camel = 'w' + stripFirst(camel)] = d;   // and `webkitX`
            if (camel !== d) names[d] = d;
            insertSorted(own, n++, camel);
        }
        for (i = 0; i <= PARSED_LIST.length; i++) {
            c = i < PARSED_LIST.length ? strCode(PARSED_LIST, i) : 32;
            if (c === 32) { add(d); d = ''; } else d += fromCode(c);
        }
        // An alias of a listed property is a name too; Chromium leaves its `-epub-` ones out.
        for (d in CSS_ALIASES) if (!parsed[d] && parsed[CSS_ALIASES[d]] && strCode(d, 1) !== 101) add(d);
        if (parsed['float']) names.cssFloat = 'float';
        PARSED_CSS = parsed; STYLE_OWN = own; STYLE_NAMES = names;
    }
    function stripFirst(t) { var out = '', i; for (i = 1; i < t.length; i++) out += fromCode(strCode(t, i)); return out; }
    function insertSorted(list, n, v) { var i = n; while (i > 0 && list[i - 1] > v) { list[i] = list[i - 1]; i--; } list[i] = v; }
    __rk.parsedCssProperty = function (name) { styleTables(); return PARSED_CSS[name] === true; };
    // The tables have no prototype, so a plain read is safe from a polluted Object.prototype.
    function styleNameOf(p) { var d = STYLE_NAMES[p]; return d === undefined ? null : d; }
    // A listed name the page has not taken over on the target: it goes to the declaration even when a
    // patched prototype answers `in` for it (R1: a data property there turned writes into a define).
    function styleNamed(t, p) { return STYLE_NAMES[p] !== undefined && p !== 'cssFloat' && !ownKey(t, p); }
    // A canonical array index (`0`, `12`; not `01`), or -1. No regex: see styleTables.
    function styleIndex(p) {
        var n = p.length, c = strCode(p, 0), i, v;
        if (!(c >= 48 && c <= 57) || (c === 48 && n > 1) || n > 9) return -1;
        for (v = 0, i = 0; i < n; i++) {
            c = strCode(p, i);
            if (c < 48 || c > 57) return -1;
            v = v * 10 + (c - 48);
        }
        return v;
    }
    // A property descriptor with no prototype, so a page's Object.prototype.get cannot join it.
    function dataDesc(value, writable) {
        var d = objCreate(null); d.value = value; d.writable = writable; d.enumerable = true; d.configurable = true; return d;
    }
    function getDesc(get) {
        var d = objCreate(null); d.get = get; d.set = undefined; d.enumerable = true; d.configurable = true; return d;
    }
    // `in`, hasOwnProperty, Object.keys and for...in on a declaration's Proxy: its indexes below
    // `length`, then the property names (`cssFloat` is the prototype's), then the target's own keys.
    // `len(t)` and `item(t, i)` read it. A name the target holds itself, or a target that is frozen or
    // not extensible, answers as the target does: the Proxy invariants allow nothing else.
    // `lazy` (getComputedStyle): a name's descriptor is an accessor, so listing keys reads no value.
    var isExtensible = Object.isExtensible, ownDesc = Reflect.getOwnPropertyDescriptor, ownKeysOf = Reflect.ownKeys;
    function styleTraps(handler, len, item, lazy) {
        styleTables();
        handler.named = styleNamed;
        handler.has = function (t, p) {
            if (typeof p === 'string') {
                if (styleNameOf(p) !== null) return true;
                var i = styleIndex(p);
                if (i >= 0 && i < len(t)) return true;
            }
            return p in t;
        };
        handler.getOwnPropertyDescriptor = function (t, p) {
            var own = ownDesc(t, p);
            if (own !== undefined || typeof p !== 'string' || !isExtensible(t)) return own;
            if (p !== 'cssFloat' && styleNameOf(p) !== null) {
                return lazy ? getDesc(function () { return handler.get(t, p, t); }) : dataDesc(handler.get(t, p, t), true);
            }
            var i = styleIndex(p);
            if (i >= 0 && i < len(t)) return dataDesc(item(t, i), false);
            return undefined;
        };
        handler.ownKeys = function (t) {
            var mine = ownKeysOf(t);
            if (!isExtensible(t)) return mine;
            var keys = [], m = 0, n = len(t), i, k;
            for (i = 0; i < n; i++) if (!ownKey(t, k = '' + i)) keys[m++] = k;
            for (i = 0; i < STYLE_OWN.length; i++) if (!ownKey(t, k = STYLE_OWN[i])) keys[m++] = k;
            for (i = 0; i < mine.length; i++) keys[m++] = mine[i];
            return keys;
        };
        return handler;
    }
    __rk.styleTraps = styleTraps;
    // Property names (el.style.backgroundColor) go through a Proxy, so any
    // CSS property reads and writes without a per-property table.
    var styles = new WeakMap();
    function styleFor(el) {
        var st = styles.get(el);
        if (st) return st;
        var target = Object.create(CSSStyleDeclaration.prototype);
        Object.defineProperty(target, OWNER, { value: el });
        st = new Proxy(target, styleTraps({
            get: function (t, p) {
                if (typeof p !== 'string') return Reflect.get(t, p, st);
                if (p in t) {
                    if (STYLE_NAMES[p] === undefined || !styleNamed(t, p)) return Reflect.get(t, p, st);
                } else if (/^\d+$/.test(p)) return t.item(Number(p)) || undefined;
                return t.getPropertyValue(cssName(p));
            },
            set: function (t, p, v) {
                if (typeof p !== 'string' || (p in t && (STYLE_NAMES[p] === undefined || !styleNamed(t, p)))) {
                    return Reflect.set(t, p, v, st);
                }
                // `setProperty(name, v)` with no priority, without the method call (NATIVE-SETPROPERTY).
                if (styleNative) styleWrite(t[OWNER], 'set', cssName(p), v == null ? '' : styleString(v), '');
                else t.setProperty(cssName(p), v);
                return true;
            }
        }, function (t) { return t.length; }, function (t, i) { return t.item(i); }));
        styles.set(el, st);
        return st;
    }
    accessor(Element.prototype, 'style', function () { slotOf(this); return styleFor(this); },
        function (v) { this.style.cssText = v; });

