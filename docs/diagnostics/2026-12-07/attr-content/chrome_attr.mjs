import { chromium } from 'playwright';
import fs from 'fs';
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage({ viewport: { width: 400, height: 200 }, deviceScaleFactor: 1 });
await page.setContent(fs.readFileSync(process.argv[2], 'utf8'));
await page.waitForTimeout(500);
const out = await page.evaluate(() => {
  const r = {};
  for (const d of document.querySelectorAll('div')) {
    const rg = document.createRange(); rg.selectNodeContents(d);
    r[d.id] = { text: d.innerText, before: getComputedStyle(d, '::before').content, after: getComputedStyle(d, '::after').content };
  }
  return r;
});
console.log(JSON.stringify(out, null, 1));
await page.screenshot({ path: process.argv[3] });
await browser.close();
