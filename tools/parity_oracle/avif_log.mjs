// What the pinned Chromium draws for the AVIF test files (crates/rustkit-codecs/tests/fixtures/avif,
// made by docs/diagnostics/2026-12-24/avif/make_fixtures.py): each file's load or error, natural size
// and the pixels at its block centres, drawn 1:1 into a canvas. The decoder is tested against these
// (crates/rustkit-codecs/tests/avif_decode.rs).
//
//   node avif_log.mjs            print
//   node avif_log.mjs --write    print, and store in fixtures/avif/chrome-148.json
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const DIR = new URL('../../crates/rustkit-codecs/tests/fixtures/avif/', import.meta.url);
const FILES = ['basic', 'alpha', 'alpha_premul', 'orient6', 'orient2', 'anim', 'icc_p3', 'tall', 'deep10', 'trail8'];
const PAGE = `<!doctype html><picture><source type="image/avif" srcset="basic.avif"><img id="pic" src="none.png"></picture>
${FILES.map((f) => `<img id="${f}" src="${f}.avif">`).join('')}`;

const server = createServer((req, res) => {
  const name = req.url.slice(1);
  if (name === 'page.html') {
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(PAGE);
  }
  try {
    const body = readFileSync(new URL(name, DIR));
    res.writeHead(200, { 'content-type': 'image/avif' });
    res.end(body);
  } catch {
    res.writeHead(404);
    res.end();
  }
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const browser = await chromium.launch(getDeterministicLaunchOptions({ requirePinned: true }));
const page = await browser.newPage();
await page.goto(`http://127.0.0.1:${server.address().port}/page.html`, { waitUntil: 'load' });
const out = await page.evaluate((files) => {
  const points = { tall: [[8, 500], [8, 1500]] };
  const blocks = [[16, 9], [48, 9], [16, 27], [48, 27]];
  const r = {};
  for (const f of files) {
    const img = document.getElementById(f);
    const e = { loaded: img.complete && img.naturalWidth > 0, w: img.naturalWidth, h: img.naturalHeight };
    if (e.loaded) {
      const c = document.createElement('canvas');
      c.width = img.naturalWidth;
      c.height = img.naturalHeight;
      const g = c.getContext('2d');
      g.drawImage(img, 0, 0);
      e.px = (points[f] || blocks).map(([x, y]) => Array.from(g.getImageData(x, y, 1, 1).data));
    }
    r[f] = e;
  }
  r.picture = document.getElementById('pic').currentSrc.split('/').pop();
  return r;
}, FILES);
out.chrome = browser.version();
console.log(JSON.stringify(out, null, 1));
if (process.argv.includes('--write')) writeFileSync(new URL('chrome-148.json', DIR), JSON.stringify(out, null, 1) + '\n');
await browser.close();
server.close();
