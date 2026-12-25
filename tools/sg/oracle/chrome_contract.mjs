// What the pinned Chrome prints for each program, by the engine contract of sg-engine-api:
//   - the program runs as an indirect eval in a realm of its own (a new page, about:blank, no network);
//   - print(...args): String(arg) each, '<unprintable>' when that throws, joined by one space, toWellFormed;
//   - the last line is '# ok', or '# throw <name>' with the exception's own string `name`, else 'Uncaught';
//   - promise jobs run before the answer is taken.
// The harness keeps its own copies of what it needs before the program runs, and reads the answer over the
// debugging protocol, so a program that replaces `Map`, `String` or `Promise` cannot break it.
//
//   node chrome_contract.mjs <dir with node_modules/playwright> <programs.json> <out.json>
//   PARITY_CHROME_PATH=<chrome>   programs.json: an array of sources
//   TZ=<zone>                     the time zone Chrome is to be in
//   out.json: { chrome, zone, inZone, results: [text | null] }   zone: what Chrome calls its zone; inZone: whether that is TZ's
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
const require = createRequire(process.argv[2] + '/');
const { chromium } = require('playwright');
const programs = JSON.parse(readFileSync(process.argv[3], 'utf8'));

const wrap = (source) => `(function () {
  var S = String, P = Promise, later = setTimeout, run = eval;
  var wellFormed = Function.prototype.call.bind(String.prototype.toWellFormed);
  var text = '';
  globalThis.print = function print() {
    var line = '';
    for (var i = 0; i < arguments.length; i++) {
      var piece;
      try { piece = S(arguments[i]); } catch (e) { piece = '<unprintable>'; }
      line += (i ? ' ' : '') + piece;
    }
    text += wellFormed(line) + '\\n';
  };
  var end = '# ok';
  try { run(${JSON.stringify(source)}); } catch (e) {
    var name = 'Uncaught';
    try { if (e !== null && typeof e === 'object') { var n = e.name; if (typeof n === 'string') name = wellFormed(n); } } catch (_) {}
    end = '# throw ' + name;
  }
  return new P(function (done) { later(function () { done(text + end + '\\n'); }, 0); });
})()`;

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
// A zone can have several names (Asia/Kolkata, Asia/Calcutta): Chrome's own name for each is what is compared.
const page = await browser.newPage();
const [zone, wanted] = await page.evaluate((asked) => {
  const name = (options) => new Intl.DateTimeFormat('en', options).resolvedOptions().timeZone;
  try { return [name(), name({ timeZone: asked })]; } catch { return [name(), null]; }
}, process.env.TZ || 'UTC');
await page.close();
const results = [];
for (const source of programs) {
  const page = await browser.newPage();
  let answer = null;
  try {
    const session = await page.context().newCDPSession(page);
    const reply = await session.send('Runtime.evaluate', { expression: wrap(source), awaitPromise: true, returnByValue: true, timeout: 120000 });
    if (!reply.exceptionDetails && reply.result && typeof reply.result.value === 'string') answer = reply.result.value;
  } catch (e) { answer = null; }
  results.push(answer);
  await page.close().catch(() => {});
}
writeFileSync(process.argv[4], JSON.stringify({ chrome: browser.version(), zone, inZone: zone === wanted, results }));
await browser.close();
