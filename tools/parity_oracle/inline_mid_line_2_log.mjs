// Row INLINE-MID-LINE-2: the rest of INLINE-MID-LINE (#1422). A span whose text does not fit the
// rest of the current line starts on that line and wraps from there (CSS2 9.4.2), also when the
// line is centred or right-aligned, and when the lines sit beside a float (each line box is
// shortened by the float, 9.5). #1422 handled left-aligned lines with no floats only; in the other
// cases RustKit still moves the whole span down to the next line.
// Records the block's height, the span's fragments (getClientRects) and bounding rect, and the
// rects of the content before (#n) and after (#t) it and of the float (#f). The same pages are the
// rustkit-engine test inline_mid_line_2_tests.
// Writes docs/diagnostics/2026-11-23/inline_mid_line_2_cft148.json.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/inline_mid_line_2_log.mjs
import { chromium } from 'playwright';
import { writeFileSync, mkdirSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const RECEIPT = join(dirname(fileURLToPath(import.meta.url)), '../../docs/diagnostics/2026-11-23/inline_mid_line_2_cft148.json');
const TEXT = 'HiWave analytics are 100% local and private. We track only domain names, never full URLs, ' +
  'page titles, or search queries. All data stays on your device and is never sent to any server.';
const LEFT_FLOAT = '<div id=f style="float:left;width:120px;height:40px"></div>';
const RIGHT_FLOAT = '<div id=f style="float:right;width:120px;height:40px"></div>';
// [label, block family, extra block style, the block's inner HTML]
const CASES = [];
for (const family of ['Arial', "'Segoe UI'"]) {
  for (const align of ['center', 'right']) {
    CASES.push([`${family}: ${align}: span after text`, family, `text-align:${align}`, `<b id=n>Lead</b> <span id=s>${TEXT}</span>`]);
    CASES.push([`${family}: ${align}: span after text, text after it`, family, `text-align:${align}`, `<b id=n>Lead</b> <span id=s>${TEXT}</span> <b id=t>tail</b>`]);
  }
  for (const [side, float] of [['left', LEFT_FLOAT], ['right', RIGHT_FLOAT]]) {
    CASES.push([`${family}: ${side} float: span after text`, family, '', `${float}<b id=n>Lead</b> <span id=s>${TEXT}</span>`]);
    CASES.push([`${family}: ${side} float: span after text, text after it`, family, '', `${float}<b id=n>Lead</b> <span id=s>${TEXT}</span> <b id=t>tail</b>`]);
  }
}

const browser = await chromium.launch({
  ...getDeterministicLaunchOptions(),
  headless: true,
  executablePath: getPinnedExecutablePath({ required: true }),
});
const cases = [];
try {
  if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
  const page = await browser.newPage({ viewport: { width: 800, height: 400 } });
  for (const [label, family, style, inner] of CASES) {
    await page.setContent(`<!doctype html><style>body{margin:0}</style><div id=d style="font:16px ${family};width:500px;${style}">${inner}</div>`);
    const got = await page.evaluate(() => {
      const r = (e) => { if (!e) return null; const b = e.getBoundingClientRect(); return [b.x, b.y, b.width, b.height]; };
      const s = document.getElementById('s');
      return {
        block_height: document.getElementById('d').getBoundingClientRect().height,
        span: r(s),
        span_fragments: [...s.getClientRects()].map((b) => [b.x, b.y, b.width, b.height]),
        before: r(document.getElementById('n')),
        after: r(document.getElementById('t')),
        float: r(document.getElementById('f')),
      };
    });
    console.log(label, JSON.stringify(got));
    cases.push({ label, family, style, inner, ...got });
  }
} finally {
  await browser.close();
}
mkdirSync(dirname(RECEIPT), { recursive: true });
writeFileSync(RECEIPT, JSON.stringify({ chrome: PIN, platform: process.platform, text: TEXT, cases }, null, 2) + '\n');
console.log('receipt ' + RECEIPT);
