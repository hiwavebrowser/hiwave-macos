// What Chrome for Testing answers for each case in slotchange_cases.json. `--write` stores the answers, which
// crates/rustkit-engine/src/tests/slotchange_tests.rs reads. Usage: PARITY_CHROME_PATH=... node slotchange_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const file = new URL('slotchange_cases.json', import.meta.url).pathname;
const data = JSON.parse(fs.readFileSync(file, 'utf8'));
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
data.chrome = b.version();
const p = await b.newPage();
for (const c of data.cases) {
  if (c.page) {
    await p.setContent(c.page);
    await p.waitForTimeout(50);
    c.expect = await p.evaluate(() => window.out);
    console.log(c.name, '=>', c.expect);
    continue;
  }
  await p.setContent('<!doctype html><body></body>');
  c.expect = await p.evaluate((js) => (0, eval)(js), `(async function () { ${data.prelude}; ${c.js} })()`);
  console.log(c.name, '=>', c.expect);
}
await b.close();
if (process.argv.includes('--write')) fs.writeFileSync(file, JSON.stringify(data, null, 1) + '\n');
