// What the pinned Chrome prints for each module program. A program is one text of several files: each starts with a
// line `//// <name>`, and the first is the one the page loads. A specifier is `./<name>`.
//   - print(...args) is chrome_contract.mjs's;
//   - the last line is '# ok', or '# throw <name>: <message>' for the error the page is told of, '# throw Uncaught'
//     for a thrown value that is no object;
//   - the answer is taken once the script element has fired `load` and the timers of that moment have run.
// The files are served from memory on a host that does not exist; anything else a page asks for is refused.
//
//   node chrome_modules.mjs <dir with node_modules/playwright> <programs.json> <out.json>
//   PARITY_CHROME_PATH, TZ, programs.json and out.json: as for chrome_contract.mjs.
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
const require = createRequire(process.argv[2] + '/');
const { chromium } = require('playwright');
const programs = JSON.parse(readFileSync(process.argv[3], 'utf8'));
const HOST = 'https://modules.test/';

function files(program) {
  const parts = program.split(/^\/\/\/\/ (.+)\n/m);
  if (parts.shift() !== '') throw new Error('a program starts with its first file');
  const map = new Map();
  for (let i = 0; i < parts.length; i += 2) map.set(parts[i], parts[i + 1]);
  return map;
}

// Runs in the page.
const load = (first) => new Promise((done) => {
  const S = String, wellFormed = Function.prototype.call.bind(String.prototype.toWellFormed), later = setTimeout;
  let text = '', end = '# ok';
  globalThis.print = function print() {
    let line = '';
    for (let i = 0; i < arguments.length; i++) {
      let piece;
      try { piece = S(arguments[i]); } catch (e) { piece = '<unprintable>'; }
      line += (i ? ' ' : '') + piece;
    }
    text += wellFormed(line) + '\n';
  };
  addEventListener('error', (event) => {
    const e = event.error;
    end = e !== null && typeof e === 'object' && typeof e.name === 'string' ? '# throw ' + e.name + ': ' + e.message : '# throw Uncaught';
  });
  const script = document.createElement('script');
  script.type = 'module';
  script.src = '/' + first;
  script.onload = () => later(() => done(text + end + '\n'), 0);
  script.onerror = () => done(null);
  document.head.append(script);
});

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const context = await browser.newContext();
let current = new Map();
await context.route('**/*', (route) => {
  const url = route.request().url();
  if (url === HOST) return route.fulfill({ contentType: 'text/html', body: '<!doctype html>' });
  const file = url.startsWith(HOST) ? current.get(url.slice(HOST.length)) : undefined;
  if (file === undefined) return route.abort();
  return route.fulfill({ contentType: 'text/javascript; charset=utf-8', headers: { 'cache-control': 'no-store' }, body: file });
});
const page = await context.newPage();
const zone = await page.evaluate(() => new Intl.DateTimeFormat('en').resolvedOptions().timeZone);
const results = [];
for (const program of programs) {
  current = files(program);
  let answer = null;
  try {
    await page.goto(HOST);
    answer = await Promise.race([page.evaluate(load, current.keys().next().value), new Promise((r) => setTimeout(r, 20000, null))]);
  } catch (e) { answer = null; }
  results.push(answer);
}
writeFileSync(process.argv[4], JSON.stringify({ chrome: browser.version(), zone, inZone: zone === (process.env.TZ || 'UTC'), results }));
await browser.close();
