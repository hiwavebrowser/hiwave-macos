// crossorigin_probe.mjs <out.json>: SCRIPT-CROSSORIGIN-MODE in the pinned Chrome (PARITY_CHROME_PATH), headless.
// A page on one loopback port loads classic scripts from another port (another origin): with `crossorigin` and
// an Access-Control-Allow-Origin, with `crossorigin` and none, without `crossorigin`, and two inserted by script
// with `crossorigin` (allowed and not). Each script sets a flag and throws; the page records which ran, what window.onerror was
// told (message only: "Script error." when muted), which element fired `error`, and each request's
// Sec-Fetch-Mode and Origin.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const seen = {};
function listen(handler) {
  return new Promise((resolve) => { const s = http.createServer(handler); s.listen(0, '127.0.0.1', () => resolve(s)); });
}
const other = await listen((req, res) => {
  const path = req.url.split('?')[0];
  seen[path] = { mode: req.headers['sec-fetch-mode'] || '-', origin: req.headers['origin'] || '-' };
  const name = path.replace(/\W/g, '_');
  const headers = { 'content-type': 'text/javascript' };
  if (path.includes('allowed')) headers['access-control-allow-origin'] = '*';
  res.writeHead(200, headers);
  res.end(`window.ran = (window.ran || []).concat(${JSON.stringify(path)}); throw new Error("thrown in ${name}");`);
});
const B = `http://127.0.0.1:${other.address().port}`;
const page = await listen((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(`<!doctype html><script>
window.errors = []; window.elementErrors = [];
window.onerror = function (msg) { window.errors.push(String(msg)); };
document.addEventListener('error', function (e) { if (e.target && e.target.src) window.elementErrors.push(new URL(e.target.src).pathname); }, true);
</script>
<script src="${B}/co-allowed.js" crossorigin></script>
<script src="${B}/co-denied.js" crossorigin></script>
<script src="${B}/plain.js"></script>
<script>var s = document.createElement('script'); s.crossOrigin = 'anonymous'; s.src = '${B}/inserted-co-denied.js'; document.head.appendChild(s);
var t = document.createElement('script'); t.crossOrigin = 'anonymous'; t.src = '${B}/inserted-co-allowed.js'; document.head.appendChild(t);</script>`);
});
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await browser.newPage();
await p.goto(`http://127.0.0.1:${page.address().port}/`, { waitUntil: 'load' });
await p.waitForTimeout(1500);
const result = await p.evaluate(() => ({ ran: window.ran || [], errors: window.errors, elementErrors: window.elementErrors }));
result.requests = seen;
result.chrome = browser.version();
await browser.close();
other.close(); page.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
