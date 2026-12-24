// Chrome for Testing 148's pixels at the edges of filled SVG shapes, for
// crates/rustkit-engine/src/tests/svg_edges_tests.rs, which builds the same pages from the same markup.
//
//   PARITY_CHROME_PATH=<Chrome for Testing 148> node svg_edges_log.mjs
//
// Each case is a white 160x120 page with one inline <svg> of that size at (0, 0). The green channel of its
// top-left `box` is kept, a row of hex to a line. The `PLACED` cases are the whole body instead.
//
// Playwright passes `--disable-field-trial-config` by default, and that changes these pixels: with it Chrome
// draws every path with 4 samples a pixel. Without it, as in a real window, a path whose box fits in 32x32
// device px has fine greys (about the exact area of each pixel inside it) and only a larger one has 4 samples.
// So the flag is left out here; a picture made with Playwright's defaults differs from these on small icons.
import { chromium } from 'playwright';
import { PNG } from 'pngjs';
import { writeFileSync } from 'fs';
import { getPinnedExecutablePath } from './deterministic.mjs';

const W = 160, H = 120;
const STAR = 'M12.3 2.1L15.9 9.7L24.2 10.6L18.1 16.3L19.8 24.5L12.3 20.4L4.9 24.5L6.5 16.3L0.4 10.6L8.7 9.7Z';
const RING = 'M12 2C20 2 22 8 22 12C22 20 16 22 12 22C6 22 2 18 2 12C2 6 6 2 12 2Z' +
  'M12 7C9 7 7 9 7 12C7 15 9 17 12 17C15 17 17 15 17 12C17 9 15 7 12 7Z';
// The word "Store" of apple.com's top menu.
const STORE = 'm26.5679 20.4629c1.002 0 1.67.738 1.693 1.857h-3.48c.076-1.119.779-1.857 1.787-1.857zm2.754 2.672v-.387c0-1.963-1.037-3.176-2.742-3.176-1.735 0-2.848 1.289-2.848 3.276 0 1.998 1.096 3.263 2.848 3.263 1.383 0 2.367-.668 2.66-1.746h-1.008c-.264.557-.814.856-1.629.856-1.072 0-1.769-.791-1.822-2.039v-.047zm-9.547-3.451h.96v.937h.094c.188-.615.914-1.049 1.752-1.049.164 0 .375.012.504.03v1.007c-.082-.023-.445-.058-.644-.058-.961 0-1.659 1.098-1.659 1.535v3.914h-1.007zm-4.27 5.519c-1.195 0-1.869-.867-1.869-2.361 0-1.5.674-2.361 1.869-2.361 1.196 0 1.87.861 1.87 2.361 0 1.494-.674 2.361-1.87 2.361zm0-5.631c-1.798 0-2.912 1.237-2.912 3.27 0 2.027 1.114 3.269 2.912 3.269 1.799 0 2.913-1.242 2.913-3.269 0-2.033-1.114-3.27-2.913-3.27zm-5.478-1.475v1.635h1.407v.843h-1.407v3.575c0 .744.282 1.06.938 1.06.182 0 .281-.006.469-.023v.849c-.199.035-.393.059-.592.059-1.301 0-1.822-.481-1.822-1.688v-3.832h-1.02v-.843h1.02v-1.635zm-8.103 5.694c.129.885.973 1.447 2.174 1.447 1.137 0 1.975-.615 1.975-1.453 0-.72-.527-1.177-1.693-1.47l-1.084-.282c-1.53-.386-2.192-1.078-2.192-2.279 0-1.436 1.201-2.408 2.988-2.408 1.635 0 2.854.972 2.942 2.338h-1.061c-.146-.867-.861-1.383-1.916-1.383-1.125 0-1.869.562-1.869 1.418 0 .662.463 1.043 1.629 1.342l.885.234c1.752.439 2.455 1.119 2.455 2.361 0 1.553-1.225 2.543-3.158 2.543-1.793 0-3.03-.949-3.141-2.408z';
const DART = (s) => `M3 ${3 + s * 0.3}L${3 + s * 0.6} 3L${3 + s} ${3 + s * 0.6}L${3 + s * 0.4} ${3 + s}L${3 + s * 0.45} ${3 + s * 0.5}Z`;
const GRAD = '<linearGradient id="g"><stop stop-color="#000"/><stop offset="1" stop-color="#0c0"/></linearGradient>';
const RADIAL = '<radialGradient id="g"><stop stop-color="#0c0"/><stop offset="1" stop-color="#000"/></radialGradient>';
// [name, the svg's content, box]
const CASES = [
  ['small_star', `<path d="${STAR}"/>`, [28, 28]],
  ['small_word', `<path d="${STORE}"/>`, [32, 32]],
  ['small_word_offset', `<path transform="translate(.4 .3)" d="${STORE}"/>`, [32, 32]],
  ['small_ring_evenodd', `<path fill-rule="evenodd" d="${RING}"/>`, [26, 26]],
  ['small_ring_nonzero', `<path d="${RING}"/>`, [26, 26]],
  ['small_colour_opacity', `<path fill="#d06030" fill-opacity=".6" d="${STAR}"/>`, [28, 28]],
  ['small_bars', '<path d="M3 3H3.3V20H3ZM8 5H18V5.5H8ZM8.25 10H12.75V14.75H8.25Z"/>', [24, 24]],
  ['small_shared_edge', '<path d="M2 2H12.5L9.3 22H2Z"/><path d="M12.5 2H22V22H9.3Z"/>', [26, 26]],
  ['small_shared_edge_one_path', '<path d="M2 2H12.5L9.3 22H2ZM12.5 2H22V22H9.3Z"/>', [26, 26]],
  ['small_polygon', '<polygon points="3,3 20,9 9,20"/>', [26, 26]],
  ['small_gradient', `${GRAD}<path fill="url(#g)" d="${STAR}"/>`, [28, 28]],
  ['small_radial', `${RADIAL}<path fill="url(#g)" d="${STAR}"/>`, [28, 28]],
  ['side_32', `<path d="${DART(32)}"/>`, [40, 40]],
  ['side_33', `<path d="${DART(33)}"/>`, [40, 40]],
  ['side_31_8_across_33_px', `<path transform="translate(.6 .6)" d="${DART(31.8)}"/>`, [40, 40]],
  ['large_dart', `<path d="${DART(100)}"/>`, [112, 112]],
  ['large_ring', `<path transform="scale(4.3)" fill-rule="evenodd" d="${RING}"/>`, [104, 104]],
  ['large_shared_edge', '<path d="M2 2H72.5L49.3 92H2Z"/><path d="M72.5 2H102V92H49.3Z"/>', [106, 96]],
  ['large_gradient', `${GRAD}<path fill="url(#g)" d="${DART(100)}"/>`, [112, 112]],
  ['zoom_1_25', `<path transform="scale(1.25)" d="${STAR}"/>`, [36, 36]],
  ['zoom_1_5', `<path transform="scale(1.5)" d="${STAR}"/>`, [40, 40]],
  ['zoom_2', `<path transform="scale(2)" d="${STAR}"/>`, [54, 54]],
  ['circle', '<circle cx="50.2" cy="48.7" r="40.5"/>', [96, 94]],
  ['small_circle', '<circle cx="10.2" cy="10.7" r="7.5"/>', [22, 22]],
  ['ellipse', '<ellipse cx="60" cy="40.5" rx="50.3" ry="30.2"/>', [116, 76]],
  ['rect_fraction', '<rect x="2.3" y="3.4" width="50.5" height="16.2"/>', [58, 24]],
];
const ICON = `viewBox="0 0 25 25"><path d="${STAR}"/></svg>`;
const inline = (w, h) => `<svg width="${w}" height="${h}" ${ICON}`;
const FILE = 'data:image/svg+xml,' + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" ${ICON}`);
const at = (x, y, html) => `<div style="position:absolute;left:${x}px;top:${y}px">${html}</div>`;
const image = (w) => `<img style="display:block;width:${w}px;height:${w}px" src="${FILE}">`;
const box = (w, css) => `<div style="width:${w}px;height:${w}px;${css}"></div>`;
const TILES = '<svg width="16" height="16" viewBox="0 0 16 16"><path fill="#a00" d="M0 0H8V8H0Z"/><path fill="#040" d="M8 0H16V8H8Z"/>' +
  '<path fill="#00a" d="M0 8H8V16H0Z"/><path fill="#080" d="M8 8H16V16H8Z"/></svg>';
// Drawings in boxes at fractions of a pixel: [name, the body, box]
const PLACED = [
  ['inline_at_a_fraction', at(4.4, 3.6, inline(20, 20)), [32, 32]],
  ['inline_of_a_fraction', at(4.4, 3.6, inline(20.6, 20.6)), [32, 32]],
  ['inline_wider_than_its_drawing', at(4.4, 3.6, inline(25, 20)), [36, 32]],
  ['inline_tiles', at(4.4, 3.6, TILES), [28, 28]],
  ['inline_under_a_transform', `<div style="transform:translate(4.4px,3.6px)">${inline(20, 20)}</div>`, [32, 32]],
  ['image_at_a_fraction', at(4.4, 3.6, image(20)), [32, 32]],
  ['image_of_a_fraction', at(4.3, 3.6, image(20.6)), [32, 32]],
  ['background_at_a_fraction', at(4.4, 3.6, box(20, `background:url('${FILE}')`)), [32, 32]],
  ['background_centred', at(4, 4, box(25, `background:url('${FILE}') center no-repeat`)), [36, 36]],
  ['mask_at_a_fraction', at(4.4, 3.6, box(20, `background:#000;mask-image:url('${FILE}')`)), [32, 32]],
];

const HEAD = '<!DOCTYPE html><html><head><style>html,body{margin:0;background:#fff}svg{display:block}</style></head>';
const whole = (svg) => `<svg width="${W}" height="${H}">${svg}</svg>`;

const browser = await chromium.launch({
  executablePath: getPinnedExecutablePath({ required: true }),
  headless: true,
  ignoreDefaultArgs: ['--disable-field-trial-config'],
});
const p = await (await browser.newContext({ viewport: { width: W, height: H }, deviceScaleFactor: 1 })).newPage();
const out = { chrome: browser.version(), without_flag: '--disable-field-trial-config', width: W, height: H, cases: [], placed: [] };
async function pixels(body, [w, h]) {
  await p.setContent(`${HEAD}<body>${body}</body></html>`);
  const png = PNG.sync.read(await p.screenshot());
  const rows = [];
  for (let y = 0; y < h; y++) {
    let row = '';
    for (let x = 0; x < w; x++) row += png.data[(y * W + x) * 4 + 1].toString(16).padStart(2, '0');
    rows.push(row);
  }
  return rows;
}
for (const [name, svg, size] of CASES) out.cases.push({ name, svg, rows: await pixels(whole(svg), size) });
for (const [name, body, size] of PLACED) out.placed.push({ name, body, rows: await pixels(body, size) });
await browser.close();
writeFileSync(new URL('./svg_edges_cases.json', import.meta.url), JSON.stringify(out, null, 1) + '\n');
