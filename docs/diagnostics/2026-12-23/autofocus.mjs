// Where Chrome puts the focus on each page of autofocus_cases.json: PARITY_CHROME_PATH=... node autofocus.mjs
import { chromium } from 'playwright'; import { readFileSync } from 'node:fs'; import { createServer } from 'node:http';
const cases = JSON.parse(readFileSync(new URL('autofocus_cases.json', import.meta.url), 'utf8'));
let now; const server = createServer((q, r) => {
  r.setHeader('content-type', 'text/html');
  if (q.url === '/slow') return setTimeout(() => r.end(), 300);
  const cross = `http://localhost:${server.address().port}`;
  r.end('<!DOCTYPE html>' + (q.url === '/frame' ? now.frame : q.url === '/' ? now.html.replaceAll('CROSS', cross) : ''));
}).listen(0);
const READ = `(() => { const e = document.activeElement, v = document.querySelector(':focus-visible');
  return [e.id || e.localName, v ? 'ring' : '-', scrollY > 0 ? 'scrolled' : '-', e.value || '', String(e.selectionStart ?? '')].join('|'); })()`;
const b = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH }), got = {};
for (now of cases) {
  const p = await b.newPage({ viewport: { width: 800, height: 600 } });
  await p.goto(`http://127.0.0.1:${server.address().port}/${now.hash ?? ''}`); await p.waitForTimeout(500);
  if (now.click) await p.mouse.click(...now.click);
  if (now.key) await p.keyboard.press(now.key);
  if (now.then) { await p.evaluate(now.then); await p.waitForTimeout(200); }
  got[now.name] = await p.evaluate(READ); await p.close();
}
console.log(JSON.stringify({ browser: b.version(), focus: got }, null, 1)); await b.close(); server.close();
