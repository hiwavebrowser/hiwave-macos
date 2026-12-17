// redirect_method_probe.mjs <out.json>: a redirected POST in the pinned Chrome (PARITY_CHROME_PATH), headless
// (REPLAY-REFERER-BASE: replay must follow redirects as live does). A page on one loopback server (A) posts
// with fetch() (text/plain body, no preflight) to its own origin and to another (B), each answering 301, 302,
// 303, 307 or 308 to a target on the same server. The target records method, body, Content-Type and Origin.
// Run by hand; no CI runs it.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const seen = {};
const names = {};
function listen(name) {
  return new Promise((resolve) => {
    const s = http.createServer((req, res) => {
      const u = new URL(req.url, 'http://x');
      const cors = { 'access-control-allow-origin': req.headers.origin || '*' };
      if (u.pathname === '/') { res.writeHead(200, { 'content-type': 'text/html' }); res.end('<!doctype html><title>p</title>'); return; }
      const code = u.pathname.match(/^\/r(\d{3})$/);
      let body = '';
      req.on('data', (c) => (body += c));
      req.on('end', () => {
        if (code) { res.writeHead(Number(code[1]), { location: `/landed?k=${u.searchParams.get('k')}`, ...cors }); res.end(); return; }
        const origin = req.headers.origin ? Object.entries(names).reduce((o, [n, url]) => o.split(url).join(n), req.headers.origin) : '-';
        seen[u.searchParams.get('k')] = { method: req.method, body: body || '-', contentType: req.headers['content-type'] || '-', origin };
        res.writeHead(200, { 'content-type': 'text/plain', ...cors });
        res.end('ok');
      });
    });
    s.listen(0, '127.0.0.1', () => resolve(s));
  });
}
const A = await listen('A'), B = await listen('B');
names.A = `http://127.0.0.1:${A.address().port}`;
names.B = `http://127.0.0.1:${B.address().port}`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage();
await page.goto(`${names.A}/`);
await page.evaluate(async (bases) => {
  for (const [where, base] of bases) {
    for (const code of [301, 302, 303, 307, 308]) {
      await fetch(`${base}/r${code}?k=${where}-${code}`, { method: 'POST', body: 'a=1', headers: { 'content-type': 'text/plain' } }).catch(() => {});
    }
  }
}, [['same', names.A], ['cross', names.B]]);
const out = { chrome: browser.version(), origins: 'A = the page, B = another origin (loopback ports)', cases: Object.fromEntries(Object.entries(seen).sort()) };
await browser.close();
A.close(); B.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out.cases));
