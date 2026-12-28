// What Chrome for Testing makes of a top-level video, audio, image, text or JSON response: the document's
// markup, its boxes and styles, whether it plays, and what it asks the server for.
//   PARITY_CHROME_PATH=<chrome> node tools/parity_oracle/media_document_cases.mjs [--write]
import { createServer } from 'http';
import { readFileSync, writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { chromium } from 'playwright';

const HERE = dirname(fileURLToPath(import.meta.url));
const read = (p) => readFileSync(join(HERE, '..', '..', p));
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64');
const video = read(process.argv.find((a) => a.startsWith('--video='))?.slice(8) || 'tools/media_fixtures/color-steps.mp4');
const wav = (() => { const n = 8000, b = Buffer.alloc(44 + n); b.write('RIFF', 0); b.writeUInt32LE(36 + n, 4); b.write('WAVEfmt ', 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22); b.writeUInt32LE(8000, 24); b.writeUInt32LE(8000, 28); b.writeUInt16LE(1, 32); b.writeUInt16LE(8, 34); b.write('data', 36); b.writeUInt32LE(n, 40); b.fill(128, 44); return b; })();
const CASES = {
  '/clip.mp4': ['video/mp4', video], '/tone.wav': ['audio/wav', wav], '/pic.png': ['image/png', png],
  '/a%20%26%20b.png?x=1&y="2"': ['image/png', png], '/note.txt': ['text/plain', 'a <b>b</b>\n  c'], '/data.json': ['application/json', '{"a": [1, "<b>"]}'],
};
let log = [];
const server = createServer((req, res) => {
  if (req.url === '/start') { res.setHeader('content-type', 'text/html'); return res.end('<a id=a href="' + server.next.replaceAll('&', '&amp;').replaceAll('"', '&quot;') + '" style="display:block;height:100px">go</a>'); }
  const path = req.url.split('?')[0];
  const hit = Object.entries(CASES).find(([k]) => k.split('?')[0] === path);
  if (!hit) { res.statusCode = 404; return res.end(); }
  log.push([req.url, req.headers.range || '-', req.headers['sec-fetch-dest']].join(' '));
  const [type, body] = hit[1], all = Buffer.from(body), m = /bytes=(\d+)-(\d*)/.exec(req.headers.range || '');
  res.setHeader('content-type', type); res.setHeader('accept-ranges', 'bytes');
  if (m) { const from = +m[1], to = m[2] ? +m[2] : all.length - 1; res.statusCode = 206; res.setHeader('content-range', `bytes ${from}-${to}/${all.length}`); return res.end(all.subarray(from, to + 1)); }
  res.end(all);
});
await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
const base = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const cases = [];
for (const url of Object.keys(CASES)) {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  server.next = url; log = [];
  await page.goto(base + '/start');
  await page.click('#a');
  await page.waitForTimeout(1200);
  const seen = await page.evaluate(() => {
    const m = document.querySelector('video,audio,img,pre'), r = m.getBoundingClientRect(), s = getComputedStyle(m), b = getComputedStyle(document.body);
    return { html: document.documentElement.outerHTML, title: document.title, contentType: document.contentType, compat: document.compatMode,
      element: m.localName, box: [r.x, r.y, r.width, r.height], position: s.position, margin: s.margin, body: { background: b.backgroundColor, margin: b.margin, height: b.height, display: b.display },
      html_background: getComputedStyle(document.documentElement).backgroundColor, paused: m.paused, time: m.currentTime > 0, muted: m.muted };
  });
  cases.push({ url, type: CASES[url][0], chrome: { ...seen, html: seen.html.replaceAll(base, '{A}'), requests: log } });
  console.log(JSON.stringify(cases.at(-1)));
  await page.close();
}
if (process.argv.includes('--write')) writeFileSync(join(HERE, 'media_document_cases.json'), JSON.stringify({ chrome_version: browser.version(), cases }, null, 1) + '\n');
console.log(browser.version());
await browser.close(); server.close();
