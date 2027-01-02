// The lines Chrome for Testing writes for empty_inline_page.html. `--write` stores them in
// empty_inline_chrome.txt, where crates/rustkit-engine/src/tests/empty_inline_tests.rs reads them.
// usage: PARITY_CHROME_PATH=... node empty_inline_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const page = fs.readFileSync(new URL('empty_inline_page.html', import.meta.url), 'utf8');
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const p = await b.newPage({ viewport: { width: 800, height: 600 } });
await p.route('http://probe.test/**', (r) => r.fulfill({ contentType: 'text/html; charset=utf-8', body: page }));
await p.goto('http://probe.test/page');
await p.waitForFunction(() => window.done);
const lines = `# Chrome ${b.version()}\n${await p.evaluate(() => document.getElementById('o').textContent)}\n`;
await b.close();
console.log(lines);
if (process.argv.includes('--write')) fs.writeFileSync(new URL('empty_inline_chrome.txt', import.meta.url), lines);
