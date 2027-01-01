// What a page and its same-origin iframes read in the oracle's Chrome. One case is a page, its frames' documents
// and an expression polled until `done()`; the engine tests replay the same file. A document is its markup, or
// `{ status, type, headers, body }`, with a list for a header sent several times.
// `again`: what a request that names the document's `ETag` is answered (a 304).
// `pause`: how long the page waits before each `run` (ms).
// `path`: where the page is, when not at `/`. `referers`: what is seen of a request includes its `Referer`.
// usage: node tools/parity_oracle/frame_page_log.mjs <cases.json> [--write]
import { chromium } from 'playwright';
import { createServer } from 'http';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const file = process.argv[2];
const cases = JSON.parse(readFileSync(file, 'utf8'));
let routes = {}, referers = false;
const seen = [];
const server = createServer(async (req, res) => {
  let sent = '';
  if (req.method === 'POST') for await (const chunk of req) sent += chunk;
  let r = routes[req.url];
  if (r && r.again && req.headers['if-none-match']) r = r.again;
  if (r === undefined) { res.writeHead(404); return res.end(); }
  const whole = r.body !== undefined || r.headers || r.status ? r : {};
  const [type, body] = whole === r ? [r.type || 'text/html', r.body || ''] : Array.isArray(r) ? r : [/\.js$/.test(req.url) ? 'text/javascript' : /\.css$/.test(req.url) ? 'text/css' : 'text/html', r];
  seen.push(`${req.method} ${req.url}` + (sent ? ` ${sent}` : '') + (referers ? ` from ${req.headers.referer || 'nobody'}` : ''));
  res.writeHead(whole.status || 200, { ...(type && { 'content-type': type }), ...whole.headers });
  res.end(body.startsWith('hex:') ? Buffer.from(body.slice(4), 'hex') : body.replaceAll('XORIGIN', `http://127.0.0.1:${other.address().port}`));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
// A second origin with the same routes: `XORIGIN` in a body.
const other = createServer((req, res) => server.emit('request', req, res));
await new Promise((r) => other.listen(0, '127.0.0.1', r));
const browser = await chromium.launch(getDeterministicLaunchOptions());
cases.chrome = browser.version();
for (const c of cases.cases) {
  routes = { ...(cases.routes || {}), ...(c.routes || {}), [c.path || '/']: c.page };
  referers = !!c.referers;
  const context = await browser.newContext({ viewport: { width: 800, height: 600 } });
  // Cookies as a response sets them, for what a script may not.
  for (const text of c.cookies || []) {
    const [pair, ...attributes] = text.split('; ');
    const at = pair.indexOf('=');
    await context.addCookies([{ name: pair.slice(0, at), value: pair.slice(at + 1), domain: '127.0.0.1', path: '/', httpOnly: attributes.includes('HttpOnly'), sameSite: attributes.find((a) => a.startsWith('SameSite='))?.slice(9) }]);
  }
  const page = await context.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}${c.path || '/'}`, { waitUntil: 'load' });
  // One script, or several with the page's reaction in between.
  for (const run of [c.run || []].flat()) { await page.waitForTimeout(c.pause || 150); await page.evaluate(run); }
  await page.waitForTimeout(c.wait || 250);
  c.expect = await page.evaluate(c.read).then((x) => String(x).replaceAll(String(server.address().port), 'PORT').replaceAll(String(other.address().port), 'XPORT'), (e) => 'threw ' + String(e).split('\n')[0]);
  if (c.seen) c.seen = seen.filter((r) => !r.includes('favicon')).map((r) => r.replaceAll(String(server.address().port), 'PORT'));
  seen.length = 0;
  console.log(c.name, '=>', c.expect, c.seen || '');
  await context.close();
}
await browser.close();
server.close();
other.close();
if (process.argv.includes('--write')) writeFileSync(file, JSON.stringify(cases, null, 1) + '\n');
