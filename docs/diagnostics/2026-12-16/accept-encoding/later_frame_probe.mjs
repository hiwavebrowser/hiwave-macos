// later_frame_probe.mjs <out.json>: what the pinned Chrome (PARITY_CHROME_PATH) does with a body of two zstd frames
// (or two gzip members) whose second one fails: a bad checksum, bytes that are not a frame, or cut off. A loopback
// server serves each with Content-Encoding; a same-origin fetch() records the decoded length or the error, and a
// navigation records whether the document loaded. Playwright from PARITY_ORACLE_DIR (default tools/parity_oracle).
import { createServer } from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import zlib from 'zlib';
const ORACLE = process.env.PARITY_ORACLE_DIR || join(dirname(fileURLToPath(import.meta.url)), '../../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');

const part = (s) => Buffer.from('<p>' + s.repeat(300) + '</p>');
const a = part('first frame '), b = part('second frame ');
const zs = (x) => zlib.zstdCompressSync(x, { params: { [zlib.constants.ZSTD_c_checksumFlag]: 1 } });
const z1 = zs(a), z2 = zs(b);
const z2bad = Buffer.from(z2); z2bad[z2bad.length - 1] ^= 0xff;       // second frame's checksum wrong
const g1 = zlib.gzipSync(a), g2 = zlib.gzipSync(b);
const g2bad = Buffer.from(g2); g2bad[g2bad.length - 5] ^= 0xff;       // second member's CRC32 wrong
const junk = Buffer.from('not a frame at all, just bytes');
const cases = {
  '/zstd-two-good': ['zstd', Buffer.concat([z1, z2])],
  '/zstd-second-bad-checksum': ['zstd', Buffer.concat([z1, z2bad])],
  '/zstd-second-not-a-frame': ['zstd', Buffer.concat([z1, junk])],
  '/zstd-second-cut-off': ['zstd', Buffer.concat([z1, z2.subarray(0, z2.length >> 1)])],
  '/gzip-two-good': ['gzip', Buffer.concat([g1, g2])],
  '/gzip-second-bad-crc': ['gzip', Buffer.concat([g1, g2bad])],
  '/gzip-second-not-a-member': ['gzip', Buffer.concat([g1, junk])],
  '/gzip-second-cut-off': ['gzip', Buffer.concat([g1, g2.subarray(0, g2.length >> 1)])],
};
const srv = createServer((req, res) => {
  const c = cases[req.url.split('?')[0]];
  if (!c) { res.writeHead(200, { 'content-type': 'text/html' }); res.end('<!doctype html><title>o</title>'); return; }
  res.writeHead(200, { 'content-type': 'text/html', 'content-encoding': c[0], 'content-length': c[1].length });
  res.end(c[1]);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const base = 'http://127.0.0.1:' + srv.address().port;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const out = { chrome: browser.version(), first_len: a.length, second_len: b.length, cases: {} };
const page = await browser.newPage();
await page.goto(base + '/');
for (const path of Object.keys(cases)) {
  const fetched = await page.evaluate(async (u) => {
    try { const r = await fetch(u); const buf = await r.arrayBuffer(); return { status: r.status, decoded_len: buf.byteLength }; }
    catch (e) { return { error: String(e) }; }
  }, path + '?f');
  const nav = await browser.newPage();
  let failed = null;
  nav.on('requestfailed', r => { failed = r.failure()?.errorText ?? 'failed'; });
  let navrow = {};
  try {
    await nav.goto(base + path, { waitUntil: 'load', timeout: 15000 });
    navrow = { text_len: await nav.evaluate(() => document.body ? document.body.innerText.length : -1), error_page: nav.url().startsWith('chrome-error:') };
  } catch (e) { navrow = { error: e.message.split('\n')[0].replace(/http:\/\/127\.0\.0\.1:\d+/, '') }; }
  navrow.request_failed = failed;
  await nav.close();
  out.cases[path] = { fetch: fetched, navigation: navrow };
}
await browser.close();
srv.close();
writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + '\n');
console.log(JSON.stringify(out, null, 1));
