/* bench.js: the Census2x in-page runtime (docs/design/CENSUS2X_BENCH.md).
 *
 * A page loads gen.js and this file, then calls C2X.config({...}) at the top of <head>. The page then
 * times itself with performance.now(), phase by phase, the same way in every browser:
 *
 *   load mode    parse (top of <head> to the end of the content), to-load, first-frame
 *   script mode  gen (C2XGen.generate), build (createElement into a fragment), attach (append it)
 *   both         style, layout, frame, mutate-toggle, mutate-append, mutate-text, mutate-remove,
 *                scroll, teardown
 *
 * Rules (the design's): nothing but the phase's own work runs inside a timed span. Progress posts,
 * checks, counter snapshots, performance marks and the panel all run between phases. A phase whose
 * check fails is a BREAK and keeps no time ("no time without a passing check"). A phase that throws is
 * an ERROR. A phase needing a feature the engine lacks is a SKIP. In every case the run stops there.
 * A phase over its budget keeps its time and is flagged OVER BUDGET.
 *
 * Reporting reuses tools/stress/run.py's loopback server: synchronous POSTs to /__stress/progress
 * right before and right after each timed span (event "c2x-edge", outside the span; the server
 * stamps their arrival, and run.py checks each span's page time against its own wall clock: the
 * clock check), and the whole record at the end (event "c2x-run"). An engine whose POST fails
 * sends the same by GET /__stress/progress?json=. A post is also where a hang is located: the
 * harness names the span of the last one. HiWave allows a page 500 script requests, so a run keeps
 * to about 70 posts and run.py gives each engine launch a few runs only.
 * Under the runner (index.html) the page is in an iframe and calls parent.c2xDone(summary) at the end.
 *
 * HiWave's counters: when the engine defines window.__hiwaveBench (HIWAVE_BENCH_HOOKS=1), its
 * snapshot() is taken right outside each timed span and the deltas go into the record's `counters`.
 * Other browsers have no hook, and nothing changes for them.
 *
 * Query: ?n=<count> or ?scale=<x> (script mode: generate that size instead), ?only=<phase,...>,
 * ?pause=<phase> (stop before it; continue from the panel or with C2X.resume()). ?run= ?it= ?retry_of= ?solo= are the
 * runner's.
 *
 * Old-style script on purpose, like tools/stress/reporter.js: it has to run in an engine that fails
 * the benchmark.
 */
(function () {
    'use strict';

    var perf = window.performance;
    function now() { return perf.now(); }

    var LOAD_PHASES = ['parse', 'to-load', 'first-frame'];
    var SCRIPT_PHASES = ['gen', 'build', 'attach'];
    var SHARED = ['style', 'layout', 'frame', 'mutate-toggle', 'mutate-append', 'mutate-text', 'mutate-remove',
                  'scroll', 'teardown'];
    var CHANGES = { 'mutate-toggle': 1, 'mutate-append': 1, 'mutate-text': 1, 'mutate-remove': 1 };

    var q = query(location.search);
    var cfg = null, rec = null, marks = {}, doc = null, refs = {}, phaseList = [];
    var current = null, finished = false, resumeFn = null;
    var B = window.__hiwaveBench;
    var HAS = {};

    function query(s) {
        var out = {};
        s.replace(/^\?/, '').split('&').forEach(function (kv) {
            var i = kv.indexOf('=');
            if (i > 0) out[decodeURIComponent(kv.slice(0, i))] = decodeURIComponent(kv.slice(i + 1));
        });
        return out;
    }

    // ── reporting ────────────────────────────────────────────────────────

    // seq numbers this document's posts; copy tells this document from another load of the same run.
    var seq = 0, copy = String(Math.floor(Math.random() * 1e9));
    function send(obj) {
        if (q.run === undefined) return false;
        obj.seq = seq++;
        obj.copy = copy;
        obj.pt = now();
        obj.dt = Date.now();
        obj.run = +q.run;
        var body;
        try { body = JSON.stringify(obj); } catch (e) { body = JSON.stringify({ event: obj.event, unserializable: String(e) }); }
        var why;
        try {
            var x = new XMLHttpRequest();
            x.open('POST', '/__stress/progress', false);
            x.send(body);
            if (x.status === 200) return true;
            why = 'status ' + x.status;
        } catch (e) { why = String(e); }
        // The POST may have reached the server even so: the GET carries the same seq and the reason,
        // and the server's reading keeps one copy.
        obj.fallback = why;
        try { body = JSON.stringify(obj); } catch (e) { /* as before */ }
        try {
            var g = new XMLHttpRequest();
            g.open('GET', '/__stress/progress?json=' + encodeURIComponent(body), false);
            g.send(null);
            return g.status === 200;
        } catch (e) { return false; }
    }

    // The clock check's posts: one right before a timed span starts and one right after it ends,
    // outside the span. The server stamps each on arrival; run.py compares the page's span (`ms`,
    // performance.now()) with the server's gap between the two arrivals (its own wall clock).
    // Each end post also carries the span by Date.now() (`dms`, whole ms), read right after the start
    // post returned and right before the end post: a second clock in the page, kept for diagnosis
    // only (the verdict is the server's).
    var dateAt = {};
    function edge(label, which, ms) {
        var o = { event: 'c2x-edge', span: label, edge: which };
        if (which === 'end') {
            o.ms = ms;
            if (dateAt[label] !== undefined) o.dms = Date.now() - dateAt[label];
        }
        send(o);
        if (which === 'start') dateAt[label] = Date.now();
    }

    // A span's posts: a calibration before it and one after it (an empty span between two posts, so
    // the server can take off what a pair of posts costs; that grows with the document, which the span
    // may change: attach fills it, teardown empties it), and the edges themselves.
    function calibrate(name) {
        edge(name, 'start');
        var t = now();
        edge(name, 'end', now() - t);
    }
    function spanStart(label) {
        calibrate('cal.' + label);
        edge(label, 'start');
    }
    function spanEnd(label, ms) {
        edge(label, 'end', ms);
        calibrate('cal2.' + label);
    }

    function line(s) {
        try { console.log('C2X ' + s); } catch (e) { /* no console */ }
    }

    // ── helpers ──────────────────────────────────────────────────────────

    function root() { return document.getElementById('c2x-root'); }

    function countUnder(node, tag) {
        if (node.getElementsByTagName) return node.getElementsByTagName(tag || '*').length;
        var n = 0, stack = [node];
        while (stack.length) {
            var c = stack.pop().firstChild;
            for (; c; c = c.nextSibling) {
                if (c.nodeType === 1) {
                    if (!tag || c.localName === tag) n++;
                    stack.push(c);
                }
            }
        }
        return n;
    }

    function lastElement() {
        var r = root(), el = r;
        while (el && el.lastElementChild) el = el.lastElementChild;
        return el || r;
    }

    // Speedometer 3's frame: a rAF callback, then a MessageChannel message.
    function frame(cb) {
        requestAnimationFrame(function () { afterFrame(cb); });
    }

    // The end of a frame-phase span: a MessageChannel message posted from inside the rAF callback
    // the span started in arrives after that frame's rendering update. As in Speedometer 3 the span
    // starts inside the callback, so the wait for the frame is not timed, only the work and the
    // rendering it causes.
    function afterFrame(cb) {
        var ch = new MessageChannel();
        ch.port1.onmessage = function () { ch.port1.onmessage = null; cb(); };
        ch.port2.postMessage(0);
    }

    function forceLayout() {
        return document.body.offsetHeight + lastElement().getBoundingClientRect().height;
    }

    function rgb(v) {
        if (v === null || v === undefined) return null;
        var s = String(v).replace(/\s+/g, '').toLowerCase(), m;
        if ((m = /^rgba?\((\d+),(\d+),(\d+)(,1(\.0+)?)?\)$/.exec(s))) return m[1] + ',' + m[2] + ',' + m[3];
        if ((m = /^#([0-9a-f]{6})$/.exec(s))) return parseInt(m[1].slice(0, 2), 16) + ',' + parseInt(m[1].slice(2, 4), 16) + ',' + parseInt(m[1].slice(4, 6), 16);
        return s;
    }

    function snapshot() {
        if (!B || typeof B.snapshot !== 'function') return null;
        try { return B.snapshot(); } catch (e) { return null; }
    }

    function delta(a, b) {
        if (!a || !b) return null;
        var d = {};
        for (var k in b) if (Object.prototype.hasOwnProperty.call(b, k) && typeof b[k] === 'number') d[k] = b[k] - (a[k] || 0);
        return d;
    }

    function pmark(name) {
        try { if (perf.mark) perf.mark(name); } catch (e) { /* no marks */ }
    }

    function pmeasure(p) {
        try { if (perf.measure) perf.measure('c2x:' + p, 'c2x:' + p + ':start', 'c2x:' + p + ':end'); } catch (e) { /* no measures */ }
    }

    // ── checks (outside the timed spans) ─────────────────────────────────

    function check(list, ok, what, want, got) {
        list.push({ ok: !!ok, what: what, want: want, got: got });
    }

    // The content's element, svg and use counts against the generator's, after `appended` icons were
    // added (mutate-append) and the remove subtree went if `removed`.
    function checkCounts(list, appended, removed) {
        var c = cfg.checks, r = root(), rm = c.remove;
        var want = c.elements + (appended ? c.extra : 0) - (removed ? rm.size : 0);
        var svg = c.svg + (appended ? c.extra_svg : 0) - (removed ? rm.svg : 0);
        var use = c.use - (removed ? rm.use : 0);
        check(list, countUnder(r) === want, 'elements in the content', want, countUnder(r));
        if (c.svg) check(list, countUnder(r, 'svg') === svg, 'svg elements', svg, countUnder(r, 'svg'));
        if (c.use) check(list, countUnder(r, 'use') === use, 'use elements', use, countUnder(r, 'use'));
    }

    function checkSentinels(list) {
        var s = cfg.checks.sentinels;
        for (var i = 0; i < s.length; i++) {
            var el = document.getElementById(s[i].id);
            if (!el) { check(list, false, 'sentinel ' + s[i].id, 'present', 'missing'); continue; }
            var r = el.getBoundingClientRect();
            if (s[i].drawn) {
                check(list, r.width > 0 && r.height > 0, 'sentinel ' + s[i].id + ' drawn', '> 0 x > 0',
                      Math.round(r.width) + ' x ' + Math.round(r.height));
                continue;
            }
            var a = document.getElementById(s[i].anchor).getBoundingClientRect();
            var x = r.left - a.left, y = r.top - a.top;
            var ok = Math.abs(x - s[i].x) <= 0.5 && Math.abs(y - s[i].y) <= 0.5 &&
                     Math.abs(r.width - s[i].w) <= 0.5 && Math.abs(r.height - s[i].h) <= 0.5;
            check(list, ok, 'sentinel ' + s[i].id + ' box', '(' + s[i].x + ', ' + s[i].y + ') ' + s[i].w + 'x' + s[i].h,
                  '(' + Math.round(x * 10) / 10 + ', ' + Math.round(y * 10) / 10 + ') ' +
                  Math.round(r.width * 10) / 10 + 'x' + Math.round(r.height * 10) / 10);
        }
    }

    function checkProbes(list, alt) {
        var p = cfg.checks.probes;
        for (var i = 0; i < p.length; i++) {
            var el = document.getElementById(p[i].id);
            if (el && p[i].child !== undefined) el = el.children[p[i].child];
            var got = el ? getComputedStyle(el).getPropertyValue(p[i].prop) : null;
            var want = alt ? p[i].alt : p[i].want;
            check(list, rgb(got) === rgb(want), p[i].prop + ' of ' + p[i].id + (p[i].child !== undefined ? ' path ' + p[i].child : ''),
                  want, got);
        }
    }

    // ── phases ───────────────────────────────────────────────────────────

    var PHASES = {
        'gen': { needs: [], run: function (done) {
            doc = C2XGen.generate(cfg.gen);
            done();
        }, check: function (list) {
            if (!cfg.custom) {
                check(list, doc.elements === cfg.checks.elements, 'generated elements (same as load mode)', cfg.checks.elements, doc.elements);
                check(list, doc.svg === cfg.checks.svg && doc.use === cfg.checks.use, 'generated svg / use',
                      cfg.checks.svg + ' / ' + cfg.checks.use, doc.svg + ' / ' + doc.use);
            }
        } },
        'build': { needs: ['createElementNS', 'DocumentFragment'], run: function (done) {
            refs.frag = C2XGen.build(document, doc.nodes);
            done();
        }, check: function (list) {
            check(list, countUnder(refs.frag) === doc.elements, 'elements built', doc.elements, countUnder(refs.frag));
        } },
        'attach': { needs: [], run: function (done) {
            root().appendChild(refs.frag);
            done();
        }, check: function (list) { checkCounts(list); } },
        'style': { needs: ['getComputedStyle'], run: function (done) {
            var el = lastElement();
            refs.style = getComputedStyle(el).getPropertyValue('color');
            done();
        }, check: function (list) { checkProbes(list, false); } },
        'layout': { needs: ['getBoundingClientRect'], run: function (done) {
            refs.layout = forceLayout();
            done();
        }, check: function (list) {
            check(list, refs.layout > 0, 'content has height', '> 0', refs.layout);
            checkSentinels(list);
        } },
        'frame': { inFrame: true, needs: ['requestAnimationFrame', 'MessageChannel'], run: function (done) { afterFrame(done); } },
        'mutate-toggle': { inFrame: true, needs: ['requestAnimationFrame', 'MessageChannel'], run: function (done) {
            var de = document.documentElement;
            de.className = de.className === 'c2x-alt' ? '' : 'c2x-alt';
            forceLayout();
            afterFrame(done);
        }, check: function (list) { checkProbes(list, true); } },
        'mutate-append': { inFrame: true, needs: ['requestAnimationFrame', 'MessageChannel', 'createElementNS'], run: function (done) {
            refs.appendTo.appendChild(C2XGen.build(document, refs.extra));
            forceLayout();
            afterFrame(done);
        }, check: function (list) { checkCounts(list, true, false); } },
        'mutate-text': { inFrame: true, needs: ['requestAnimationFrame', 'MessageChannel'], run: function (done) {
            var t = refs.texts;
            for (var i = 0; i < t.length; i++) t[i].firstChild.data = 'edited ' + i;
            forceLayout();
            afterFrame(done);
        }, check: function (list) {
            var t = refs.texts;
            check(list, t.length === cfg.checks.texts.length, 'texts found', cfg.checks.texts.length, t.length);
            check(list, t.length > 0 && t[t.length - 1].textContent === 'edited ' + (t.length - 1), 'text edited',
                  'edited ' + (t.length - 1), t.length ? t[t.length - 1].textContent : null);
        } },
        'mutate-remove': { inFrame: true, needs: ['requestAnimationFrame', 'MessageChannel'], run: function (done) {
            refs.remove.parentNode.removeChild(refs.remove);
            forceLayout();
            afterFrame(done);
        }, check: function (list) { checkCounts(list, true, true); } },
        'scroll': { needs: ['requestAnimationFrame', 'MessageChannel', 'scrollTo'], run: function (done) {
            // Ten steps, each in its own frame: scrolled inside a rAF callback, ended by the message
            // after that frame (afterFrame). The phase's time is the sum of the steps' spans.
            var steps = [], k = 0, max = refs.scrollMax;
            function step() {
                if (k === 10) {
                    calibrate('cal2.scroll');
                    refs.steps = steps;
                    var sum = 0;
                    for (var i = 0; i < steps.length; i++) sum += steps[i];
                    done(sum);
                    return;
                }
                k++;
                requestAnimationFrame(function () {
                    // Each step calibrated where it runs, inside the frame callback.
                    calibrate('cal.scroll.' + k);
                    edge('scroll.' + k, 'start');
                    var t = now();
                    window.scrollTo(0, Math.round(max * k / 10));
                    afterFrame(function () {
                        var ms = now() - t;
                        edge('scroll.' + k, 'end', ms);
                        steps.push(ms);
                        step();
                    });
                });
            }
            step();
        }, check: function (list) {
            var y = window.pageYOffset || document.documentElement.scrollTop || 0;
            if (refs.scrollMax > 0) check(list, y > 0, 'scrolled', '> 0 of ' + refs.scrollMax, y);
            window.scrollTo(0, 0);
        } },
        'teardown': { inFrame: true, needs: ['requestAnimationFrame', 'MessageChannel'], run: function (done) {
            root().textContent = '';
            afterFrame(done);
        }, check: function (list) { check(list, countUnder(root()) === 0, 'content removed', 0, countUnder(root())); } }
    };

    // What a phase needs set up before its span starts (lookups are not the phase's work).
    function prepare(name) {
        if (name === 'mutate-append') {
            refs.appendTo = document.getElementById(cfg.checks.appendTo);
            refs.extra = (doc || C2XGen.generate(cfg.gen)).extra;
        } else if (name === 'mutate-text') {
            refs.texts = [];
            for (var i = 0; i < cfg.checks.texts.length; i++) {
                var el = document.getElementById(cfg.checks.texts[i]);
                if (el && el.firstChild) refs.texts.push(el);
            }
        } else if (name === 'mutate-remove') {
            var r = cfg.checks.remove;
            refs.remove = r.id ? document.getElementById(r.id) : root().querySelector('[data-c2x="' + r.attr + '"]');
            if (!refs.remove) throw new Error('nothing to remove: ' + JSON.stringify(r));
        } else if (name === 'scroll') {
            var se = document.scrollingElement || document.documentElement;
            refs.scrollMax = Math.max(0, se.scrollHeight - window.innerHeight);
        }
    }

    function detect() {
        HAS.requestAnimationFrame = typeof window.requestAnimationFrame === 'function';
        HAS.MessageChannel = typeof window.MessageChannel === 'function';
        HAS.getComputedStyle = typeof window.getComputedStyle === 'function';
        HAS.createElementNS = typeof document.createElementNS === 'function';
        HAS.DocumentFragment = typeof document.createDocumentFragment === 'function';
        HAS.scrollTo = typeof window.scrollTo === 'function';
        HAS.getBoundingClientRect = !!(document.documentElement && document.documentElement.getBoundingClientRect);
        for (var k in HAS) if (!HAS[k]) rec.missing.push(k);
    }

    // ── the run ──────────────────────────────────────────────────────────

    function phaseRecord(name) {
        var p = { name: name, ms: null, status: 'not-run', checks: [] };
        rec.phases.push(p);
        return p;
    }

    function stop(kind, p, detail) {
        p.status = kind;
        p.ms = null;
        rec.breaks.push({ kind: kind, phase: p.name, detail: detail });
    }

    function afterPhase(p, ms, c0, c1, then) {
        current = null;
        pmark('c2x:' + p.name + ':end');
        pmeasure(p.name);
        var d = delta(c0, c1);
        if (d) rec.counters[p.name] = d;
        var list = p.checks, failed = null;
        try {
            if (PHASES[p.name] && PHASES[p.name].check) PHASES[p.name].check(list);
        } catch (e) {
            check(list, false, 'check threw', 'no exception', String(e && e.message || e));
        }
        for (var i = 0; i < list.length; i++) if (!list[i].ok) { failed = list[i]; break; }
        if (failed) {
            stop('BREAK', p, failed.what + ': expected ' + failed.want + ', got ' + failed.got);
        } else {
            p.ms = ms;
            p.status = 'ok';
            var budget = CHANGES[p.name] ? cfg.budgets.change_ms : null;
            if (budget !== null && ms > budget) rec.flags.push('OVER BUDGET ' + p.name + ': ' + ms.toFixed(1) + ' ms (budget ' + budget + ')');
            if (p.name === 'scroll' && refs.steps) {
                p.steps = refs.steps;
                var worst = Math.max.apply(null, refs.steps);
                // A step's span is its own work and rendering (the wait for the frame is untimed).
                if (worst > cfg.budgets.scroll_frame_ms) rec.flags.push('OVER BUDGET scroll: worst step ' + worst.toFixed(1) + ' ms (budget ' + cfg.budgets.scroll_frame_ms + ')');
            }
        }
        if (p.status !== 'ok') { finish(); return; }
        setTimeout(then, 0);
    }

    function runPhase(i) {
        if (finished) return;
        if (i >= phaseList.length) { finish(); return; }
        var name = phaseList[i], spec = PHASES[name], p;
        if (q.only && (',' + q.only + ',').indexOf(',' + name + ',') < 0) {
            phaseRecord(name);
            runPhase(i + 1);
            return;
        }
        if (q.pause === name && !resumeFn) {
            resumeFn = function () { runPhase(i); };
            pausePanel(name);
            return;
        }
        resumeFn = null;
        p = phaseRecord(name);
        for (var k = 0; k < spec.needs.length; k++) {
            if (!HAS[spec.needs[k]]) {
                stop('SKIP', p, 'missing ' + spec.needs[k]);
                finish();
                return;
            }
        }
        try {
            prepare(name);
        } catch (e) {
            stop('ERROR', p, 'set-up: ' + String(e && e.message || e));
            finish();
            return;
        }
        current = p;
        function start() {
            // mark, snapshot, clock: the measure covers the timed span (a frame phase's rAF wait is outside).
            pmark('c2x:' + name + ':start');
            var c0 = snapshot();
            if (name !== 'scroll') spanStart(name);
            var t0 = now();
            try {
                spec.run(function (measured) {
                    var t1 = now();
                    if (name !== 'scroll') spanEnd(name, t1 - t0);
                    var c1 = snapshot();
                    afterPhase(p, typeof measured === 'number' ? measured : t1 - t0, c0, c1, function () { runPhase(i + 1); });
                });
            } catch (e) {
                current = null;
                stop('ERROR', p, String(e && e.message || e) + (e && e.stack ? '\n' + String(e.stack).slice(0, 800) : ''));
                finish();
            }
        }
        // A frame phase starts inside a rAF callback (Speedometer 3), so the wait for it is untimed.
        if (spec.inFrame) requestAnimationFrame(start); else start();
    }

    // Load mode: the three phases the page lived through before any script of ours ran again.
    function loadPhases() {
        // Each span starts after its clock-check post (edge), so the post is outside it.
        var spans = [['parse', marks.start, marks.parsed], ['to-load', marks.toLoadStart, marks.load],
                     ['first-frame', marks.firstFrameStart, marks['first-frame']]];
        for (var i = 0; i < spans.length; i++) {
            var p = phaseRecord(spans[i][0]);
            if (spans[i][1] === undefined || spans[i][2] === undefined) {
                stop('BREAK', p, 'mark missing: ' + (spans[i][1] === undefined ? 'start of ' : 'end of ') + p.name);
                return false;
            }
            if (p.name === 'parse') checkCounts(p.checks);
            var bad = null;
            for (var k = 0; k < p.checks.length; k++) if (!p.checks[k].ok) { bad = p.checks[k]; break; }
            if (bad) stop('BREAK', p, bad.what + ': expected ' + bad.want + ', got ' + bad.got);
            else { p.ms = spans[i][2] - spans[i][1]; p.status = 'ok'; pmeasure(p.name); }
            if (p.status !== 'ok') return false;
        }
        return true;
    }

    function begin() {
        detect();
        if (cfg.mode === 'load') {
            if (!loadPhases()) { finish(); return; }
            phaseList = SHARED.slice();
        } else {
            phaseList = SCRIPT_PHASES.concat(SHARED);
        }
        runPhase(0);
    }

    function timerResolution() {
        var best = Infinity, last = now();
        for (var i = 0; i < 20000 && best > 0.0005; i++) {
            var t = now();
            if (t > last) { best = Math.min(best, t - last); last = t; }
        }
        return best === Infinity ? null : best * 1000;
    }

    function finish() {
        if (finished) return;
        finished = true;
        current = null;
        var total = 0, timed = 0, broke = rec.breaks.length > 0;
        for (var i = 0; i < rec.phases.length; i++) {
            if (typeof rec.phases[i].ms === 'number') { total += rec.phases[i].ms; timed++; }
        }
        rec.total_ms = broke ? null : total;
        rec.status = broke ? rec.breaks[0].kind : 'ok';
        if (!broke && rec.mode === 'load') {
            var load = 0;
            for (var j = 0; j < rec.phases.length && j < 3; j++) load += rec.phases[j].ms || 0;
            if (load > cfg.budgets.load_ms) rec.flags.push('OVER BUDGET load: ' + load.toFixed(0) + ' ms (budget ' + cfg.budgets.load_ms + ')');
        }
        rec.timer_us = timerResolution();
        send({ event: 'c2x-run', record: rec });
        panel();
        try {
            if (window.parent && window.parent !== window && window.parent.c2xDone)
                window.parent.c2xDone({ page: rec.page, mode: rec.mode, n: rec.n, status: rec.status, total_ms: rec.total_ms,
                                        run: rec.run, it: rec.it });
        } catch (e) { /* not under the runner */ }
        // Opened alone (?solo=1, HiWave's counter pass: one launch per page): the run's end is the result.
        if (q.solo === '1') {
            try {
                var x = new XMLHttpRequest();
                x.open('POST', '/__stress/result', false);
                x.send(JSON.stringify({ suite: 'census2x', done: true, solo: true, run: rec.run }));
            } catch (e) {
                try {
                    var g = new XMLHttpRequest();
                    g.open('GET', '/__stress/result?json=' + encodeURIComponent(JSON.stringify({ suite: 'census2x', done: true, solo: true })), false);
                    g.send(null);
                } catch (e2) { /* the stall ends it */ }
            }
        }
    }

    window.addEventListener('error', function (ev) {
        if (finished || !rec) return;
        var p = current || phaseRecord('(between phases)');
        stop('ERROR', p, String(ev.message) + (ev.error && ev.error.stack ? '\n' + String(ev.error.stack).slice(0, 800) : ''));
        finish();
    });

    // ── the panel (after the last phase only) ────────────────────────────

    function el(tag, text, style) {
        var e = document.createElement(tag);
        if (text !== undefined && text !== null) e.textContent = text;
        if (style) e.setAttribute('style', style);
        return e;
    }

    function linkTo(label, href) {
        var a = el('a', label, 'margin-right:8px');
        a.setAttribute('href', href);
        return a;
    }

    function pageFile(scale) { return cfg.page + '-' + cfg.mode + '-' + scale + 'x.html'; }

    function panelBox() {
        var box = el('div', null, 'position:fixed;left:8px;top:8px;z-index:2147483647;max-width:900px;background:rgba(255,255,255,0.96);' +
                                  'border:1px solid #888;padding:8px 10px;font:11px/1.45 Menlo,Consolas,monospace;color:#111;white-space:pre');
        document.body.appendChild(box);
        return box;
    }

    function pausePanel(name) {
        var box = panelBox();
        box.appendChild(el('div', 'census2x paused before ' + name + ' (attach a profiler now)'));
        var b = el('button', 'continue');
        b.onclick = function () { box.parentNode.removeChild(box); C2X.resume(); };
        box.appendChild(b);
        line('PAUSED before ' + name + ': click continue or call C2X.resume()');
    }

    function panel() {
        var lines = [];
        var head = 'census2x / ' + rec.page + ' · ' + rec.mode + ' mode · ' + rec.scale + 'x · n = ' + rec.n +
                   (rec.custom ? ' (custom size)' : '') + (rec.hooks ? ' · HiWave counters on (not a timed run)' : '');
        var verdict;
        if (rec.breaks.length) {
            var b = rec.breaks[0];
            verdict = b.kind + ' in ' + b.phase + ': ' + b.detail.split('\n')[0];
        } else if (rec.flags.length) {
            verdict = rec.flags[0];
        } else {
            verdict = 'OK: every check passed';
        }
        var slow = null, sum = 0;
        for (var i = 0; i < rec.phases.length; i++) {
            var p = rec.phases[i];
            if (typeof p.ms === 'number') { sum += p.ms; if (!slow || p.ms > slow.ms) slow = p; }
        }
        lines.push(head);
        lines.push(verdict);
        lines.push('Total ' + (rec.total_ms === null ? '(none: broken)' : rec.total_ms.toFixed(1) + ' ms') +
                   (slow && sum > 0 ? ' · slowest phase: ' + slow.name + ', ' + Math.round(slow.ms * 100 / sum) + '%' : ''));
        lines.push('');
        lines.push(pad('phase', 15) + pad('ms', 10) + pad('status', 12) + 'top counter');
        for (var j = 0; j < rec.phases.length; j++) {
            var ph = rec.phases[j], top = '';
            var c = rec.counters && rec.counters[ph.name];
            if (c) {
                var bestK = null;
                for (var k in c) if (bestK === null || c[k] > c[bestK]) bestK = k;
                if (bestK !== null) top = bestK + ' ' + c[bestK];
            }
            lines.push(pad(ph.name, 15) + pad(typeof ph.ms === 'number' ? ph.ms.toFixed(1) : '—', 10) + pad(ph.status, 12) + top);
        }
        lines.push('');
        var checks = [];
        for (var m = 0; m < rec.phases.length; m++) {
            var cl = rec.phases[m].checks || [];
            for (var n = 0; n < cl.length; n++) {
                if (!cl[n].ok || checks.length < 6) checks.push((cl[n].ok ? '✓ ' : '✗ ') + rec.phases[m].name + ' / ' + cl[n].what +
                                                                 (cl[n].ok ? '' : ': expected ' + cl[n].want + ', got ' + cl[n].got));
            }
        }
        for (var o = 0; o < checks.length; o++) lines.push(checks[o]);
        for (var f = 0; f < rec.flags.length; f++) lines.push('! ' + rec.flags[f]);
        lines.push('Timer ' + (rec.timer_us === null ? '?' : rec.timer_us.toFixed(1) + ' µs') +
                   ' · Clock check: by the harness · Missing: ' + (rec.missing.length ? rec.missing.join(', ') : 'none'));
        var box = panelBox();
        for (var x = 0; x < lines.length; x++) {
            box.appendChild(el('div', lines[x] || ' '));
            if (lines[x]) line(lines[x]);
        }
        var links = el('div');
        links.appendChild(document.createTextNode('Links: '));
        for (var s = 0; s < cfg.scales.length; s++) links.appendChild(linkTo(cfg.scales[s] + 'x', pageFile(cfg.scales[s])));
        var firstPhase = rec.phases.length ? (cfg.mode === 'load' ? 'style' : 'gen') : 'style';
        links.appendChild(linkTo('pause before ' + firstPhase, '?pause=' + firstPhase));
        var copy = el('button', 'copy JSON');
        copy.onclick = function () {
            var t = el('textarea', JSON.stringify(rec, null, 1), 'display:block;width:860px;height:200px;font:10px monospace');
            box.appendChild(t);
            t.select();
            try { document.execCommand('copy'); } catch (e) { /* select it by hand */ }
        };
        links.appendChild(copy);
        box.appendChild(links);
        line('JSON ' + JSON.stringify({ page: rec.page, mode: rec.mode, scale: rec.scale, status: rec.status, total_ms: rec.total_ms,
                                        phases: rec.phases.map(function (p) { return [p.name, p.ms, p.status]; }) }));
    }

    function pad(s, w) { s = String(s); while (s.length < w) s += ' '; return s; }

    // ── entry points ─────────────────────────────────────────────────────

    function config(c) {
        cfg = c;
        if (c.mode === 'load') spanStart('parse');
        marks.start = now();
        pmark('c2x:parse:start');
        var n = c.n, custom = false;
        if (c.mode === 'script' && (q.n || q.scale)) {
            n = q.n ? Math.max(1, parseInt(q.n, 10) || c.n) : Math.max(1, Math.round(c.census_max * parseFloat(q.scale)));
            custom = n !== c.n;
        }
        cfg.custom = custom;
        cfg.gen = { page: c.page, seed: c.seed, n: n, depth: c.depth, classes: c.classes, cols: c.cols };
        if (custom) {
            // A size no file was generated for: the expected counts come from this page's own generator.
            var g = C2XGen.generate(cfg.gen);
            cfg.checks = g.checks;
        }
        rec = { page: c.page, mode: c.mode, scale: custom ? null : c.scale, n: n, custom: custom,
                run: q.run === undefined ? null : +q.run, it: q.it === undefined ? null : +q.it,
                retry_of: q.retry_of === undefined ? null : +q.retry_of,
                hooks: !!B, pending: c.pending, phases: [], breaks: [], flags: [], missing: [],
                counters: B ? {} : undefined, total_ms: null, status: null, timer_us: null,
                user_agent: navigator.userAgent };
        document.addEventListener('DOMContentLoaded', function () { marks.dcl = now(); });
        window.addEventListener('load', function () {
            marks.load = now();
            if (c.mode === 'load') spanEnd('to-load', marks.load - marks.toLoadStart);
            pmark('c2x:to-load:end');
            pmark('c2x:first-frame:start');
            if (c.mode === 'load') spanStart('first-frame');
            marks.firstFrameStart = now();
            if (c.mode === 'load' && typeof requestAnimationFrame === 'function' && typeof MessageChannel === 'function') {
                frame(function () {
                    marks['first-frame'] = now();
                    spanEnd('first-frame', marks['first-frame'] - marks.firstFrameStart);
                    pmark('c2x:first-frame:end');
                    setTimeout(begin, 0);
                });
            } else {
                setTimeout(begin, 0);
            }
        });
    }

    // Load mode's inline mark at the end of the content (C2X.mark("parsed")).
    function mark(name) {
        marks[name] = now();
        if (name === 'parsed') {
            spanEnd('parse', marks.parsed - marks.start);
            pmark('c2x:parse:end');
            pmark('c2x:to-load:start');
            spanStart('to-load');
            marks.toLoadStart = now();
        }
    }

    window.C2X = {
        config: config,
        mark: mark,
        resume: function () { if (resumeFn) { var f = resumeFn; f(); } },
        record: function () { return rec; }
    };
})();
