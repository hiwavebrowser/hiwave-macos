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
  ['a link that holds a bold run', `<p id=p>xxxx xxx <a id=a>xxxxx xxxxxx <b>xxx</b> xxxx xxxxx</a> xx xxx</p>`],
  ['a link that starts the next line', '<p id=p>xxxx xxxx xxxx xxx <a id=a>xxxx xx</a> xx xxx</p>'],
  ['centred', `<p id=p style="text-align:center">${LINK}</p>`],
  ['to the right', `<p id=p style="text-align:right">${LINK}</p>`],
  ['right to left', `<p id=p dir=rtl style="text-align:right">${LINK}</p>`],
  ['a paragraph that is all link', `<p id=p>${LINK}</p>`],
  ['a link that keeps its line breaks', '<p id=p><a id=a style="white-space:pre-wrap">xxxxx xxx\nxxxx\nxx</a> xxx</p>'],
  ['a link, then text that wraps', '<p id=p>xxxx <a id=a>xxx</a> xxxxx xxxxxx xxx xxxx xxxxx</p>'],
  ['a wrapped link, then text that wraps', `<p id=p>xxxx xxx ${LINK} xx xxxxxx xxxxxxx xx xxx</p>`],
  ['an inline-block link', '<p id=p>xxxx <a id=a style="display:inline-block;width:100px;padding:0 10px">xxxxx xxx xxxx</a> xx</p>'],
  ['a wrapped link with padding', `<p id=p>xxxx xx <a id=a style="padding:0 10px">xxxxx xxxxxx xxx xxxx xxxxx</a> xx xxx</p>`],
  ['a wrapped link with a picture in it', '<p id=p>xxxx xxx <a id=a>xxxxx xxxxxx xxx <b style="display:inline-block;vertical-align:top;width:40px;height:20px"></b> xxxxx</a> xx</p>'],
  ['after a float, a link that starts the next line', `${ENDED}<p id=p>xxxx xxxx xxxx xxx <a id=a>xxxx xx</a> xx xxx</p>`],
];
// Our lines are elsewhere than Chrome's here, so the hits are too; the last word says why.
// What holds in both is MATCH.
const MOVES = 'only a left-aligned, left-to-right line splits an inline that starts mid-line';
const SPACE = 'a space at the end of a line keeps its width when an inline ends after it';
const LEAD = 'a word after the space an inline begins with stays on a line too short for it';
const ELSEWHERE = [
  ['centred, words before the link', `<p id=p style="text-align:center">xxxx xxx ${LINK} xx xxx</p>`, MOVES],
  ['to the right, words before the link', `<p id=p style="text-align:right">xxxx xxx ${LINK} xx xxx</p>`, MOVES],
  ['right to left, words before the link', `<p id=p dir=rtl>xxxx xxx ${LINK} xx xxx</p>`, 'lines of a right-to-left block start at the left'],
  ['a link that keeps its line breaks, words before it', '<p id=p>xxxx <a id=a style="white-space:pre-wrap">xxx xx\nxxxx\nxx</a> xxx</p>', 'lines after a kept line break start where the link does'],
  ['a link with a space before its bold run', `<p id=p>xxxx xxx <a id=a>xxxxx <b>xxxxxx xxx xxxx</b> xxxxx</a> xx xxx</p>`, SPACE],
  ['a link with a space before a bold run on the next line', '<p id=p>xxxx xxxx xxx <a id=a>xx <b>xxxx xx</b></a> xxx</p>', SPACE],
  ['a link whose bold run begins with a space', `<p id=p>xxxx xxx <a id=a>xxxxx<b> xxxxxx xxx xxxx</b> xxxxx</a> xx xxx</p>`, LEAD],
  ['a link whose bold run begins with a space and starts the next line', '<p id=p>xxxx xxxx xxx <a id=a>xx<b> xxxx xx</b></a> xxx</p>', LEAD],
];
// Also between the lines: a point every 2.5px down. Only where Ahem's real height is known (macOS).
// One with a last word is a known gap, for that reason.
const FINE = [
  ['a low picture in a wrapped link', '<p id=p>xxxx xxx <a id=a>xxxxx xxxxxx xxx <b id=b style="display:inline-block;width:40px;height:10px"></b> xxxxx</a> xx</p>', 'a picture in a link that starts mid-line sits at the top of the letters, not on the baseline'],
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

// A click lands where the letters are, wherever a line is placed: every letter (its middle and near its top and
// bottom) and every point of a <b> with a size of its own hit their element; a point in the middle of a line with
// neither hits no link, unless padding is there. The strip above and below a <b> is the link's. Lists what is not so.
const MATCH = `(function () {
  var id = function (e) { e = e && e.closest('[id]'); return e ? e.id : '.'; }, at = function (x, y) { return document.elementFromPoint(x, y); };
  var p = document.getElementById('p'), box = p.getBoundingClientRect(), wrong = [], drawn = [], rows = [], letters = 0;
  (function walk(n) {
    for (var c = n.firstChild; c; c = c.nextSibling) {
      if (c.nodeType === 1) {
        if (getComputedStyle(c).display === 'inline-block' && !c.firstChild) {
          var b = c.getBoundingClientRect(); drawn.push({ left: b.left, right: b.right, top: b.top - 10, bottom: b.bottom + 10 });
          for (var i = 0; i < 9; i++) {
            var bx = b.left + b.width * (i % 3 + 0.5) / 3, by = b.top + b.height * (Math.floor(i / 3) + 0.5) / 3;
            if (id(at(bx, by)) !== id(c)) wrong.push('picture ' + Math.round(b.left - box.left) + ',' + Math.round(b.top - box.top) + ' ' + b.width + 'x' + b.height + ' at ' + Math.round(by - box.top) + ' hits ' + id(at(bx, by)));
          }
        }
        walk(c);
      } else if (c.nodeType === 3) {
        for (var k = 0; k < c.data.length; k++) {
          var range = document.createRange(); range.setStart(c, k); range.setEnd(c, k + 1);
          var r = range.getClientRects()[0];
          if (!r || r.width <= 0) continue;
          drawn.push(r);
          if (c.data[k] !== 'x') continue;
          letters++; if (rows.indexOf((r.top + r.bottom) / 2) < 0) rows.push((r.top + r.bottom) / 2);
          for (var part = 0.1; part < 1; part += 0.4) {
            var x = (r.left + r.right) / 2, y = r.top + r.height * part;
            if (id(at(x, y)) !== id(n)) wrong.push('letter ' + Math.round(x - box.left) + ',' + Math.round(y - box.top) + ' of ' + id(n) + ' hits ' + id(at(x, y)));
          }
        }
      }
    }
  })(p);
  var padded = p.querySelector('[style*=padding]');
  rows.forEach(function (y) {
    for (var x = box.left + 2.5; x < box.right && !padded; x += 5) {
      if (!drawn.some(function (r) { return r.left <= x && x < r.right && r.top <= y && y < r.bottom; }) && id(at(x, y)) !== 'p') {
        wrong.push('nothing drawn ' + Math.round(x - box.left) + ',' + Math.round(y - box.top) + ' hits ' + id(at(x, y)));
      }
    }
  });
  return letters + ' letters' + wrong.map(function (w) { return '; ' + w; }).join('');
})()`;

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), executablePath: getPinnedExecutablePath() });
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
const measure = async (pages, down) => {
  const cases = [];
  for (const [name, body, why] of pages) {
    await page.setContent(`<!doctype html><style>@font-face{font-family:Ahem;src:url(data:font/ttf;base64,${AHEM})}${CSS}</style><body>${body}`);
    await page.evaluate(() => document.fonts.ready);
    cases.push({ name, body, why, chrome: await page.evaluate(ask(down)), match: await page.evaluate(MATCH) });
    console.log(cases.at(-1).chrome.slice(0, 90), name, '|', cases.at(-1).match);
  }
  return { ask: ask(down), cases };
};
const result = { chrome: browser.version(), css: CSS, match: MATCH, lines: await measure(PAGES, 20), elsewhere: await measure(ELSEWHERE, 20), between: await measure(FINE, 2.5) };
writeFileSync(new URL('./wrapped_link_click_cases.json', import.meta.url), JSON.stringify(result, null, 1) + '\n');
await browser.close();
