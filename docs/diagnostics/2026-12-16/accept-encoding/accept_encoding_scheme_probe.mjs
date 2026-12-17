// accept_encoding_scheme_probe.mjs <out.json>: the Accept-Encoding the pinned Chrome (PARITY_CHROME_PATH) sends over
// plain http to a loopback name (potentially trustworthy) and to a public-looking name (probe.test, mapped to
// 127.0.0.1 by --host-resolver-rules: the same server, not trustworthy). Playwright from PARITY_ORACLE_DIR.
import { createServer } from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = process.env.PARITY_ORACLE_DIR || join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');
const sent = {};
const srv = createServer((req, res) => {
  sent[(req.headers.host || '').replace(/:\d+$/, '') + req.url] = req.headers['accept-encoding'] || null;
  res.writeHead(200, { 'content-type': req.url.endsWith('.js') ? 'text/javascript' : 'text/html' });
  res.end(req.url.endsWith('.js') ? '1' : '<script src="/s.js"></script><p>x</p>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const port = srv.address().port;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true,
  args: ['--host-resolver-rules=MAP probe.test 127.0.0.1'] });
for (const host of ['127.0.0.1', 'localhost', 'probe.test']) {
  const page = await browser.newPage();
  await page.goto(`http://${host}:${port}/`, { waitUntil: 'load', timeout: 15000 }).catch(e => console.error(host, e.message.split('\n')[0]));
  await page.close();
}
const out = { chrome: browser.version(), sent };
await browser.close();
srv.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out));
