// Runs steps.json in Chrome (each step one task, a fresh page per test) and prints what the
// slotchange listeners logged. playwright resolves from the script's folder, so copy this file
// into tools/parity_oracle and run it there:
//   PARITY_CHROME_PATH=<CfT 148.0.7778.216> node slotchange_steps.mjs <path>/steps.json
import { chromium } from 'playwright';
import fs from 'fs';
const spec = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const out = { chrome: (await b.version()), tests: {} };
for (const t of spec.tests) {
  const p = await b.newPage();
  await p.setContent(spec.page);
  await p.evaluate(h => (0, eval)(h), spec.helpers);
  const res = [];
  for (const [kind, s] of t.steps) {
    const v = await p.evaluate(s => { const r = (0, eval)(s); return r === undefined ? null : String(r); }, s);
    await p.evaluate(() => new Promise(r => setTimeout(r, 0)));
    const logged = await p.evaluate(() => log.join(' '));
    res.push({ kind, value: v, logged });
    if (kind !== 'ev') await p.evaluate(() => take());
  }
  out.tests[t.name] = res; await p.close();
}
console.log(JSON.stringify(out, null, 1)); await b.close();
