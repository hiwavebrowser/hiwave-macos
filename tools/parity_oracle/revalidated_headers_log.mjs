// Which headers of a stored response Chrome for Testing 148 changes when the server says 304 (Not Modified). A row:
// the header, its values in the stored response, its values in the 304, what the page then reads, and what it reads
// from the cache afterwards (several lines of one name are read as one, with commas).
//   PARITY_CHROME_PATH=... node revalidated_headers_log.mjs > revalidated_headers.json
import { chromium } from 'playwright';
import { createServer } from 'net';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const NAMES = [
  'X-Frame-Options', 'Content-Security-Policy', 'Content-Security-Policy-Report-Only', 'Referrer-Policy', 'Permissions-Policy',
  'Strict-Transport-Security', 'X-Content-Type-Options', 'X-Content-Anything', 'X-Contents', 'X-XSS-Protection', 'X-WebKit-CSP', 'X-Own',
  'Cross-Origin-Opener-Policy', 'Cross-Origin-Embedder-Policy', 'Cross-Origin-Resource-Policy', 'Origin-Agent-Cluster',
  'Content-Disposition', 'Content-Language', 'Content-Location', 'Content-MD5', 'Content-Range', 'Content-Anything', 'Accept-Ranges',
  'Access-Control-Allow-Origin', 'Access-Control-Expose-Headers', 'Timing-Allow-Origin', 'Age', 'Expires', 'Warning', 'Server', 'Link', 'Refresh', 'Location', 'SourceMap',
  'WWW-Authenticate', 'Proxy-Authenticate', 'Proxy-Authorization', 'Proxy-Connection', 'Keep-Alive', 'TE', 'Trailer', 'Upgrade', 'Clear-Site-Data', 'Alt-Svc', 'Pragma',
];
const rows = NAMES.flatMap((name) => [
  [name, ['a=1'], ['b=2']], [name, ['a=1'], []], [name, [], ['b=2']], [name, ['a=1', 'c=3'], ['b=2', 'd=4']], [name, ['a=1', 'c=3'], ['b=2']],
]);
rows.push(
  ['Content-Type', ['text/plain'], ['text/html']], ['Content-Type', ['text/plain'], []], ['Content-Type', [], ['text/html']],
  ['Content-Encoding', [], ['gzip']], ['Content-Length', ['4'], ['9']], ['Content-Length', ['4'], ['0']], ['ETag', ['"1"'], ['"2"']],
  ['Last-Modified', ['Thu, 01 Jan 2026 00:00:00 GMT'], ['Fri, 02 Jan 2026 00:00:00 GMT']], ['Date', ['Thu, 01 Jan 2026 00:00:00 GMT'], ['Fri, 02 Jan 2026 00:00:00 GMT']],
  ['Vary', ['X-One'], ['X-Two']], ['Cache-Control', ['no-cache, a'], ['no-cache, b']],
);
// Written by hand: Node's own server has a say in some of these.
const server = createServer((socket) => {
  socket.on('error', () => {});
  socket.once('data', (data) => {
    const asked = data.toString();
    const at = /^GET \/h(\d+) /.exec(asked);
    const [name, stored, again] = at ? rows[+at[1]] : ['Content-Type', ['text/html'], []];
    const known = /^if-none-match:/im.test(asked);
    const body = known ? '' : 'body';
    const lines = [known ? 'HTTP/1.1 304 Not Modified' : 'HTTP/1.1 200 OK', 'Connection: close'];
    const own = (known ? again : stored).map((value) => `${name}: ${value}`);
    if (!known && name !== 'Content-Length') lines.push('Content-Length: 4');
    if (!known && name !== 'Cache-Control') lines.push('Cache-Control: no-cache');
    if (!known && name !== 'ETag') lines.push('ETag: "1"');
    socket.end([...lines, ...own, '', body].join('\r\n'));
  });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const browser = await chromium.launch(getDeterministicLaunchOptions());
if (browser.version() !== '148.0.7778.216') throw new Error('not the pinned Chrome: ' + browser.version());
const page = await (await browser.newContext()).newPage();
await page.goto(`http://127.0.0.1:${server.address().port}/`);
for (const [i, row] of rows.entries()) {
  row.push(...await page.evaluate(async ([url, name]) => {
    const read = async (cache) => { try { const r = await fetch(url, { cache }); await r.text(); return r.headers.get(name); } catch { return "failed"; } };
    await read('default');
    return [await read('default'), await read('force-cache')];
  }, [`/h${i}`, row[0]]));
}
await browser.close();
server.close();
console.log(`{"chrome": "148.0.7778.216",\n"rows": [\n${rows.map((r) => JSON.stringify(r)).join(',\n')}\n]}`);
