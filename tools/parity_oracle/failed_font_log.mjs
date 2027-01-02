// When a web font that failed is asked for again: a 404, a connection cut in the body, and a 200
// that holds no font. Each step's font requests so far; the server's third answer for the file is
// the font. Writes failed_font_cases.json, which failed_font_tests.rs runs through the engine.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node failed_font_log.mjs [--write]
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const AHEM = readFileSync(new URL('../../crates/rustkit-text/tests/fixtures/Ahem.ttf', import.meta.url));
const page = (src) => `<!doctype html><style>@font-face { font-family: L; src: url(${src}); } span { font: 20px/20px L, monospace; }</style><span id=a>XXXXX</span>`;
let requests = 0;
const server = createServer((req, res) => {
  const path = new URL(req.url, 'http://x').pathname;
  if (path.startsWith('/page/')) { res.writeHead(200, { 'content-type': 'text/html' }); res.end(page('/' + path.split('/')[2] + '.ttf') + (path.endsWith('/framed') ? '<iframe src=inner></iframe>' : '')); return; }
  if (!path.endsWith('.ttf')) { res.writeHead(404); res.end(); return; }
  requests += 1;
  if (requests > 2) { res.writeHead(200, { 'content-type': 'font/ttf', 'cache-control': 'no-store' }); res.end(AHEM); return; }
  if (path === '/missing.ttf') { res.writeHead(404); res.end(); return; }
  if (path === '/nofont.ttf') { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end('<!doctype html><p>No such page'); return; }
  res.writeHead(200, { 'content-type': 'font/ttf', 'content-length': AHEM.length });
  res.write(AHEM.subarray(0, 100), () => res.socket.destroy());
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = 'http://127.0.0.1:' + server.address().port;
const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true });
const out = { chrome: browser.version(), cases: [] };
for (const name of ['missing', 'cut', 'nofont']) {
  requests = 0;
  const p = await browser.newPage();
  const steps = [];
  const read = async (what) => {
    await p.waitForTimeout(400);
    steps.push({ what, requests, ahem: await p.evaluate(() => document.getElementById('a').offsetWidth === 100) });
  };
  await p.goto(`${base}/page/${name}`);
  await read('load');
  await p.evaluate(() => { document.getElementById('a').textContent = 'XXXX'; document.body.offsetWidth; document.getElementById('a').textContent = 'XXXXX'; });
  await read('edit');
  await p.reload();
  await read('reload');
  await p.goto(`${base}/page/${name}/next`);
  await read('next page');
  console.log(name, JSON.stringify(steps));
  out.cases.push({ name, steps });
  await p.close();
}
// Each document asks for itself, and only once: two tabs, then a page with a frame of its own site.
for (const [name, first, second] of [['two tabs', 'missing', 'missing'], ['a frame', 'missing/framed', null]]) {
  requests = 0;
  const context = await browser.newContext();
  const p = await context.newPage();
  const steps = [];
  const read = async (what, of = p) => {
    await of.waitForTimeout(400);
    steps.push({ what, requests, ahem: await of.evaluate(() => document.getElementById('a').offsetWidth === 100) });
  };
  await p.goto(`${base}/page/${first}`);
  await read('load');
  if (second) {
    const other = await context.newPage();
    await other.goto(`${base}/page/${second}`);
    await read('second tab', other);
  }
  // A new sheet: the rules are listed again.
  await p.evaluate(() => { const e = document.createElement('style'); e.textContent = '@font-face { font-family: N; src: url(/other); } b { color: red; }'; document.head.appendChild(e); document.body.offsetWidth; });
  await read('sheet');
  console.log(name, JSON.stringify(steps));
  out.cases.push({ name, page: first, steps });
  await context.close();
}
await browser.close();
server.close();
if (process.argv.includes('--write')) writeFileSync(new URL('./failed_font_cases.json', import.meta.url), JSON.stringify(out, null, 1) + '\n');
