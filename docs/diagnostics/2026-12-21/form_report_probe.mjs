// form_report_probe.mjs <out.json>: form_report.html, and what typing makes invalid, in the pinned Chrome (PARITY_CHROME_PATH).
import { readFileSync, writeFileSync } from 'fs';
import { createRequire } from 'module';
const { chromium } = createRequire(new URL('../../../tools/parity_oracle/package.json', import.meta.url))('playwright');
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await (await browser.newContext({ locale: 'en-US', viewport: { width: 800, height: 600 } })).newPage();
await p.setContent(readFileSync(new URL('form_report.html', import.meta.url), 'utf8'));
const log = await p.evaluate(() => run());
const typed = {};
for (const [name, html, keys, after] of [
  ['minlength', '<input minlength=5>', 'abc'], ['minlength one', '<input minlength=5>', 'a'], ['minlength textarea', '<textarea minlength=5></textarea>', 'abc'],
  ['minlength then script', '<input minlength=5>', 'abc', "el.value = 'xy'"], ['minlength same value set', '<input minlength=5>', 'abc', "el.value = 'abc'"],
  ['minlength enough', '<input minlength=2>', 'abc'], ['minlength emptied', '<input minlength=2 value=a>', '\b'],
  ['maxlength over by default', '<input maxlength=3 value=abcdef>', '\b'],
  ['number junk', '<input type=number>', 'e'], ['number 1.5', '<input type=number>', '1.5'], ['number 1e', '<input type=number>', '1e'],
  ['number required junk', '<input type=number required>', '-'],
  ['email', '<input type=email>', 'nope'],
]) {
  await p.setContent('<!doctype html><body>' + html);
  await p.focus('body > *');
  await p.keyboard.press('End');
  for (const k of keys) await p.keyboard.press(k === '\b' ? 'Backspace' : k);
  if (after) await p.evaluate((js) => new Function('el', js)(document.body.firstElementChild), after);
  typed[name] = await p.evaluate(() => {
    const el = document.body.firstElementChild, flags = [];
    for (const k in el.validity) if (el.validity[k]) flags.push(k);
    return [el.value, flags.join('+'), el.validationMessage].join(' | ');
  });
}
const result = { chrome: browser.version(), log, typed };
await browser.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
