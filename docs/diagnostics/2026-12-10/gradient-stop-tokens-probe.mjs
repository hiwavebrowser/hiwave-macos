import puppeteer from 'puppeteer-core';
const b = await puppeteer.launch({executablePath:'<path to Chrome for Testing 148.0.7778.216>',headless:true,args:['--no-sandbox','--disable-gpu','--disable-extensions'],userDataDir:'<temp profile dir>'});
const pg = await b.newPage();
await pg.goto('file://<path>/gradient-stop-tokens-probe.html');
console.log(await b.version());
console.log(await pg.$eval('#o', e=>e.textContent));
await b.close();
