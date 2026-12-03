// Chrome's result for the name-resolution probe (overlap item 4): the expected text of
// crates/rustkit-js/tests/name_resolution.rs, which runs the same scripts in RustKit. The probe is
// several classic scripts (split at "//--- script" lines), run in order as <script> elements so
// that a later script's top-level `let` joins the global lexical scope the earlier ones read.
// Usage: PARITY_CHROME_PATH=<Chrome for Testing 148.0.7778.216> node name_resolution_log.mjs
import { chromium } from 'playwright';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const WANT = '148.0.7778.216';
if (!process.env.PARITY_CHROME_PATH) {
  console.error('PARITY_CHROME_PATH must name Chrome for Testing ' + WANT);
  process.exit(2);
}
const scripts = readFileSync(
  fileURLToPath(new URL('../../crates/rustkit-js/tests/name_resolution_probe.js', import.meta.url)),
  'utf8',
).split(/^\/\/--- script$/m);
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
if (browser.version() !== WANT) {
  console.error('expected Chrome ' + WANT + ', got ' + browser.version());
  await browser.close();
  process.exit(2);
}
console.log('chrome ' + browser.version());
const page = await browser.newPage();
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
await page.setContent('<html><body></body></html>');
for (const content of scripts) await page.addScriptTag({ content });
if (errors.length) console.error('script errors: ' + errors.join('; '));
console.log(await page.evaluate(() => __out.join('|')));
await browser.close();
