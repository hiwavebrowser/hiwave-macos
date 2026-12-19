// Chrome value for a component connecting (#2950): serve this folder on 18734, then
// PARITY_CHROME_PATH=<CfT 148.0.7778.216> node chrome_connect.mjs
import { chromium } from 'playwright';
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage({ viewport: { width: 400, height: 200 }, deviceScaleFactor: 1 });
await page.goto('http://127.0.0.1:18734/page-connect.html', { waitUntil: 'load' });
const out = await page.evaluate(() => {
  var m = document.getElementById('m'); m.style.width = '20px'; m.offsetWidth;
  var h = document.getElementById('h'); var r = h.attachShadow({mode: 'open'});
  var s = new CSSStyleSheet(); s.replaceSync(':host{display:block;width:120px} p{margin:0;height:9px}');
  r.adoptedStyleSheets = [s]; var p = document.createElement('p'); p.textContent = 'x'; r.appendChild(p);
  return h.offsetWidth + ',' + h.offsetHeight + ',' + h.nextElementSibling.offsetTop;
});
console.log('page-connect.html', out);
console.log('chrome', browser.version());
await browser.close();
