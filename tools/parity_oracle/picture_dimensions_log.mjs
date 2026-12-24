// The size of an <img> in a <picture>: the chosen <source>'s width and height attributes stand in for the <img>'s.
// Each case is laid out at 800 px, resized to 400 px and back, so a media query changes the source in the same page.
// Writes tools/parity_oracle/picture_dimensions_cases.json (what Chrome for Testing 148 answered) with --write.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/picture_dimensions_log.mjs [--write]
import { chromium } from 'playwright';
import { writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const svg = (w, h, c) => 'data:image/svg+xml;base64,' + Buffer.from(
  `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><rect width="${w}" height="${h}" fill="${c}"/></svg>`).toString('base64');
const WIDE = svg(120, 40, 'green'), SMALL = svg(30, 30, 'blue'); // natural 120x40 and 30x30
const pic = (source, img = 'width=25 height=25') => `<picture>${source}<img src="${SMALL}" ${img}></picture>`;
const src = (attrs, media = '(min-width: 500px)') => `<source srcset="${WIDE}" media="${media}" ${attrs}>`;

// [name, body, script run before measuring at 800 px (optional)]
const CASES = [
  ['both', pic(src('width=84 height=29'))],
  ['width-only', pic(src('width=84'))],
  ['height-only', pic(src('height=29'))],
  ['neither', pic(src(''))],
  ['img-has-none', pic(src('width=84 height=29'), '')],
  ['width-only-img-has-none', pic(src('width=84'), '')],
  ['css-width-auto-height', '<style>img{width:60px;height:auto}</style>' + pic(src('width=84 height=29'))],
  ['css-height-auto-one-attr', '<style>img{height:auto}</style>' + pic(src('width=84'))],
  ['percent', pic(src('width="50%" height=29'))],
  ['not-a-number', pic(src('width=abc height=29'))],
  ['both-not-numbers', pic(src('width=abc height=def'))],
  ['empty', pic(src('width="" height=""'))],
  ['zero', pic(src('width=0 height=29'))],
  ['second-source-chosen', pic(src('width=84 height=29', '(min-width: 5000px)') + src('width=70 height=20'))],
  ['type-not-supported', pic(src('width=84 height=29 type="image/nope"'))],
  ['source-without-srcset', pic('<source media="(min-width: 500px)" width=84 height=29>')],
  ['source-after-img', `<picture><img src="${SMALL}" width=25 height=25>${src('width=84 height=29')}</picture>`],
  ['not-in-a-picture', `<div>${src('width=84 height=29')}<img src="${SMALL}" width=25 height=25></div>`],
  ['two-sources-one-per-width', pic(src('width=84 height=29') + src('width=50 height=10', '(max-width: 499px)'))],
  ['script-sets-the-sources-width', pic(src('width=84 height=29')), "document.querySelector('source').setAttribute('width', '100')"],
  ['script-removes-both', pic(src('width=84 height=29')), "let s = document.querySelector('source'); s.removeAttribute('width'); s.removeAttribute('height')"],
  ['script-sets-the-imgs-width', pic(src('width=84 height=29')), "document.querySelector('img').setAttribute('width', '100')"],
];

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const page = await browser.newPage();
const cases = [];
for (const [name, body, script] of CASES) {
  const html = `<!doctype html><style>body{margin:0}</style>${body}`;
  await page.setViewportSize({ width: 800, height: 600 });
  await page.setContent(html);
  const read = async () => {
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    await page.waitForFunction(() => document.querySelector('img').complete);
    return page.evaluate((wide) => {
      const i = document.querySelector('img'), r = i.getBoundingClientRect(), n = (v) => Math.round(v * 100) / 100;
      return { size: [n(r.width), n(r.height)], wide: i.currentSrc === wide, idl: [i.width, i.height], ratio: getComputedStyle(i).aspectRatio };
    }, WIDE);
  };
  if (script) await page.evaluate(script);
  const at800 = await read();
  await page.setViewportSize({ width: 400, height: 600 });
  const at400 = await read();
  await page.setViewportSize({ width: 800, height: 600 });
  const back = await read();
  if (JSON.stringify(back) !== JSON.stringify(at800)) throw new Error(`${name}: ${JSON.stringify(at800)} then ${JSON.stringify(back)}`);
  console.log(name.padEnd(32), JSON.stringify(at800), JSON.stringify(at400));
  cases.push({ name, html, ...(script && { script }), at800, at400 });
}
await browser.close();
if (process.argv.includes('--write')) {
  writeFileSync(join(dirname(fileURLToPath(import.meta.url)), 'picture_dimensions_cases.json'), JSON.stringify({ chrome: PIN, cases }, null, 1) + '\n');
}
