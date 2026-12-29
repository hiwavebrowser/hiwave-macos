// form_redirect_origin_probe.mjs <out.json>: #1998 R2, in the pinned Chrome (PARITY_CHROME_PATH), headless.
// A form POST navigation answered by a redirect: what Origin does the POST carry, and what Origin does the
// request after the redirect carry? Each case is a fresh page on 127.0.0.1 (optionally with
// <meta name=referrer content=no-referrer>) whose form posts to the same origin or to another one (localhost,
// same port); `/rNNN` answers NNN to `/after` on its own host. `A` = the page's origin, `-` = none.
// Run by hand; no CI runs it.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const seen = {};
let port;
const kind = (o) => !o ? '-' : o === 'null' ? 'null' : /^http:\/\/127\.0\.0\.1:\d+$/.test(o) ? 'A' : o.replace(/:\d+/, ':PORT');
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/page') {
    const meta = u.searchParams.get('noref') ? '<meta name=referrer content=no-referrer>' : '';
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html><head>${meta}<title>p</title></head><body><form method=post action="${u.searchParams.get('to')}">`
      + `<input name=a value=1><button id=go>Go</button></form></body>`);
    return;
  }
  const k = u.searchParams.get('k');
  req.resume();
  req.on('end', () => {
    const code = /^\/r(\d+)$/.exec(u.pathname);
    if (code) {
      seen[`${k}-post`] = `${req.method} ${kind(req.headers.origin)}`;
      res.writeHead(Number(code[1]), { location: `/after?k=${k}` });
      res.end();
      return;
    }
    seen[`${k}-after`] = `${req.method} ${kind(req.headers.origin)}`;
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><title>after</title>after');
  });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
port = server.address().port;
const same = `http://127.0.0.1:${port}`, cross = `http://localhost:${port}`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true,
  args: ['--host-resolver-rules=MAP localhost 127.0.0.1'] });
const CASES = [];
for (const noref of [false, true]) for (const [where, base] of [['same', same], ['cross', cross]]) for (const code of [301, 302, 303, 307]) {
  CASES.push([`${noref ? 'noref-' : ''}${where}-${code}`, noref, `${base}/r${code}`]);
}
const out = { chrome: browser.version(), page: `${same}/page`, legend: 'A = the page origin, - = no Origin', cases: {} };
for (const [name, noref, to] of CASES) {
  const page = await browser.newPage();
  await page.goto(`${same}/page?to=${encodeURIComponent(`${to}?k=${name}`)}${noref ? '&noref=1' : ''}`);
  await Promise.all([page.waitForURL(/\/after/, { timeout: 10000 }).catch(() => {}), page.click('#go')]);
  out.cases[name] = { post: seen[`${name}-post`] || 'not seen', after: seen[`${name}-after`] || 'not seen' };
  await page.close();
}
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 2) + '\n');
console.log(JSON.stringify(out.cases, null, 1));
