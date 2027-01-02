// Which font files Chrome asks a server for when two pages of one site are opened one after the other and their
// @font-face rules are alike up to a point: the same first source with different later ones, and the same
// relative address in two directories. The server counts what reaches it, so a file Chrome took from a cache
// is not listed.
//   node chrome.mjs <dir with node_modules/playwright> <dir of Ahem.ttf, Ahem.woff, Ahem.woff2> <out.json>
import { createRequire } from 'node:module';
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
const require = createRequire(process.argv[2] + '/');
const { chromium } = require('playwright');
const fonts = process.argv[3];
const page = (rule) => `<!doctype html><html><head><style>@font-face { font-family: T; src: ${rule}; } p { font: 20px T; }</style></head><body><p id="p">text</p></body></html>`;
const routes = {
  '/one.html': page('url(/a.bin), url(/a.woff2)'),
  '/two.html': page('url(/a.bin), url(/b.woff)'),
  '/x/p.html': page('url(f.ttf)'),
  '/y/p.html': page('url(f.ttf)'),
  // One page, two rules of one family that share the first source only; text in both weights.
  '/both.html': `<!doctype html><html><head><style>@font-face { font-family: T; font-weight: 400; src: url(/a.bin), url(/a.woff2); } @font-face { font-family: T; font-weight: 700; src: url(/a.bin), url(/b.woff); } p { font: 20px T; } b { font: bold 20px T; }</style></head><body><p id="p">text <b>bold</b></p></body></html>`,
  '/a.bin': Buffer.from('not a font'),
  '/a.woff2': readFileSync(fonts + '/Ahem.woff2'),
  '/b.woff': readFileSync(fonts + '/Ahem.woff'),
  '/x/f.ttf': readFileSync(fonts + '/Ahem.ttf'),
  '/y/f.ttf': readFileSync(fonts + '/Ahem.ttf'),
};
let hits = [];
const server = createServer((req, res) => {
  hits.push(req.url);
  const body = routes[req.url];
  if (body === undefined) { res.writeHead(404); res.end(); return; }
  res.writeHead(200, { 'content-type': typeof body === 'string' ? 'text/html' : 'application/octet-stream' });
  res.end(body);
});
await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
const origin = 'http://127.0.0.1:' + server.address().port;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const context = await browser.newContext();
const tab = await context.newPage();
const out = { chrome: browser.version(), pairs: [] };
for (const [first, second] of [['/one.html', '/two.html'], ['/x/p.html', '/y/p.html'], ['/one.html', '/one.html']]) {
  const row = { pages: [first, second], asked: [], status: [], check: [] };
  for (const path of [first, second]) {
    hits = [];
    await tab.goto(origin + path);
    await tab.evaluate('document.fonts.ready');
    row.asked.push(hits.filter((h) => h !== path && h !== '/favicon.ico').join(' '));
    row.status.push(await tab.evaluate('Array.from(document.fonts).map(f => f.status).join()'));
    row.check.push(await tab.evaluate("document.fonts.check('20px T')"));
  }
  out.pairs.push(row);
}
hits = [];
await tab.goto(origin + '/both.html');
await tab.evaluate('document.fonts.ready');
out.both = { page: '/both.html', asked: hits.filter((h) => h !== '/both.html' && h !== '/favicon.ico').join(' '), status: await tab.evaluate('Array.from(document.fonts).map(f => f.weight + " " + f.status).join()') };
await browser.close();
server.close();
writeFileSync(process.argv[4], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out, null, 1));
