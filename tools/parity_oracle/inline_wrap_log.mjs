// Where an inline element's lines end up near floats:
// the paragraph's height, and the place of the inline-block after the inline. Ahem, 10px/20px.
// Writes inline_wrap_cases.json, read by rustkit-engine's inline_wrap_tests.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/inline_wrap_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const AHEM = readFileSync(new URL('../../crates/rustkit-text/tests/fixtures/Ahem.ttf', import.meta.url)).toString('base64');
const FACE = `@font-face{font-family:Ahem;src:url(data:font/ttf;base64,${AHEM})}`;
const CSS = 'body{margin:0;font:10px/20px Ahem;width:200px}p{margin:0}.t{display:inline-block;width:10px;height:10px}';
const T = '<b class=t id=t></b>';
const LONG = 'xxxx xxx xxxxx xx xxxxxx xxx xxxx xxxxx xx xxx';
const SPAN = `<span>${LONG}</span>`;
const MIXED = `<span>xx</span> ${SPAN}`;
const fl = (h, side = 'right') => `<div style="float:${side};width:60px;height:${h}px"></div>`;
const GAP = '<div style="height:60px"></div>';
const p = (inner, style = '') => `<p id=p style="${style}">${inner}${T}</p>`;

const li = (id, end) => `<li id=${id}><span><b>x</b></span> <span><cite>xxxx, xxx; <a>xxxxx xx xxxxxx</a>. <i>xxx</i>. <a>xxxx</a> xxxxx<b>. xx</b></cite></span>${end}</li>`;

const FLOATS = [
  ['no float: a span', p(SPAN)],
  ['no float: two spans', p(MIXED)],
  ['a float that ended above: a span', fl(20) + GAP + p(SPAN)],
  ['a float that ended above: two spans', fl(20) + GAP + p(MIXED)],
  ['a float that ended above: text, then a span', fl(20) + GAP + p(`xx ${SPAN}`)],
  ['a float that ended above: a span in a span', fl(20) + GAP + p(`<span>xx ${SPAN}</span>`)],
  ['a left float that ended above: two spans', fl(20, 'left') + GAP + p(MIXED)],
  ['a cleared float: two spans', fl(20) + '<div style="clear:both"></div>' + p(MIXED)],
  ['a float that ended above, in columns: two spans', `${fl(20)}${GAP}<div style="column-width:150px">${p(MIXED)}</div>`],
  ['a float that ended above, in a flow-root: two spans', `${fl(20)}${GAP}<div style="display:flow-root">${p(MIXED)}</div>`],
  ['a float with no height: two spans', fl(0) + p(MIXED)],
  ['a float after it: two spans', p(MIXED) + fl(20)],
  ['a float beside every line: a span', fl(200) + p(SPAN)],
  ['a float beside every line: two spans', fl(200) + p(MIXED)],
  ['a left float beside every line: two spans', fl(200, 'left') + p(MIXED)],
  ['a float beside the first line: two spans', fl(20) + p(MIXED)],
  ['a float that ends where the line starts: two spans', fl(20) + '<div style="height:20px"></div>' + p(MIXED)],
  ['a list of references in columns after an infobox', `${fl(20)}${GAP}<div style="column-width:150px"><ol style="margin:0;padding-left:30px">${li('p', T)}${li('q', '')}</ol></div>`],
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
const result = { chrome: browser.version(), css: CSS, floats: await measure(FLOATS) };
writeFileSync(new URL('./inline_wrap_cases.json', import.meta.url), JSON.stringify(result, null, 1) + '\n');
await browser.close();
