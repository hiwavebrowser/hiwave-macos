// Text tracks made by script in the pinned Chrome: text_tracks_cases.js, each case on a fresh page.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/text_tracks_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync, mkdirSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const HERE = dirname(fileURLToPath(import.meta.url));
const RECEIPT = join(HERE, '../../docs/diagnostics/2026-12-23/text_tracks_cft148.json');
const CASES = readFileSync(join(HERE, 'text_tracks_cases.js'), 'utf8');
const RIG = readFileSync(join(HERE, 'media_mse_rig.js'), 'utf8');

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const open = async () => {
  const page = await browser.newPage({ viewport: { width: 200, height: 200 } });
  await page.route('http://media.test/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === '/') return route.fulfill({ contentType: 'text/html', body: '<!doctype html><body></body>' });
    return route.fulfill({ contentType: 'application/octet-stream', body: readFileSync(join(HERE, '../../fixtures/media/mse', path)) });
  });
  await page.goto('http://media.test/');
  await page.evaluate(RIG + '\n' + CASES);
  return page;
};
const first = await open();
const names = await first.evaluate(() => Object.keys(TEXT_TRACK_CASES));
await first.close();
const cases = {};
for (const n of names) {
  const page = await open();
  cases[n] = await page.evaluate((n) => TEXT_TRACK_CASES[n]().catch((e) => ({ failed: String(e) })), n);
  await page.close();
}
await browser.close();
mkdirSync(dirname(RECEIPT), { recursive: true });
writeFileSync(RECEIPT, JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
console.log(JSON.stringify(cases));
