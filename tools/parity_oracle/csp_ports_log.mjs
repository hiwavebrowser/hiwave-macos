// Which schemes and ports `frame-src` and `form-action` match in Chrome for Testing 148, beside `connect-src`:
// a source on port 443 of http covers https for the last one only. Every request is answered here (CDP Fetch).
//   PARITY_CHROME_PATH=<the full browser> node csp_ports_log.mjs > ../../docs/diagnostics/2026-12-23/csp_ports_cft148.json
import { chromium } from 'playwright';

const b64 = (s) => Buffer.from(s).toString('base64');
const out = { chrome: '', urls: [], rows: [], redirects: [] };

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true, args: ['--allow-running-insecure-content'] });
out.chrome = browser.version();
if (!out.chrome.startsWith('148.0.7778.216')) throw new Error('not the pinned Chrome: ' + out.chrome);
const context = await browser.newContext({ serviceWorkers: 'block' });
const page = await context.newPage(), cdp = await context.newCDPSession(page);
let doc = null, seen = [];
await cdp.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
cdp.on('Fetch.requestPaused', async (e) => {
  const url = e.request.url, u = new URL(url);
  const reply = (code, h, body = '') => cdp.send('Fetch.fulfillRequest', { requestId: e.requestId, responseCode: code, body: b64(body), responseHeaders: Object.entries(h).map(([name, value]) => ({ name, value })) }).catch(() => {});
  if (doc && url === doc.url && !doc.used) { doc.used = true; return reply(200, { 'Content-Type': 'text/html', 'Content-Security-Policy': doc.csp }, '<!doctype html><body></body>'); }
  if (u.pathname === '/favicon.ico') return reply(404, {});
  seen.push(url);
  const to = u.searchParams.get('to');
  if (to) return reply(302, { Location: to, 'Access-Control-Allow-Origin': '*' });
  return reply(200, { 'Content-Type': 'text/html', 'Access-Control-Allow-Origin': '*' }, 'x');
});
const ACT = {
  'connect-src': (u) => `fetch(${JSON.stringify(u)}, { mode: 'no-cors' }).catch(() => {})`,
  'frame-src': (u) => `{ const f = document.createElement('iframe'); f.src = ${JSON.stringify(u)}; document.body.append(f); }`,
  'form-action': (u) => `{ const i = document.createElement('iframe'); i.name = 'there'; document.body.append(i); const f = document.createElement('form'); f.method = 'post'; f.target = 'there'; f.action = ${JSON.stringify(u)}; document.body.append(f); f.submit(); }`,
};
async function ask(from, directive, source, url) {
  seen = []; doc = { url: from, csp: `${directive} ${source}`, used: false };
  await page.goto(from, { waitUntil: 'load' });
  const got = await page.evaluate(`(async () => { const got = []; document.addEventListener('securitypolicyviolation', (e) => got.push(e.effectiveDirective)); ${ACT[directive](url)}; await new Promise((r) => setTimeout(r, 90)); return got; })()`);
  return { refused: got.length > 0, asked: seen.slice() };
}
const PAGES = ['http://page.test/', 'http://page.test:81/', 'https://page.test/', 'https://page.test:444/'];
const URLS = ['http://a.test/', 'http://a.test:81/', 'http://a.test:443/', 'https://a.test/', 'https://a.test:444/', 'https://a.test:80/', 'http://page.test/', 'https://page.test/', 'https://page.test:81/', 'https://page.test:444/'];
const SOURCES = ["'self'", '*', 'http:', 'https:', 'a.test', 'a.test:80', 'a.test:81', 'a.test:443', 'a.test:444', 'a.test:*', 'http://a.test', 'http://a.test:80', 'http://a.test:81', 'http://a.test:443', 'http://a.test:444', 'http://a.test:*', 'https://a.test', 'https://a.test:80', 'https://a.test:443', 'https://a.test:444', '*:443', 'http://*:443', 'http://*:80'];
for (const directive of Object.keys(ACT)) for (const from of PAGES) for (const source of SOURCES) {
  let answers = '';
  for (const url of URLS) {
    const r = await ask(from, directive, source, url);
    answers += r.refused ? '0' : '1';
    // Not refused, yet not asked for (or the reverse): something other than the policy decided.
    if (r.refused === r.asked.includes(url)) throw new Error(`${directive} ${source} on ${from}: ${url}`);
  }
  out.rows.push([directive, from, source, answers]);
}
out.urls = URLS;
for (const directive of Object.keys(ACT)) for (const source of ['http://a.test:443', 'a.test:443', 'http://a.test:80', 'http://a.test', 'http://a.test:80/other', 'https://a.test']) {
  const url = 'http://r.test/?to=' + encodeURIComponent('https://a.test/x');
  const r = await ask('http://page.test/', directive, `http://r.test ${source}`, url);
  out.redirects.push([directive, source, r.refused, r.asked]);
}
await browser.close();
const lines = (rows) => '[\n' + rows.map((r) => JSON.stringify(r)).join(',\n') + '\n]';
console.log('{' + Object.entries(out).map(([k, v]) => JSON.stringify(k) + ': ' + (k === 'rows' || k === 'redirects' ? lines(v) : JSON.stringify(v))).join(',\n') + '}');
