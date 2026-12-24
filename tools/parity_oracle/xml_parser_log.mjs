// What Chrome for Testing answers for each case in xml_parser_cases.json (DOMParser's XML types). `--write` stores the
// answers, which crates/rustkit-bindings/src/xml_parser_tests.rs reads.
// usage: PARITY_CHROME_PATH=... node xml_parser_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const file = new URL('xml_parser_cases.json', import.meta.url).pathname;
const data = JSON.parse(fs.readFileSync(file, 'utf8'));
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
data.chrome = b.version();
const p = await b.newPage();
await p.setContent('<!doctype html><body></body>');
for (const c of data.cases) {
  c.expect = await p.evaluate((js) => String((0, eval)(js)), `${data.prelude};${c.js}`);
  console.log(c.name, '=>', c.expect);
}
await b.close();
if (process.argv.includes('--write')) fs.writeFileSync(file, JSON.stringify(data, null, 1) + '\n');
