#!/usr/bin/env node
/**
 * canvas_background_log.mjs - what Chromium paints the canvas with (CSS 2.1
 * section 14.2: html's background, else body's).
 *
 *   PARITY_CHROME_PATH=<pinned Chrome for Testing> node canvas_background_log.mjs [--write]
 *
 * Reads canvas_background_cases.json and the pixels at each case's points, after
 * scrolling to `scroll`. The system colour scheme is pinned to light.
 */
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const url = new URL('./canvas_background_cases.json', import.meta.url);
const doc = JSON.parse(readFileSync(url, 'utf8'));
const write = process.argv.includes('--write');
const browser = await chromium.launch(getDeterministicLaunchOptions({ requirePinned: true }));
const page = await browser.newPage({ viewport: { width: 400, height: 300 }, deviceScaleFactor: 1, colorScheme: 'light' });
const reader = await browser.newPage();
let bad = 0;
for (const c of doc.cases) {
  await page.setContent(c.html, { waitUntil: 'load' });
  await page.evaluate((y) => scrollTo(0, y), c.scroll);
  const shot = (await page.screenshot()).toString('base64');
  const read = await reader.evaluate(async ([png, points]) => {
    const image = new Image();
    image.src = 'data:image/png;base64,' + png;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = image.width; canvas.height = image.height;
    const context = canvas.getContext('2d');
    context.drawImage(image, 0, 0);
    return points.map(([x, y]) => [...context.getImageData(x, y, 1, 1).data].slice(0, 3));
  }, [shot, c.points]);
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
