// The lines Chrome for Testing writes for blob_modules_page.html. `--write` stores them in blob_modules_chrome.txt,
// where crates/rustkit-engine/src/tests/blob_module_tests.rs reads them.
// usage: PARITY_CHROME_PATH=... node blob_modules_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const page = fs.readFileSync(new URL('blob_modules_page.html', import.meta.url), 'utf8');
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const p = await b.newPage();
await p.route('http://probe.test/**', (r) => r.fulfill(r.request().url().endsWith('/dep.js')
  ? { contentType: 'text/javascript', body: 'export const v = "dep";' }
  : { contentType: 'text/html; charset=utf-8', body: page }));
await p.goto('http://probe.test/page');
await p.waitForFunction(() => window.done);
const lines = `# Chrome ${b.version()}\n${await p.evaluate(() => document.getElementById('o').textContent)}\n`;
await b.close();
console.log(lines);
if (process.argv.includes('--write')) fs.writeFileSync(new URL('blob_modules_chrome.txt', import.meta.url), lines);
