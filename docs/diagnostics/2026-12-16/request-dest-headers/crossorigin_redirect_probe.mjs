// crossorigin_redirect_probe.mjs <out.json>: redirected CORS requests in the pinned Chrome (PARITY_CHROME_PATH),
// headless. Three loopback servers stand for three origins: the page (A), B and C. Every response, redirects
// included, allows the request's own Origin (reflected) only when its path says `allowed`.
// Scripts with `crossorigin` (#1967): a redirect within B; a redirect from B to C; a redirect within B whose 302
// carries no Access-Control-Allow-Origin. fetch() (POLICY-TAINT-RULE): a redirect within B, from B to C, and from
// B back to A. Records each request's Sec-Fetch-Mode and Origin, which scripts ran, and which elements fired
// `error`. Run by hand; no CI runs it.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const seen = {};
let page = '';
const urls = {};
function listen(name, handler) {
  return new Promise((resolve) => {
    const s = http.createServer((req, res) => {
      const path = req.url.split('?')[0];
      if (path !== '/') seen[`${name}${path}`] = { mode: req.headers['sec-fetch-mode'] || '-', origin: req.headers['origin'] || '-' };
      const headers = {};
      if (path.includes('allowed') && req.headers.origin) headers['access-control-allow-origin'] = req.headers.origin;
      handler(path, headers, res);
    });
    s.listen(0, '127.0.0.1', () => resolve(s));
  });
}
const redirects = () => ({
  '/redir-allowed.js': `${urls.B}/redir-target-allowed.js`,
  '/xredir-allowed.js': `${urls.C}/xredir-target-allowed.js`,
  '/redir-bare.js': `${urls.B}/redir-bare-target-allowed.js`,
  '/fetch-redir-allowed': `${urls.B}/fetch-target-allowed`,
  '/fetch-xredir-allowed': `${urls.C}/fetch-xtarget-allowed`,
  '/fetch-back-allowed': `${urls.A}/fetch-back-target-allowed`,
});
function serve(path, headers, res) {
  const to = redirects()[path];
  if (to) { res.writeHead(302, { location: to, ...headers }); res.end(); return; }
  if (path === '/') { res.writeHead(200, { 'content-type': 'text/html' }); res.end(page); return; }
  if (path.endsWith('.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript', ...headers });
    res.end(`window.ran = (window.ran || []).concat(${JSON.stringify(path)});`);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/plain', ...headers });
  res.end('ok');
}
const servers = { A: await listen('A', serve), B: await listen('B', serve), C: await listen('C', serve) };
for (const [k, s] of Object.entries(servers)) urls[k] = `http://127.0.0.1:${s.address().port}`;
page = `<!doctype html><script>
window.elementErrors = []; window.fetches = {};
document.addEventListener('error', function (e) { if (e.target && e.target.src) window.elementErrors.push(new URL(e.target.src).pathname); }, true);
</script>
<script src="${urls.B}/redir-allowed.js" crossorigin></script>
<script src="${urls.B}/xredir-allowed.js" crossorigin></script>
<script src="${urls.B}/redir-bare.js" crossorigin></script>
<script>
['fetch-redir-allowed', 'fetch-xredir-allowed', 'fetch-back-allowed'].forEach(function (p) {
  fetch('${urls.B}/' + p).then(function (r) { window.fetches[p] = 'ok ' + r.status; }, function () { window.fetches[p] = 'error'; });
});
</script>`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await browser.newPage();
await p.goto(`${urls.A}/`, { waitUntil: 'load' });
await p.waitForTimeout(1500);
const result = await p.evaluate(() => ({ ran: (window.ran || []).slice().sort(), elementErrors: window.elementErrors.slice().sort(), fetches: window.fetches }));
result.origins = 'A = the page, B and C = two other origins (loopback ports); "origin" is the Origin header, by origin name';
const named = (v) => Object.entries(urls).reduce((s, [k, u]) => s.split(u).join(k), v);
result.requests = Object.fromEntries(Object.entries(seen).sort().map(([k, v]) => [k, { mode: v.mode, origin: named(v.origin) }]));
result.chrome = browser.version();
await browser.close();
Object.values(servers).forEach((s) => s.close());
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
console.log(JSON.stringify(result, null, 1));
