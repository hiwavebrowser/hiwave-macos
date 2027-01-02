// The lines Chrome for Testing writes for inline_edges_page.html. `--write` stores them in
// inline_edges_chrome.txt, where crates/rustkit-engine/src/tests/inline_edges_tests.rs reads them.
// usage: PARITY_CHROME_PATH=... node inline_edges_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const page = fs.readFileSync(new URL('inline_edges_page.html', import.meta.url), 'utf8');
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const p = await b.newPage({ viewport: { width: 800, height: 600 } });
await p.setContent(page);
const lines = `# Chrome ${b.version()}\n${await p.evaluate(() => document.getElementById('o').textContent)}\n`;
await b.close();
console.log(lines);
if (process.argv.includes('--write')) fs.writeFileSync(new URL('inline_edges_chrome.txt', import.meta.url), lines);
