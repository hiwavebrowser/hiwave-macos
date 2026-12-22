// What a page and its same-origin iframe hear as the pointer, the keys and the wheel go into the frame and come
// back: the steps and logs `frame_input_tests` replays (frame_input_cases.json).
// usage: node tools/parity_oracle/frame_input_log.mjs [--write]
import { chromium } from 'playwright';
import { createServer } from 'http';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const file = new URL('./frame_input_cases.json', import.meta.url);
const cases = JSON.parse(readFileSync(file, 'utf8'));
const server = createServer((req, res) => {
  const body = cases.routes[req.url];
  res.writeHead(body === undefined ? 404 : 200, { 'content-type': 'text/html' });
  res.end(body || '');
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const browser = await chromium.launch(getDeterministicLaunchOptions());
cases.chrome = browser.version();
for (const c of cases.cases) {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  await page.goto(`http://127.0.0.1:${server.address().port}${c.path}`, { waitUntil: 'load' });
  for (const s of c.steps) {
    await page.evaluate(() => { window.log.length = 0; });
    const [op, a, b, d] = s.do;
    if (op === 'move') await page.mouse.move(a, b);
    if (op === 'down') { await page.mouse.move(a, b); await page.evaluate(() => { window.log.length = 0; }); await page.mouse.down(); }
    if (op === 'up') await page.mouse.up();
    if (op === 'key') await page.keyboard.press(a);
    if (op === 'wheel') { await page.mouse.move(a, b); await page.evaluate(() => { window.log.length = 0; }); await page.mouse.wheel(0, d); }
    if (op === 'js') await page.evaluate(a);
    await page.waitForTimeout(op === 'wheel' ? 400 : 60);
    s.log = await page.evaluate(() => window.log.slice());
    s.state = await page.evaluate(() => window.state());
  }
  await page.close();
}
await browser.close();
server.close();
if (process.argv.includes('--write')) writeFileSync(file, JSON.stringify(cases, null, 1) + '\n');
for (const c of cases.cases) for (const s of c.steps) console.log(c.name, JSON.stringify(s.do), '\n   ', s.log.join('\n    '), '\n   =', s.state);
