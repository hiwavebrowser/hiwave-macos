// What `in`, hasOwnProperty, Object.keys and for...in answer for CSS property
// names on style declarations (style_in_cases.json), in the pinned Chromium.
// The engine is tested against these answers (crates/rustkit-bindings,
// style_in_tests). With --write it also stores Chromium's CSS property names
// (every property accessor on the prototype chain, as its dashed name), which the test
// uses to tell a CSS property from any other name.
//
//   node style_in_log.mjs            print
//   node style_in_log.mjs --write    print, and store in the case file
import { readFileSync, writeFileSync } from 'node:fs';
import { chromium } from 'playwright';

const FILE = new URL('./style_in_cases.json', import.meta.url);
const data = JSON.parse(readFileSync(FILE, 'utf8'));
const browser = await chromium.launch();
console.log('chrome ' + browser.version());
const page = await browser.newPage();
for (const c of data.cases) {
  await page.setContent(data.page);
  c.chrome = await page.evaluate((js) => {
    try { return String((0, eval)(js)); } catch (e) { return 'THREW ' + e.name; }
  }, c.js);
  console.log(c.name + ': ' + c.chrome);
}
await page.setContent(data.page);
// Every CSS property Chromium exposes, as its dashed name: the accessors on
// the prototype chain, each camel-cased or webkit-cased name turned back.
const names = await page.evaluate(() => {
  const skip = new Set(['cssText', 'length', 'parentRule', 'cssFloat']);
  const out = new Set();
  for (let p = Object.getPrototypeOf(document.body.style); p && p !== Object.prototype; p = Object.getPrototypeOf(p)) {
    for (const n of Object.getOwnPropertyNames(p)) {
      const d = Object.getOwnPropertyDescriptor(p, n);
      if (!d || typeof d.get !== 'function' || skip.has(n)) continue;
      out.add(n.includes('-') ? n : n.replace(/^webkit(?=[A-Z])/, 'Webkit').replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()));
    }
  }
  return [...out].sort();
});
const chain = await page.evaluate(() => {
  const out = [];
  for (let p = Object.getPrototypeOf(document.body.style); p && p !== Object.prototype; p = Object.getPrototypeOf(p)) {
    out.push(p.constructor.name + ':' + Object.getOwnPropertyNames(p).length);
  }
  return out.join(' > ');
});
console.log('prototype chain ' + chain + '; ' + names.length + ' dashed names');
if (process.argv.includes('--write')) {
  data.chrome = browser.version();
  data.chrome_prototype_chain = chain;
  data.chrome_css_properties = names;
  writeFileSync(FILE, JSON.stringify(data, null, 1) + '\n');
}
await browser.close();
