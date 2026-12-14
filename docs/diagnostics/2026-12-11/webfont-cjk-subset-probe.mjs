// Chrome for Testing 148.0.7778.216 widths for unicode_range_web_font_tests::cjk_only_text_stays_in_the_subset_that_covers_it.
// Run from the repo root: CHROME_148=<chrome> node docs/diagnostics/2026-12-11/webfont-cjk-subset-probe.mjs
// Result: p1_400 "80.00 120.00 100.00", p1_700 "80.00 120.00 100.00", p2_400 "80.00 120.00 100.00", p2_700 "53.36 120.00 86.69" (XXXX, CJK only, mixed).
import puppeteer from 'puppeteer-core';
import os from 'os'; import fs from 'fs'; import path from 'path';
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cft_cjk'));
const b = await puppeteer.launch({executablePath:process.env.CHROME_148,headless:true,userDataDir:dir,args:['--no-sandbox','--disable-gpu','--disable-extensions']});
const p = await b.newPage();
const cjk = fs.readFileSync('crates/rustkit-text/tests/fixtures/CjkSquare.ttf').toString('base64');
const ahem = fs.readFileSync('crates/rustkit-text/tests/fixtures/Ahem.ttf').toString('base64');
const L = 'U+0000-00FF', C = 'U+4E00-9FFF';
const page = (cjk700) => `<!doctype html><style>
@font-face{font-family:S;font-weight:400;src:url(data:font/ttf;base64,${cjk});unicode-range:${C}}
@font-face{font-family:S;font-weight:400;src:url(data:font/ttf;base64,${ahem});unicode-range:${L}}
${cjk700 ? '@font-face{font-family:S;font-weight:700;src:url(data:font/ttf;base64,'+cjk+');unicode-range:'+C+'}' : ''}
body{margin:20px;font:20px/20px S,Helvetica} p{margin:0;white-space:pre;display:inline-block}</style>
<p id=a>XXXX</p><br><p id=b>\u6F22\u5B57\u6F22\u5B57</p><br><p id=c>XX\u6F22\u5B57</p>`;
const out = {};
for (const [name, c7] of [['p1', false], ['p2', true]]) {
  await p.setContent(page(c7));
  await p.evaluate(() => document.fonts.ready);
  for (const w of [400, 700]) {
    out[name + '_' + w] = await p.evaluate((w) => { document.body.style.fontWeight = w; return ['a','b','c'].map(i => document.getElementById(i).getBoundingClientRect().width.toFixed(2)).join(' '); }, w);
  }
}
console.log(JSON.stringify(out, null, 1));
await b.close();
