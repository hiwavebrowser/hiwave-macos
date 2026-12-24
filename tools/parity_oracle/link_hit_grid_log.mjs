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
const css = 'body{margin:20px;font:10px/20px Ahem;width:200px}p{margin:0}';
const pages = MODES.flatMap(([mode, attr, a, b]) => SHAPES.map(([shape, style, inside]) => ({
  name: `${mode}: ${shape}`,
  body: `<p id=p${attr}>xxxx <a id=a${style && ` style="${style}"`}>${inside(a, b)}</a> xx</p>`,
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
}
await browser.close();
const out = here('link_hit_grid.json');
writeFileSync(out, JSON.stringify({ chrome: '148.0.7778.216', css, ask, pages }, null, 1) + '\n');
console.log(pages.length, 'pages');
