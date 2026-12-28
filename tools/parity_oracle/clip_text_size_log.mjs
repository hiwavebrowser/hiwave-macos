#!/usr/bin/env node
/**
 * clip_text_size_log.mjs - the colours Chromium shows through the glyphs of a
 * `background-clip: text` box whose gradient has a size and a position.
 *
 *   PARITY_CHROME_PATH=<pinned Chrome for Testing> node clip_text_size_log.mjs [--write]
 *
 * Reads clip_text_size_cases.json. The text is Ahem's full squares, so every
 * point of the box is glyph. `boxes` are the same box with no text clip. With --write the colours at `points` are stored;
 * without, every case that differs is printed and the exit code is 1.
 */
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const url = new URL('./clip_text_size_cases.json', import.meta.url);
const ahem = readFileSync(new URL('../../crates/rustkit-text/tests/fixtures/Ahem.ttf', import.meta.url)).toString('base64');
const doc = JSON.parse(readFileSync(url, 'utf8'));
const write = process.argv.includes('--write');
const browser = await chromium.launch(getDeterministicLaunchOptions({ requirePinned: true }));
const page = await browser.newPage({ viewport: { width: 400, height: 100 }, deviceScaleFactor: 1 });
let bad = 0;
for (const c of [...doc.cases, ...doc.boxes]) {
  const clip = doc.boxes.includes(c) ? '' : ';-webkit-background-clip:text';
  await page.setContent(`<!doctype html><style>@font-face{font-family:Ahem;src:url(data:font/ttf;base64,${ahem})}
body{margin:0;background:#fff}h1{margin:0;width:400px;height:100px;font:100px/100px Ahem;${c.css}${clip};color:transparent}</style><h1>XXXX</h1>`);
  await page.evaluate(() => document.fonts.ready);
  const shot = (await page.screenshot()).toString('base64');
  const read = await page.evaluate(async ([png, points]) => {
    const image = new Image();
    image.src = 'data:image/png;base64,' + png;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = image.width; canvas.height = image.height;
    const context = canvas.getContext('2d');
    context.drawImage(image, 0, 0);
    return points.map(([x, y]) => [...context.getImageData(x, y, 1, 1).data].slice(0, 3));
  }, [shot, doc.points]);
  if (write) c.chrome = read;
  else if (JSON.stringify(c.chrome) !== JSON.stringify(read)) { bad++; console.log(c.name, JSON.stringify(c.chrome), JSON.stringify(read)); }
}
const version = browser.version();
console.log('chromium', version);
await browser.close();
if (write) {
  doc.oracle = version;
  writeFileSync(url, JSON.stringify(doc, null, 1) + '\n');
}
process.exit(bad ? 1 : 0);
