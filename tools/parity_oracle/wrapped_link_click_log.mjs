// What a click lands on along each line of a paragraph with a wrapped link: a letter every 10px,
// the nearest id under the point, '.' for none. Writes wrapped_link_click_cases.json, read by
// rustkit-engine's wrapped_link_click_tests.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/wrapped_link_click_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const AHEM = readFileSync(new URL('../../crates/rustkit-text/tests/fixtures/Ahem.ttf', import.meta.url)).toString('base64');
const CSS = 'body{margin:0;font:10px/20px Ahem;width:200px}p{margin:0}';
const LINK = '<a id=a>xxxxx xxxxxx xxx xxxx xxxxx</a>';
const ENDED = '<div style="float:right;width:60px;height:20px"></div><div style="height:60px"></div>';
const PAGES = [
  ['a link over three lines', `<p id=p>xxxx xxx ${LINK} xx xxx</p>`],
  ['two links', `<p id=p>xxxx <a id=b>xxx xxx</a> ${LINK} xx xxx</p>`],
  ['a link in a span', `<p id=p>xxxx <span id=s>xxx ${LINK} xx</span> xxx</p>`],
  ['a link that holds a bold run', `<p id=p>xxxx xxx <a id=a>xxxxx<b> xxxxxx xxx xxxx</b> xxxxx</a> xx xxx</p>`],
  ['a link that starts the next line', '<p id=p>xxxx xxxx xxxx xxx <a id=a>xxxx xx</a> xx xxx</p>'],
  // All link: with words before it our centred and right-to-left lines are not Chrome's yet.
  ['centred', `<p id=p style="text-align:center">${LINK}</p>`],
  ['to the right', `<p id=p style="text-align:right">${LINK}</p>`],
  ['right to left', `<p id=p dir=rtl style="text-align:right">${LINK}</p>`],
  ['a paragraph that is all link', `<p id=p>${LINK}</p>`],
  ['a link that keeps its line breaks', '<p id=p><a id=a style="white-space:pre-wrap">xxxxx xxx\nxxxx\nxx</a> xxx</p>'],
  ['a link, then text that wraps', '<p id=p>xxxx <a id=a>xxx</a> xxxxx xxxxxx xxx xxxx xxxxx</p>'],
  ['a wrapped link, then text that wraps', `<p id=p>xxxx xxx ${LINK} xx xxxxxx xxxxxxx xx xxx</p>`],
  ['a link whose bold run starts the next line', '<p id=p>xxxx xxxx xxx <a id=a>xx<b> xxxx xx</b></a> xxx</p>'],
  ['an inline-block link', '<p id=p>xxxx <a id=a style="display:inline-block;width:100px;padding:0 10px">xxxxx xxx xxxx</a> xx</p>'],
  ['a wrapped link with padding', `<p id=p>xxxx xx <a id=a style="padding:0 10px">xxxxx xxxxxx xxx xxxx xxxxx</a> xx xxx</p>`],
  ['a wrapped link with a picture in it', '<p id=p>xxxx xxx <a id=a>xxxxx xxxxxx xxx <b style="display:inline-block;vertical-align:top;width:40px;height:20px"></b> xxxxx</a> xx</p>'],
  ['after a float, a link that starts the next line', `${ENDED}<p id=p>xxxx xxxx xxxx xxx <a id=a>xxxx xx</a> xx xxx</p>`],
];
// Also between the lines: a point every 2.5px down. Only where Ahem's real height is known (macOS).
const FINE = [
  ['lines twice as high as the text', `<p id=p>xxxx xxx ${LINK} xx xxx</p>`],
  ['lines four times as high', `<p id=p style="line-height:40px">xxxx xxx ${LINK} xx xxx</p>`],
  ['lines as high as the text', `<p id=p style="line-height:10px">xxxx xxx ${LINK} xx xxx</p>`],
  ['padding on all sides', `<p id=p style="line-height:40px">xxxx xx <a id=a style="padding:5px 10px">xxxxx xxxxxx xxx xxxx xxxxx</a> xx xxx</p>`],
  ['padding and a border', `<p id=p style="line-height:40px">xxxx xx <a id=a style="padding:5px;border:5px solid">xxxxx xxxxxx xxx xxxx xxxxx</a> xx xxx</p>`],
];
const ask = (down) => `(function () {
  var p = document.getElementById('p').getBoundingClientRect(), lines = [];
  for (var y = ${down / 2}; y < p.height; y += ${down}) {
    var line = '';
    for (var x = 5; x < 200; x += 10) { var e = document.elementFromPoint(p.x + x, p.y + y); e = e && e.closest('[id]'); line += e ? e.id : '.'; }
    lines.push(line);
  }
  return lines.join('|');
})()`;

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), executablePath: getPinnedExecutablePath() });
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
const measure = async (pages, down) => {
  const cases = [];
  for (const [name, body] of pages) {
    await page.setContent(`<!doctype html><style>@font-face{font-family:Ahem;src:url(data:font/ttf;base64,${AHEM})}${CSS}</style><body>${body}`);
    await page.evaluate(() => document.fonts.ready);
    cases.push({ name, body, chrome: await page.evaluate(ask(down)) });
    console.log(cases.at(-1).chrome, name);
  }
  return { ask: ask(down), cases };
};
const result = { chrome: browser.version(), css: CSS, lines: await measure(PAGES, 20), between: await measure(FINE, 2.5) };
writeFileSync(new URL('./wrapped_link_click_cases.json', import.meta.url), JSON.stringify(result, null, 1) + '\n');
await browser.close();
