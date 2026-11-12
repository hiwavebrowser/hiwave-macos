import puppeteer from "puppeteer-core";
import fs from "fs";
import { pathToFileURL } from "url";
const [exe,page,out]=process.argv.slice(2);
const b = await puppeteer.launch({executablePath:exe,headless:true,args:["--no-sandbox","--disable-gpu"]});
const p = await b.newPage(); await p.goto(pathToFileURL(page).href);
const t = await p.$eval("#out",e=>e.textContent); fs.writeFileSync(out, JSON.stringify(JSON.parse(t),null,1)); console.log(await b.version());
await b.close();
