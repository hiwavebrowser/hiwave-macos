// What a page and its frames of other sites do in the oracle's Chrome. One case is a page at `start` (http://a.test/)
// with the documents of `routes`, by URL. A document is its markup, or `{ status, type, headers, body }`.
// A page cannot look into such a frame, so each document says things itself: a request for `/said?<text>`, which
// `say(text)` makes (`SAY` in a body is its source). `expect`: the page's own `read`. `pixels`: colours at [x, y].
// `then`: a second page, opened in the same tab after the first.
// usage: node tools/parity_oracle/frame_remote_log.mjs <cases.json> [--write]
import { chromium } from 'playwright';
import { createServer } from 'http';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const SAY = "function say(t) { new Image().src = '/said?' + encodeURIComponent(t); }";
const file = process.argv[2];
const cases = JSON.parse(readFileSync(file, 'utf8'));
let routes = {}, said = [];
const server = createServer((req, res) => {
  const url = `http://${req.headers.host}${req.url}`;
  const at = req.url.indexOf('/said?');
  if (at === 0) said.push(`${req.headers.host} ${decodeURIComponent(req.url.slice(6))}`);
  const r = routes[url];
  if (r === undefined) { res.writeHead(404); return res.end(); }
  const whole = typeof r === 'string' ? { body: r } : r;
  const type = whole.type || (/\.js$/.test(req.url) ? 'text/javascript' : /\.css$/.test(req.url) ? 'text/css' : 'text/html');
  const headers = { 'content-type': type, 'cache-control': 'no-store', ...whole.headers };
  if (whole.referer) said.push(`${req.headers.host} ${req.url} from ${req.headers.referer || 'nobody'}`);
  res.writeHead(whole.status || 200, headers);
  res.end((whole.body || '').replaceAll('SAY', SAY));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const options = getDeterministicLaunchOptions({ required: true });
options.args = [...(options.args || []), `--host-resolver-rules=MAP *.test 127.0.0.1:${server.address().port}`];
const browser = await chromium.launch(options);
cases.chrome = browser.version();
for (const c of cases.cases) {
  routes = c.routes;
  said = [];
  const context = await browser.newContext({ viewport: { width: 800, height: 600 } });
  const page = await context.newPage();
  await page.goto(c.start || 'http://a.test/', { waitUntil: 'load' });
  await page.waitForTimeout(400);
  for (const run of [c.run || []].flat()) { await page.evaluate(run); await page.waitForTimeout(400); }
  if (c.then) { await page.goto(c.then, { waitUntil: 'load' }); await page.waitForTimeout(400); }
  if (c.read) c.expect = await page.evaluate(c.read).then(String, (e) => 'threw ' + String(e).split('\n')[0]);
  c.said = said.sort();
  if (c.pixels) {
    const shot = (await page.screenshot()).toString('base64');
    const reader = await context.newPage();
    c.pixels = await reader.evaluate(async ([shot, pixels]) => {
      const image = new Image();
      image.src = 'data:image/png;base64,' + shot;
      await image.decode();
      const canvas = new OffscreenCanvas(image.width, image.height).getContext('2d');
      canvas.drawImage(image, 0, 0);
      return pixels.map(([x, y]) => [x, y, '#' + [...canvas.getImageData(x, y, 1, 1).data].slice(0, 3).map((v) => v.toString(16).padStart(2, '0')).join('')]);
    }, [shot, c.pixels]);
  }
  console.log(c.name, '=>', c.expect ?? '', JSON.stringify(c.said), c.pixels ? JSON.stringify(c.pixels) : '');
  await context.close();
}
await browser.close();
server.close();
if (process.argv.includes('--write')) writeFileSync(file, JSON.stringify(cases, null, 1) + '\n');
