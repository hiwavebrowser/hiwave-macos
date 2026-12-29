// media_probe.mjs <out.json>: MEDIA-DEST in the pinned Chrome (PARITY_CHROME_PATH), headless.
// A loopback page with <video src> and <audio src> (preload=auto); the server records the request headers
// each media fetch carries. The bodies are not real media: the request, not playback, is measured.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const KEPT = ['sec-fetch-dest', 'sec-fetch-mode', 'sec-fetch-site', 'sec-fetch-user', 'accept', 'accept-encoding', 'range', 'origin', 'referer'];
const seen = {};
const server = http.createServer((req, res) => {
  const path = req.url.split('?')[0];
  if (path === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><video src="/v.mp4" preload="auto"></video><audio src="/a.mp3" preload="auto"></audio>');
    return;
  }
  const h = {};
  for (const k of KEPT) h[k] = req.headers[k] === undefined ? '-' : (k === 'referer' ? new URL(req.headers[k]).pathname : req.headers[k]);
  (seen[path] = seen[path] || []).push(h);
  res.writeHead(200, { 'content-type': path.endsWith('.mp4') ? 'video/mp4' : 'audio/mpeg', 'content-length': 1024 });
  res.end(Buffer.alloc(1024));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await browser.newPage();
await p.goto(`http://127.0.0.1:${server.address().port}/`, { waitUntil: 'load' });
await p.waitForTimeout(2000);
const result = { requests: seen, chrome: browser.version() };
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
