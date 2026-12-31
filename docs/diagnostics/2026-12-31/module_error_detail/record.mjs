// What Chrome tells a page of an error in a script that came from another origin: the window's `error` and
// `unhandledrejection` events for module scripts, and for classic ones to compare. `other` is a second port, so another
// origin; it answers with `Access-Control-Allow-Origin: *` except for `/nocors/`.
//   node record.mjs > cft148.json
//   PARITY_CHROME_PATH=<Chrome for Testing 148.0.7778.216> PLAYWRIGHT_PATH=<playwright, if not installed here>
import { readFileSync } from 'node:fs';
import http from 'node:http';
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || 'playwright');

// OWN/ and OTHER/ stand for the two origins. The engine's test reads the same file.
const { hook, scripts, pages } = JSON.parse(readFileSync(new URL('./cases.json', import.meta.url), 'utf8'));

let own, other;
const serve = (isOther) => http.createServer((req, res) => {
  const path = req.url.slice(1), name = path.split('/').pop();
  const cors = path.startsWith('credentials/')
    ? { 'access-control-allow-origin': req.headers.origin || '*', 'access-control-allow-credentials': 'true' }
    : isOther && !path.startsWith('nocors/') || path.startsWith('cors/') || req.headers.origin === 'null' ? { 'access-control-allow-origin': '*' } : {};
  if (path.startsWith('to-other/')) { res.writeHead(302, { location: other + name }); return res.end(); }
  if (path.startsWith('to-own/')) { res.writeHead(302, { ...cors, location: `${own}cors/${name}` }); return res.end(); }
  if (scripts[name]) { res.writeHead(200, { 'content-type': 'text/javascript', ...cors }); return res.end(scripts[name]); }
  if (!isOther && pages[name]) {
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(`<!doctype html><html><body>${hook}${pages[name].split('OWN/').join(own).split('OTHER/').join(other)}</body></html>`);
  }
  res.writeHead(404, { 'content-type': 'text/plain', ...cors });
  res.end('not found');
}).listen(0, '127.0.0.1');
const servers = [serve(false), serve(true)];
await Promise.all(servers.map((s) => s.listening || new Promise((r) => s.once('listening', r))));
[own, other] = servers.map((s) => `http://127.0.0.1:${s.address().port}/`);
const local = (s) => s.split(own).join('OWN/').split(other).join('OTHER/');

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const out = { chrome: browser.version(), cases: {} };
for (const name of Object.keys(pages)) {
  if (name === 'framed') continue;
  const tab = await browser.newPage();
  await tab.goto(own + name);
  await tab.waitForTimeout(300);
  out.cases[name] = JSON.parse(local(JSON.stringify(await tab.evaluate(() => window.__events))));
  await tab.close();
}
console.log(JSON.stringify(out, null, 1));
await browser.close();
servers.forEach((s) => s.close());
