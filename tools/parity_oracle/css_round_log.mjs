// What Chrome for Testing computes for each page in css_round_cases.json (round(), mod(), rem()): one property of #t.
// `--write` stores it in the case file, where crates/rustkit-engine/src/tests/css_round_tests.rs reads it.
// usage: PARITY_CHROME_PATH=... node css_round_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const file = new URL('css_round_cases.json', import.meta.url).pathname;
const data = JSON.parse(fs.readFileSync(file, 'utf8'));
const [width, height] = data.viewport;
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
data.chrome = b.version();
const p = await b.newPage({ viewport: { width, height } });
for (const c of data.cases) {
  await p.setContent(`<!doctype html><style>body{margin:0}#t{width:9px;height:9px}${c.css}</style><div id="t"></div>`);
  c.expect = await p.evaluate((read) => getComputedStyle(document.getElementById('t')).getPropertyValue(read), c.read);
  console.log(c.name, '=>', c.expect);
}
await b.close();
if (process.argv.includes('--write')) fs.writeFileSync(file, JSON.stringify(data, null, 1) + '\n');
