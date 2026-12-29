// form_validity_probe.mjs <out.json>: each form_validity_cases.json row in the pinned Chrome (PARITY_CHROME_PATH), en-US.
import { readFileSync, writeFileSync } from 'fs';
import { createRequire } from 'module';
const { chromium } = createRequire(new URL('../../../tools/parity_oracle/package.json', import.meta.url))('playwright');
const cases = JSON.parse(readFileSync(new URL('form_validity_cases.json', import.meta.url)));
const read = readFileSync(new URL('form_validity_read.js', import.meta.url), 'utf8');
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await (await browser.newContext({ locale: 'en-US' })).newPage();
const rows = {};
for (const c of cases) {
  await p.setContent('<!doctype html><body>' + c.html);
  rows[c.name] = await p.evaluate(`(${read})(${JSON.stringify(c.setup)})`);
}
const result = { chrome: browser.version(), rows };
await browser.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
