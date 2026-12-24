#!/usr/bin/env node
/**
 * negative_calc_log.mjs - the pinned Chromium's answers for negative_calc_tests.rs: negative calc()
 * with a variable in margin (GitHub's menu links: `margin: calc(-1 * var(--base-size-12))`), inset,
 * letter-spacing, text-indent and translate, and padding refusing negative values.
 *
 *   node negative_calc_log.mjs [--write]
 *
 * Reads negative_calc_cases.json; with --write stores each answer in `chrome`, without it prints the
 * cases whose stored answer differs and exits 1.
 */
import { chromium } from 'playwright';
import { readFileSync, writeFileSync } from 'fs';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const url = new URL('./negative_calc_cases.json', import.meta.url);
const doc = JSON.parse(readFileSync(url, 'utf8'));
const write = process.argv.includes('--write');

// The same page as page_of() in negative_calc_tests.rs.
const page_html = '<!doctype html><style>:root{--s:12px;--r:.75rem}body{margin:0}'
  + '.w{padding:20px;width:200px}.box{width:100px;height:10px}\n'
  + doc.cases.map((c) => `#${c.id}{${c.decl}}`).join('\n')
  + '</style><body>' + doc.cases.map((c) => `<div class=w><div id=${c.id} class=box></div></div>`).join('') + '</body>';

const browser = await chromium.launch(getDeterministicLaunchOptions({ requirePinned: true }));
const page = await browser.newPage({ viewport: { width: 400, height: 300 } });
await page.setContent(page_html, { waitUntil: 'load' });
const reads = await page.evaluate((cases) => cases.map((c) => {
  const e = document.getElementById(c.id);
  const r = e.getBoundingClientRect();
  return c.read.map((p) => p === 'rect'
    ? [r.x, r.y + window.scrollY, r.width, r.height].map(Math.round).join(',')
    : getComputedStyle(e).getPropertyValue(p));
}), doc.cases);
let bad = 0;
reads.forEach((r, i) => {
  const c = doc.cases[i];
  if (write) c.chrome = r;
  else if (JSON.stringify(c.chrome) !== JSON.stringify(r)) { bad++; console.log(c.id, JSON.stringify(c.chrome), JSON.stringify(r)); }
  console.log(c.id, c.decl, '=>', JSON.stringify(r));
});
const version = browser.version();
console.log('chromium', version);
await browser.close();
if (version !== doc.oracle) { console.log('wrong oracle, wanted', doc.oracle); process.exit(1); }
if (write) writeFileSync(url, JSON.stringify(doc, null, 1) + '\n');
process.exit(bad ? 1 : 0);
