// Which Content Security Policies a document's WebSockets are held to, in the oracle's Chrome. A case is the page's
// `headers`, `head` and `body`, and the pages its `frames` show, by path. When it has loaded, each script of `run` runs;
// then a socket is opened from `window` (the page, if it has none), and `then` runs in the same task.
// usage: node tools/parity_oracle/meta_connect_src_log.mjs <cases.json> [--write]
import { chromium } from 'playwright';
import { createServer } from 'http';
import { createHash } from 'crypto';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const file = process.argv[2];
const cases = JSON.parse(readFileSync(file, 'utf8'));
let shown = {};
const markupOf = (c) => `<!DOCTYPE html><html><head>${c.head || ''}</head><body>${c.body || ''}</body></html>`;
const server = createServer((req, res) => {
  const page = req.url === '/' ? shown : shown.frames?.[req.url];
  res.writeHead(page ? page.status || 200 : 404, { 'content-type': 'text/html', ...page?.headers });
  res.end(page ? markupOf(page) : '');
});
server.on('upgrade', (req, socket) => {
  const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
  socket.on('error', () => {});
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const browser = await chromium.launch(getDeterministicLaunchOptions({ required: true }));
cases.chrome = browser.version();
for (const c of cases.cases) {
  shown = c;
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  for (const script of c.run || []) {
    await page.evaluate((script) => { (0, eval)(script); }, script);
    await page.waitForTimeout(100);
  }
  c.expect = await page.evaluate(([from, then]) => new Promise((done) => {
    const socket = new ((0, eval)(from).WebSocket)(`ws://${location.host}/s`);
    (0, eval)(then);
    socket.onopen = () => done('open');
    socket.onerror = () => done('error');
  }), [c.window || 'window', c.then || '']);
  console.log(c.name, '=>', c.expect);
  await page.close();
}
await browser.close();
server.closeAllConnections();
server.close();
if (process.argv.includes('--write')) writeFileSync(file, JSON.stringify(cases, null, 1) + '\n');
process.exit(0);
