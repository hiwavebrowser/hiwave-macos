// sri_probe.mjs <out.json>: sri.html in the pinned Chrome (PARITY_CHROME_PATH).
import http from 'http';
import zlib from 'zlib';
import { readFileSync, writeFileSync } from 'fs';
import { createRequire } from 'module';
const { chromium } = createRequire(new URL('../../../tools/parity_oracle/package.json', import.meta.url))('playwright');
const PAGE = readFileSync(new URL('sri.html', import.meta.url), 'utf8');
const BODY = {
  '/js': ['text/javascript', 'ran(document.currentScript.id);\n'],
  '/mod': ['text/javascript', "ran(new URL(import.meta.url).searchParams.get('id'));\n"],
  '/css': ['text/css', '.probe { color: rgb(1, 2, 3); }\n'],
};
const origins = {}, requests = {};
function serve(name) {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      const url = new URL(req.url, 'http://x'), q = url.searchParams;
      if (url.pathname === '/') { res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }); return res.end(PAGE.replaceAll('{{B}}', origins.B)); }
      if (!BODY[url.pathname]) { res.writeHead(404); return res.end(); }
      requests[name + req.url] = (requests[name + req.url] || 0) + 1;
      const headers = q.get('cors') ? { 'access-control-allow-origin': '*' } : {};
      headers['cache-control'] = q.get('cache') ? 'max-age=600' : 'no-store';
      if (q.get('redir')) {
        const to = origins[q.get('redir')] + url.pathname + '?id=' + q.get('id') + (q.get('cors') ? '&cors=1' : '');
        res.writeHead(302, { ...headers, location: to });
        return res.end();
      }
      let [type, body] = BODY[url.pathname];
      body = q.get('empty') ? Buffer.alloc(0) : Buffer.from((q.get('bom') ? '﻿' : '') + body);
      if (q.get('gzip')) { body = zlib.gzipSync(body); headers['content-encoding'] = 'gzip'; }
      res.writeHead(Number(q.get('status') || 200), { ...headers, 'content-type': type, 'content-length': body.length });
      res.end(req.method === 'HEAD' ? undefined : body);
    });
    server.listen(0, '127.0.0.1', () => { origins[name] = `http://127.0.0.1:${server.address().port}`; resolve(server); });
  });
}
const servers = [await serve('A'), await serve('B')];
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await browser.newPage();
const messages = [];
p.on('console', (m) => messages.push(m.text().replaceAll(origins.A, 'A').replaceAll(origins.B, 'B')));
await p.goto(origins.A + '/', { waitUntil: 'load' });
await p.waitForTimeout(1500);
const result = { chrome: browser.version(), results: await p.evaluate(() => results()), requests, messages: [...new Set(messages)].sort() };
await browser.close();
servers.forEach((s) => s.close());
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
