// Chrome side of boa-shipped-builtins-cases.json: node boa-shipped-builtins-probe.mjs > boa-shipped-builtins-cft148.json
// CHROME_148 names the pinned Chrome for Testing 148.0.7778.216 binary; puppeteer-core is resolved from the cwd.
import puppeteer from 'puppeteer-core';
import fs from 'fs'; import os from 'os'; import path from 'path';
const cases = JSON.parse(fs.readFileSync(new URL('./boa-shipped-builtins-cases.json', import.meta.url), 'utf8'));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cft_shipped'));
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, headless: true, userDataDir: dir, args: ['--no-sandbox', '--disable-gpu', '--disable-extensions'] });
const p = await b.newPage(); await p.setContent('<!doctype html>');
const out = {};
for (const [name, c] of Object.entries(cases)) {
  await p.evaluate(`delete globalThis.__r; (function () { ${c.setup} })(); `).catch(() => {});
  await p.evaluate(() => new Promise(r => setTimeout(r, 30)));
  out[name] = await p.evaluate(`(function () { ${c.read} })()`);
}
console.log(JSON.stringify(out, null, 1));
await b.close();
