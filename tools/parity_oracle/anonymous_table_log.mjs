// Boxes in the anonymous table, row and cell CSS wraps around misplaced children: the size of `#o`, the size of `#t`, and whether `#t`
// (green) is painted at its centre. Writes tools/parity_oracle/anonymous_table_cases.json (Chrome for Testing 148) with --write.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/anonymous_table_log.mjs [--write]
import { chromium } from 'playwright';
import { writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const CSS = 'body{margin:0;font-size:0}#t{background:rgb(0,128,0)}.b{display:inline-block;width:40px;height:20px}';
const T = '<div id=t style="height:20px;width:60px"></div>', TWO = '<span class=b id=t></span> <span class=b></span>';
const CASES = [
  ['wikipedia-thumbnail', '<style>figure{display:table;float:right;margin:0;border:1px solid}a{display:block;position:relative}figcaption{display:table-caption;height:10px}img{margin:3px;height:auto;max-width:calc(100% - 6px)}</style><figure id=o><a><img id=t width=100 height=50></a><figcaption></figcaption></figure>'],
  ['block-in-table', `<div id=o style="display:table">${T}</div>`],
  ['block-in-inline-table', `<div id=o style="display:inline-table">${T}</div>`],
  ['block-in-row', `<div style="display:table"><div id=o style="display:table-row">${T}</div></div>`],
  ['block-in-row-group', `<div style="display:table"><div id=o style="display:table-row-group">${T}</div></div>`],
  ['cell-in-table', `<div style="display:table"><div id=o style="display:table-cell">${T}</div></div>`],
  ['cell-in-block', `<div><div id=o style="display:table-cell">${T}</div></div>`],
  ['cell-in-inline', `<span><span id=o style="display:table-cell">${T}</span></span>`],
  ['row-in-block', `<div><div id=o style="display:table-row"><div style="display:table-cell">${T}</div></div></div>`],
  ['positioned-in-table', `<div id=o style="display:table"><div style="position:relative">${T}</div></div>`],
  ['two-inline-blocks-in-table', `<div id=o style="display:table">${TWO}</div>`],
  ['two-inline-blocks-in-row', `<div id=o style="display:table"><div style="display:table-row">${TWO}</div></div>`],
  ['two-inline-blocks-in-cell-in-block', `<div><div id=o style="display:table-cell">${TWO}</div></div>`],
  ['two-inline-blocks-in-a-wide-table', `<div id=o style="display:table;width:300px">${TWO}</div>`],
  ['half-width-child-in-table', '<div id=o style="display:table;width:300px"><div id=t style="width:50%;height:20px"></div></div>'],
  ['faded-table', `<div id=o style="display:table;opacity:0">${T}</div>`],
  ['hidden-table', `<div id=o style="display:table;visibility:hidden">${T}</div>`],
];
const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
const reader = await browser.newPage();
const cases = [];
for (const [name, body] of CASES) {
  const html = `<!doctype html><style>${CSS}</style>${body}`;
  await page.setContent(html);
  const got = await page.evaluate(() => {
    const box = (id) => { const r = document.getElementById(id).getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map((v) => Math.round(v * 100) / 100); };
    return { o: box('o'), t: box('t') };
  });
  const png = (await page.screenshot()).toString('base64');
  const [x, y] = [got.t[0] + got.t[2] / 2, got.t[1] + got.t[3] / 2];
  const rgb = await reader.evaluate(async ({ png, x, y }) => {
    const i = new Image(); i.src = 'data:image/png;base64,' + png; await i.decode();
    const c = document.createElement('canvas'); c.width = i.width; c.height = i.height;
    const g = c.getContext('2d'); g.drawImage(i, 0, 0); return [...g.getImageData(x, y, 1, 1).data].slice(0, 3);
  }, { png, x, y });
  const painted = rgb.join() === '0,128,0';
  console.log(name.padEnd(36), JSON.stringify(got), 'painted', painted);
  cases.push({ name, html, ...got, painted });
}
await browser.close();
if (process.argv.includes('--write')) {
  writeFileSync(join(dirname(fileURLToPath(import.meta.url)), 'anonymous_table_cases.json'), JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
}
