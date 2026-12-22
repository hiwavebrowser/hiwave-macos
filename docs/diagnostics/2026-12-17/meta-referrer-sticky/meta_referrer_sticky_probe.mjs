// meta_referrer_sticky_probe.mjs <out.json>: META-REFERRER-STICKY in the pinned Chrome (PARITY_CHROME_PATH), headless.
// When does a <meta name=referrer> set the document's referrer policy, and does it stay after the meta goes? Each
// case is a fresh page on 127.0.0.1 with a default policy unless it says otherwise; script changes the metas, then
// sends fetch() and an <img> to another site (localhost, same port), whose Referer the server records:
// `full` = the page URL, `origin` = its origin, `-` = none. Run by hand; no CI runs it.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const seen = {};
let port;
const kind = (ref) => !ref ? '-' : /\/page/.test(ref) ? 'full' : /^http:\/\/127\.0\.0\.1:\d+\/$/.test(ref) ? 'origin' : ref.replace(/:\d+/, ':PORT');
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  const cors = { 'access-control-allow-origin': '*' };
  if (u.pathname === '/page') {
    const metas = (u.searchParams.get('m') || '').split(',').filter(Boolean)
      .map((p, i) => `<meta id=m${i} name=referrer content="${p}">`).join('');
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html><head>${metas}<title>p</title></head><body></body>`);
    return;
  }
  req.resume();
  req.on('end', () => {
    const k = u.searchParams.get('k');
    if (k) seen[k] = kind(req.headers.referer);
    if (u.pathname === '/img') { res.writeHead(200, { 'content-type': 'image/gif', ...cors }); res.end(Buffer.from('R0lGODlhAQABAAAAACw=', 'base64')); return; }
    res.writeHead(200, { 'content-type': 'text/plain', ...cors });
    res.end('ok');
  });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
port = server.address().port;
const same = `http://127.0.0.1:${port}`, cross = `http://localhost:${port}`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true,
  args: ['--host-resolver-rules=MAP localhost 127.0.0.1'] });
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
// name, the page's parsed metas (comma list), the script that changes them (runs before the requests)
const CASES = [
  ['parsed-none', '', ''],
  ['parsed-unsafe', 'unsafe-url', ''],
  ['parsed-unsafe-removed', 'unsafe-url', 'document.getElementById("m0").remove()'],
  ['inserted-unsafe', '', 'add("unsafe-url")'],
  ['inserted-unsafe-then-removed', '', 'add("unsafe-url").remove()'],
  ['inserted-no-referrer-then-removed', 'unsafe-url', 'add("no-referrer").remove()'],
  ['two-parsed-later-removed', 'unsafe-url,no-referrer', 'document.getElementById("m1").remove()'],
  ['two-parsed-earlier-removed', 'unsafe-url,no-referrer', 'document.getElementById("m0").remove()'],
  ['inserted-before-parsed', 'no-referrer', 'document.head.insertBefore(make("unsafe-url"), document.head.firstChild)'],
  ['content-changed', 'no-referrer', 'document.getElementById("m0").content = "unsafe-url"'],
  ['content-changed-invalid', 'unsafe-url', 'document.getElementById("m0").content = "bogus"'],
  ['inserted-invalid', 'unsafe-url', 'add("bogus")'],
  ['inserted-empty', 'unsafe-url', 'add("")'],
  ['name-set-later', 'no-referrer', 'const m = document.createElement("meta"); m.content = "unsafe-url"; document.head.appendChild(m); m.name = "referrer"'],
  ['detached-never-inserted', 'no-referrer', 'make("unsafe-url")'],
  ['inner-html', 'no-referrer', 'document.body.innerHTML = "<meta name=referrer content=unsafe-url>"'],
  ['inner-html-then-cleared', 'no-referrer', 'document.body.innerHTML = "<meta name=referrer content=unsafe-url>"; document.body.innerHTML = ""'],
  ['in-body', 'no-referrer', 'document.body.appendChild(make("unsafe-url"))'],
  ['in-fragment-then-inserted', 'no-referrer', 'const f = document.createDocumentFragment(); f.appendChild(make("unsafe-url")); document.body.appendChild(f)'],
];
const out = { chrome: browser.version(), page: `${same}/page`, request: `${cross}/r and ${cross}/img`, cases: {} };
for (const [name, metas, script] of CASES) {
  const page = await browser.newPage();
  await page.goto(`${same}/page?m=${encodeURIComponent(metas)}`);
  await page.evaluate(async ([script, base, name]) => {
    const make = (p) => { const m = document.createElement('meta'); m.name = 'referrer'; m.content = p; return m; };
    const add = (p) => document.head.appendChild(make(p));
    void make; void add;
    eval(script);
    await fetch(`${base}/r?k=${name}-fetch`).catch(() => {});
    await new Promise((r) => { const i = new Image(); i.onload = i.onerror = r; i.src = `${base}/img?k=${name}-img`; });
  }, [script, cross, name]);
  await wait(200);
  out.cases[name] = { parsed: metas || '-', script: script || '-', fetch: seen[`${name}-fetch`] || 'not seen', img: seen[`${name}-img`] || 'not seen' };
  await page.close();
}
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out.cases, null, 1));
