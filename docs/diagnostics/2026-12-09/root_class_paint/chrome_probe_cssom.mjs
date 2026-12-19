import { chromium } from 'playwright';
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH });
const page = await browser.newPage({ viewport: { width: 400, height: 200 } });
await page.setContent("<html><head><style>body{margin:0} .z1{color:rgb(10,20,30)} .alt .z3{color:rgb(200,0,0)}</style></head><body><div id=a class=z1 style='width:100px'>one <b id=b class=z2>two</b></div><span class='z1 z3' id=s style='display:inline-block'>three</span></body></html>");
console.log(browser.version(), await page.evaluate("document.styleSheets[0].cssRules[2].style.width = '80px'; var w0=document.getElementById('s').offsetWidth; document.documentElement.classList.add('alt'); w0+','+document.getElementById('s').offsetWidth"));
await browser.close();
