// unload_probe.mjs <out.json>: what a page hears when it is left, and when "Leave site?" shows, in the pinned Chrome
// (PARITY_CHROME_PATH). The page logs into sessionStorage, so the document after it can read the log.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
const { chromium } = createRequire(new URL('../../../tools/parity_oracle/package.json', import.meta.url))('playwright');
const PAGE = `<!doctype html><title>page</title><input id="field"><a id="link" href="/two">two</a><a id="down" href="/file">file</a>
<a id="hash" href="#x">hash</a><iframe id="frame" src="/frame"></iframe><script>
function note(s) { sessionStorage.log = (sessionStorage.log || '') + s + '\\n'; }
var who = window === top ? 'page' : 'frame';
function facts(e) { return [document.visibilityState, 'persisted' in e ? 'persisted=' + e.persisted : '', e.isTrusted, e.bubbles, e.cancelable, e.target === document ? 'document' : 'window', e.constructor.name].join(' '); }
['pageshow', 'pagehide', 'unload', 'beforeunload', 'load'].forEach(function (t) { addEventListener(t, function (e) { note(who + ' ' + t + ' ' + facts(e)); if (window.on_[t]) window.on_[t](e); }); });
document.addEventListener('visibilitychange', function (e) { note(who + ' visibilitychange ' + facts(e)); });
window.on_ = {};
if (window === top && location.search) {
  on_.beforeunload = function (e) { e.preventDefault(); };
  if (location.search === '?go') setTimeout(function () { location.href = '/two'; }, 200);
}
</script>`;
const hits = [];
const server = http.createServer((req, res) => {
  if (/beacon|kept|plain/.test(req.url)) { hits.push(req.method + ' ' + req.url); res.writeHead(204); return res.end(); }
  if (req.url === '/file') { res.writeHead(200, { 'content-type': 'application/octet-stream', 'content-disposition': 'attachment; filename=a.bin' }); return res.end('x'); }
  if (req.url === '/slow.js') return setTimeout(() => { res.writeHead(200, { 'content-type': 'text/javascript' }); res.end("note('slow ran')"); }, 1500);
  if (req.url === '/loading') { res.writeHead(200, { 'content-type': 'text/html' }); return res.end(PAGE.replace(/<iframe.*?<\/iframe>/, '') + "<script>location.href = '/two'</script><script src=/slow.js></script>"); }
  if (req.url === '/nothing') { res.writeHead(204); return res.end(); }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(req.url === '/two' ? '<title>two</title>' : req.url === '/frame' ? PAGE.replace(/<iframe.*?<\/iframe>/, '') : PAGE);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const rows = {};
async function run(name, set, act, { activate = false, answer = 'accept', url = '/' } = {}) {
  const context = await browser.newContext(), p = await context.newPage(), dialogs = [];
  p.on('dialog', async (d) => { dialogs.push(d.type() + ' ' + JSON.stringify(d.message())); await d[answer](); });
  await p.goto(base + url, { waitUntil: 'load' });
  await p.waitForTimeout(100);
  if (activate) await p.click('#field');
  const before = await p.evaluate(() => { const l = sessionStorage.log; sessionStorage.log = ''; return l; });
  hits.length = 0;
  if (set) await p.evaluate(set);
  await act(p).catch((e) => {});
  await new Promise((r) => setTimeout(r, 400));
  const row = { dialogs, hits: hits.slice() };
  if (name === 'load') row.log = before.trim().split('\n');
  else if (!p.isClosed()) { row.log = (await p.evaluate(() => sessionStorage.log || '')).trim().split('\n'); row.title = await p.title(); }
  rows[name] = row;
  await context.close();
}
// Playwright's evaluate() is a user activation, so nothing is evaluated in these pages before they are left.
async function bare(name, url, act) {
  const context = await browser.newContext(), p = await context.newPage(), dialogs = [];
  p.on('dialog', async (d) => { dialogs.push(d.type()); await d.dismiss(); });
  await p.goto(base + url, { waitUntil: 'load' });
  await act(p);
  await new Promise((r) => setTimeout(r, 700));
  rows[name] = { dialogs, closed: p.isClosed() };
  if (!p.isClosed()) rows[name].title = await p.title();
  await context.close();
}
await bare('no activation, navigates itself', '/?go', async () => {});
await bare('no activation, reload', '/?ask', (p) => p.reload());
await bare('no activation, close', '/?ask', (p) => p.close({ runBeforeUnload: true }));
await bare('activation, close', '/?ask', async (p) => { await p.click('#field'); await p.close({ runBeforeUnload: true }); });
await bare('a key is an activation', '/?ask', async (p) => { await p.keyboard.press('a'); await p.close({ runBeforeUnload: true }); });
await bare('Escape is not', '/?ask', async (p) => { await p.keyboard.press('Escape'); await p.close({ runBeforeUnload: true }); });
await bare('a pointer move is not', '/?ask', async (p) => { await p.mouse.move(50, 50); await p.close({ runBeforeUnload: true }); });
const ask = `on_.beforeunload = function (e) { e.preventDefault(); }`;
const go = (p) => p.evaluate(() => { location.href = '/two'; });
// Left while a parser script is still out.
{
  const context = await browser.newContext(), p = await context.newPage();
  await p.goto(base + '/loading', { waitUntil: 'commit' });
  await new Promise((r) => setTimeout(r, 2500));
  rows['left while loading'] = { log: (await p.evaluate(() => sessionStorage.log || '')).trim().split('\n'), title: await p.title() };
  await context.close();
}
await run('load', '', async () => {});
await run('navigate', '', go);
await run('link', '', (p) => p.click('#link'));
await run('reload', '', (p) => p.evaluate(() => location.reload()));
await run('fragment', ask, (p) => p.click('#hash'), { activate: true });
await run('download', '', (p) => p.click('#down'));
await run('204', '', (p) => p.evaluate(() => { location.href = '/nothing'; }));
await run('ask, leave', ask, go, { activate: true });
await run('ask, stay', ask, go, { activate: true, answer: 'dismiss' });
await run('ask on reload, stay', ask, (p) => p.evaluate(() => location.reload()), { activate: true, answer: 'dismiss' });
await run('ask by returnValue', `on_.beforeunload = function (e) { e.returnValue = 'x'; }`, go, { activate: true, answer: 'dismiss' });
await run('ask by empty returnValue', `on_.beforeunload = function (e) { e.returnValue = ''; }`, go, { activate: true, answer: 'dismiss' });
await run('ask by onbeforeunload string', `onbeforeunload = function () { return 'x'; }`, go, { activate: true, answer: 'dismiss' });
await run('ask by onbeforeunload empty string', `onbeforeunload = function () { return ''; }`, go, { activate: true, answer: 'dismiss' });
await run('onbeforeunload undefined', `onbeforeunload = function () { }`, go, { activate: true, answer: 'dismiss' });
await run('listener returns a string', `addEventListener('beforeunload', function () { return 'x'; })`, go, { activate: true, answer: 'dismiss' });
await run('frame asks', `frames[0].on_.beforeunload = function (e) { e.preventDefault(); }`, go, { activate: true, answer: 'dismiss' });
await run('sends in pagehide', `on_.pagehide = function () { navigator.sendBeacon('/beacon', 'x'); fetch('/kept', { method: 'POST', body: 'x', keepalive: true }); fetch('/plain'); }`, go);
await run('sends in unload', `on_.unload = function () { navigator.sendBeacon('/beacon', 'x'); }`, go);
await run('alert in handlers', `on_.beforeunload = on_.pagehide = on_.unload = function () { note('alert ' + alert('hi')); }`, go, { activate: true });
await run('navigates in pagehide', `on_.pagehide = function () { location.href = '/frame'; }`, go);
await run('close', `on_.pagehide = function () { navigator.sendBeacon('/beacon?pagehide'); }; on_.unload = function () { navigator.sendBeacon('/beacon?unload'); }; document.addEventListener('visibilitychange', function () { navigator.sendBeacon('/beacon?hidden'); });`, (p) => p.close({ runBeforeUnload: true }));
await run('close, asks, stay', ask, (p) => p.close({ runBeforeUnload: true }), { activate: true, answer: 'dismiss' });
const result = { chrome: browser.version(), rows };
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
