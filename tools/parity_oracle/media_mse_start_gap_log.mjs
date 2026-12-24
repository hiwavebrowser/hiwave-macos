// Small holes in a MediaSource's data in the pinned Chrome: media_mse_start_gap_cases.js on the fixtures of
// media_mse_log.mjs.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/media_mse_start_gap_log.mjs
import { chromium } from 'playwright';
import { readFileSync, writeFileSync, mkdirSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const RECEIPT = join(ROOT, 'docs/diagnostics/2026-12-23/media_mse_start_gap_cft148.json');
const read = (f) => readFileSync(join(HERE, f), 'utf8');
const NAMES = ['none', 'b_frames', 'b_frames_ended', 'half', 'nearly_one', 'one', 'more_than_one', 'more_than_one_half_before', 'late_900ms_before', 'late_half_before', 'late_100ms_before', 'seek_before_the_start', 'seek_back_to_zero',
  'over_30ms', 'over_67ms', 'over_120ms', 'over_250ms', 'over_half', 'into_30ms', 'into_67ms', 'into_120ms', 'into_half',
  'over_30ms_25fps', 'over_50ms_25fps', 'over_67ms_25fps', 'into_30ms_25fps', 'into_120ms_25fps', 'into_250ms_25fps',
  'long_last_half', 'long_last_1500ms', 'long_last_3s', 'long_last_5s', 'long_first_half', 'long_first_1500ms', 'long_first_3s', 'long_first_5s',
  'long_removed_half', 'long_removed_5s', 'long_seek_3s_before', 'long_seek_4500ms_before'];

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
    const run = `START_GAP_CASES.${name}().then((r) => console.log('CASE ' + JSON.stringify(r)), (e) => console.log('CASE ' + JSON.stringify({ failed: String(e) })))`;
    return route.fulfill({ contentType: 'text/html', body: `<!doctype html><body><script>${read('media_mse_rig.js')}\n${read('media_mse_start_gap_cases.js')}\n${run}</script></body>` });
  });
  const answer = page.waitForEvent('console', { predicate: (m) => m.text().startsWith('CASE '), timeout: 20000 });
  await page.goto('http://media.test/');
  cases[name] = JSON.parse((await answer).text().slice(5));
  if (cases[name].failed) throw new Error(`${name}: ${cases[name].failed}`);
  const left = (await page.evaluate(() => Object.keys(START_GAP_CASES))).filter((n) => !NAMES.includes(n));
  if (left.length) throw new Error(`not in NAMES: ${left}`);
  await page.close();
}
await browser.close();
mkdirSync(dirname(RECEIPT), { recursive: true });
writeFileSync(RECEIPT, JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
console.log(JSON.stringify(cases, null, 1));
