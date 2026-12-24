// Where Chrome for Testing 148 puts a drawing whose viewBox has another shape than its box
// (`preserveAspectRatio`), for crates/rustkit-engine/src/tests/svg_aspect_tests.rs.
//
//   PARITY_CHROME_PATH=<Chrome for Testing 148> node svg_aspect_log.mjs
//
// The drawing is four squares, each of one colour, in a 10x10 viewBox. Every size is chosen so that their
// sides land on whole pixels. Kept: the box of each colour's pixels, [left, top, right, bottom], or null.
import { chromium } from 'playwright';
import { PNG } from 'pngjs';
import { writeFileSync } from 'fs';
import { getPinnedExecutablePath } from './deterministic.mjs';

const W = 120, H = 120;
const COLORS = { red: [255, 0, 0], lime: [0, 255, 0], blue: [0, 0, 255], black: [0, 0, 0] };
const SQUARES = '<path fill="#f00" d="M0 0H5V5H0Z"/><path fill="#0f0" d="M5 0H10V5H5Z"/>' +
  '<path fill="#00f" d="M0 5H5V10H0Z"/><path fill="#000" d="M5 5H10V10H5Z"/>';
const svg = (w, h, attrs = '', view = '0 0 10 10') =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="${view}" ${attrs}>${SQUARES}</svg>`;
const uri = (s) => 'data:image/svg+xml,' + encodeURIComponent(s);
const at = (html) => `<div style="position:absolute;left:40px;top:40px">${html}</div>`;
const par = (v) => `preserveAspectRatio="${v}"`;

const CASES = [
  ['wide', svg(40, 20)],
  ['tall', svg(20, 40)],
  ['none_wide', svg(40, 20, par('none'))],
  ['none_tall', svg(20, 40, par('none'))],
  ['meet_alone', svg(40, 20, par('meet'))],
  ['unknown', svg(40, 20, par('left'))],
  ['lower_case', svg(40, 20, par('xminymin'))],
  ['overflow_visible_slice', svg(40, 20, par('xMidYMid slice') + ' style="overflow:visible"')],
  ['origin_of_the_viewbox', svg(40, 20, '', '5 0 10 10')],
  ['size_from_css', svg(10, 10, 'style="width:40px;height:20px"')],
  ['padding', svg(40, 20, 'style="padding:4px 8px"')],
];
for (const y of ['YMin', 'YMid', 'YMax'])
  for (const x of ['xMin', 'xMid', 'xMax'])
    for (const fit of ['meet', 'slice']) {
      CASES.push([`${x}${y}_${fit}_wide`, svg(40, 20, par(`${x}${y} ${fit}`))]);
      CASES.push([`${x}${y}_${fit}_tall`, svg(20, 40, par(`${x}${y} ${fit}`))]);
    }
for (const v of ['', 'none', 'xMinYMin', 'xMaxYMax slice']) {
  const name = v.replace(' ', '_') || 'default', attrs = v && par(v);
  const file = uri(svg(40, 20, attrs)), sizeless = uri(svg(10, 10, attrs).replace(' width="10" height="10"', ''));
  CASES.push([`image_${name}`, `<img src="${file}">`]);
  CASES.push([`image_in_a_tall_box_${name}`, `<img style="width:20px;height:40px" src="${file}">`]);
  CASES.push([`image_with_no_size_${name}`, `<img style="width:40px;height:20px" src="${sizeless}">`]);
  CASES.push([`background_${name}`, `<div style="width:40px;height:20px;background:url('${file}') no-repeat"></div>`]);
  CASES.push([`background_stretched_${name}`, `<div style="width:20px;height:40px;background:url('${file}') 0 0/100% 100% no-repeat"></div>`]);
}

const browser = await chromium.launch({ executablePath: getPinnedExecutablePath({ required: true }), headless: true });
const p = await (await browser.newContext({ viewport: { width: W, height: H }, deviceScaleFactor: 1 })).newPage();
const out = { chrome: browser.version(), width: W, height: H, cases: [] };
const HEAD = '<!DOCTYPE html><html><head><style>html,body{margin:0;background:#fff}svg,img{display:block}</style></head>';
for (const [name, html] of CASES) {
  const body = at(html);
  await p.setContent(`${HEAD}<body>${body}</body></html>`);
  await p.waitForLoadState('load');
  const png = PNG.sync.read(await p.screenshot());
  const boxes = {};
  let mixed = 0;
  for (const c of Object.keys(COLORS)) boxes[c] = null;
  for (let y = 0; y < H; y++)
    for (let x = 0; x < W; x++) {
      const i = (y * W + x) * 4, rgb = [png.data[i], png.data[i + 1], png.data[i + 2]];
      if (rgb.every((v) => v === 255)) continue;
      const c = Object.keys(COLORS).find((k) => COLORS[k].every((v, j) => v === rgb[j]));
      if (!c) { mixed++; continue; }
      const b = boxes[c] ?? [x, y, x + 1, y + 1];
      boxes[c] = [Math.min(b[0], x), Math.min(b[1], y), Math.max(b[2], x + 1), Math.max(b[3], y + 1)];
    }
  if (mixed) throw new Error(`${name}: ${mixed} pixels of a mixed colour`);
  out.cases.push({ name, body, ...boxes });
}
await browser.close();
const cases = out.cases.map((c) => '  ' + JSON.stringify(c)).join(',\n');
writeFileSync(new URL('./svg_aspect_cases.json', import.meta.url),
  `{"chrome": "${out.chrome}", "width": ${W}, "height": ${H}, "cases": [\n${cases}\n]}\n`);
