/* gen.js: Census2x content, the same nodes in the page and in node (docs/design/CENSUS2X_BENCH.md).
 *
 * Script mode runs this in the page (the timed `gen` phase); generate.js runs it in node to write load
 * mode's HTML. Both get the same node list from the same seed, so the two modes hold the same DOM.
 *
 * Old-style script on purpose (ES5, no modules): it runs in engines that fail the benchmark. Integer
 * arithmetic only, so every engine produces the same nodes: mulberry32 for the stream, `uint() % n`
 * for choices, a Zipf (s = 1) class mix from integer weights. No Math.random, no clock, no float
 * maths a JS engine may round differently.
 *
 * A node is [parent, tag, attrs, text, svg]: parent is an earlier node's index (-1 for the content
 * root), attrs a flat [name, value, ...] list, text the node's leading text or null, svg 1 for an
 * element in the SVG namespace. Nodes come in tree order (every parent before its children).
 */
(function (root) {
    'use strict';

    var SVGNS = 'http://www.w3.org/2000/svg';
    var WORDS = ('lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore ' +
                 'et dolore magna aliqua enim ad minim veniam quis nostrud exercitation ullamco laboris nisi aliquip ' +
                 'ex ea commodo consequat duis aute irure in reprehenderit voluptate velit esse cillum fugiat nulla ' +
                 'pariatur excepteur sint occaecat cupidatat non proident sunt culpa qui officia deserunt mollit anim').split(' ');
    var CELL = 28, ICON = 24, SYMBOLS = 64, LEGEND = 100, BOX_EVERY = 997;

    // ── deterministic stream ──────────────────────────────────────────────

    function Rng(seed) { this.a = seed | 0; }
    // mulberry32: one 32-bit unsigned integer per call.
    Rng.prototype.uint = function () {
        this.a = (this.a + 0x6D2B79F5) | 0;
        var t = this.a;
        t = Math.imul(t ^ (t >>> 15), t | 1);
        t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
        return (t ^ (t >>> 14)) >>> 0;
    };
    Rng.prototype.below = function (n) { return this.uint() % n; };

    // FNV-1a over a string: the seed of one page's stream.
    function hash(s) {
        var h = 0x811c9dc5;
        for (var i = 0; i < s.length; i++) {
            h ^= s.charCodeAt(i);
            h = Math.imul(h, 0x01000193);
        }
        return h >>> 0;
    }

    // Zipf, s = 1, over k classes, from integer weights floor(10^6 / rank).
    function Zipf(k) {
        this.cum = [];
        var total = 0;
        for (var i = 1; i <= k; i++) {
            total += Math.floor(1000000 / i);
            this.cum.push(total);
        }
        this.total = total;
    }
    Zipf.prototype.pick = function (rng) {
        var u = rng.below(this.total), lo = 0, hi = this.cum.length - 1;
        while (lo < hi) {
            var mid = (lo + hi) >> 1;
            if (this.cum[mid] > u) hi = mid; else lo = mid + 1;
        }
        return lo;
    };

    function hex2(n) { return (n < 16 ? '0' : '') + n.toString(16); }
    function Colour(rng) {
        this.r = rng.below(200); this.g = rng.below(200); this.b = rng.below(200);
    }
    Colour.prototype.css = function () { return '#' + hex2(this.r) + hex2(this.g) + hex2(this.b); };
    Colour.prototype.computed = function () { return 'rgb(' + this.r + ', ' + this.g + ', ' + this.b + ')'; };

    function words(rng, min, max) {
        var n = min + rng.below(max - min + 1), out = [];
        for (var i = 0; i < n; i++) out.push(WORDS[rng.below(WORDS.length)]);
        return out.join(' ');
    }

    function pathData(rng) {
        var segs = 4 + rng.below(6), d = 'M' + rng.below(ICON + 1) + ' ' + rng.below(ICON + 1);
        for (var i = 0; i < segs; i++) {
            var k = rng.below(3);
            if (k === 0) d += 'L' + rng.below(ICON + 1) + ' ' + rng.below(ICON + 1);
            else if (k === 1) d += 'Q' + rng.below(ICON + 1) + ' ' + rng.below(ICON + 1) + ' ' + rng.below(ICON + 1) + ' ' + rng.below(ICON + 1);
            else d += 'H' + rng.below(ICON + 1) + 'V' + rng.below(ICON + 1);
        }
        return d + 'Z';
    }

    // ── one page's nodes ─────────────────────────────────────────────────

    function Doc() {
        this.nodes = [];
        this.elements = 0; this.svg = 0; this.use = 0;
        this.checks = { sentinels: [], probes: [], texts: [] };
    }
    Doc.prototype.add = function (parent, tag, attrs, text, svg) {
        this.nodes.push([parent, tag, attrs, text === undefined ? null : text, svg ? 1 : 0]);
        this.elements++;
        if (tag === 'svg') this.svg++;
        if (tag === 'use') this.use++;
        return this.nodes.length - 1;
    };

    // The legend: LEGEND short texts the mutate-text phase edits (the same on every page and scale).
    function legend(doc, rng, parent) {
        var box = doc.add(parent, 'div', ['class', 'c2x-legend'], null, 0);
        for (var i = 0; i < LEGEND; i++) {
            doc.add(box, 'span', ['id', 'c2x-t' + i, 'class', 'c2x-tag'], words(rng, 1, 2), 0);
            doc.checks.texts.push('c2x-t' + i);
        }
    }

    // One icon svg in its grid cell; paths painted by the svg's class (inherited) or by their own
    // fill attribute (about one in three).
    function icon(doc, rng, zipf, cell, idPrefix, i) {
        var cls = zipf.pick(rng);
        var svg = doc.add(cell, 'svg', ['id', idPrefix + i, 'class', 'ic z' + cls, 'width', '' + ICON, 'height', '' + ICON,
                                        'viewBox', '0 0 ' + ICON + ' ' + ICON], null, 1);
        var paths = 1 + rng.below(3), firstPlain = -1;
        for (var p = 0; p < paths; p++) {
            var attrs = ['d', pathData(rng)];
            if (rng.below(3) === 0) attrs.push('fill', new Colour(rng).css());
            else if (firstPlain < 0) firstPlain = p;
            doc.add(svg, 'path', attrs, null, 1);
        }
        return { svg: svg, cls: cls, plain: firstPlain };
    }

    function svgPage(doc, rng, n, zipf, colours, alt, cols) {
        var main = doc.add(-1, 'div', ['id', 'c2x-main', 'class', 'c2x-main'], null, 0);
        legend(doc, rng, main);
        var grid = doc.add(main, 'div', ['id', 'c2x-grid', 'class', 'c2x-grid'], null, 0);
        var sentinelAt = { 0: 1 };
        sentinelAt[n >> 1] = 1; sentinelAt[n - 1] = 1;
        var removeAt = Math.floor(n / 3);
        for (var i = 0; i < n; i++) {
            var cell = doc.add(grid, 'span', i === removeAt ? ['id', 'c2x-rm', 'class', 'c2x-cell'] : ['class', 'c2x-cell'], null, 0);
            var ic = icon(doc, rng, zipf, cell, 'c2x-i', i);
            if (sentinelAt[i]) {
                doc.checks.sentinels.push({ id: 'c2x-i' + i, anchor: 'c2x-grid',
                                           x: (i % cols) * CELL + 2, y: Math.floor(i / cols) * CELL + 2, w: ICON, h: ICON });
                if (ic.plain >= 0)
                    doc.checks.probes.push({ id: 'c2x-i' + i, child: ic.plain, prop: 'fill',
                                             want: colours[ic.cls].computed(), alt: alt.computed() });
            }
        }
        doc.checks.remove = { id: 'c2x-rm', size: 0 };
        doc.checks.appendTo = 'c2x-grid';
    }

    function usePage(doc, rng, n, zipf, colours, alt, cols) {
        var main = doc.add(-1, 'div', ['id', 'c2x-main', 'class', 'c2x-main'], null, 0);
        legend(doc, rng, main);
        var sprite = doc.add(main, 'svg', ['class', 'c2x-sprite', 'width', '0', 'height', '0', 'aria-hidden', 'true'], null, 1);
        for (var s = 0; s < SYMBOLS; s++) {
            var sym = doc.add(sprite, 'symbol', ['id', 'c2x-s' + s, 'viewBox', '0 0 ' + ICON + ' ' + ICON], null, 1);
            var paths = 1 + rng.below(3);
            for (var p = 0; p < paths; p++) doc.add(sym, 'path', ['d', pathData(rng)], null, 1);
        }
        var symbols = new Zipf(SYMBOLS);
        var grid = doc.add(main, 'div', ['id', 'c2x-grid', 'class', 'c2x-grid'], null, 0);
        var sentinelAt = { 0: 1 };
        sentinelAt[n >> 1] = 1; sentinelAt[n - 1] = 1;
        var removeAt = Math.floor(n / 3);
        for (var i = 0; i < n; i++) {
            var cell = doc.add(grid, 'span', i === removeAt ? ['id', 'c2x-rm', 'class', 'c2x-cell'] : ['class', 'c2x-cell'], null, 0);
            var cls = zipf.pick(rng);
            var svg = doc.add(cell, 'svg', ['id', 'c2x-i' + i, 'class', 'ic z' + cls, 'width', '' + ICON, 'height', '' + ICON,
                                            'viewBox', '0 0 ' + ICON + ' ' + ICON], null, 1);
            doc.add(svg, 'use', ['id', 'c2x-u' + i, 'href', '#c2x-s' + symbols.pick(rng)], null, 1);
            if (sentinelAt[i]) {
                doc.checks.sentinels.push({ id: 'c2x-i' + i, anchor: 'c2x-grid',
                                           x: (i % cols) * CELL + 2, y: Math.floor(i / cols) * CELL + 2, w: ICON, h: ICON });
                doc.checks.sentinels.push({ id: 'c2x-u' + i, drawn: true });
                doc.checks.probes.push({ id: 'c2x-u' + i, prop: 'fill', want: colours[cls].computed(), alt: alt.computed() });
            }
        }
        doc.checks.remove = { id: 'c2x-rm', size: 0 };
        doc.checks.appendTo = 'c2x-grid';
    }

    // The elements page: a mixed tree with real tag proportions, nested so the parser keeps it as
    // written (no element whose start tag would close another).
    var FLOW = [['div', 30], ['span', 18], ['a', 9], ['ul', 5], ['p', 8], ['i', 4], ['button', 2], ['section', 3],
                ['h3', 2], ['strong', 3], ['em', 3], ['label', 2], ['article', 2], ['nav', 1], ['b', 2]];
    var PHRASING = { span: 1, a: 1, i: 1, button: 1, strong: 1, em: 1, label: 1, b: 1 };
    var INLINE_ONLY = { span: 1, a: 1, i: 1, button: 1, strong: 1, em: 1, label: 1, b: 1, p: 1, h3: 1 };

    function allowed(parentTag, tag, ancestors) {
        if (parentTag === 'ul') return tag === 'li';
        if (tag === 'li') return parentTag === 'ul';
        if (INLINE_ONLY[parentTag] && !PHRASING[tag]) return false;
        if ((tag === 'a' || tag === 'button' || tag === 'label') && (ancestors.a || ancestors.button || ancestors.label)) return false;
        if (tag === 'p' && ancestors.p) return false;
        return true;
    }

    function weighted(rng, table, total) {
        var u = rng.below(total);
        for (var i = 0; i < table.length; i++) {
            if (u < table[i][1]) return table[i][0];
            u -= table[i][1];
        }
        return table[table.length - 1][0];
    }

    function elementsPage(doc, rng, n, zipf, colours, alt, depth) {
        var main = doc.add(-1, 'div', ['id', 'c2x-main', 'class', 'c2x-main'], null, 0);
        legend(doc, rng, main);
        var total = 0;
        for (var t = 0; t < FLOW.length; t++) total += FLOW[t][1];
        // stack of [index, tag]
        var stack = [[main, 'div']], probesLeft = 3;
        function ancestorsOf() {
            var a = {};
            for (var j = 0; j < stack.length; j++) a[stack[j][1]] = 1;
            return a;
        }
        function open(tag) {
            var cls = zipf.pick(rng), text = rng.below(3) === 0 ? null : words(rng, 1, 4);
            var attrs = ['class', 'z' + cls];
            if (text !== null && probesLeft > 0 && doc.elements > (n * (4 - probesLeft)) / 4) {
                attrs.push('id', 'c2x-p' + probesLeft);
                doc.checks.probes.push({ id: 'c2x-p' + probesLeft, prop: 'color', want: colours[cls].computed(),
                                         alt: (cls % 10 === 0 ? alt.computed() : colours[cls].computed()) });
                probesLeft--;
            }
            if (tag === 'a') attrs.push('href', '#z' + cls);
            if (tag === 'button') attrs.push('type', 'button');
            var at = doc.add(stack[stack.length - 1][0], tag, attrs, text, 0);
            stack.push([at, tag]);
            return at;
        }
        // The deepest chain first, so the page reaches `depth` exactly (main is depth 1).
        while (stack.length < depth) open(stack.length % 2 ? 'section' : 'div');
        var boxSeq = 0, nextBox = BOX_EVERY;
        while (doc.elements < n) {
            var top = stack[stack.length - 1];
            if (stack.length > 1 && (stack.length >= depth || rng.below(100) < 42)) {
                stack.pop();
                continue;
            }
            // A sentinel box every BOX_EVERY elements, where a block may go.
            if (doc.elements >= nextBox && stack.length <= depth - 2 && !INLINE_ONLY[top[1]] && top[1] !== 'ul' &&
                doc.elements + 2 <= n) {
                var box = doc.add(top[0], 'div', ['id', 'c2x-b' + boxSeq, 'class', 'c2x-box'], null, 0);
                doc.add(box, 'i', ['id', 'c2x-x' + boxSeq, 'class', 'c2x-sent'], null, 0);
                doc.checks.sentinels.push({ id: 'c2x-x' + boxSeq, anchor: 'c2x-b' + boxSeq, x: 17, y: 9, w: 5, h: 5 });
                boxSeq++;
                nextBox += BOX_EVERY;
                continue;
            }
            var anc = ancestorsOf(), tag = null;
            for (var tries = 0; tries < 8 && tag === null; tries++) {
                var cand = top[1] === 'ul' ? 'li' : weighted(rng, FLOW, total);
                if (allowed(top[1], cand, anc)) tag = cand;
            }
            if (tag === null) { if (stack.length > 1) stack.pop(); else tag = 'div'; }
            if (tag === null) continue;
            open(tag);
        }
        // mutate-remove takes one subtree: the first past the middle of the page with 20-200 elements.
        var size = [], rm = -1, k;
        for (k = 0; k < doc.nodes.length; k++) size.push(1);
        for (k = doc.nodes.length - 1; k > 0; k--) if (doc.nodes[k][0] >= 0) size[doc.nodes[k][0]] += size[k];
        for (k = Math.floor(doc.nodes.length / 2); k < doc.nodes.length && rm < 0; k++)
            if (size[k] >= 20 && size[k] <= 200) rm = k;
        for (k = 1; k < doc.nodes.length && rm < 0; k++) if (size[k] >= 2) rm = k;
        doc.nodes[rm][2].push('data-c2x', 'rm');
        doc.checks.remove = { attr: 'rm', size: 0 };
        doc.checks.appendTo = 'c2x-main';
    }

    // ── CSS (a function of the seed alone: the same at every scale) ──────

    function palette(seed, k) {
        var rng = new Rng(hash(seed + ':palette')), out = [];
        for (var i = 0; i < k; i++) out.push(new Colour(rng));
        return { colours: out, alt: new Colour(rng) };
    }

    function css(page, seed, k, cols) {
        var p = palette(seed, k), rng = new Rng(hash(seed + ':css:' + page)), s = [];
        s.push('html,body{margin:0;padding:0}body{font:13px/1.35 "Helvetica Neue",Helvetica,Arial,sans-serif;color:#222}');
        s.push('.c2x-main{width:' + (cols * CELL) + 'px;padding:0;margin:0}');
        s.push('.c2x-legend{height:120px;overflow:hidden;font-size:11px}.c2x-tag{margin-right:4px}');
        if (page === 'elements') {
            for (var i = 0; i < k; i++)
                s.push('.z' + i + '{color:' + p.colours[i].css() + ';margin-right:' + rng.below(4) + 'px;padding-left:' + rng.below(3) + 'px}');
            for (var j = 0; j < k; j += 10) s.push('.c2x-alt .z' + j + '{color:' + p.alt.css() + '}');
            s.push('.c2x-box{position:relative;width:200px;height:20px;display:block}');
            s.push('.c2x-sent{position:absolute;left:17px;top:9px;width:5px;height:5px;display:block;background:#c33}');
            s.push('ul{margin:0 0 0 12px;padding:0}h3{font-size:14px;margin:2px 0}p{margin:2px 0}');
        } else {
            for (var c = 0; c < k; c++) s.push('.z' + c + '{fill:' + p.colours[c].css() + '}');
            s.push('.c2x-alt .ic{fill:' + p.alt.css() + '}');
            s.push('.c2x-grid{display:flex;flex-wrap:wrap;width:' + (cols * CELL) + 'px}');
            s.push('.c2x-cell{display:block;flex:0 0 ' + CELL + 'px;width:' + CELL + 'px;height:' + CELL + 'px}');
            s.push('.c2x-cell svg{display:block;margin:2px}');
            s.push('.c2x-sprite{position:absolute;width:0;height:0;overflow:hidden}');
        }
        return s.join('\n');
    }

    // ── public ───────────────────────────────────────────────────────────

    // The page's nodes and checks. cfg: {page, seed, n, depth, classes, cols}.
    function generate(cfg) {
        var p = palette(cfg.seed, cfg.classes);
        var rng = new Rng(hash(cfg.seed + ':' + cfg.page + ':' + cfg.n));
        var zipf = new Zipf(cfg.classes), doc = new Doc();
        if (cfg.page === 'svg-inline') svgPage(doc, rng, cfg.n, zipf, p.colours, p.alt, cfg.cols);
        else if (cfg.page === 'svg-use') usePage(doc, rng, cfg.n, zipf, p.colours, p.alt, cfg.cols);
        else if (cfg.page === 'elements') elementsPage(doc, rng, cfg.n, zipf, p.colours, p.alt, cfg.depth);
        else throw new Error('census2x: no page ' + cfg.page);
        // The subtree mutate-remove takes away, and its size.
        var rm = -1, k;
        for (k = 0; k < doc.nodes.length && rm < 0; k++) {
            var a = doc.nodes[k][2];
            for (var j = 0; j < a.length; j += 2)
                if ((a[j] === 'id' && a[j + 1] === 'c2x-rm') || (a[j] === 'data-c2x' && a[j + 1] === 'rm')) rm = k;
        }
        if (rm >= 0) {
            var inside = {}, size = 1, svgs = doc.nodes[rm][1] === 'svg' ? 1 : 0, uses = doc.nodes[rm][1] === 'use' ? 1 : 0;
            inside[rm] = 1;
            for (k = rm + 1; k < doc.nodes.length; k++) {
                if (inside[doc.nodes[k][0]]) {
                    inside[k] = 1;
                    size++;
                    if (doc.nodes[k][1] === 'svg') svgs++;
                    if (doc.nodes[k][1] === 'use') uses++;
                }
            }
            doc.checks.remove.size = size;
            doc.checks.remove.svg = svgs;
            doc.checks.remove.use = uses;
        }
        // The svg mutate-append adds: one more icon, its own stream.
        var extra = new Doc(), xrng = new Rng(hash(cfg.seed + ':extra'));
        var xcell = extra.add(-1, 'span', ['class', 'c2x-cell'], null, 0);
        icon(extra, xrng, zipf, xcell, 'c2x-extra', 0);
        doc.checks.elements = doc.elements;
        doc.checks.svg = doc.svg;
        doc.checks.use = doc.use;
        doc.checks.extra = extra.elements;
        doc.checks.extra_svg = extra.svg;
        return { nodes: doc.nodes, extra: extra.nodes, checks: doc.checks, elements: doc.elements, svg: doc.svg, use: doc.use };
    }

    // Script mode's build: the nodes as DOM under a fragment (createElement / createElementNS, setAttribute).
    function build(document, nodes) {
        var frag = document.createDocumentFragment(), made = new Array(nodes.length);
        for (var i = 0; i < nodes.length; i++) {
            var n = nodes[i];
            var el = n[4] ? document.createElementNS(SVGNS, n[1]) : document.createElement(n[1]);
            var a = n[2];
            for (var j = 0; j < a.length; j += 2) el.setAttribute(a[j], a[j + 1]);
            if (n[3] !== null) el.appendChild(document.createTextNode(n[3]));
            made[i] = el;
            (n[0] < 0 ? frag : made[n[0]]).appendChild(el);
        }
        return frag;
    }

    function escapeText(s) { return s.replace(/&/g, '&amp;').replace(/</g, '&lt;'); }
    function escapeAttr(s) { return s.replace(/&/g, '&amp;').replace(/"/g, '&quot;'); }
    var VOID_SVG = { path: 1, use: 1 };

    // Load mode's HTML for the nodes: what the parser turns back into the same tree.
    function serialize(nodes) {
        var out = [], stack = [];
        function closeTo(parent) {
            while (stack.length && stack[stack.length - 1][0] !== parent) {
                var top = stack.pop();
                if (!top[2]) out.push('</' + top[1] + '>');
            }
        }
        for (var i = 0; i < nodes.length; i++) {
            var n = nodes[i];
            closeTo(n[0]);
            var attrs = '';
            for (var j = 0; j < n[2].length; j += 2) attrs += ' ' + n[2][j] + '="' + escapeAttr(n[2][j + 1]) + '"';
            var selfClose = n[4] && VOID_SVG[n[1]];
            out.push('<' + n[1] + attrs + (selfClose ? '/>' : '>'));
            if (n[3] !== null) out.push(escapeText(n[3]));
            stack.push([i, n[1], selfClose]);
        }
        closeTo(-1);
        return out.join('');
    }

    var api = { generate: generate, build: build, serialize: serialize, css: css, hash: hash, Rng: Rng, Zipf: Zipf };
    if (typeof module !== 'undefined' && module.exports) module.exports = api;
    else root.C2XGen = api;
})(this);
