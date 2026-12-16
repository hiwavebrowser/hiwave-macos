// zstd_checksum_probe.mjs <out.json>: what the pinned Chrome (PARITY_CHROME_PATH) does with a zstd document whose
// content checksum is right, wrong, or cut off. A loopback server (http://127.0.0.1, potentially trustworthy)
// serves each page with Content-Encoding: zstd; for each the Accept-Encoding Chrome sent, the navigation's
// outcome and the page's text length are recorded. Playwright from PARITY_ORACLE_DIR (default tools/parity_oracle).
import { createServer } from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import zlib from 'zlib';
const ORACLE = process.env.PARITY_ORACLE_DIR || join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const html = Buffer.from('<!doctype html><title>z</title><p>' + 'zstd body '.repeat(200) + '</p>');
const good = zlib.zstdCompressSync(html, { params: { [zlib.constants.ZSTD_c_checksumFlag]: 1 } });
const bad = Buffer.from(good); bad[bad.length - 1] ^= 0xff;            // the 4-byte checksum is the frame's tail
const cut = good.subarray(0, good.length - 4);                          // the checksum missing
const bodies = { '/good.html': good, '/bad-checksum.html': bad, '/no-checksum-bytes.html': cut };
const sent = {};
const srv = createServer((req, res) => {
  sent[req.url] = req.headers['accept-encoding'] || null;
  const b = bodies[req.url];
  if (!b) { res.writeHead(404); res.end(); return; }
  res.writeHead(200, { 'content-type': 'text/html', 'content-encoding': 'zstd', 'content-length': b.length });
  res.end(b);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const base = 'http://127.0.0.1:' + srv.address().port;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const out = { chrome: browser.version(), html_bytes: html.length, zstd_bytes: good.length, pages: {} };
for (const path of Object.keys(bodies)) {
  const page = await browser.newPage();
  let row = {};
  page.on('requestfailed', r => { if (r.url().endsWith(path)) row.request_failed = r.failure()?.errorText ?? 'failed'; });
  try {
    const resp = await page.goto(base + path, { waitUntil: 'commit', timeout: 15000 });
    await page.waitForTimeout(1500);
    const text = await page.evaluate(() => document.body ? document.body.innerText.length : -1);
    Object.assign(row, { status: resp ? resp.status() : null, text_len: text, page_url_is_error: page.url().startsWith('chrome-error:') });
  } catch (e) {
    row.error = e.message.split('\n')[0].replace(/http:\/\/127\.0\.0\.1:\d+/, '');
  }
  row.accept_encoding_sent = sent[path] ?? null;
  out.pages[path] = row;
  await page.close();
}
await browser.close();
srv.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out));
