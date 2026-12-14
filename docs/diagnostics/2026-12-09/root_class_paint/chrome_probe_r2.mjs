import { chromium } from 'playwright';
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH });
console.log('chrome ' + browser.version());
const page = await browser.newPage({ viewport: { width: 400, height: 200 } });
const body = "<div id=a class=z1 style='width:100px'>one <b id=b class=z2>two</b></div><span class='z1 z3' id=s style='display:inline-block'>three</span>";
const cases = {
 mixed: { css: 'body{margin:0} .alt{color:rgb(200,0,0)} .z3{width:40px} .wide{width:90px}',
   js: ["document.getElementById('s').className = 'z1 z3 alt wide'", "var s=document.getElementById('s'); [s.offsetWidth, getComputedStyle(s).color].join()"] },
 attr: { css: 'body{margin:0} .alt{color:rgb(200,0,0)} #s::before{content:attr(class)}',
   js: ["window.__w0 = document.getElementById('s').offsetWidth; document.getElementById('s').classList.add('alt'); window.__w1 = document.getElementById('s').offsetWidth", "[__w0, __w1, document.getElementById('s').offsetWidth].join()"] },
};
for (const [k, c] of Object.entries(cases)) {
  await page.setContent('<html><head><style>' + c.css + '</style></head><body>' + body + '</body></html>');
  await page.evaluate(c.js[0]);
  await page.evaluate('new Promise(r => requestAnimationFrame(() => r()))');
  console.log(k + ': ' + await page.evaluate(c.js[1]));
}
await browser.close();
