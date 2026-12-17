// fetch_referrer_probe.mjs <out.json>: FETCH-REFERRER-POLICY in the pinned Chrome (PARITY_CHROME_PATH), headless.
// A loopback page (127.0.0.1) with <meta name=referrer content=POLICY> (or none) sends fetch(), XHR and
// navigator.sendBeacon() to its own origin and to another site (localhost, same port; CORS allowed). Then, on a
// default-policy page, fetch() with each `referrerPolicy` option, and with `referrer` inits: "" (none), a
// same-origin path, "about:client", and a cross-origin URL (which Chrome turns to about:client). The server
// records each request's Referer and Origin. Run by hand; no CI runs it.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const POLICIES = ['', 'no-referrer', 'origin', 'same-origin', 'strict-origin', 'no-referrer-when-downgrade', 'unsafe-url'];
const OPTIONS = ['no-referrer', 'origin', 'same-origin', 'strict-origin', 'origin-when-cross-origin', 'unsafe-url'];
const seen = {};
const strip = (v) => (v ? v.replace(/:\d+/, ':PORT') : '-');
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  const cors = { 'access-control-allow-origin': req.headers.origin || '*', 'access-control-allow-headers': '*' };
  if (req.method === 'OPTIONS') { res.writeHead(204, cors); res.end(); return; }
  if (u.pathname === '/page') {
    const policy = u.searchParams.get('p');
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html>${policy ? `<meta name=referrer content="${policy}">` : ''}<title>p</title>`);
    return;
  }
  req.resume();
  req.on('end', () => {
    const key = u.searchParams.get('k');
    if (key) seen[key] = { method: req.method, referer: strip(req.headers.referer), origin: strip(req.headers.origin) };
    res.writeHead(200, { 'content-type': 'text/plain', ...cors });
    res.end('ok');
  });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const port = server.address().port;
const same = `http://127.0.0.1:${port}`, cross = `http://localhost:${port}`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true,
  args: ['--host-resolver-rules=MAP localhost 127.0.0.1'] });
const out = { chrome: browser.version(), page: `${same}/page?p=POLICY`, cases: {} };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
for (const p of POLICIES) {
  const page = await browser.newPage();
  await page.goto(`${same}/page?p=${encodeURIComponent(p)}`);
  for (const [where, base] of [['same', same], ['cross', cross]]) {
    const k = (api) => `${p || 'default'}-${api}-${where}`;
    await page.evaluate(async ([base, kf, kx, kb]) => {
      await fetch(`${base}/r?k=${kf}`);
      await new Promise((r) => { const x = new XMLHttpRequest(); x.onloadend = r; x.open('GET', `${base}/r?k=${kx}`); x.send(); });
      navigator.sendBeacon(`${base}/r?k=${kb}`, 'b');
    }, [base, k('fetch'), k('xhr'), k('beacon')]);
  }
  await wait(300);
  await page.close();
}
const page = await browser.newPage();
await page.goto(`${same}/page?p=`);
for (const o of OPTIONS) for (const [where, base] of [['same', same], ['cross', cross]]) {
  await page.evaluate(([u, o]) => fetch(u, { referrerPolicy: o }), [`${base}/r?k=option-${o}-${where}`, o]);
}
// An option on a no-referrer page: the option wins (Fetch: the request's policy, else the client's).
const strict = await browser.newPage();
await strict.goto(`${same}/page?p=no-referrer`);
await strict.evaluate((u) => fetch(u, { referrerPolicy: 'unsafe-url' }), `${same}/r?k=nrpage-option-unsafe-url-same`);
for (const [name, init] of [['empty', ''], ['same-path', '/other?x=1'], ['about-client', 'about:client'], ['cross-url', `${cross}/elsewhere`]]) {
  for (const [where, base] of [['same', same], ['cross', cross]]) {
    await page.evaluate(([u, r]) => fetch(u, { referrer: r }).catch(() => {}), [`${base}/r?k=init-${name}-${where}`, init]);
  }
}
await wait(300);
await browser.close();
server.close();
for (const k of Object.keys(seen).sort()) out.cases[k] = seen[k];
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(Object.entries(out.cases).map(([k, v]) => `${k}: ${v.method} ref=${v.referer} origin=${v.origin}`).join('\n'));
