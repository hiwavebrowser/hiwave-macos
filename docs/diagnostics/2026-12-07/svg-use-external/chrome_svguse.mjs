import { chromium } from 'playwright';
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage({ viewport: { width: 100, height: 200 }, deviceScaleFactor: 1 });
await page.goto('http://127.0.0.1:18731/page.html', { waitUntil: 'load' });
await page.waitForTimeout(1000);
const out = await page.evaluate(async () => {
  const r = {};
  for (const s of document.querySelectorAll('svg')) { const b = s.getBoundingClientRect(); r[s.id] = [b.x, b.y, b.width, b.height]; }
  return r;
});
const png = await page.screenshot({ fullPage: true });
const fs = await import('fs');
fs.writeFileSync(process.argv[2], png);
console.log(JSON.stringify(out));
await browser.close();
