// The lines Chrome for Testing writes for css_grouping_rules_page.html. `--write` stores them in
// css_grouping_rules_chrome.txt, where crates/rustkit-engine/src/tests/css_grouping_rules_tests.rs reads them.
// usage: PARITY_CHROME_PATH=... node css_grouping_rules_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const page = fs.readFileSync(new URL('css_grouping_rules_page.html', import.meta.url), 'utf8');
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const p = await b.newPage({ viewport: { width: 800, height: 600 } });
await p.route('http://probe.test/**', (r) => r.fulfill({ contentType: 'text/html; charset=utf-8', body: page }));
await p.goto('http://probe.test/page');
const lines = `# Chrome ${b.version()}\n${await p.evaluate(() => document.getElementById('o').textContent)}\n`;
await b.close();
console.log(lines);
if (process.argv.includes('--write')) fs.writeFileSync(new URL('css_grouping_rules_chrome.txt', import.meta.url), lines);
