// What Chrome says of each script in cases.mjs: the window's `error` and `unhandledrejection` events (message, file,
// line, column, the error's own `stack`) and each console call's stack, as DevTools gets it.
//   node record.mjs > cft148.json
//   PARITY_CHROME_PATH=<Chrome for Testing 148.0.7778.216> PLAYWRIGHT_PATH=<playwright, if not installed here>
import http from 'node:http';
import { createRequire } from 'node:module';
import { cases } from './cases.mjs';
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_PATH || 'playwright');
const HOOK = `<script>
window.__log = []; window.__events = [];
window.addEventListener('error', function (e) {
  if (e.target !== window) { __events.push({ element: e.target.localName + ' error' }); return; }
  __events.push({ type: 'error', message: e.message, file: e.filename, line: e.lineno, column: e.colno,
    error: e.error === null ? 'null' : typeof e.error, stack: e.error && e.error.stack || null });
}, true);
window.addEventListener('load', function (e) { if (e.target !== document) __events.push({ element: e.target.localName + ' load' }); }, true);
window.addEventListener('unhandledrejection', function (e) {
  __events.push({ type: 'unhandledrejection', reason: String(e.reason), stack: e.reason && e.reason.stack || null });
});
</script>`;
const server = http.createServer((req, res) => {
  const name = req.url.slice(1);
  const js = name.endsWith('.js') && cases[name.slice(0, -3)];
  if (js) { res.writeHead(200, { 'content-type': 'text/javascript' }); return res.end(js.js); }
  if (cases[name]) {
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(`<!doctype html><html><body>${HOOK}<script ${cases[name].module ? 'type="module"' : ''} src="/${name}.js"></script></body></html>`);
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
}).listen(0, '127.0.0.1');
await new Promise((r) => server.once('listening', r));
const base = `http://127.0.0.1:${server.address().port}/`;
const local = (s) => typeof s === 'string' ? s.split(base).join('/') : s;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const out = { chrome: browser.version(), cases: {} };
for (const name of Object.keys(cases)) {
  const tab = await browser.newPage();
  const cdp = await tab.context().newCDPSession(tab);
  const console_ = [];
  const uncaught = [];
  await cdp.send('Runtime.enable');
  const frames = (t) => (t ? t.callFrames : []).map((f) => `${f.functionName} ${local(f.url)}:${f.lineNumber + 1}:${f.columnNumber + 1}`);
  cdp.on('Runtime.consoleAPICalled', (e) => console_.push({
    level: e.type, args: e.args.map((a) => local(a.value !== undefined ? String(a.value) : a.description)), at: frames(e.stackTrace),
  }));
  cdp.on('Runtime.exceptionThrown', ({ exceptionDetails: d }) => uncaught.push({
    text: d.text, line: d.lineNumber + 1, column: d.columnNumber + 1, url: local(d.url), at: frames(d.stackTrace),
    description: local(d.exception && d.exception.description),
  }));
  await tab.goto(base + name);
  await tab.waitForTimeout(300);
  const page = await tab.evaluate(() => ({ events: window.__events, log: window.__log }));
  for (const e of page.events) for (const k of ['message', 'file', 'stack', 'reason']) if (k in e) e[k] = local(e[k]);
  out.cases[name] = { events: page.events, log: page.log.map(local), uncaught, console: console_ };
  await tab.close();
}
console.log(JSON.stringify(out, null, 1));
await browser.close();
server.close();
