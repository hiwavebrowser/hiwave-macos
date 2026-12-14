import { chromium } from 'playwright';
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH });
console.log('chrome ' + browser.version());
const page = await browser.newPage({ viewport: { width: 400, height: 200 } });
const cases = {
 colour: { css: 'body{margin:0} .z1{color:rgb(10,20,30)} .alt .z1{color:rgb(200,0,0)} .alt .z2{background-color:rgb(0,0,200)} .z3{width:40px}',
   js: "var r=document.documentElement; r.classList.add('alt'); var a=document.getElementById('a'), b=document.getElementById('b'), s=document.getElementById('s'); [a.offsetHeight, a.offsetWidth, b.getBoundingClientRect().width, s.offsetWidth, getComputedStyle(a).color, getComputedStyle(b).backgroundColor, getComputedStyle(s).color].join()" },
 width: { css: 'body{margin:0} .z1{color:rgb(10,20,30)} .alt .z1{color:rgb(200,0,0)} .alt .z3{width:80px}',
   js: "document.documentElement.classList.add('alt'); var s=document.getElementById('s'); [s.offsetWidth, getComputedStyle(s).color].join()" },
 body: { css: 'body{margin:0} .z1{color:rgb(10,20,30)} .dark .z1{color:rgb(0,128,0)}',
   js: "document.body.classList.add('dark'); var a=document.getElementById('a'); [a.offsetHeight, getComputedStyle(a).color].join()" },
 attr: { css: 'body{margin:0} .z1{color:rgb(10,20,30)} .alt .z1{color:rgb(200,0,0)} html[class*=al] #a{padding-left:5px}',
   js: "document.documentElement.classList.add('alt'); var a=document.getElementById('a'); [a.offsetWidth, a.getBoundingClientRect().width, getComputedStyle(a).paddingLeft].join()" },
};
const body = "<div id=a class=z1 style='width:100px'>one <b id=b class=z2>two</b></div><span class='z1 z3' id=s style='display:inline-block'>three</span>";
for (const [k, c] of Object.entries(cases)) {
  await page.setContent('<html><head><style>' + c.css + '</style></head><body>' + body + '</body></html>');
  console.log(k + ': ' + await page.evaluate(c.js));
}
await browser.close();
