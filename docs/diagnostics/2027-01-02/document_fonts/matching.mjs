// What Chrome answers for page_matching.html + matching_probe.js on http://a.test/: which faces
// document.fonts.load() picks for families of several faces and every asked weight, style and width, what a
// FontFace made by script and added answers, and which shorthands check() takes. Writes page_matching.html (the
// families below as @font-face rules) and the answers.
//   node matching.mjs <dir with node_modules/playwright> <out.json>
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(process.argv[2] + '/');
const { chromium } = require('playwright');
const ahem = readFileSync(process.argv[2] + '/../../crates/rustkit-text/tests/fixtures/Ahem.ttf');

// Each family: its faces in the order declared, as [weight, style, stretch, unicode-range].
const families = {
  W1: [['100'], ['600']],
  W2: [['400'], ['700']],
  W3: [['300'], ['500'], ['900']],
  W4: [['200']],
  W5: [['500'], ['600']],
  W6: [['100 300'], ['400 900']],
  W7: [['300'], ['500']],
  W8: [['400'], ['400']],
  S1: [['400', 'normal'], ['400', 'italic'], ['700', 'normal']],
  S2: [['400', 'italic'], ['700', 'italic']],
  S3: [['400', 'oblique'], ['400', 'normal']],
  X1: [['400', 'normal', '75%'], ['400', 'normal', '100%'], ['400', 'normal', '125%']],
  X2: [['400', 'normal', '50%'], ['400', 'normal', '200%']],
  X3: [['400', 'normal', '75%'], ['700', 'normal', '100%']],
  X4: [['400', 'normal', '75% 125%'], ['400', 'normal', '150%']],
};
const unicode = { U1: [['400', 'normal', '100%', 'U+0-7F'], ['400', 'normal', '100%', 'U+80-FFFF']] };
let css = '';
for (const [family, faces] of Object.entries({ ...families, ...unicode })) {
  faces.forEach((f, i) => {
    css += `@font-face { font-family: ${family}; src: url(/ahem.ttf?${family}-${i}); font-weight: ${f[0]}; font-style: ${f[1] || 'normal'}; font-stretch: ${f[2] || '100%'};` + (f[3] ? ` unicode-range: ${f[3]};` : '') + ' }\n';
  });
}
const html = `<!doctype html><html><head><style>\n${css}</style></head><body><p>text</p></body></html>\n`;
writeFileSync(join(here, 'page_matching.html'), html);

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage();
await page.route('http://a.test/**', (route) => {
  const path = new URL(route.request().url()).pathname;
  if (path === '/') return route.fulfill({ status: 200, contentType: 'text/html', body: html });
  if (path === '/ahem.ttf') return route.fulfill({ status: 200, contentType: 'font/ttf', body: ahem });
  return route.fulfill({ status: 404, body: '' });
});
await page.goto('http://a.test/');
await page.evaluate(readFileSync(join(here, 'matching_probe.js'), 'utf8'));
await page.waitForFunction('window.fontDone === true', null, { timeout: 120000 });
const out = await page.evaluate('window.fontMatching');
const chrome = browser.version();
await browser.close();
writeFileSync(process.argv[3], JSON.stringify({ chrome, families: { ...families, ...unicode }, ...out }, null, 0).replace(/","/g, '",\n"') + '\n');
console.log(chrome, Object.keys(out.matching).length, 'matching cases');
console.log(JSON.stringify(out.texts)); console.log(JSON.stringify(out.script)); console.log(JSON.stringify(out.shorthand));
for (const k of ['normal 400 normal 20px W1', 'normal 400 normal 20px W7', 'normal 450 normal 20px W7', 'normal 500 normal 20px W2', 'normal 600 normal 20px W3', 'italic 400 normal 20px S1', 'normal 400 normal 20px S2', 'normal 400 condensed 20px X1', 'normal 400 expanded 20px X2', 'normal 400 normal 20px X2', 'normal 400 normal 20px W8']) console.log(k, '=>', out.matching[k]);
