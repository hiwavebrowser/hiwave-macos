// A box taken out of the flow inside an inline element: its lines are its own, not the inline's.
// Records the paragraph's height and the place of the inline-block after the inline. Ahem, 10px/20px.
// Writes inline_lines_cases.json, read by rustkit-engine's inline_out_of_flow_tests.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/inline_lines_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const AHEM = readFileSync(new URL('../../crates/rustkit-text/tests/fixtures/Ahem.ttf', import.meta.url)).toString('base64');
const FACE = `@font-face{font-family:Ahem;src:url(data:font/ttf;base64,${AHEM})}`;
const CSS = 'body{margin:0;font:10px/20px Ahem;width:200px}p{margin:0}.t{display:inline-block;width:10px;height:10px}';
const T = '<b class=t id=t></b>';
const LONG = 'xxxx xxx xxxxx xx xxxxxx xxx xxxx xxxxx xx xxx';
const SPAN = `<span>${LONG}</span>`;
const p = (inner, style = '') => `<p id=p style="${style}">${inner}${T}</p>`;
const out = (style, text = 'xxxx xx xxx') => `<i style="${style}">${text}</i>`;
const NARROW = 'position:absolute;width:10px';

const OUT_OF_FLOW = [
  ['an absolute box with lines of its own, before text', p(`<span>${out(NARROW)}xx</span>`)],
  ['the same, fixed', p(`<span>${out('position:fixed;width:10px')}xx</span>`)],
  ['the same, one line', p(`<span>${out('position:absolute')}xx</span>`)],
  ['the same, hidden and 1px high', p(`<span>${out('position:absolute;width:1px;height:1px;overflow:hidden')}xx</span>`)],
  ['the same, after text', p(`<span>xx${out(NARROW)}</span>`)],
  ['the same, two inlines deep', p(`<span><span>${out(NARROW)}xx</span></span>`)],
  ['the same, a float', p(`<span>${out('float:left;width:10px')}xx</span>`)],
  ['the same, before text that wraps', p(`<span>${out(NARROW)}${LONG}</span>`)],
  ['the same, after text that wraps', p(`<span>${LONG}${out(NARROW)}</span>`)],
  ['the same, then a span that wraps', p(`<span>${out(NARROW)}xx</span> ${SPAN}`)],
  ['the same, straight in the block', p(`${out(NARROW)}xx`)],
  ['the same, then a break', p(`<span>${out(NARROW)}xx</span><br>xx`)],
  ['the same, centred', p(`<span>${out(NARROW)}xx</span>`, 'text-align:center')],
  ['the same, in a block with a taller line', p(`<span style="font-size:8px">${out(NARROW)}xx</span>`, 'line-height:30px')],
  ['two of them', p(`<span>${out(NARROW)}xx${out(NARROW)}</span>`)],
  ['an inline-block with lines of its own', p(`<span>${out('display:inline-block;width:40px')}xx</span>`)],
];

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), executablePath: getPinnedExecutablePath() });
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
const measure = async (rows) => {
  const cases = [];
  for (const [name, body] of rows) {
    await page.setContent(`<!doctype html><style>${FACE}${CSS}</style><body>${body}`);
    await page.evaluate(() => document.fonts.ready);
    const got = await page.evaluate(() => {
      const box = document.getElementById('p').getBoundingClientRect();
      const t = document.getElementById('t').getBoundingClientRect();
      return [box.height, t.x - box.x, t.y - box.y].map((v) => Math.round(v * 10) / 10);
    });
    cases.push({ name, body, height: got[0], x: got[1], y: got[2] });
  }
  return cases;
};
const result = { chrome: browser.version(), css: CSS, cases: await measure(OUT_OF_FLOW) };
writeFileSync(new URL('./inline_lines_cases.json', import.meta.url), JSON.stringify(result, null, 1) + '\n');
await browser.close();
