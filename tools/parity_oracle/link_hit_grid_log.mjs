// Which element a click hits, every 5 px across and 2.5 px down, on and around a link of many shapes:
// one line and wrapped, also centred and right to left. Ahem, 10px/20px, in a paragraph 200px wide.
// Writes link_hit_grid.json, read by rustkit-engine's link_hit_grid_tests. Rows are run lengths
// (`18p10a12p`: paragraph, link, i = icon, s = span, . = none of them), `4*` a row that repeats.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/link_hit_grid_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const icon = (css) => `<b id=i style="display:inline-block;width:20px;height:5px;${css}"></b>`;
const span = (css, text = 'xxx') => `<span id=s style="${css}">${text}</span>`;
const PICTURE = 'data:image/gif;base64,R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==';
// name, the link's style, its content from its first and its other words
const SHAPES = [
  ['text only', '', (a, b) => `${a} ${b}`],
  ['a bold word', '', (a, b) => `${a} ${span('font-weight:bold')} ${b}`],
  ['a low icon first', '', (a, b) => `${icon('margin-right:10px')}${a} ${b}`],
  ['a low icon last', '', (a, b) => `${a} ${b}${icon('margin-left:10px')}`],
  ['a low icon in the middle', '', (a, b) => `${a}${icon('margin:0 10px')}${b}`],
  ['a high icon first', '', (a, b) => `${icon('height:40px;margin-right:10px')}${a} ${b}`],
  ['a high icon last', '', (a, b) => `${a} ${b}${icon('height:40px;margin-left:10px')}`],
  ['an icon at the top of its line', '', (a, b) => `${a}${icon('height:40px;margin:0 10px;vertical-align:top')}${b}`],
  ['an icon in the middle of its line', '', (a, b) => `${icon('height:15px;margin-right:10px;vertical-align:middle')}${a} ${b}`],
  ['a wide icon last', '', (a, b) => `${a} ${b} ${icon('width:120px;height:10px')}`],
  ['a moved icon', '', (a, b) => `${icon('margin-right:10px;position:relative;top:-6px;left:5px')}${a} ${b}`],
  ['a floated icon', '', (a, b) => `${icon('float:right')}${a} ${b}`],
  ['a positioned icon', '', (a, b) => `${icon('position:absolute')}${a} ${b}`],
  ['a picture', '', (a, b) => `<img id=i style="width:20px;height:10px;margin:0 5px" src="${PICTURE}">${a} ${b}`],
  ['a span with margins', '', (a, b) => `${a} ${span('margin:0 10px')} ${b}`],
  ['a span with margins first', '', (a, b) => `${span('margin:0 10px')} ${a} ${b}`],
  ['a span with margins last', '', (a, b) => `${a} ${b} ${span('margin:0 10px')}`],
  ['a long span with margins', '', (a, b) => span('margin:0 10px', `${a} ${b}`)],
  ['a span with padding', '', (a, b) => `${a} ${span('padding:5px 10px')} ${b}`],
  ['a span with a border', '', (a, b) => `${a} ${span('border:5px solid')} ${b}`],
  ['an empty span with padding', '', (a, b) => `${a}${span('padding:0 10px', '')}${b}`],
  ['a small word', '', (a, b) => `${a} ${span('font-size:5px')} ${b}`],
  ['a big word', '', (a, b) => `${a} ${span('font-size:20px')} ${b}`],
  ['an inline-block with text', '', (a, b) => `${a} ${span('display:inline-block;margin:0 5px;padding:5px')} ${b}`],
  ['a line break', '', (a, b) => `${a}<br>${b}`],
  ['padding', 'padding:5px 10px', (a, b) => `${a} ${b}`],
  ['padding and a border', 'padding:5px;border:5px solid', (a, b) => `${a} ${b}`],
  ['padding, a low icon first', 'padding:0 10px', (a, b) => `${icon('margin-right:10px')}${a} ${b}`],
  ['padding, a low icon last', 'padding:0 10px', (a, b) => `${a} ${b}${icon('margin-left:10px')}`],
  ['padding, a span with margins last', 'padding:0 10px', (a, b) => `${a} ${b} ${span('margin:0 10px')}`],
  ['an inline-block link', 'display:inline-block', (a, b) => `${a} ${b}`],
  ['an inline-block link with a low icon', 'display:inline-block;padding:5px', (a, b) => `${icon('margin-right:10px')}${a} ${b}`],
];
const MODES = [
  ['one line', '', 'xx', 'xxx'],
  ['wrapped', '', 'xxxxx', 'xxxxxx xxx xxxx xxxxx'],
  ['wrapped, centred', ' style="text-align:center"', 'xxxxx', 'xxxxxx xxx xxxx xxxxx'],
  ['wrapped, right to left', ' dir=rtl', 'xxxxx', 'xxxxxx xxx xxxx xxxxx'],
];
// Known gaps: pages where our hits are not Chrome's, each with its reason. All but the first are lines or boxes
// that the layout puts elsewhere. A click must land on what is drawn at all but exactly `off` points.
const ONE_LINE = 'a link on one line is also hit above and below its letters';
const BASELINE = 'in a link that starts mid-line, an icon, a picture or a word of another size is not on the baseline';
const TALL = 'in a link that starts mid-line, something tall does not make its line higher';
const WIDE = 'in a link that starts mid-line, something too wide for the line does not start the next one';
const FLOAT = 'in a link that starts mid-line, a float stays at the start of the link';
const EMPTY = 'the padding of an empty span counts twice';
const CENTRED = 'in a centred line, a link with words before it starts the next line';
const RTL = 'the lines of a right-to-left block start at the left';
const BLOCK_LINK = 'the words after a wrapped inline-block link are drawn over its last line';
const AS_CHROME = {
  'one line': ['a line break', 'padding and a border', 'an inline-block link', 'an inline-block link with a low icon'],
  wrapped: ['text only', 'a bold word', 'a positioned icon', 'a span with margins', 'a span with margins first', 'a span with margins last',
    'a long span with margins', 'a span with padding', 'a span with a border', 'a line break', 'padding', 'padding and a border'],
  'wrapped, centred': ['a line break'],
  'wrapped, right to left': [],
};
const WRAPPED = { 'a wide icon last': WIDE, 'padding, a span with margins last': WIDE, 'a floated icon': FLOAT, 'an empty span with padding': EMPTY,
  'a high icon first': TALL, 'a high icon last': TALL, 'an icon at the top of its line': TALL, 'an inline-block with text': TALL };
// ONE_LINE's points on each page. In LATELY the link did not react at all before
// text was hit on its lines: text that wraps after it covered it.
const ABOVE_AND_BELOW = Object.fromEntries([
  [36, ['a high icon first', 'a high icon last']],
  [40, ['a low icon in the middle', 'an icon at the top of its line', 'a positioned icon', 'an empty span with padding', 'padding']],
  [48, ['text only', 'a low icon first', 'a low icon last', 'an icon in the middle of its line', 'a moved icon', 'a picture', 'a long span with margins', 'padding, a low icon first', 'padding, a low icon last']],
  [56, ['a floated icon', 'a span with padding', 'a span with a border', 'an inline-block with text']],
  [71, ['a small word']],
  [80, ['a bold word', 'a span with margins', 'a span with margins first', 'a span with margins last']],
].flatMap(([points, shapes]) => shapes.map((shape) => [shape, points])));
const LATELY = { 'a big word': 80, 'padding, a span with margins last': 80, 'a wide icon last': 56 };
// The next word starts too far left, on the link's last letter.
const OFF = { 'a low icon first': 4, 'a low icon last': 4, 'a high icon first': 4, 'a high icon last': 4, 'an icon in the middle of its line': 4,
  'a moved icon': 4, 'a picture': 4, 'padding, a low icon first': 8, 'padding and a border': 12 };
const gap = (mode, shape) => {
  if (AS_CHROME[mode].includes(shape)) return {};
  if (mode === 'one line') return { gap: shape === 'a wide icon last' ? `${ONE_LINE}; ${WIDE}` : ONE_LINE, off: LATELY[shape] || ABOVE_AND_BELOW[shape] };
  if (shape.startsWith('an inline-block link')) return { gap: BLOCK_LINK, off: 16 };
  if (mode === 'wrapped') return { gap: WRAPPED[shape] || BASELINE, off: 0 };
  return mode === 'wrapped, centred' ? { gap: CENTRED, off: OFF[shape] || 0 } : { gap: RTL, off: 0 };
};
const css = 'body{margin:20px;font:10px/20px Ahem;width:200px}p{margin:0}';
const pages = MODES.flatMap(([mode, attr, a, b]) => SHAPES.map(([shape, style, inside]) => ({
  name: `${mode}: ${shape}`,
  body: `<p id=p${attr}>xxxx <a id=a${style && ` style="${style}"`}>${inside(a, b)}</a> xx</p>`,
  ...gap(mode, shape),
})));
const ask = `(function () {
  var p = document.getElementById('p').getBoundingClientRect(), rows = [];
  for (var y = p.top - 13.75; y < p.bottom + 15; y += 2.5) {
    var row = '', last = '', n = 0;
    for (var x = p.left - 7.5; x <= p.left + 210; x += 5) {
      var e = document.elementFromPoint(x, y); e = e && e.closest('[id]'); e = e ? e.id : '.';
      if (e !== last) { if (n) row += n + last; last = e; n = 0; }
      n++;
    }
    row += n + last;
    var end = rows[rows.length - 1];
    if (end && end[1] === row) end[0]++; else rows.push([1, row]);
  }
  return rows.map(function (r) { return (r[0] > 1 ? r[0] + '*' : '') + r[1]; }).join(' ');
})()`;

// The same points by where the letters and boxes are drawn, wherever that is: an inline is hit on one piece per
// line, from the first to the last thing it holds there with their margins, as high as its font, with its
// padding and border; one on a single line on its own rect. Answers `chrome` differs from: none in Chrome.
const rule = `(function () {
  var rects = [], unsure = [], p = document.getElementById('p'), rtl = p.dir === 'rtl' && document.querySelector('#a[style],#s');
  var css = function (e) { return getComputedStyle(e); }, px = function (v) { return parseFloat(v) || 0; };
  var box = function (e) { var r = e.getBoundingClientRect(); return { l: r.left, r: r.right, t: r.top, b: r.bottom }; };
  var edge = function (c, side) { return px(c['margin' + side]) + px(c['border' + side + 'Width']) + px(c['padding' + side]); };
  var out = function (e, c) { return c.cssFloat !== 'none' || c.position === 'absolute'; };
  function held(e, list) {
    for (var n = e.firstChild; n; n = n.nextSibling) {
      if (n.nodeType === 3) {
        for (var k = 0, size = px(css(e).fontSize); k < n.data.length; k++) {
          var range = document.createRange(); range.setStart(n, k); range.setEnd(n, k + 1);
          var q = range.getClientRects()[0];
          if (q && q.width > 0) list.push({ l: q.left, r: q.right, base: (q.top + q.bottom) / 2 + size * 0.3, text: true });
        }
      } else if (n.nodeType === 1 && n.tagName !== 'BR') {
        var c = css(n), from = list.length;
        if (out(n, c)) continue;
        if (c.display === 'inline' && n.tagName !== 'IMG') held(n, list);
        if (list.length > from) {
          list[from].l -= edge(c, 'Left'); list[list.length - 1].r += edge(c, 'Right');
        } else {
          var b = box(n);
          if (b.r > b.l) list.push({ l: b.l - px(c.marginLeft) - px(c.left), r: b.r + px(c.marginRight) - px(c.left), base: b.b + px(c.marginBottom) - px(c.top) });
        }
      }
    }
    return list;
  }
  function pieces(e) {
    var c = css(e), size = px(c.fontSize), lines = [], line, end;
    if (c.display !== 'inline') return [box(e)];
    held(e, []).forEach(function (h) {
      // Something high beside two lines is on the one that it goes on from.
      var from = !h.text && lines.filter(function (l) { return Math.abs(h.l - l.r) < 1; }).pop(), last = line;
      if (from) line = from;
      var beside = line && (Math.abs(h.l - line.r) < 10.6 || Math.abs(line.l - h.r) < 10.6);
      if (!beside || (h.text && line.text && Math.abs(h.base - line.base) > 8)) lines.push(line = { l: h.l, r: h.r, base: h.base, text: h.text });
      else {
        line.l = Math.min(line.l, h.l); line.r = Math.max(line.r, h.r);
        if (h.text && !line.text) { line.base = h.base; line.text = true; }
        end = line; line = last || line;
        return;
      }
      end = line;
    });
    if (!lines.length) return [box(e)];
    var before = edge(c, 'Left') - px(c.marginLeft), after = edge(c, 'Right') - px(c.marginRight);
    lines[0].l -= before; end.r += after;
    if (rtl) lines.forEach(function (l) { unsure.push([l.l, l.r, before + after + 20, l.base]); });
    return lines.map(function (l) {
      var t = l.base - size * 0.8;
      return { l: l.l, r: l.r, t: t - px(c.paddingTop) - px(c.borderTopWidth), b: t + size + px(c.paddingBottom) + px(c.borderBottomWidth) };
    });
  }
  ['i', 's', 'a', 'p'].forEach(function (id) {
    var e = document.getElementById(id);
    if (e) (id === 'i' || id === 'p' ? [box(e)] : pieces(e)).forEach(function (r) { r.id = id; rects.push(r); });
  });
  // Every letter where it is drawn, and whose it is.
  var letters = [], walk = document.createTreeWalker(p, 4), n;
  while ((n = walk.nextNode())) for (var k = 0, size = px(css(n.parentNode).fontSize); k < n.data.length; k++) {
    if (n.data[k] !== 'x') continue;
    var range = document.createRange(); range.setStart(n, k); range.setEnd(n, k + 1);
    var g = range.getClientRects()[0], mid = g && (g.top + g.bottom) / 2;
    if (g) letters.push({ l: g.left, r: g.right, t: mid - size / 2, b: mid + size / 2, id: n.parentNode.closest('[id]').id });
  }
  var q = box(p), wrong = [], skipped = [], x, y;
  for (y = q.t - 13.75; y < q.b + 15; y += 2.5) for (x = q.l - 7.5; x <= q.l + 210; x += 5) {
    var e = document.elementFromPoint(x, y); e = e && e.closest('[id]'); e = e ? e.id : '.';
    var here = rects;
    if (unsure.some(function (u) { return Math.abs(y - u[3]) < 25 && (Math.abs(x - u[0]) < u[2] || Math.abs(x - u[1]) < u[2]); })) {
      // Where the edges are is not known here, but the letters and the icon are.
      here = rects.filter(function (r) { return r.id === 'i'; }).concat(letters);
      if (!here.some(function (r) { return r.l <= x && x < r.r && r.t <= y && y < r.b; })) { skipped.push((x - q.l) + ',' + (y - q.t)); continue; }
    }
    // Within a pixel of an edge either side will do: Chrome snaps edges to whole pixels.
    var at = function (dx, dy) {
      var r = here.filter(function (r) { return r.l <= x + dx && x + dx < r.r && r.t <= y + dy && y + dy < r.b; })[0];
      return r ? r.id : '.';
    };
    var by = at(0, 0);
    if ([[0, 1], [0, -1], [1, 0], [-1, 0]].some(function (d) { return at(d[0], d[1]) === e; })) by = e;
    // Where two things are drawn on each other, either will do.
    if (letters.some(function (r) { return r.id === e && r.l <= x && x < r.r && r.t <= y && y < r.b; })) by = e;
    if (by !== e) wrong.push((x - q.l) + ',' + (y - q.t) + ' ' + by + '>' + e);
  }
  return wrong.length + ' not where it is drawn: ' + wrong.join('; ') + (skipped.length ? ' / ' + skipped.length + ' not judged: ' + skipped.join(' ') : '');
})()`;

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), executablePath: getPinnedExecutablePath() });
if (browser.version() !== '148.0.7778.216') throw new Error(browser.version());
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
const face = readFileSync(here('../../crates/rustkit-text/tests/fixtures/Ahem.ttf')).toString('base64');
await page.setContent(`<!doctype html><style>@font-face{font-family:Ahem;src:url(data:font/ttf;base64,${face})}${css}</style><body>x`);
await page.evaluate(() => document.fonts.load('10px Ahem'));
for (const p of pages) {
  await page.evaluate(async (body) => {
    document.body.innerHTML = body;
    await Promise.all([...document.images].map((i) => i.decode()));
  }, p.body);
  p.chrome = await page.evaluate(ask);
  const drawn = await page.evaluate(rule);
  if (!drawn.startsWith('0 ')) console.log(p.name, '|', drawn);
}
await browser.close();
const out = here('link_hit_grid.json');
writeFileSync(out, JSON.stringify({ chrome: '148.0.7778.216', css, ask, rule, pages }, null, 1) + '\n');
console.log(pages.length, 'pages');
