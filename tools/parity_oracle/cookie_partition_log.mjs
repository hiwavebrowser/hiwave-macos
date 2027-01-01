// Which partition Chrome keeps a `Partitioned` cookie in, what it takes as one, and how many (CROSS_ORIGIN_FRAMES section 6).
//
// One local https server answers for every host (`*.test` is 127.0.0.1; `a.test`, `b.test` and `c.test` are three sites). In each
// place a request or a script of b.test sets a cookie named after the place; then every place says which of them it has.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node cookie_partition_log.mjs > cookie_partition_cases.json
import { createServer } from 'node:https';
import { createServer as createPlain } from 'node:http';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright';

const dir = mkdtempSync(join(tmpdir(), 'partition-'));
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=a.test', '-keyout', join(dir, 'k'), '-out', join(dir, 'c')], { stdio: 'ignore' });

// What the next request to /b is answered with (`Set-Cookie`), and the `Cookie` header it came with.
let set = [];
let came = null;
const names = header => (header || '').split('; ').filter(Boolean).map(c => c.split('=')[0]);
const answer = (req, res) => {
  const u = new URL(req.url, 'https://' + req.headers.host);
  const headers = { 'cache-control': 'no-store', 'content-type': 'text/html' };
  if (u.pathname === '/b') {
    came = req.headers.cookie ?? '';
    headers['set-cookie'] = set;
    headers['content-type'] = { img: 'image/svg+xml', js: 'text/javascript' }[u.searchParams.get('as')] ?? 'text/html';
    headers['access-control-allow-origin'] = req.headers.origin ?? '*';
    headers['access-control-allow-credentials'] = 'true';
  }
  if (u.pathname === '/to') { res.writeHead(302, { location: u.searchParams.get('url'), 'cache-control': 'no-store' }); return res.end(); }
  res.writeHead(200, headers);
  res.end(u.searchParams.get('as') === 'img' ? '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>' : u.searchParams.get('as') === 'js' ? '' : '<!doctype html><body>' + (u.searchParams.get('html') ?? ''));
};
const upgrade = (req, socket) => { came = req.headers.cookie ?? ''; socket.end('HTTP/1.1 403 Forbidden\r\n' + set.map(c => 'Set-Cookie: ' + c + '\r\n').join('') + '\r\n'); };
const server = createServer({ key: readFileSync(join(dir, 'k')), cert: readFileSync(join(dir, 'c')) }, answer).on('upgrade', upgrade);
await new Promise(r => server.listen(0, '127.0.0.1', r));
const plain = createPlain(answer);
await new Promise(r => plain.listen(0, '127.0.0.1', r));
const at = (host, path) => 'https://' + host + ':' + server.address().port + path;
const page = (host, html) => at(host, '/p?html=' + encodeURIComponent(html));
const plainPage = (host, html) => 'http://' + host + ':' + plain.address().port + '/p?html=' + encodeURIComponent(html);
const quoted = s => s.replaceAll('&', '&amp;').replaceAll('"', '&quot;');
const frame = (url, more = '') => '<iframe ' + more + ' src="' + quoted(url) + '"></iframe>';
const srcdoc = (html, more = '') => '<iframe ' + more + ' srcdoc="' + quoted(html) + '"></iframe>';
const B = at('b.test', '/b');
const IMG = '<img src="' + at('b.test', '/b?as=img') + '">';
const DOC = html => at('b.test', '/b?html=' + encodeURIComponent(html));
const settle = p => p.waitForTimeout(250);

// The request to b.test that each place makes.
const go = url => async p => { await p.goto(url); await settle(p); };
const run = (url, js) => async p => { await p.goto(url); await p.evaluate(js).catch(() => {}); await settle(p); };
const PLACES = {
  'page b': go(B),
  'page b, from a link on a': async p => { await p.goto(page('a.test', '<a href="' + B + '">l</a>')); await p.click('a'); await settle(p); },
  'image in page b': go(page('b.test', IMG)),
  'image in page sub.b': go(page('sub.b.test', IMG)),
  'frame b in page b': go(page('b.test', frame(B))),
  'frame b in page a': go(page('a.test', frame(B))),
  'frame b in page sub.a': go(page('sub.a.test', frame(B))),
  'frame b in page c': go(page('c.test', frame(B))),
  'frame b in the http page a': go(plainPage('a.test', frame(B))),
  'frame b in page a, through a redirect by c': go(page('a.test', frame(at('c.test', '/to?url=' + encodeURIComponent(B))))),
  'image in page a': go(page('a.test', IMG)),
  'fetch in page a': run(page('a.test', ''), "fetch('" + B + "?as=js', { credentials: 'include' }) && 0"),
  'WebSocket in page a': run(page('a.test', ''), "new WebSocket('" + B.replace('https:', 'wss:') + "') && 0"),
  'image in frame b in page a': go(page('a.test', frame(page('b.test', IMG)))),
  'image in frame c in page a': go(page('a.test', frame(page('c.test', IMG)))),
  'frame b in frame c in page a': go(page('a.test', frame(page('c.test', frame(B))))),
  'frame b in frame a in page b': go(page('b.test', frame(page('a.test', frame(B))))),
  'image in frame a in page b': go(page('b.test', frame(page('a.test', IMG)))),
  'image in frame b in frame a in page b': go(page('b.test', frame(page('a.test', frame(page('b.test', IMG)))))),
  'image in a srcdoc frame of page b': go(page('b.test', srcdoc(IMG))),
  'image in a sandboxed srcdoc frame of page b': go(page('b.test', srcdoc(IMG, 'sandbox'))),
  'page b, from a form POST on a': async p => { await p.goto(page('a.test', '<form method=post action="' + B + '"><button>s</button></form>')); await p.click('button'); await settle(p); },
  'frame a in page b goes to b by itself': async p => { await p.goto(page('b.test', frame(page('a.test', '<a href="' + B + '">l</a>')))); await p.frames()[1].click('a'); await settle(p); },
  'page b sends its frame a to b': async p => { await p.goto(page('b.test', frame(page('a.test', '')))); await p.evaluate("frames[0].location = '" + B + "'; 0"); await settle(p); },
  'sandboxed frame b in page a': go(page('a.test', frame(B, 'sandbox'))),
  'sandboxed frame b in page b': go(page('b.test', frame(B, 'sandbox'))),
};

// Scripts of b.test: the frame's document.cookie.
const SCRIPTS = {
  'page b': async p => { await p.goto(page('b.test', '')); return p.mainFrame(); },
  'frame b in page a': async p => { await p.goto(page('a.test', frame(page('b.test', '')))); return p.frames()[1]; },
  'frame b in page b': async p => { await p.goto(page('b.test', frame(page('b.test', '')))); return p.frames()[1]; },
  'frame b in frame a in page b': async p => { await p.goto(page('b.test', frame(page('a.test', frame(page('b.test', '')))))); return p.frames()[2]; },
};

// What is taken as a partitioned cookie: set by a response to frame b in page a, then by page b itself.
const ATTRIBUTES = [
  '; Secure; SameSite=None; Partitioned', '; SameSite=None; Partitioned', '; Secure; Partitioned', '; Partitioned', '; Secure; SameSite=Lax; Partitioned',
  '; Secure; SameSite=Strict; Partitioned', '; Secure; SameSite=None; partitioned', '; Secure; SameSite=None; Partitioned=no', '; Secure; SameSite=None; Partitioned; Partitioned',
  '; Secure; SameSite=None; Partitioned; Domain=b.test', '; Secure; SameSite=None; Partitioned; HttpOnly', '; Secure; SameSite=None',
];

async function fresh(act) {
  const context = await chromium.launchPersistentContext(mkdtempSync(join(dir, 'p-')), {
    executablePath: process.env.PARITY_CHROME_PATH, headless: true, ignoreHTTPSErrors: true, args: ['--host-resolver-rules=MAP *.test 127.0.0.1'],
  });
  try { return await act(await context.newPage(), context); } finally { await context.close(); }
}
const request = async (place, p, cookies = []) => { set = cookies; came = null; await PLACES[place](p); set = []; return came; };

const out = { chrome: '', places: {}, scripts: {}, attributes: {}, one_name: {}, limits: {} };
await fresh(async (p, context) => {
  out.chrome = (await (await context.newCDPSession(p)).send('Browser.getVersion')).product;
  const places = Object.keys(PLACES);
  for (const [n, place] of places.entries()) await request(place, p, ['p' + n + '=1; Path=/; Secure; SameSite=None; Partitioned']);
  // Each place, and the places whose cookie it sends.
  for (const place of places) out.places[place] = names(await request(place, p)).map(n => places[n.slice(1)]).sort();
});
await fresh(async p => {
  const places = Object.keys(SCRIPTS);
  for (const [n, place] of places.entries()) await (await SCRIPTS[place](p)).evaluate(n => { document.cookie = 's' + n + '=1; Path=/; Secure; SameSite=None; Partitioned'; }, n);
  for (const place of places) out.scripts[place] = names(await (await SCRIPTS[place](p)).evaluate(() => document.cookie)).map(n => places[n.slice(1)]).sort();
});
for (const attributes of ATTRIBUTES) {
  const row = out.attributes[attributes] = {};
  for (const by of ['frame b in page a', 'page b']) {
    await fresh(async p => {
      await request(by, p, ['x=1; Path=/' + attributes]);
      row['set by ' + by] = [];
      for (const place of ['page b', 'frame b in page a', 'frame b in page c', 'frame b in frame a in page b']) if (await request(place, p)) row['set by ' + by].push(place);
    });
  }
}
await fresh(async p => {
  const here = 'page b';
  await request(here, p, ['x=plain; Path=/; Secure; SameSite=None', 'x=part; Path=/; Secure; SameSite=None; Partitioned']);
  out.one_name['one with and one without the attribute'] = await request(here, p);
  await request(here, p, ['x=; Path=/; Max-Age=0; Secure; SameSite=None']);
  out.one_name['after the one without was deleted'] = await request(here, p);
  await request(here, p, ['x=again; Path=/; Secure; SameSite=None', 'x=; Path=/; Max-Age=0; Secure; SameSite=None; Partitioned']);
  out.one_name['after the other was deleted'] = await request(here, p);
  await request(here, p, ['y=1; Path=/; Secure; SameSite=None; Partitioned', 'z=1; Path=/; Secure; SameSite=None', 'w=1; Path=/; Secure; SameSite=None; Partitioned']);
  out.one_name['order of both kinds'] = await request(here, p);
});
const many = (from, to, prefix, length) => Array.from({ length: to - from }, (_, i) => prefix + (from + i) + '=' + 'v'.repeat(length) + '; Path=/; Secure; SameSite=None; Partitioned');
const fill = async (p, place, total, prefix, length) => { for (let n = 0; n < total; n += 20) await request(place, p, many(n, Math.min(total, n + 20), prefix, length)); };
const kept = (header, prefix) => { const n = names(header).filter(c => c.startsWith(prefix)).map(c => Number(c.slice(prefix.length))); return { count: n.length, first: Math.min(...n), last: Math.max(...n) }; };
await fresh(async p => {
  for (const total of [170, 180, 190, 200]) { await fill(p, 'frame b in page a', total, 'n', 1); out.limits[total + ' small cookies in one partition'] = kept(await request('frame b in page a', p), 'n'); }
  await fill(p, 'frame b in page c', 20, 'n', 1);
  out.limits['another partition of the same site, 20'] = kept(await request('frame b in page c', p), 'n');
  out.limits['the first one after that'] = kept(await request('frame b in page a', p), 'n');
});
await fresh(async p => {
  for (const total of [8, 10, 12, 20]) { await fill(p, 'frame b in page a', total, 'k', 1020); out.limits[total + ' cookies of about 1 KiB in one partition'] = kept(await request('frame b in page a', p), 'k'); }
});
console.log(JSON.stringify(out, null, 1));
server.close(); plain.close(); server.closeAllConnections(); plain.closeAllConnections();
rmSync(dir, { recursive: true, force: true });
