// The pinned Chromium's answers for a case file: each case is a page (`html`) and one expression (`js`)
// whose string value is stored as `chrome`. Engine tests load the same page and compare.
//
//   node css_cases_log.mjs <file.json>            print
//   node css_cases_log.mjs <file.json> --write    print, and store in the file
import { readFileSync, writeFileSync } from 'node:fs';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const file = process.argv[2];
const data = JSON.parse(readFileSync(file, 'utf8'));
// `"scrollbars": true` in the file: Playwright hides them by default.
const shown = data.scrollbars ? { ignoreDefaultArgs: ['--hide-scrollbars'] } : {};
const browser = await chromium.launch({ ...getDeterministicLaunchOptions({ requirePinned: true }), ...shown });
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
for (const c of data.cases) {
  await page.setContent(c.html);
  c.chrome = String(await page.evaluate(c.js));
  console.log(c.name + ': ' + c.chrome);
}
if (process.argv.includes('--write')) {
  data.chrome = browser.version();
  writeFileSync(file, JSON.stringify(data, null, 1) + '\n');
}
await browser.close();
