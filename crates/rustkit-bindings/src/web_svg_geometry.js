// SVG geometry methods (STR-8): getBBox(), getTotalLength(), getPointAtLength() on SVG shapes.
//
// Every shape is turned into a path of lines and cubic Beziers (arcs and quadratics are converted
// exactly or to well under a thousandth of a unit). The bounding box is exact (cubic extrema); the
// length is the sum of 64 chords per cubic, which is within about 0.7% of Chrome's (Skia flattens
// to a tolerance and measures a circle of r=20 as 124.85, the analytic 125.66). The methods are on
// SVGElement.prototype, where the engine puts every SVG element but the root, so the ones that
// belong to geometry elements only (getTotalLength, getPointAtLength) throw a TypeError on any
// other tag, as a missing method would. `text`, `use`, `image` and `foreignObject` have no box
// here (0 x 0), which is stated rather than guessed.
(function (g) {
    'use strict';
    if (!g.SVGElement || !g.SVGElement.prototype) return;
    var SHAPES = { path: 1, rect: 1, circle: 1, ellipse: 1, line: 1, polyline: 1, polygon: 1 };
    var CONTAINERS = { g: 1, svg: 1, a: 1, 'switch': 1, symbol: 1, marker: 1 };
    var NUMBER = /[-+]?(?:\d*\.\d+|\d+\.?)(?:[eE][-+]?\d+)?/g;

    function num(el, name) {
        var v = parseFloat(el.getAttribute(name));
        return isFinite(v) ? v : 0;
    }
    function tag(el) { return String(el.localName || el.tagName || ''); }

    // ---- path model: segments {p0, c1, c2, p3, line} grouped in subpaths { segs, closed }.
    function line(a, b) { return { p0: a, c1: a, c2: b, p3: b, line: true }; }
    function cubic(a, b, c, d) { return { p0: a, c1: b, c2: c, p3: d, line: false }; }

    // An elliptical arc as cubics (SVG 1.1 F.6.5 endpoint to centre, split into <= 90 degree pieces).
    function arc(x1, y1, rx, ry, phiDeg, large, sweep, x2, y2) {
        if (x1 === x2 && y1 === y2) return [];
        rx = Math.abs(rx); ry = Math.abs(ry);
        if (rx === 0 || ry === 0) return [line([x1, y1], [x2, y2])];
        var phi = phiDeg * Math.PI / 180, cp = Math.cos(phi), sp = Math.sin(phi);
        var dx = (x1 - x2) / 2, dy = (y1 - y2) / 2;
        var x1p = cp * dx + sp * dy, y1p = -sp * dx + cp * dy;
        var lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
        if (lam > 1) { var sc = Math.sqrt(lam); rx *= sc; ry *= sc; }
        var top = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
        var den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
        var co = Math.sqrt(Math.max(0, top / den)) * (large === sweep ? -1 : 1);
        var cxp = co * rx * y1p / ry, cyp = -co * ry * x1p / rx;
        var cx = cp * cxp - sp * cyp + (x1 + x2) / 2, cy = sp * cxp + cp * cyp + (y1 + y2) / 2;
        function ang(ux, uy, vx, vy) { return Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy); }
        var t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry);
        var dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
        if (!sweep && dt > 0) dt -= 2 * Math.PI;
        else if (sweep && dt < 0) dt += 2 * Math.PI;
        var n = Math.max(1, Math.ceil(Math.abs(dt) / (Math.PI / 2) - 1e-9));
        var step = dt / n, k = 4 / 3 * Math.tan(step / 4), out = [], prev = [x1, y1];
        function pt(t) {
            var c = Math.cos(t), s = Math.sin(t);
            return [cx + rx * c * cp - ry * s * sp, cy + rx * c * sp + ry * s * cp];
        }
        function dv(t) {
            var c = Math.cos(t), s = Math.sin(t);
            return [-rx * s * cp - ry * c * sp, -rx * s * sp + ry * c * cp];
        }
        for (var i = 0; i < n; i++) {
            var a = t1 + i * step, b = a + step;
            var pb = i === n - 1 ? [x2, y2] : pt(b);
            var da = dv(a), db = dv(b);
            out.push(cubic(prev, [prev[0] + k * da[0], prev[1] + k * da[1]], [pb[0] - k * db[0], pb[1] - k * db[1]], pb));
            prev = pb;
        }
        return out;
    }

    // Path data to subpaths.
    function parsePath(d) {
        var re = new RegExp('([MmLlHhVvCcSsQqTtAaZz])|(' + NUMBER.source + ')', 'g'), toks = [], m;
        d = String(d || '');
        while ((m = re.exec(d))) toks.push(m[1] ? m[1] : parseFloat(m[2]));
        var subs = [], cur = null, i = 0, x = 0, y = 0, sx = 0, sy = 0, cmd = '', pc = null, pq = null;
        function nums(n) {
            var r = [];
            for (var k = 0; k < n; k++) { if (typeof toks[i] !== 'number') return null; r.push(toks[i++]); }
            return r;
        }
        function start(px, py) { cur = { segs: [], closed: false }; subs.push(cur); x = sx = px; y = sy = py; }
        while (i < toks.length) {
            if (typeof toks[i] === 'string') cmd = toks[i++];
            else if (!cmd || cmd === 'Z' || cmd === 'z') break;
            var rel = cmd === cmd.toLowerCase(), C = cmd.toUpperCase(), a, o = rel ? [x, y] : [0, 0];
            if (C === 'M') {
                if (!(a = nums(2))) break;
                start(a[0] + o[0], a[1] + o[1]); cmd = rel ? 'l' : 'L'; pc = pq = null; continue;
            }
            if (C === 'Z') {
                if (cur) { if (x !== sx || y !== sy) cur.segs.push(line([x, y], [sx, sy])); cur.closed = true; }
                x = sx; y = sy; cur = null; pc = pq = null; continue;
            }
            if (!cur) start(x, y);
            if (C === 'L') { if (!(a = nums(2))) break; var lx = a[0] + o[0], ly = a[1] + o[1]; cur.segs.push(line([x, y], [lx, ly])); x = lx; y = ly; pc = pq = null; }
            else if (C === 'H') { if (!(a = nums(1))) break; var hx = a[0] + o[0]; cur.segs.push(line([x, y], [hx, y])); x = hx; pc = pq = null; }
            else if (C === 'V') { if (!(a = nums(1))) break; var vy = a[0] + o[1]; cur.segs.push(line([x, y], [x, vy])); y = vy; pc = pq = null; }
            else if (C === 'C') {
                if (!(a = nums(6))) break;
                var c2 = [a[2] + o[0], a[3] + o[1]], e = [a[4] + o[0], a[5] + o[1]];
                cur.segs.push(cubic([x, y], [a[0] + o[0], a[1] + o[1]], c2, e)); pc = c2; pq = null; x = e[0]; y = e[1];
            } else if (C === 'S') {
                if (!(a = nums(4))) break;
                var r1 = pc ? [2 * x - pc[0], 2 * y - pc[1]] : [x, y];
                var s2 = [a[0] + o[0], a[1] + o[1]], e2 = [a[2] + o[0], a[3] + o[1]];
                cur.segs.push(cubic([x, y], r1, s2, e2)); pc = s2; pq = null; x = e2[0]; y = e2[1];
            } else if (C === 'Q' || C === 'T') {
                var q, e3;
                if (C === 'Q') { if (!(a = nums(4))) break; q = [a[0] + o[0], a[1] + o[1]]; e3 = [a[2] + o[0], a[3] + o[1]]; }
                else { if (!(a = nums(2))) break; q = pq ? [2 * x - pq[0], 2 * y - pq[1]] : [x, y]; e3 = [a[0] + o[0], a[1] + o[1]]; }
                cur.segs.push(cubic([x, y], [x + 2 / 3 * (q[0] - x), y + 2 / 3 * (q[1] - y)],
                    [e3[0] + 2 / 3 * (q[0] - e3[0]), e3[1] + 2 / 3 * (q[1] - e3[1])], e3));
                pq = q; pc = null; x = e3[0]; y = e3[1];
            } else if (C === 'A') {
                if (!(a = nums(7))) break;
                var ax = a[5] + o[0], ay = a[6] + o[1];
                Array.prototype.push.apply(cur.segs, arc(x, y, a[0], a[1], a[2], a[3] !== 0, a[4] !== 0, ax, ay)); x = ax; y = ay; pc = pq = null;
            } else break;
        }
        return subs.filter(function (s) { return s.segs.length; });
    }

    function ellipsePath(cx, cy, rx, ry) {
        var k = 0.5522847498307936, P = function (a, b) { return [cx + a, cy + b]; };
        return [{ closed: true, segs: [
            cubic(P(rx, 0), P(rx, k * ry), P(k * rx, ry), P(0, ry)),
            cubic(P(0, ry), P(-k * rx, ry), P(-rx, k * ry), P(-rx, 0)),
            cubic(P(-rx, 0), P(-rx, -k * ry), P(-k * rx, -ry), P(0, -ry)),
            cubic(P(0, -ry), P(k * rx, -ry), P(rx, -k * ry), P(rx, 0))
        ] }];
    }

    // The subpaths of a shape element, or null for any other element.
    function shapePath(el) {
        var t = tag(el);
        if (t === 'path') return parsePath(el.getAttribute('d'));
        if (t === 'circle') { var r = num(el, 'r'); return r > 0 ? ellipsePath(num(el, 'cx'), num(el, 'cy'), r, r) : []; }
        if (t === 'ellipse') { var rx = num(el, 'rx'), ry = num(el, 'ry'); return rx > 0 && ry > 0 ? ellipsePath(num(el, 'cx'), num(el, 'cy'), rx, ry) : []; }
        if (t === 'line') return [{ segs: [line([num(el, 'x1'), num(el, 'y1')], [num(el, 'x2'), num(el, 'y2')])], closed: false }];
        if (t === 'polyline' || t === 'polygon') {
            var n = String(el.getAttribute('points') || '').match(NUMBER) || [], pts = [];
            for (var i = 0; i + 1 < n.length; i += 2) pts.push([parseFloat(n[i]), parseFloat(n[i + 1])]);
            if (pts.length < 2) return [];
            var segs = [];
            for (var j = 1; j < pts.length; j++) segs.push(line(pts[j - 1], pts[j]));
            if (t === 'polygon') segs.push(line(pts[pts.length - 1], pts[0]));
            return [{ segs: segs, closed: t === 'polygon' }];
        }
        if (t === 'rect') {
            var x = num(el, 'x'), y = num(el, 'y'), w = num(el, 'width'), h = num(el, 'height');
            if (!(w > 0 && h > 0)) return [];
            var qx = parseFloat(el.getAttribute('rx')), qy = parseFloat(el.getAttribute('ry'));
            if (!(qx >= 0)) qx = qy >= 0 ? qy : 0;
            if (!(qy >= 0)) qy = qx;
            qx = Math.min(qx, w / 2); qy = Math.min(qy, h / 2);
            if (qx === 0 || qy === 0) {
                var a = [x, y], b = [x + w, y], c = [x + w, y + h], d = [x, y + h];
                return [{ segs: [line(a, b), line(b, c), line(c, d), line(d, a)], closed: true }];
            }
            var s = [], add = function (list) { Array.prototype.push.apply(s, list); };
            s.push(line([x + qx, y], [x + w - qx, y]));
            add(arc(x + w - qx, y, qx, qy, 0, false, true, x + w, y + qy));
            s.push(line([x + w, y + qy], [x + w, y + h - qy]));
            add(arc(x + w, y + h - qy, qx, qy, 0, false, true, x + w - qx, y + h));
            s.push(line([x + w - qx, y + h], [x + qx, y + h]));
            add(arc(x + qx, y + h, qx, qy, 0, false, true, x, y + h - qy));
            s.push(line([x, y + h - qy], [x, y + qy]));
            add(arc(x, y + qy, qx, qy, 0, false, true, x + qx, y));
            return [{ segs: s, closed: true }];
        }
        return null;
    }

    function bez(s, t) {
        var u = 1 - t, a = u * u * u, b = 3 * u * u * t, c = 3 * u * t * t, d = t * t * t;
        return [a * s.p0[0] + b * s.c1[0] + c * s.c2[0] + d * s.p3[0], a * s.p0[1] + b * s.c1[1] + c * s.c2[1] + d * s.p3[1]];
    }
    function extrema(p0, p1, p2, p3) {
        var a = -p0 + 3 * p1 - 3 * p2 + p3, b = 2 * (p0 - 2 * p1 + p2), c = p1 - p0, ts = [];
        if (Math.abs(a) < 1e-12) { if (Math.abs(b) > 1e-12) ts.push(-c / b); }
        else { var disc = b * b - 4 * a * c; if (disc >= 0) { var r = Math.sqrt(disc); ts.push((-b + r) / (2 * a), (-b - r) / (2 * a)); } }
        return ts.filter(function (t) { return t > 0 && t < 1; });
    }
    function pathBox(subs) {
        var x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
        function add(p) { x0 = Math.min(x0, p[0]); y0 = Math.min(y0, p[1]); x1 = Math.max(x1, p[0]); y1 = Math.max(y1, p[1]); }
        subs.forEach(function (sp) {
            sp.segs.forEach(function (s) {
                add(s.p0); add(s.p3);
                if (!s.line) {
                    extrema(s.p0[0], s.c1[0], s.c2[0], s.p3[0]).forEach(function (t) { add(bez(s, t)); });
                    extrema(s.p0[1], s.c1[1], s.c2[1], s.p3[1]).forEach(function (t) { add(bez(s, t)); });
                }
            });
        });
        return x0 === Infinity ? null : [x0, y0, x1 - x0, y1 - y0];
    }

    // The chords every length query walks, over all subpaths in order.
    function chords(subs) {
        var out = [];
        function chord(a, b) { out.push({ a: a, b: b, len: Math.hypot(b[0] - a[0], b[1] - a[1]) }); }
        subs.forEach(function (sp) {
            sp.segs.forEach(function (s) {
                if (s.line) { chord(s.p0, s.p3); return; }
                var prev = s.p0;
                for (var i = 1; i <= 64; i++) { var p = bez(s, i / 64); chord(prev, p); prev = p; }
            });
        });
        return out;
    }

    function matrixOf(el) {
        var s = String(el.getAttribute('transform') || ''), m = [1, 0, 0, 1, 0, 0], re = /(\w+)\s*\(([^)]*)\)/g, f;
        function mul(a, b) {
            return [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3],
                a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]];
        }
        while ((f = re.exec(s))) {
            var v = f[2].split(/[\s,]+/).filter(Boolean).map(parseFloat), t = f[1], n = null;
            if (t === 'translate') n = [1, 0, 0, 1, v[0] || 0, v[1] || 0];
            else if (t === 'scale') n = [v[0], 0, 0, v.length > 1 ? v[1] : v[0], 0, 0];
            else if (t === 'rotate') {
                var r = (v[0] || 0) * Math.PI / 180, c = Math.cos(r), sn = Math.sin(r), cx = v[1] || 0, cy = v[2] || 0;
                n = mul(mul([1, 0, 0, 1, cx, cy], [c, sn, -sn, c, 0, 0]), [1, 0, 0, 1, -cx, -cy]);
            } else if (t === 'matrix' && v.length === 6) n = v;
            else if (t === 'skewX') n = [1, 0, Math.tan((v[0] || 0) * Math.PI / 180), 1, 0, 0];
            else if (t === 'skewY') n = [1, Math.tan((v[0] || 0) * Math.PI / 180), 0, 1, 0, 0];
            if (n) m = mul(m, n);
        }
        return m;
    }

    // An element's box in its own user space: its own `transform` is not applied, a child's is.
    function boxOf(el) {
        var t = tag(el);
        if (SHAPES[t]) { var subs = shapePath(el); return subs && subs.length ? pathBox(subs) : null; }
        if (!CONTAINERS[t]) return null;
        var x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
        Array.prototype.forEach.call(el.children || [], function (c) {
            var b = boxOf(c);
            if (!b) return;
            var m = matrixOf(c);
            [[b[0], b[1]], [b[0] + b[2], b[1]], [b[0], b[1] + b[3]], [b[0] + b[2], b[1] + b[3]]].forEach(function (p) {
                var px = m[0] * p[0] + m[2] * p[1] + m[4], py = m[1] * p[0] + m[3] * p[1] + m[5];
                x0 = Math.min(x0, px); y0 = Math.min(y0, py); x1 = Math.max(x1, px); y1 = Math.max(y1, py);
            });
        });
        return x0 === Infinity ? null : [x0, y0, x1 - x0, y1 - y0];
    }

    function rect(b) {
        b = b || [0, 0, 0, 0];
        return typeof g.DOMRect === 'function' ? new g.DOMRect(b[0], b[1], b[2], b[3])
            : { x: b[0], y: b[1], width: b[2], height: b[3], top: b[1], left: b[0], right: b[0] + b[2], bottom: b[1] + b[3] };
    }
    function geometry(el, name) {
        var subs = shapePath(el);
        if (!subs) throw new TypeError('el.' + name + ' is not a function');
        return subs;
    }

    var P = g.SVGElement.prototype;
    Object.defineProperty(P, 'getBBox', { value: function getBBox() { return rect(boxOf(this)); }, writable: true, configurable: true });
    Object.defineProperty(P, 'getTotalLength', {
        value: function getTotalLength() {
            var t = 0;
            chords(geometry(this, 'getTotalLength')).forEach(function (c) { t += c.len; });
            return t;
        },
        writable: true, configurable: true
    });
    Object.defineProperty(P, 'getPointAtLength', {
        value: function getPointAtLength(d) {
            var ch = chords(geometry(this, 'getPointAtLength'));
            d = Number(d);
            var pt = function (x, y) { return typeof g.DOMPoint === 'function' ? new g.DOMPoint(x, y) : { x: x, y: y, w: 1, z: 0 }; };
            if (!ch.length) return pt(0, 0);
            if (!(d > 0)) return pt(ch[0].a[0], ch[0].a[1]);
            for (var i = 0; i < ch.length; i++) {
                var c = ch[i];
                if (d <= c.len || i === ch.length - 1) {
                    var f = c.len > 0 ? Math.min(1, d / c.len) : 0;
                    return pt(c.a[0] + (c.b[0] - c.a[0]) * f, c.a[1] + (c.b[1] - c.a[1]) * f);
                }
                d -= c.len;
            }
        },
        writable: true, configurable: true
    });
})(globalThis);
