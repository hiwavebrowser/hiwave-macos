// `autoplay` with MediaSource in the pinned Chrome: media_mse_autoplay_cases.js on the fixtures of
// media_mse_log.mjs. The cases run from the page's own script and answer on the console: page.evaluate()
// counts as a user gesture, which lets sound start.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/media_mse_autoplay_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync, mkdirSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const RECEIPT = join(ROOT, 'docs/diagnostics/2026-12-23/media_mse_autoplay_cft148.json');
const read = (f) => readFileSync(join(HERE, f), 'utf8');
const NAMES = ['muted', 'muted_set_when_attached', 'muted_set_when_ready', 'sound', 'sound_play', 'paused_by_script'];

const options = getDeterministicLaunchOptions();
const browser = await chromium.launch({ ...options, headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
if ((options.args || []).some((a) => a.includes('autoplay'))) throw new Error('the launch options change the autoplay policy');
const cases = {};
for (const name of NAMES) {
  const page = await browser.newPage({ viewport: { width: 200, height: 200 } });
  await page.route('http://media.test/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path !== '/') return route.fulfill({ contentType: 'application/octet-stream', body: readFileSync(join(ROOT, 'fixtures/media/mse', path)) });
    const run = `AUTOPLAY_CASES.${name}().then((r) => console.log('CASE ' + JSON.stringify(r)), (e) => console.log('CASE ' + JSON.stringify({ failed: String(e) })))`;
    return route.fulfill({ contentType: 'text/html', body: `<!doctype html><body><script>${read('media_mse_rig.js')}\n${read('media_mse_autoplay_cases.js')}\n${run}</script></body>` });
  });
  const answer = page.waitForEvent('console', { predicate: (m) => m.text().startsWith('CASE '), timeout: 20000 });
  await page.goto('http://media.test/');
  cases[name] = JSON.parse((await answer).text().slice(5));
  await page.close();
}
await browser.close();
mkdirSync(dirname(RECEIPT), { recursive: true });
writeFileSync(RECEIPT, JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
console.log(JSON.stringify(cases, null, 1));
