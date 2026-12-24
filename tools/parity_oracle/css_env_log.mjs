// What Chrome for Testing computes for each env() page in css_env_cases.json: one computed property of #t, or
// its box. `--write` stores it in the case file, where crates/rustkit-engine/src/tests/css_env_tests.rs reads it.
// usage: PARITY_CHROME_PATH=... node css_env_log.mjs [--write]
import fs from 'node:fs';
import { chromium } from 'playwright';
const file = new URL('css_env_cases.json', import.meta.url).pathname;
const data = JSON.parse(fs.readFileSync(file, 'utf8'));
const [width, height] = data.viewport;
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
data.chrome = b.version();
for (const c of data.cases) {
  const p = await b.newPage({ viewport: { width, height } });
  const html = `<!doctype html>${c.head || ''}<style>body{margin:0}#t{padding-top:9px}${c.css}</style><div id="t" style="${c.inline || ''}"></div>`;
  await p.route('http://probe.test/**', (r) => r.fulfill({ contentType: 'text/html', body: html }));
  await p.goto('http://probe.test/page');
  c.expect = await p.evaluate((read) => {
    const t = document.getElementById('t');
    const r = t.getBoundingClientRect();
    return read === 'rect' ? [r.x, r.y, r.width, r.height].join(',') : getComputedStyle(t).getPropertyValue(read);
  }, c.read);
  console.log(c.name, '=>', c.expect);
  await p.close();
}
await b.close();
if (process.argv.includes('--write')) fs.writeFileSync(file, JSON.stringify(data, null, 1) + '\n');
