// Where an inline element's lines end up near floats:
// the paragraph's height, and the place of the inline-block after the inline, or of the link that is `t`. Ahem, 10px/20px.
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
  ['a float beside the first line: a span', fl(20) + p(SPAN)],
  ['a float beside the first line: a span in a span', fl(20) + p(`<span>xx ${SPAN}</span>`)],
  ['a float beside the first line: text, then a span', fl(20) + p(`xx ${SPAN}`)],
  ['a float beside the first line: a long span and more', fl(20) + p(`${SPAN} <i>xx xxx</i> xxxx <span>xxx xxxx xxx</span>`)],
  ['a left float beside two lines: a span', fl(40, 'left') + p(SPAN)],
  ['a left float beside two lines: two spans', fl(40, 'left') + p(MIXED)],
  ['a left float beside two lines: a span in a span and more', fl(40, 'left') + p(`<span>xx ${SPAN} xxx</span> xx`)],
  ['a float beside the first line, one below it: a span', fl(20) + '<div style="float:left;clear:right;width:100px;height:20px"></div>' + p(SPAN)],
  ['a float beside the first line: centred span', fl(20) + p(SPAN, 'text-align:center')],
  ['a float beside the first line: span to the right', fl(20) + p(SPAN, 'text-align:right')],
  ['a float beside the first line: a span that keeps its spaces', fl(20) + p(`<span style="white-space:pre-wrap">${LONG}</span>`)],
  ['a float beside every line: a span that keeps its spaces', fl(200) + p(`<span style="white-space:pre-wrap">${LONG}</span>`)],
  ['a float beside the first line: a span with double spaces kept', fl(20) + p(`<span style="white-space:pre-wrap">${LONG.replaceAll(' xx ', '  xx  ')}</span>`)],
  ['a float beside two lines: a span with line breaks kept', fl(40) + p(`<span style="white-space:pre-wrap">xxxx xxx\n\n${LONG}\nxx xx</span>`)],
  ['a float beside the first line: a span with only its line breaks kept', fl(20) + p(`<span style="white-space:pre-line">xx  xx\n${LONG}</span>`)],
  ['a float beside the first line: text that keeps its spaces', fl(20) + p(LONG, 'white-space:pre-wrap')],
  ['a float beside two lines: text with line breaks kept', fl(40) + p(`xxxx xxx\n\n${LONG}\nxx xx`, 'white-space:pre-wrap')],
  ['a picture in the paragraph: a span round all of it', p(`${fl(40, 'left').replaceAll('div', 'b')}${SPAN}`)],
  ['a picture in the paragraph, in the span', p(`<span>${fl(40, 'left').replaceAll('div', 'b')}${LONG}</span>`)],
  ['a float that ends where the line starts: two spans', fl(20) + '<div style="height:20px"></div>' + p(MIXED)],
  ['a list of references in columns after an infobox', `${fl(20)}${GAP}<div style="column-width:150px"><ol style="margin:0;padding-left:30px">${li('p', T)}${li('q', '')}</ol></div>`],
  ['no float: a link of two words that starts the next line', `<p id=p>xxxx xxxx xxxx xxx <a id=t>xxxx xx</a> xx</p>`],
  ['no float: the same with padding', `<p id=p>xxxx xxxx xxxx xxx <a id=t style="padding:0 10px">xxxx xx</a> xx</p>`],
  ['no float: the same in a span', `<p id=p><span>xxxx xxxx xxxx xxx <a id=t>xxxx xx</a> xx</span></p>`],
  ['no float: the same, all of the span', `<p id=p>xxxx xxxx xxxx xxx <span><a id=t>xxxx xx</a> xx</span></p>`],
  ['a float beside every line: a link of two words that starts the next line', `${fl(200)}<p id=p>xxxx xxxx xxx <a id=t>xxxx xx</a> xx</p>`],
  ['a float beside the first line: the same', `${fl(20)}<p id=p>xxxx xxxx xxx <a id=t>xxxx xx</a> xx</p>`],
  ['a left float beside the first line: the same', `${fl(20, 'left')}<p id=p>xxxx xxxx xxx <a id=t>xxxx xx</a> xx</p>`],
  ['a left float beside the first line: the same in a span', `${fl(20, 'left')}<p id=p><span>xxxx xxxx xxx <a id=t>xxxx xx</a> xx</span></p>`],
  ['a float beside two lines: spans with a space at their start and end', fl(40) + p(`xxxx<span> xxx xxxxx xx </span><i>xxxxxx xxx xxxx </i>xxxxx <span>xx xxx </span>`)],
  ['a left float beside two lines: the same', fl(40, 'left') + p(`xxxx<span> xxx xxxxx xx </span><i>xxxxxx xxx xxxx </i>xxxxx <span>xx xxx </span>`)],
  ['a float beside the first line: a link that starts the next line with its space', `${fl(20)}<p id=p>xxxx xxxx xxx<a id=t> xxxx xx</a> xx</p>`],
  ['a float beside two lines: the same in a span', `${fl(40)}<p id=p><span>xxxx xxxx xxx<a id=t> xxxx xx </a>xx</span></p>`],
  ['no float: a span that starts with a kept line break at the end of a line', p(`xxxx xxxx xxxx xxxxx<span style="white-space:pre-wrap">\nxxx xx\n</span>xx `)],
  ['no float: the same after other text in a span', p(`<span>xxxx xxxx xxxx xxxxx<i style="white-space:pre-line">\nxxx xx</i></span> `)],
  ['a float beside two lines: a span that starts with a kept line break', fl(40) + p(`xxxx xxxx xxxx<span style="white-space:pre-wrap">\nxxx xx\n</span>xx `)],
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
