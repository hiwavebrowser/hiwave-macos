// What Chrome answers for page.html + probe.js served on http://a.test/, and which font URLs it asked for.
//   node chrome.mjs <dir with node_modules/playwright> <ahem.ttf> <out.json> [<page> [<probe> | -]]
// The page is page.html and the probe probe.js unless named; `-` is no probe: the page's own script writes the log.
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(process.argv[2] + '/');
const { chromium } = require('playwright');
const font = readFileSync(process.argv[3]);
const page_html = readFileSync(join(here, process.argv[5] || 'page.html'), 'utf8');
const probe = process.argv[6] === '-' ? null : readFileSync(join(here, process.argv[6] || 'probe.js'), 'utf8');
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage();
const requests = [];
await page.route('http://a.test/**', (route) => {
  const url = new URL(route.request().url());
  const path = url.pathname + url.search;
  if (url.pathname === '/') return route.fulfill({ status: 200, contentType: 'text/html', body: page_html });
  requests.push(path);
  if (url.pathname === '/ahem.ttf') return route.fulfill({ status: 200, contentType: 'font/ttf', body: font });
  return route.fulfill({ status: 404, contentType: 'text/plain', body: 'no' });
});
await page.goto('http://a.test/');
await page.waitForTimeout(300);
const before = requests.slice();
if (probe) await page.evaluate(probe);
await page.waitForFunction('window.fontDone === true', null, { timeout: 30000 });
const log = await page.evaluate('window.fontLog');
const chrome = browser.version();
await browser.close();
writeFileSync(process.argv[4], JSON.stringify({ chrome, requests_before_the_probe: before, requests, log }, null, 1) + '\n');
console.log(chrome); console.log('before the probe:', JSON.stringify(before)); for (const l of log) console.log(l); console.log('requests:', JSON.stringify(requests));
