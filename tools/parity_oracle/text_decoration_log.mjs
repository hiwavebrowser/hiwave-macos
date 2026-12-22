#!/usr/bin/env node
/**
 * text_decoration_log.mjs - where Chromium paints underlines, overlines and
 * line-throughs, how thick, and in what pattern.
 *
 *   PARITY_CHROME_PATH=<pinned Chrome for Testing> node text_decoration_log.mjs [--write]
 *
 * Reads text_decoration_cases.json. Each case is a cell of HTML whose text is
 * transparent and whose decorations are black, so the screenshot shows the
 * decoration alone. `rows` is the ink down the middle of the text
 * (`[y, 255 - gray]`, y from the cell's top) and `across` the ink along the
 * strongest row from the text's left edge, 48 px of it.
 */
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const url = new URL('./text_decoration_cases.json', import.meta.url);
const doc = JSON.parse(readFileSync(url, 'utf8'));
const write = process.argv.includes('--write');
const browser = await chromium.launch(getDeterministicLaunchOptions({ requirePinned: true }));
const page = await browser.newPage({ viewport: { width: 400, height: 120 }, deviceScaleFactor: 1 });
let bad = 0;
for (const c of doc.cases) {
  await page.setContent(`<!doctype html><style>body{margin:0;color:transparent}*,*::before{text-decoration-color:#000!important}${c.css || ''}</style><body>${c.html}`);
  const shot = (await page.screenshot()).toString('base64');
  const read = await page.evaluate(async ([png, x]) => {
    const image = new Image();
    image.src = 'data:image/png;base64,' + png;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = image.width; canvas.height = image.height;
    const context = canvas.getContext('2d');
    context.drawImage(image, 0, 0);
    const ink = (x, y) => 255 - context.getImageData(x, y, 1, 1).data[0];
    const rows = [];
    for (let y = 0; y < 120; y++) if (ink(x, y)) rows.push([y, ink(x, y)]);
    let best = 0, sum = -1;
    for (let y = 0; y < 120; y++) {
      let s = 0;
      for (let k = 0; k < 48; k++) s += ink(k, y);
      if (s > sum) { sum = s; best = y; }
    }
    return { rows, across: Array.from({ length: 48 }, (_, k) => ink(k, best)) };
  }, [shot, c.x ?? 20]);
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
