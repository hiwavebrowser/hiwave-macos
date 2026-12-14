import puppeteer from 'puppeteer-core';
import os from 'os'; import fs from 'fs'; import path from 'path';
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cft_chk'));
const b = await puppeteer.launch({executablePath:process.env.CHROME_148,headless:true,userDataDir:dir,args:['--no-sandbox','--disable-gpu','--disable-extensions']});
const p = await b.newPage();
const C='color:rgb(8,8,8)';
const cases = JSON.parse(fs.readFileSync('checked_cases.json','utf8'));
const out={};
for (const c of cases) {
  await p.setContent(`<!doctype html><style>${c.css}</style>${c.html}`);
  out[c.name] = await p.evaluate((steps,tgt)=>{ const el=document.getElementById(tgt); const r=[getComputedStyle(el).color]; for(const s of steps){ new Function(s)(); r.push(getComputedStyle(el).color);} return r.map(x=>x==='rgb(8, 8, 8)'?'on':x==='rgb(0, 0, 0)'?'off':x).join(' ');},c.steps,c.target);
}
console.log(JSON.stringify(out,null,1));
await b.close();
