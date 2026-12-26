// Chrome on email addresses with a non-ASCII domain, typed and set by script, and on `invalid` listeners that
// change the controls after them. email_idn_probe.mjs <out.json>, in the pinned Chrome (PARITY_CHROME_PATH).
import fs from 'fs';
import { createRequire } from 'module';
const { chromium } = createRequire(new URL('../../../tools/parity_oracle/package.json', import.meta.url))('playwright');
const out = process.argv[2];
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, args: ['--lang=en-US'] });
const page = await browser.newPage();
await page.setContent('<!doctype html><meta charset=utf-8><body>');
const read = '[e.value, e.validationMessage]';
const field = attrs => page.evaluate(a => { document.body.innerHTML = `<input id=e type=email ${a}>`; e.focus(); }, attrs);
const long = n => 'me@' + 'ä'.repeat(n) + '.de';
const addresses = [
  'me@exämple.de', 'me@EXÄMPLE.de', 'me@Straße.de', 'me@ẞ.de', 'me@ς.gr', 'me@例え.jp', 'me@例え。jp', 'me@मराठी.भारत',
  'me@مثال.إختبار', 'me@א1a.de', 'me@☃.net', 'me@Ⓐ.de', 'me@İ.de', 'me@ä', 'me@ä.1', 'me@１.2.3.4', 'me@a。ä.de',
  'me@ex\u00adample.de', 'me@\u00ad.de', 'me@a\u200db.de', 'me@क्\u200dष.in', 'me@\u0301a.de', 'me@\ufffd.de', 'me@ä\u2260b.de',
  'me@xn--exmple-cua.de', 'me@xn--exmple-cua.ä.de', 'me@xn--ä.de', 'me@ab--ä.de', 'me@ab--c.ä.de', 'me@-ä.de', 'me@ä-.de',
  'me@ä..de', 'me@ä.de.', 'me@.ä.de', 'me@ä b.de', 'me@ä_b.de', 'me@ä!b.de', 'me@ä%41.de', 'me@ä/b.de', 'me@ä:80', 'me@[ä]',
  'mé@example.de', 'mé@exämple.de', 'a@b@exämple.de', 'exämple.de', '@exämple.de', ' me@exämple.de ', long(57), long(60),
  'me@' + ('ä'.repeat(50) + '.').repeat(5) + 'de', 'a@ä.de,b@ö.de',
];
const typed = [];
// Each row: the address, the value and message once typed, and the message once script set it.
for (const address of addresses) {
  await field('');
  await page.keyboard.insertText(address);
  const [value, message] = await page.evaluate(read);
  await field('');
  await page.evaluate(v => { e.value = v; }, address);
  typed.push([address, value, message, (await page.evaluate(read))[1]]);
}
const attributes = [];
for (const [attrs, text] of [
  ['multiple', 'a@ä.de, b@ö.de ,c@d.e'], ['multiple', 'a@ä.de,é@ö.de'], ['minlength=15', 'me@exämple.de'],
  ['minlength=22', 'me@exämple.de'], ['maxlength=10', 'me@exämple'], ['pattern=".*ä.*"', 'me@exämple.de'],
  ['pattern=".*xn--.*"', 'me@exämple.de'],
]) {
  await field(attrs);
  await page.keyboard.insertText(text);
  attributes.push([attrs, text, ...(await page.evaluate(read))]);
}
const three = '<input id=a required><input id=b required><input id=c required>';
const listeners = [];
for (const [html, script] of [
  [three, "a.oninvalid = function () { b.value = 'x'; }; answer = f.checkValidity()"],
  [three, "a.oninvalid = function (e) { e.preventDefault(); b.value = 'x'; }; answer = f.reportValidity()"],
  [three, "a.oninvalid = function () { a.value = 'x'; }; answer = f.reportValidity()"],
  ['<input id=a required><input id=b value=x required><input id=c required>', "a.oninvalid = function () { b.value = ''; }; answer = f.checkValidity()"],
  [three, 'a.oninvalid = function () { b.remove(); }; answer = f.checkValidity()'],
  [three, 'a.oninvalid = function () { b.disabled = true; }; answer = f.checkValidity()'],
  [three, 'a.oninvalid = function () { document.body.appendChild(b); }; answer = f.checkValidity()'],
  [three, "a.oninvalid = function () { var n = document.createElement('input'); n.id = 'n'; n.required = true; f.appendChild(n); }; answer = f.checkValidity()"],
  ['<input id=a required>', "a.oninvalid = function () { a.value = 'x'; }; answer = f.reportValidity()"],
]) {
  const p = await browser.newPage();
  await p.setContent(`<!doctype html><body><form id=f>${html}</form>`);
  const got = await p.evaluate(`(function () { var answer, log = []; document.addEventListener('invalid', function (e) { log.push(e.target.id); }, true); ${script}; return [log.join(), String(answer), document.activeElement.id].join(' '); })()`);
  listeners.push([html, script, got]);
  await p.close();
}
const rows = list => '[\n' + list.map(r => '  ' + JSON.stringify(r)).join(',\n') + '\n ]';
fs.writeFileSync(out, `{\n "chrome": ${JSON.stringify(browser.version())},\n "typed": ${rows(typed)},\n "attributes": ${rows(attributes)},\n "listeners": ${rows(listeners)}\n}\n`);
await browser.close();
