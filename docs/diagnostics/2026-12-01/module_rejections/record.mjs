// Chrome's answer for page.html (#1572 retention checks): the page's own log of `unhandledrejection`
// and `error` events, and what reaches Chrome's console as errors, 1.5 s after load.
//   node record.mjs > cft148.json    PARITY_CHROME_PATH=<Chrome for Testing 148.0.7778.216>
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || 'playwright');
const here = path.dirname(new URL(import.meta.url).pathname);
const page = fs.readFileSync(path.join(here, 'page.html'));
const server = http.createServer((req, res) => {
  if (req.url === '/' || req.url === '/page.html') { res.writeHead(200, { 'content-type': 'text/html' }); res.end(page); }
  else { res.writeHead(404, { 'content-type': 'text/plain' }); res.end('not found'); }
}).listen(0, '127.0.0.1');
await new Promise((r) => server.once('listening', r));
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const tab = await browser.newPage();
const consoleErrors = [];
const pageErrors = [];
tab.on('console', (m) => { if (m.type() === 'error') consoleErrors.push(m.text().replace(/127\.0\.0\.1:\d+/g, 'HOST')); });
tab.on('pageerror', (e) => pageErrors.push(String(e.message).replace(/127\.0\.0\.1:\d+/g, 'HOST')));
await tab.goto(`http://127.0.0.1:${server.address().port}/`);
await tab.waitForTimeout(1500);
const log = await tab.evaluate(() => window.__log.slice());
const out = { chrome: browser.version(), log, sortedLog: log.slice().sort(), consoleErrors, pageErrors };
console.log(JSON.stringify(out, null, 2));
await browser.close();
server.close();
