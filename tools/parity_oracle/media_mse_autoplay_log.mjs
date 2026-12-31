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
const NAMES = ['left_after_another_source_and_play', 'left_after_a_load_and_play', 'left_after_what_a_player_sets', 'left_after_a_source_taken_back', 'left_and_put_back_at_once', 'left_and_put_back_later', 'play_with_the_source', 'play_before_the_source', 'play_when_open', 'play_then_another_source', 'play_then_the_source', 'load_between_the_source_and_play', 'play_a_while_after_another_source', 'load_then_the_source_and_play', 'the_source_and_play_on_an_empty_element', 'another_source_before_the_first_play', 'pause_after_another_source_and_play', 'another_source_while_it_plays', 'a_load_after_another_source_and_play', 'a_play_between_a_load_and_another_source', 'two_sources_and_a_load', 'what_a_load_after_the_calls_keeps', 'a_source_taken_back', 'muted', 'muted_set_when_attached', 'muted_set_when_ready', 'sound', 'sound_play', 'paused_by_script', 'paused_before_the_source', 'seek_to_the_data', 'ended_then_seek', 'sound_after_a_gesture', 'file_paused_before_the_source'];

const options = getDeterministicLaunchOptions();
const browser = await chromium.launch({ ...options, headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
if ((options.args || []).some((a) => a.includes('autoplay'))) throw new Error('the launch options change the autoplay policy');
const cases = {};
for (const name of NAMES) {
  const page = await browser.newPage({ viewport: { width: 200, height: 200 } });
  await page.route('http://media.test/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === '/color-steps.mp4') return route.fulfill({ contentType: 'video/mp4', body: readFileSync(join(ROOT, 'fixtures/media', path)) });
    if (path !== '/') return route.fulfill({ contentType: 'application/octet-stream', body: readFileSync(join(ROOT, 'fixtures/media/mse', path)) });
    const go = `AUTOPLAY_CASES.${name}('/color-steps.mp4').then((r) => console.log('CASE ' + JSON.stringify(r)), (e) => console.log('CASE ' + JSON.stringify({ failed: String(e) })))`;
    const run = name.endsWith('gesture') ? `addEventListener('click', () => ${go}, { once: true })` : go;
    return route.fulfill({ contentType: 'text/html', body: `<!doctype html><body><script>${read('media_mse_rig.js')}\n${read('media_mse_autoplay_cases.js')}\n${run}</script></body>` });
  });
  const answer = page.waitForEvent('console', { predicate: (m) => m.text().startsWith('CASE '), timeout: 20000 });
  await page.goto('http://media.test/');
  if (name.endsWith('gesture')) await page.mouse.click(150, 150);
  cases[name] = JSON.parse((await answer).text().slice(5));
  if (cases[name].failed) throw new Error(`${name}: ${cases[name].failed}`);
  const left = (await page.evaluate(() => Object.keys(AUTOPLAY_CASES))).filter((n) => !NAMES.includes(n));
  if (left.length) throw new Error(`not in NAMES: ${left}`);
  await page.close();
}
await browser.close();
mkdirSync(dirname(RECEIPT), { recursive: true });
writeFileSync(RECEIPT, JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
console.log(JSON.stringify(cases, null, 1));
