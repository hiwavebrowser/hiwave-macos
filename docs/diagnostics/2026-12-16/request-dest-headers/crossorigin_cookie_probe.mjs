// crossorigin_cookie_probe.mjs <out.json>: cookies on a redirected `<script crossorigin>` in the pinned Chrome
// (PARITY_CHROME_PATH), headless (#1967 R1 6384872359). Two loopback servers on one host stand for the page's
// origin (A) and another (B); a cookie set by A's page goes to both (cookies ignore the port). Each script starts
// at A and is redirected to B: with `crossorigin` (anonymous), and with `crossorigin=use-credentials` answered
// with an exact Access-Control-Allow-Origin and Allow-Credentials, or with `*`. Records the Cookie each request
// carried and which scripts ran. Run by hand; no CI runs it.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const seen = {};
const urls = {};
let page = '';
function listen(name) {
  return new Promise((resolve) => {
    const s = http.createServer((req, res) => {
      const path = req.url.split('?')[0];
      if (path === '/') {
        res.writeHead(200, { 'content-type': 'text/html', 'set-cookie': 'sid=1; Path=/' });
        res.end(page);
        return;
      }
      if (path === '/favicon.ico') { res.writeHead(404); res.end(); return; }
      seen[`${name}${path}`] = { cookie: req.headers.cookie || '-', origin: req.headers.origin || '-' };
      const to = path.match(/^\/redir-(.*)$/);
      if (to) { res.writeHead(302, { location: `${urls.B}/target-${to[1]}` }); res.end(); return; }
      const headers = { 'content-type': 'text/javascript' };
      if (path.includes('exact')) {
        headers['access-control-allow-origin'] = req.headers.origin || 'null';
        headers['access-control-allow-credentials'] = 'true';
      } else {
        headers['access-control-allow-origin'] = '*';
      }
      res.writeHead(200, headers);
      res.end(`window.ran = (window.ran || []).concat(${JSON.stringify(path)});`);
    });
    s.listen(0, '127.0.0.1', () => resolve(s));
  });
}
const A = await listen('A'), B = await listen('B');
urls.A = `http://127.0.0.1:${A.address().port}`;
urls.B = `http://127.0.0.1:${B.address().port}`;
page = `<!doctype html>
<script src="${urls.A}/redir-anon.js" crossorigin></script>
<script src="${urls.A}/redir-cred-exact.js" crossorigin="use-credentials"></script>
<script src="${urls.A}/redir-cred-star.js" crossorigin="use-credentials"></script>
<script src="${urls.B}/direct-anon.js" crossorigin></script>`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await browser.newPage();
await p.goto(`${urls.A}/`);
await p.reload({ waitUntil: 'load' });
await p.waitForTimeout(1000);
const ran = await p.evaluate(() => (window.ran || []).slice().sort());
const named = (v) => Object.entries(urls).reduce((s, [k, u]) => s.split(u).join(k), v);
const out = {
  chrome: browser.version(),
  origins: 'A = the page, B = another origin on the same host (loopback ports); the page set sid=1; second load (reload) recorded',
  ran,
  requests: Object.fromEntries(Object.entries(seen).sort().map(([k, v]) => [k, { cookie: v.cookie, origin: named(v.origin) }])),
};
await browser.close();
A.close(); B.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out, null, 1));
