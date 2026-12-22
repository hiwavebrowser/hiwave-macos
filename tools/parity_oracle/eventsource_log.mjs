// EventSource in Chrome for Testing 148: which failures end a source and which it retries, what it sends,
// and what reaches the page. Two loopback servers (two origins); no other network.
//   PARITY_CHROME_PATH=... node eventsource_log.mjs > ../../docs/diagnostics/2026-12-21/eventsource_cft148.json
import http from 'node:http';
import { chromium } from 'playwright';

const SSE = { 'Content-Type': 'text/event-stream' };
const requests = {}, open = {}, closed = {};
let other = 0;

function serve(req, res) {
  const url = new URL(req.url, 'http://x');
  const name = url.searchParams.get('n') || '';
  if (url.pathname === '/') { res.setHeader('Content-Type', 'text/html'); return res.end('<!doctype html><title>t</title>'); }
  const n = (requests[name] = requests[name] || []);
  n.push({ method: req.method, ms: Date.now(), headers: req.headers });
  open[name] = (open[name] || 0) + 1;
  res.on('close', () => { closed[name] = (closed[name] || 0) + 1; });
  const body = url.searchParams.get('body') ?? 'data: x\n\n';
  const first = n.length === 1;
  const head = (status, extra) => res.writeHead(status, { ...SSE, ...extra });
  switch (url.pathname) {
    case '/hold': head(200); res.write(body); return;                       // never ends
    case '/end': head(200); return res.end(first ? body : 'data: again\n\n');
    case '/status': head(Number(url.searchParams.get('s'))); return res.end(body);
    case '/type': res.writeHead(200, url.searchParams.get('t') ? { 'Content-Type': url.searchParams.get('t') } : {}); return res.end(body);
    case '/cors': head(200, { 'Access-Control-Allow-Origin': url.searchParams.get('o') || req.headers.origin,
      ...(url.searchParams.get('c') ? { 'Access-Control-Allow-Credentials': 'true' } : {}) }); res.write(body); return;
    case '/nocors': head(200); return res.end(body);
    case '/redirect': res.writeHead(302, { Location: url.searchParams.get('to') }); return res.end();
    case '/drop': return req.socket.destroy();                               // no response at all
    case '/slow': setTimeout(() => { head(200); res.write(body); }, 700); return;
  }
  res.writeHead(404); res.end();
}
const a = http.createServer(serve), b = http.createServer(serve);
await new Promise((r) => a.listen(0, '127.0.0.1', r));
await new Promise((r) => b.listen(0, '127.0.0.1', r));
other = b.address().port;
const origin = `http://127.0.0.1:${a.address().port}`, far = `http://127.0.0.1:${other}`;

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH });
const page = await browser.newPage();
await page.goto(origin + '/');

const run = (name, path, ms, init, act) => page.evaluate(async ({ url, ms, init, act }) => {
  const log = [], t0 = performance.now();
  let es;
  try { es = new EventSource(url, init); } catch (e) { return ['threw ' + e.name]; }
  const at = () => Math.round((performance.now() - t0) / 100) / 10;
  es.onopen = (e) => { log.push(['open', es.readyState, e.isTrusted, e.constructor.name]); if (act === 'closeInOpen') es.close(); };
  es.onerror = (e) => log.push(['error', es.readyState, at(), e.constructor.name, e.bubbles, e.cancelable]);
  const hear = (e) => log.push([e.type, e.data, e.lastEventId, e.origin.replace(/:\d+$/, ''), es.readyState, e.isTrusted, e.source, e.ports.length, e.bubbles, e.cancelable]);
  es.onmessage = hear; es.addEventListener('ev', hear); es.addEventListener('open', (e) => { if (e.data !== undefined) hear(e); });
  if (act === 'stop') setTimeout(() => window.stop(), 300);
  await new Promise((r) => setTimeout(r, ms));
  log.push(['end', es.readyState]); es.close();
  if (log.length > 12) log.splice(8, log.length - 9, ['...', log.length - 9]);
  return log;
}, { url: path.startsWith('http') ? path : `${path}${path.includes('?') ? '&' : '?'}n=${name}`, ms, init, act });

const q = encodeURIComponent, out = {};
const cases = [
  ['end', `/end?body=${q('retry: 200\nid: 7\ndata: x\n\n')}`, 900],
  ['end-default-delay', '/end?', 4500],
  ['retry-empty', `/end?body=${q('retry: 200\nretry\ndata: x\n\n')}`, 4000],
  ['retry-huge', `/end?body=${q('retry: 200\nretry: 99999999999999999999999\ndata: x\n\n')}`, 4000],
  ['retry-zero', `/end?body=${q('retry: 0\ndata: x\n\n')}`, 400],
  ['id-only', `/end?body=${q('retry: 200\nid: 9\n\n')}`, 700],
  ['id-undispatched', `/end?body=${q('retry: 200\n\nid: 9\n')}`, 700],
  ['id-unicode', `/end?body=${q('retry: 200\nid: é…\ndata: x\n\n')}`, 700],
  ['event-open', `/hold?body=${q('event: open\ndata: y\n\nevent: ev\ndata: 1\ndata: 2\ndata\n\ndata\n\nevent: message\ndata: m\n\n')}`, 400],
  ['crlf-nul-bad-utf8', `/hold?body=${q('data: a\r\rdata: b\r\n\r\ndata:\u0000c\n\n')}`, 400],
  ...[204, 301, 400, 404, 500, 503].map((s) => ['status-' + s, `/status?s=${s}`, 4000]),
  ['type-none', '/type?', 4000], ['type-html', '/type?t=text/html', 4000],
  ['type-charset', `/type?t=${q('text/event-stream; charset=windows-1252')}`, 400],
  ['type-case', `/type?t=${q('TEXT/Event-Stream;foo')}`, 400],
  ['cors-ok', `${far}/cors?n=cors-ok&body=${q('retry: 200\nid: 7\ndata: x\n\n')}`, 400],
  ['cors-missing', `${far}/nocors?n=cors-missing`, 4000],
  ['cors-credentials-star', `${far}/cors?n=cors-credentials-star&o=*`, 4000, { withCredentials: true }],
  ['cors-credentials', `${far}/cors?n=cors-credentials&c=1`, 400, { withCredentials: true }],
  ['redirect-far', `/redirect?to=${q(`${far}/cors?n=redirect-far-2`)}`, 400],
  ['drop', '/drop?', 4000],
  ['refused', 'http://127.0.0.1:1/x', 4000],
  ['about', 'about:blank', 1000], ['data-url', `data:text/event-stream,${q('retry: 200\ndata: x\n\n')}`, 500],
  ['bad-url', 'http://', 100],
  ['stop', '/hold?', 1000, undefined, 'stop'], ['close-in-open', '/hold?', 400, undefined, 'closeInOpen'],
  ['slow', '/slow?', 1100],
];
for (const [name, path, ms, init, act] of cases) out[name] = await run(name, path, ms, init, act);
// A navigation closes the connection.
await page.evaluate(() => { window.es = new EventSource('/hold?n=leave'); return new Promise((r) => { es.onopen = r; }); });
const before = closed.leave || 0;
await page.goto(origin + '/?2');
await new Promise((r) => setTimeout(r, 300));
out.leave = { closedBefore: before, closedAfter: closed.leave || 0 };
// The interface.
out.shape = await page.evaluate(() => {
  const d = (o, k) => { const p = Object.getOwnPropertyDescriptor(o, k); return p && [typeof (p.value ?? p.get), p.enumerable, p.configurable, p.writable ?? null]; };
  const es = new EventSource('/hold?n=shape'); es.close();
  const calls = {};
  for (const [k, f] of Object.entries({ noNew: () => EventSource('/'), noArgs: () => new EventSource(), badInit: () => new EventSource('/', 1), badUrl: () => new EventSource('http://') })) {
    try { f(); calls[k] = 'ok'; } catch (e) { calls[k] = `${e.name}: ${e.message}`; }
  }
  return { global: d(window, 'EventSource'), length: EventSource.length, proto: Object.fromEntries(Object.getOwnPropertyNames(EventSource.prototype).map((k) => [k, d(EventSource.prototype, k)])),
    statics: Object.fromEntries(['CONNECTING', 'OPEN', 'CLOSED'].map((k) => [k, d(EventSource, k)])), tag: String(es), own: Object.getOwnPropertyNames(es), url: es.url.replace(/:\d+/, ''), calls };
});
out.requests = Object.fromEntries(Object.entries(requests).map(([k, v]) => [k, v.map((r, i) => ({ method: r.method, afterMs: i ? Math.round((r.ms - v[i - 1].ms) / 100) * 100 : 0,
  ...Object.fromEntries(['accept', 'cache-control', 'pragma', 'last-event-id', 'accept-encoding', 'sec-fetch-mode', 'sec-fetch-dest', 'sec-fetch-site', 'origin', 'referer', 'cookie'].filter((h) => r.headers[h] !== undefined).map((h) => [h, r.headers[h].replace(/127\.0\.0\.1:\d+/g, 'HOST')])) })) .slice(0, 4)]));
out.counts = Object.fromEntries(Object.entries(requests).map(([k, v]) => [k, v.length]));
console.log(JSON.stringify({ version: browser.version(), out }, (k, v) => v, 1).replace(/\n\s{4,}/g, ' '));
await browser.close(); a.close(); b.close(); a.closeAllConnections(); b.closeAllConnections();
