// redirect_hop_probe.mjs <out.json>: what a followed redirect hop carries, in the pinned Chrome (PARITY_CHROME_PATH),
// headless. Hosts a.test, b.test and c.test all map to one loopback server (one port), so they are three origins.
// The page is on a.test. `script-*` cases load <script crossorigin src=X/redir/Y/case>: X answers 302 to Y; every
// response, the redirect too, reflects the request's Origin in Access-Control-Allow-Origin, so the script runs
// wherever Chrome's CORS check would pass. `img-*` cases load a plain <img> the same way under a meta referrer
// policy. The server records each hop's Origin, Referer and Sec-Fetch-Mode; the page records which scripts ran.
// Run by hand for #1974 (redirect hop); no CI runs it.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const CASES = [
  // [name, kind, first host, redirect host, page policy]
  ['script-b-to-b', 'script', 'b.test', 'b.test', ''],
  ['script-b-to-c', 'script', 'b.test', 'c.test', ''],
  ['script-a-to-b', 'script', 'a.test', 'b.test', ''],
  ['script-b-to-a', 'script', 'b.test', 'a.test', ''],
  ['img-default-b-to-c', 'img', 'b.test', 'c.test', ''],
  ['img-default-a-to-a', 'img', 'a.test', 'a.test', ''],
  ['img-unsafe-b-to-c', 'img', 'b.test', 'c.test', 'unsafe-url'],
  ['img-noref-a-to-a', 'img', 'a.test', 'a.test', 'no-referrer'],
  ['img-origin-a-to-b', 'img', 'a.test', 'b.test', 'origin'],
];
const seen = {};
let port;
const strip = (v) => (v ? v.replace(/:\d+/, '') : '-');
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  const host = (req.headers.host || '').replace(/:\d+$/, '');
  const hop = { origin: strip(req.headers.origin), referer: strip(req.headers.referer), mode: req.headers['sec-fetch-mode'] || '-' };
  const cors = req.headers.origin ? { 'access-control-allow-origin': req.headers.origin } : {};
  const redir = u.pathname.match(/^\/redir\/([a-z.]+)\/(.+)$/);
  if (redir) {
    seen[redir[2]] = { ...(seen[redir[2]] || {}), first: { host, ...hop } };
    res.writeHead(302, { location: `http://${redir[1]}:${port}/t/${redir[2]}`, 'content-length': '0', ...cors });
    res.end();
    return;
  }
  if (u.pathname.startsWith('/t/')) {
    const name = u.pathname.slice(3);
    seen[name] = { ...(seen[name] || {}), target: { host, ...hop } };
    if (name.startsWith('script')) {
      res.writeHead(200, { 'content-type': 'text/javascript', ...cors });
      res.end(`window.ran = (window.ran || []).concat(${JSON.stringify(name)});`);
    } else {
      res.writeHead(404);
      res.end();
    }
    return;
  }
  if (u.pathname === '/page') {
    const [name, kind, first, second, policy] = CASES.find((c) => c[0] === u.searchParams.get('c'));
    const meta = policy ? `<meta name=referrer content="${policy}">` : '';
    const src = `http://${first}:${port}/redir/${second}/${name}?q=1`;
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html>${meta}<body>` + (kind === 'script' ? `<script crossorigin src="${src}"></script>` : `<img src="${src}">`));
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
port = server.address().port;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true,
  args: ['--host-resolver-rules=MAP *.test 127.0.0.1'] });
const out = { chrome: browser.version(), cases: {} };
for (const [name] of CASES) {
  const page = await browser.newPage();
  await page.goto(`http://a.test:${port}/page?c=${name}`, { waitUntil: 'load' });
  await page.waitForTimeout(300);
  const ran = await page.evaluate(() => window.ran || []);
  out.cases[name] = { ...seen[name], ran: ran.includes(name) };
  await page.close();
}
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out.cases, null, 0));
