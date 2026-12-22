// Cross-Origin-Resource-Policy and web font CORS in Chrome: which cross-origin subresources a page gets.
import http from 'node:http'; import fs from 'node:fs'; import { chromium } from 'playwright';
const exe = process.env.PARITY_CHROME_PATH, font = fs.readFileSync(process.argv[2]);
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==', 'base64');
const values = { none: null, 'same-origin': 'same-origin', 'same-site': 'same-site', 'cross-origin': 'cross-origin', upper: 'Same-Origin', bogus: 'bogus', list: 'same-origin, same-origin', two: ['same-origin', 'same-origin'], padded: ' same-origin ' };
const log = [];
const server = http.createServer((q, s) => {
  const u = new URL(q.url, 'http://x'), p = u.pathname, h = { 'cache-control': 'no-store' };
  if (p === '/page') { s.writeHead(200, { 'content-type': 'text/html' }); return s.end('<!doctype html><body>'); }
  if (u.searchParams.has('v')) { const v = values[u.searchParams.get('v')]; if (v) h['cross-origin-resource-policy'] = v; }
  if (u.searchParams.has('acao')) h['access-control-allow-origin'] = u.searchParams.get('acao');
  if (p === '/font') log.push([q.headers.host.split(':')[0], q.headers.origin ?? null, q.headers['sec-fetch-mode'], q.headers.cookie ?? null]);
  if (u.searchParams.has('to')) { h.location = u.searchParams.get('to'); s.writeHead(302, h); return s.end(); }
  const [t, b] = { '/img': ['image/png', PNG], '/js': ['text/javascript', 'window.ran=1'], '/css': ['text/css', 'body{color:red}'], '/font': ['font/ttf', font], '/x': ['text/plain', 'x'], '/frame': ['text/html', '<p>f'] }[p] ?? [];
  if (!t) { s.writeHead(404); return s.end(); }
  s.writeHead(200, { ...h, 'content-type': t }); s.end(b);
});
await new Promise(r => server.listen(0, r)); const port = server.address().port;
const b = await chromium.launch({ executablePath: exe, args: ['--host-resolver-rules=MAP * 127.0.0.1'] });
const page = await b.newPage(); await page.goto(`http://a.site.test:${port}/page`);
const at = (h, p) => `http://${h}:${port}${p}`;
const run = (doc, kind, url) => page.evaluate(([doc, kind, url]) => new Promise(async done => {
  let d = document; if (doc === 'blank') { const f = document.createElement('iframe'); document.body.append(f); d = f.contentDocument; }
  if (kind === 'fetch') return fetch(url, { mode: 'no-cors' }).then(r => done(r.type), () => done('error'));
  if (kind === 'cors') return fetch(url).then(r => done(r.type), () => done('error'));
  if (kind === 'font') return new d.defaultView.FontFace('F', `url(${url})`).load().then(() => done('load'), () => done('error'));
  const e = d.createElement({ img: 'img', js: 'script', css: 'link', frame: 'iframe' }[kind]);
  e.onload = () => done(kind === 'img' ? `load ${e.naturalWidth}` : 'load'); e.onerror = () => done('error');
  if (kind === 'css') { e.rel = 'stylesheet'; e.href = url; } else e.src = url;
  (d.body ?? d.documentElement).append(e);
}), [doc, kind, url]);
const out = { browser: b.version(), corp: {}, redirect: {}, blank: {}, font: {} };
for (const v of Object.keys(values)) for (const host of ['a.site.test', 'b.site.test', 'other.test']) for (const kind of ['img', 'js', 'css', 'fetch'])
  out.corp[`${v} ${host} ${kind}`] = await run('page', kind, at(host, `/${{ fetch: 'x' }[kind] ?? kind}?v=${v}`));
out.corp['same-origin other.test frame'] = await run('page', 'frame', at('other.test', '/frame?v=same-origin'));
out.corp['same-origin other.test cors'] = await run('page', 'cors', at('other.test', '/x?v=same-origin&acao=*'));
const enc = encodeURIComponent;
out.redirect['refusing hop, open end'] = await run('page', 'img', at('other.test', `/img?v=same-origin&to=${enc(at('other.test', '/img'))}`));
out.redirect['refusing hop, own end'] = await run('page', 'img', at('other.test', `/img?v=same-origin&to=${enc(at('a.site.test', '/img?v=same-origin'))}`));
out.redirect['own refusing hop, open end'] = await run('page', 'img', at('a.site.test', `/img?v=same-origin&to=${enc(at('other.test', '/img'))}`));
out.blank['same-origin a.site.test img'] = await run('blank', 'img', at('a.site.test', '/img?v=same-origin&n=1'));
out.blank['same-origin other.test img'] = await run('blank', 'img', at('other.test', '/img?v=same-origin&n=1'));
const O = `http://a.site.test:${port}`; await page.context().addCookies([{ name: 'c', value: '1', domain: 'a.site.test', path: '/' }, { name: 'c', value: '1', domain: 'other.test', path: '/' }]);
for (const [n, h, q, d] of [['own', 'a.site.test', ''], ['other', 'other.test', ''], ['other *', 'other.test', 'acao=*'], ['other named', 'other.test', `acao=${enc(O)}`], ['other wrong', 'other.test', 'acao=http://c.test'], ['other * corp', 'other.test', 'acao=*&v=same-origin'], ['own to other', 'a.site.test', `to=${enc(at('other.test', '/font'))}`], ['own to other *', 'a.site.test', `to=${enc(at('other.test', '/font?acao=*'))}`], ['blank own', 'a.site.test', 'n=2', 'blank'], ['blank other *', 'other.test', 'acao=*&n=2', 'blank']]) {
  log.length = 0; const r = await run(d ?? 'page', 'font', at(h, `/font?${q}`));
  out.font[n] = { result: r, requests: log.map(l => l.map(x => x === O ? 'page' : x)) };
}
console.log(JSON.stringify(out, null, 1)); await b.close(); server.close();
