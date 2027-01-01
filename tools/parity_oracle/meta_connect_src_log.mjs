// Which `<meta http-equiv=Content-Security-Policy>`s a page's WebSockets are held to, in the oracle's Chrome. One case
// is the markup of a page's head and body; a socket is opened when all of it is parsed and its scripts have run.
// `then`: a script that runs right after `new WebSocket()`, in the same task.
// usage: node tools/parity_oracle/meta_connect_src_log.mjs <cases.json> [--write]
import { chromium } from 'playwright';
import { createServer } from 'http';
import { createHash } from 'crypto';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const file = process.argv[2];
const cases = JSON.parse(readFileSync(file, 'utf8'));
let markup = '';
const server = createServer((req, res) => { res.setHeader('content-type', 'text/html'); res.end(markup); });
server.on('upgrade', (req, socket) => {
  const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
  socket.on('error', () => {});
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const browser = await chromium.launch(getDeterministicLaunchOptions({ required: true }));
cases.chrome = browser.version();
for (const c of cases.cases) {
  markup = `<!DOCTYPE html><html><head>${c.head}</head><body>${c.body}</body></html>`;
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  c.expect = await page.evaluate((then) => new Promise((done) => {
    const socket = new WebSocket('/s');
    (0, eval)(then);
    socket.onopen = () => done('open');
    socket.onerror = () => done('error');
  }), c.then || '');
  console.log(c.name, '=>', c.expect);
  await page.close();
}
await browser.close();
server.closeAllConnections();
server.close();
if (process.argv.includes('--write')) writeFileSync(file, JSON.stringify(cases, null, 1) + '\n');
process.exit(0);
