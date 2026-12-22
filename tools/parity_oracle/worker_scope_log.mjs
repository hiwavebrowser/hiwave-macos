// What a dedicated worker's global scope answers in Chrome for Testing 148, for each expression of
// docs/diagnostics/2026-12-21/worker_scope_cases.json; the bindings' test runs the same ones.
//   PARITY_CHROME_PATH=... node worker_scope_log.mjs > ../../docs/diagnostics/2026-12-21/worker_scope_cft148.json
import http from 'node:http';
import { readFileSync } from 'node:fs';
import { chromium } from 'playwright';
const cases = JSON.parse(readFileSync(new URL('../../docs/diagnostics/2026-12-21/worker_scope_cases.json', import.meta.url)));
const worker = "onmessage = function (e) { var v; try { v = String((0, eval)('(' + e.data + ')')); } catch (x) { v = 'threw ' + x.name; } postMessage(v); };";
const server = http.createServer((q, r) => {
  r.setHeader('Content-Type', q.url === '/w.js' ? 'text/javascript' : 'text/html');
  r.end(q.url === '/w.js' ? worker : '<!doctype html>');
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const page = await browser.newPage();
const origin = `http://127.0.0.1:${server.address().port}`;
await page.goto(origin + '/');
const out = await page.evaluate(async (cases) => {
  const out = {}, w = new Worker('/w.js');
  for (const [name, code] of Object.entries(cases)) {
    out[name] = await new Promise((r) => { w.onmessage = (e) => r(e.data); w.postMessage(code); });
  }
  return out;
}, cases);
for (const k of Object.keys(out)) out[k] = out[k].replaceAll(origin, 'http://a.test');
console.log(JSON.stringify(out, null, 1));
console.error(browser.version());
await browser.close(); server.close(); server.closeAllConnections();
