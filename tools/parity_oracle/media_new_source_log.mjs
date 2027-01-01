// What a media element says straight after a new source, in the pinned Chrome: media_new_source_cases.js on
// the fixtures of media_mse_log.mjs.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/media_new_source_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync, mkdirSync, existsSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const RECEIPT = join(ROOT, 'docs/diagnostics/2026-12-31/media_new_source_cft148.json');
const script = ['media_mse_rig.js', 'media_new_source_cases.js'].map((f) => readFileSync(join(HERE, f), 'utf8')).join('\n');

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const open = async () => {
  const page = await browser.newPage({ viewport: { width: 200, height: 200 } });
  const requests = [];
  await page.route('http://media.test/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    // What was asked for of the file, for the cases that count it.
    if (path === '/requests') return route.fulfill({ contentType: 'application/json', body: JSON.stringify([...new Set(requests)]) });
    if (path === '/color-steps.mp4') requests.push(route.request().url());
    if (path === '/') return route.fulfill({ contentType: 'text/html', body: `<!doctype html><body><script>${script}</script></body>` });
    const file = join(ROOT, path === '/color-steps.mp4' ? 'fixtures/media' : 'fixtures/media/mse', path);
    if (!existsSync(file)) return route.fulfill({ status: 404, contentType: 'text/plain', body: 'none' });
    const body = readFileSync(file), contentType = path.endsWith('.mp4') ? 'video/mp4' : 'application/octet-stream';
    // In parts where they are asked for: without them Chrome cannot seek in a file.
    const part = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range || '');
    if (!part) return route.fulfill({ contentType, body });
    const from = +part[1], to = part[2] ? +part[2] : body.length - 1;
    return route.fulfill({ status: 206, headers: { 'Content-Type': contentType, 'Accept-Ranges': 'bytes', 'Content-Range': `bytes ${from}-${to}/${body.length}` }, body: body.subarray(from, to + 1) });
  });
  await page.goto('http://media.test/');
  return page;
};
const list = await open();
const names = await list.evaluate(() => Object.keys(NEW_SOURCE_CASES));
await list.close();
const cases = {};
for (const name of names) {
  const page = await open();
  cases[name] = await page.evaluate((n) => NEW_SOURCE_CASES[n](), name);
  await page.close();
}
await browser.close();
mkdirSync(dirname(RECEIPT), { recursive: true });
writeFileSync(RECEIPT, JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
