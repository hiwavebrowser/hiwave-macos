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
  ['a link that holds a bold run', `<p id=p>xxxx xxx <a id=a>xxxxx <b>xxxxxx xxx xxxx</b> xxxxx</a> xx xxx</p>`],
  ['a link that starts the next line', '<p id=p>xxxx xxxx xxxx xxx <a id=a>xxxx xx</a> xx xxx</p>'],
  ['centred', `<p id=p style="text-align:center">xxxx xxx ${LINK} xx xxx</p>`],
  ['to the right', `<p id=p style="text-align:right">xxxx xxx ${LINK} xx xxx</p>`],
  ['a paragraph that is all link', `<p id=p>${LINK}</p>`],
  ['a link that keeps its line breaks', '<p id=p>xxxx <a id=a style="white-space:pre-wrap">xxx xx\nxxxx\nxx</a> xxx</p>'],
  ['after a float, a link that starts the next line', `${ENDED}<p id=p>xxxx xxxx xxxx xxx <a id=a>xxxx xx</a> xx xxx</p>`],
];
const ASK = `(function () {
  var p = document.getElementById('p').getBoundingClientRect(), lines = [];
  for (var y = 10; y < p.height; y += 20) {
    var line = '';
    for (var x = 5; x < 200; x += 10) { var e = document.elementFromPoint(p.x + x, p.y + y); e = e && e.closest('[id]'); line += e ? e.id : '.'; }
    lines.push(line);
  }
  return lines.join('|');
})()`;

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), executablePath: getPinnedExecutablePath() });
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
const cases = [];
for (const [name, body] of PAGES) {
  await page.setContent(`<!doctype html><style>@font-face{font-family:Ahem;src:url(data:font/ttf;base64,${AHEM})}${CSS}</style><body>${body}`);
  await page.evaluate(() => document.fonts.ready);
  cases.push({ name, body, chrome: await page.evaluate(ASK) });
  console.log(cases.at(-1).chrome, name);
}
writeFileSync(new URL('./wrapped_link_click_cases.json', import.meta.url), JSON.stringify({ chrome: browser.version(), css: CSS, ask: ASK, cases }, null, 1) + '\n');
await browser.close();
