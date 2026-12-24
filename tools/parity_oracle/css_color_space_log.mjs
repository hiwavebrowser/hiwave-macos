#!/usr/bin/env node
/**
 * css_color_space_log.mjs - what Chromium paints for the css-color-4 and
 * css-color-5 colours and gradient interpolation spaces.
 *
 *   PARITY_CHROME_PATH=<pinned Chrome for Testing> node css_color_space_log.mjs [--write]
 *
 * Reads css_color_space_cases.json. `colors` are painted as a cell's background,
 * `gradients` as a 101px wide one, over white, and read off a screenshot as
 * sRGB bytes: a gradient at x = 0, 25, 50, 75 and 100. A value Chromium does not
 * take reads as the white behind it. With --write the answers are stored;
 * without, every case that differs is printed and the exit code is 1.
 */
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const url = new URL('./css_color_space_cases.json', import.meta.url);
const doc = JSON.parse(readFileSync(url, 'utf8'));
const write = process.argv.includes('--write');
const browser = await chromium.launch(getDeterministicLaunchOptions({ requirePinned: true }));
const page = await browser.newPage({ viewport: { width: 1200, height: 900 }, deviceScaleFactor: 1 });
let bad = 0;
for (const family of ['colors', 'gradients']) {
  const cases = doc[family];
  const cell = (i) => [(i % 11) * 105, Math.floor(i / 11) * 12];
  await page.setContent('<!doctype html><style>body{margin:0;background:#fff}i{position:absolute;width:101px;height:10px}</style><body>'
    + cases.map((c, i) => `<i style="left:${cell(i)[0]}px;top:${cell(i)[1]}px;background:${c.value}"></i>`).join(''));
  const shot = (await page.screenshot()).toString('base64');
  const xs = family === 'colors' ? [50] : [0, 25, 50, 75, 100];
  const reads = await page.evaluate(async ([png, points]) => {
    const image = new Image();
    image.src = 'data:image/png;base64,' + png;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = image.width; canvas.height = image.height;
    const context = canvas.getContext('2d');
    context.drawImage(image, 0, 0);
    return points.map((ps) => ps.map(([x, y]) => [...context.getImageData(x, y, 1, 1).data].slice(0, 3)));
  }, [shot, cases.map((_, i) => xs.map((x) => [cell(i)[0] + x, cell(i)[1] + 5]))]);
  cases.forEach((c, i) => {
    const read = family === 'colors' ? reads[i][0] : reads[i];
    if (write) c.chrome = read;
    else if (JSON.stringify(c.chrome) !== JSON.stringify(read)) { bad++; console.log(c.value, JSON.stringify(c.chrome), JSON.stringify(read)); }
  });
}
const version = browser.version();
console.log('chromium', version);
await browser.close();
if (write) {
  doc.oracle = version;
  writeFileSync(url, JSON.stringify(doc, null, 1) + '\n');
}
process.exit(bad ? 1 : 0);
