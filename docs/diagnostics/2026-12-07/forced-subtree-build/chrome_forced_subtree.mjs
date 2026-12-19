// Chrome values for FORCED-SUBTREE-BUILD: serve this folder on 18732, then
// PARITY_CHROME_PATH=<CfT 148.0.7778.216> node chrome_forced_subtree.mjs
import { chromium } from 'playwright';
import fs from 'fs';
const script = fs.readFileSync(new URL('./script.js', import.meta.url), 'utf8');
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
for (const [name, root] of [['page-light.html', 'document'], ['page-shadow.html', "document.getElementById('host').shadowRoot"]]) {
  const page = await browser.newPage({ viewport: { width: 400, height: 200 }, deviceScaleFactor: 1 });
  await page.goto('http://127.0.0.1:18732/' + name, { waitUntil: 'load' });
  const out = await page.evaluate(`(function(){ var ROOT = ${root}; ${script}; return window.__w; })()`);
  console.log(name, JSON.stringify(out));
  await page.close();
}
console.log('chrome', browser.version());
await browser.close();
