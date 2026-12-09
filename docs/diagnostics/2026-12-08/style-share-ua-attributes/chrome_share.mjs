// Chrome values for STYLE-SHARE-UA-ATTRIBUTES: serve this folder on 18733, then
// PARITY_CHROME_PATH=<CfT 148.0.7778.216> node chrome_share.mjs
import { chromium } from 'playwright';
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage({ viewport: { width: 400, height: 200 }, deviceScaleFactor: 1 });
await page.goto('http://127.0.0.1:18733/page.html', { waitUntil: 'load' });
const out = await page.evaluate(() => ['l1', 'l2', 'm1', 'm2', 'p1', 'p2'].map((id) => {
  const s = getComputedStyle(document.getElementById(id));
  return `${id} cursor=${s.cursor} display=${s.display} position=${s.position}`;
}));
console.log(out.join('\n'));
console.log('chrome', browser.version());
await browser.close();
