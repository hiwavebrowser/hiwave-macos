// Between which two ASCII characters a line may break: every pair, after a letter, a digit, and at the start.
// Writes ascii_line_breaks.txt, read by rustkit-text's line_break tests: what comes before, the first character,
// and the second ones a line may start with.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/ascii_line_breaks_log.mjs
import { chromium } from 'playwright';
import { writeFileSync } from 'fs';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), executablePath: getPinnedExecutablePath() });
const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
await page.setContent('<!doctype html><style>div{width:0;font:16px/20px Arial}</style><body>');
// For each first character, the second ones a line may start with after it.
const after = (before) => page.evaluate((before) => {
  const chars = Array.from({ length: 94 }, (_, i) => String.fromCharCode(33 + i));
  const text = (x, y) => { const d = document.createElement('div'); d.textContent = before + x + y; return document.body.appendChild(d); };
  const breaks = {};
  for (const x of chars) {
    const boxes = chars.map((y) => [y, text(x, y)]);
    const range = document.createRange();
    const top = (node, i) => { range.setStart(node, i); range.setEnd(node, i + 1); return range.getBoundingClientRect().top; };
    const at = before.length;
    breaks[x] = boxes.filter(([, d]) => top(d.firstChild, at + 1) > top(d.firstChild, at) + 5).map(([y]) => y).join('');
    boxes.forEach(([, d]) => d.remove());
  }
  return breaks;
}, before);
const lines = [`chrome ${browser.version()}`];
for (const [name, before] of [['start', ''], ['letter', 'a'], ['digit', '1']]) {
  for (const [x, breaks] of Object.entries(await after(before))) lines.push(`${name} ${x} ${breaks}`.trimEnd());
}
writeFileSync(new URL('./ascii_line_breaks.txt', import.meta.url), lines.join('\n') + '\n');
await browser.close();
