// Chrome's answers for DOM-NODE-TABLE's behaviour guards
// (crates/rustkit-bindings/src/node_table_release_tests.rs), with a full
// collection (gc(), --js-flags=--expose-gc) where the tests force one.
// Usage: PARITY_CHROME_PATH=<Chrome for Testing 148.0.7778.216> node node_table_release_log.mjs
import { chromium } from 'playwright';

const WANT = '148.0.7778.216';
if (!process.env.PARITY_CHROME_PATH) {
  console.error('PARITY_CHROME_PATH must name Chrome for Testing ' + WANT);
  process.exit(2);
}
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, args: ['--js-flags=--expose-gc'] });
if (browser.version() !== WANT) {
  console.error('expected Chrome ' + WANT + ', got ' + browser.version());
  await browser.close();
  process.exit(2);
}
console.log('chrome ' + browser.version());
async function fresh() {
  const page = await browser.newPage();
  await page.setContent('<html><body><ul id=l></ul></body></html>');
  return page;
}
let page = await fresh();
await page.evaluate(() => {
  var l = document.getElementById('l'); l.innerHTML = '<li id=a><b>kept</b> text</li><li>other</li>';
  window.held = l.firstChild; l.innerHTML = '';
});
await page.evaluate(() => { gc(); gc(); });
console.log('held ' + await page.evaluate(() => {
  var l = document.getElementById('l'); var t = held.textContent + '|' + held.firstChild.tagName;
  l.appendChild(held); return t + '|' + l.children.length + '|' + (document.getElementById('a') === held);
}));
page = await fresh();
await page.evaluate(() => {
  var l = document.getElementById('l'); l.innerHTML = '<li><button>go</button></li>';
  var btn = l.querySelector('button'); window.clicks = 0;
  btn.addEventListener('click', function () { clicks++; }); btn.mark = 'm';
  btn = null; window.detached = l; l.remove();
});
await page.evaluate(() => { gc(); gc(); });
console.log('detached ' + await page.evaluate(() => {
  document.body.appendChild(detached); var b2 = detached.querySelector('button');
  b2.click(); return clicks + '|' + b2.mark;
}));
page = await fresh();
await page.evaluate(() => { document.getElementById('l').note = 'n'; });
await page.evaluate(() => { gc(); gc(); });
console.log('connected ' + await page.evaluate(() => String(document.getElementById('l').note)));
await browser.close();
