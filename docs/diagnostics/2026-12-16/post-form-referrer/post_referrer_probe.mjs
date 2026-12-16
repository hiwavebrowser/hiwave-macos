// post_referrer_probe.mjs <out.json>: POST-FORM-REFERRER in the pinned Chrome (PARITY_CHROME_PATH), headless.
// A loopback page with <meta name=referrer content=POLICY> (or none) holds one form, GET or POST, aimed at the
// same origin (127.0.0.1) or another site (localhost, same port). Playwright clicks its button (a trusted
// click); the server records the submission's method, Referer, Origin and Sec-Fetch-Site. `blank` cases aim a
// same-origin POST at a new tab (target=_blank).
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const POLICIES = ['', 'no-referrer', 'origin', 'same-origin', 'strict-origin', 'no-referrer-when-downgrade', 'unsafe-url'];
const seen = {};
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/favicon.ico') { res.writeHead(404); res.end(); return; }
  if (u.pathname === '/page') {
    const policy = u.searchParams.get('p'), method = u.searchParams.get('m'), target = u.searchParams.get('t');
    const host = target === 'cross' ? `http://localhost:${server.address().port}` : '';
    const aim = target === 'blank' ? ' target=_blank' : '';
    const meta = policy ? `<meta name=referrer content="${policy}">` : '';
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html>${meta}<body style="margin:0"><form${aim} method=${method} action="${host}/r/${policy || 'default'}-${method}-${target}">` +
      `<input type=hidden name=q value=1><button style="display:block;width:400px;height:300px">go</button></form>`);
    return;
  }
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    seen[u.pathname.replace('/r/', '')] = {
      method: req.method,
      referer: req.headers['referer'] ? req.headers['referer'].replace(/:\d+\//, ':PORT/') : '-',
      origin: req.headers['origin'] ? req.headers['origin'].replace(/:\d+$/, ':PORT') : '-',
      site: req.headers['sec-fetch-site'] || '-',
    };
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><p>landed</p>');
  });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const port = server.address().port;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true, args: [`--host-resolver-rules=MAP localhost 127.0.0.1`] });
for (const p of POLICIES) for (const m of ['get', 'post']) for (const t of ['same', 'cross']) {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${port}/page?p=${p}&m=${m}&t=${t}`, { waitUntil: 'load' });
  await Promise.all([page.waitForNavigation({ timeout: 10000 }).catch(() => {}), page.mouse.click(50, 50)]);
  await page.close();
}
for (const p of ['', 'no-referrer', 'origin']) {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${port}/page?p=${p}&m=post&t=blank`, { waitUntil: 'load' });
  const popup = page.context().waitForEvent('page', { timeout: 10000 }).catch(() => null);
  await page.mouse.click(50, 50);
  const tab = await popup;
  if (tab) { await tab.waitForLoadState('load').catch(() => {}); await tab.close(); }
  await page.close();
}
const result = { cases: seen, chrome: browser.version(), note: 'Referer/Origin ports replaced by PORT' };
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
