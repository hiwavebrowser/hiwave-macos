// Which cookies Chrome sends, keeps and shows to script, by SameSite and by who asks (CROSS_ORIGIN_FRAMES section 6).
//
// One local https server answers for every host (`*.test` is mapped to 127.0.0.1; `.test` is no public suffix, so `a.test` and
// `b.test` are two sites and `sub.b.test` is b.test's). Each case starts from a new profile. The jar of b.test holds one cookie of
// each kind: strict, lax, none (with Secure), plain (no attribute) and odd (SameSite=banana). All are new, so
// a cross-site POST shows Chrome's two-minute grace for `plain`; the `grace` cases age the cookies first.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node samesite_log.mjs [--write]
import { createServer } from 'node:https';
import { createServer as createPlain } from 'node:http';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright';

const dir = mkdtempSync(join(tmpdir(), 'samesite-'));
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=a.test', '-keyout', join(dir, 'k'), '-out', join(dir, 'c')], { stdio: 'ignore' });

const KINDS = [['strict', '; SameSite=Strict'], ['lax', '; SameSite=Lax'], ['none', '; SameSite=None; Secure'], ['plain', ''], ['odd', '; SameSite=banana']];
let seen = [];
const handler = (req, res) => {
  const u = new URL(req.url, 'https://' + req.headers.host);
  const names = (req.headers.cookie || '').split('; ').filter(Boolean).map(c => c.split('=')[0]).sort();
  const reply = (type, body, headers = {}) => { res.writeHead(200, { 'content-type': type, 'cache-control': 'no-store', ...headers }); res.end(body); };
  if (u.pathname === '/echo') {
    seen.push(names);
    const as = u.searchParams.get('as') || 'html';
    const cors = { 'access-control-allow-origin': req.headers.origin || '*', 'access-control-allow-credentials': 'true' };
    if (as === 'events') return reply('text/event-stream', 'retry: 60000\ndata: x\n\n', cors);
    if (as === 'js') return reply('text/javascript', '', cors);
    if (as === 'css') return reply('text/css', '', cors);
    if (as === 'img') return reply('image/svg+xml', '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>', cors);
    return reply('text/html', '<!doctype html><body>echo</body>', cors);
  }
  if (u.pathname === '/set') {
    const header = KINDS.map(([n, a]) => n + '=1' + a + '; Path=/').concat(u.searchParams.has('insecure') ? ['insecure=1; SameSite=None; Path=/'] : []);
    return reply(u.searchParams.has('img') ? 'image/svg+xml' : 'text/html', u.searchParams.has('img') ? '<svg xmlns="http://www.w3.org/2000/svg"/>' : 'set', { 'set-cookie': header });
  }
  if (u.pathname === '/redirect') { res.writeHead(Number(u.searchParams.get('status') || 302), { location: u.searchParams.get('to'), 'cache-control': 'no-store' }); return res.end(); }
  if (u.pathname === '/worker') return reply('text/javascript', u.searchParams.get('js') || '');
  if (u.pathname === '/again') return reply('text/html', 'set', { 'set-cookie': u.searchParams.get('c') });
  if (u.pathname === '/page') return reply('text/html', '<!doctype html><body>' + (u.searchParams.get('html') || '') + '</body>');
  res.writeHead(404); res.end();
};
const upgrade = (req, socket) => { seen.push((req.headers.cookie || '').split('; ').filter(Boolean).map(c => c.split('=')[0]).sort()); socket.end('HTTP/1.1 403 Forbidden\r\n\r\n'); };
const server = createServer({ key: readFileSync(join(dir, 'k')), cert: readFileSync(join(dir, 'c')) }, handler).on('upgrade', upgrade);
await new Promise(r => server.listen(0, '127.0.0.1', r));
const PORT = server.address().port;
const plain = createPlain(handler).on('upgrade', upgrade);
await new Promise(r => plain.listen(0, '127.0.0.1', r));
const plainPage = (host, html) => 'http://' + host + ':' + plain.address().port + '/page?html=' + encodeURIComponent(html);
const at = (host, path) => 'https://' + host + ':' + PORT + path;
const page = (host, html) => at(host, '/page?html=' + encodeURIComponent(html));
const via = (host, to, status = 302) => at(host, '/redirect?status=' + status + '&to=' + encodeURIComponent(to));
const B = as => at('b.test', '/echo' + (as ? '?as=' + as : ''));
const settle = p => p.waitForTimeout(400);
const frame = url => '<iframe src="' + url.replaceAll('"', '&quot;') + '"></iframe>';

// Each case drives the page; its answer is the cookies of the last request /echo saw.
const link = (from, to, extra = '') => async p => { await p.goto(page(from, '<a id=l ' + extra + ' href="' + to + '">l</a>')); seen = []; await p.click('#l'); await settle(p); };
const form = (from, method, to) => async p => { await p.goto(page(from, '<form method=' + method + ' action="' + to + '"><button id=l>s</button></form>')); seen = []; await p.click('#l'); await settle(p); };
const sub = (from, html) => async p => { seen = []; await p.goto(page(from, html)); await settle(p); };
const script = (from, js) => async p => { await p.goto(page(from, '')); seen = []; await p.evaluate(js).catch(() => {}); await settle(p); };
const img = url => '<img src="' + url + '">';
const sends = {
  'typed address': async p => { seen = []; await p.goto(B()); },
  'link, other site': link('a.test', B()),
  'link, same site': link('sub.b.test', B()),
  'link, same origin': link('b.test', B()),
  'link in a new tab, other site': link('a.test', B(), 'target=_blank'),
  'link with noreferrer, other site': link('a.test', B(), 'rel=noreferrer'),
  'location set by script, other site': script('a.test', "location.href = '" + B() + "'"),
  'window.open, other site': script('a.test', "window.open('" + B() + "') && 0"),
  'form GET, other site': form('a.test', 'get', B()),
  'form POST, other site': form('a.test', 'post', B()),
  'form POST, same site': form('sub.b.test', 'post', B()),
  'reload after a link from another site': async p => { await link('a.test', B())(p); seen = []; await p.reload(); },
  'image, other site': sub('a.test', img(B('img'))),
  'image, same site': sub('sub.b.test', img(B('img'))),
  'image, same origin': sub('b.test', img(B('img'))),
  'script element, other site': sub('a.test', '<script src="' + B('js') + '"></script>'),
  'style sheet, other site': sub('a.test', '<link rel=stylesheet href="' + B('css') + '">'),
  'fetch with credentials, other site': script('a.test', "fetch('" + B('js') + "', { credentials: 'include' }) && 0"),
  'fetch with credentials, same site': script('sub.b.test', "fetch('" + B('js') + "', { credentials: 'include' }) && 0"),
  'frame, other site': sub('a.test', frame(B())),
  'frame, same site': sub('sub.b.test', frame(B())),
  'image in a same-origin frame of another site page': sub('a.test', frame(page('b.test', img(B('img'))))),
  'frame b in a in b': sub('b.test', frame(page('a.test', frame(B())))),
  'image in b in a in b': sub('b.test', frame(page('a.test', frame(page('b.test', img(B('img'))))))),
  'image in a frame of another site, page of ours': sub('b.test', frame(page('a.test', img(B('img'))))),
  'link inside a frame, other site page': async p => { await p.goto(page('a.test', frame(page('b.test', '<a id=l href="' + B() + '">l</a>')))); seen = []; await p.frames()[1].click('#l'); await settle(p); },
  'image, sandboxed page of our own': sub('b.test', '<iframe sandbox srcdoc="' + img(B('img')).replaceAll('"', '&quot;') + '"></iframe>'),
  'typed address that redirects here from another site': async p => { seen = []; await p.goto(via('a.test', B())); },
  'link on our page through another site': link('b.test', via('a.test', B())),
  'link on another site through our site': link('a.test', via('b.test', B())),
  'image on our page through another site': sub('b.test', img(via('a.test', B('img')))),
  'image on another site through our site': sub('a.test', img(via('b.test', B('img')))),
  'form POST on another site through a 307': form('a.test', 'post', via('b.test', B(), 307)),
  'form POST on another site through a 303': form('a.test', 'post', via('b.test', B(), 303)),
};
const worker = (from, js, kind = 'Worker') => script(from, 'new ' + kind + "('/worker?js=" + encodeURIComponent(js).replaceAll("'", '%27') + "') && 0");
const inFrame = (top, own, html, act) => async p => { await p.goto(page(top, frame(page(own, html)))); seen = []; await act(p.frames()[1]); await settle(p); };
const F = "fetch('" + B('js') + "', { credentials: 'include' })";
Object.assign(sends, {
  'location set by script, same site': script('sub.b.test', "location.href = '" + B() + "'"),
  'meta refresh, other site': sub('a.test', '<meta http-equiv=refresh content="0;url=' + B() + '">'),
  'window.open, same site': script('sub.b.test', "window.open('" + B() + "') && 0"),
  'opened window sent on by its opener, other site': script('a.test', "{ const w = window.open('about:blank'); w.location = '" + B() + "'; 0 }"),
  'form POST in a new tab, other site': async p => { await p.goto(page('a.test', '<form method=post target=_blank action="' + B() + '"><button id=l>s</button></form>')); seen = []; await p.click('#l'); await settle(p); },
  'reload by the page after a link from another site': async p => { await link('a.test', B())(p); seen = []; await p.evaluate('location.reload()').catch(() => {}); await settle(p); },
  'reload after a typed address': async p => { await p.goto(B()); seen = []; await p.reload(); },
  'reload after a form POST from another site': async p => { await form('a.test', 'post', B())(p); seen = []; await p.reload(); },
  'back to a page reached from another site': async p => { await link('a.test', B())(p); await p.goto(page('c.test', '')); seen = []; await p.goBack(); await settle(p); },
  'back by script from another site to a typed page': async p => { await p.goto(B()); await p.goto(page('a.test', '')); seen = []; await p.evaluate('history.back()').catch(() => {}); await settle(p); },
  'back by script from another site to a page reached from there': async p => { await link('a.test', B())(p); await p.goto(page('a.test', '')); seen = []; await p.evaluate('history.back()').catch(() => {}); await settle(p); },
  'link from the http page of the same host': async p => { await p.goto(plainPage('b.test', '<a id=l href="' + B() + '">l</a>')); seen = []; await p.click('#l'); await settle(p); },
  'form POST from the http page of the same host': async p => { await p.goto(plainPage('b.test', '<form method=post action="' + B() + '"><button id=l>s</button></form>')); seen = []; await p.click('#l'); await settle(p); },
  'image on the http page of the same host': async p => { seen = []; await p.goto(plainPage('b.test', img(B('img')))); await settle(p); },
  'fetch without a referrer, same origin': script('b.test', "fetch('/echo?as=js', { referrerPolicy: 'no-referrer' }) && 0"),
  'fetch without a referrer, other site': script('a.test', "fetch('" + B('js') + "', { credentials: 'include', referrerPolicy: 'no-referrer' }) && 0"),
  'fetch default credentials, same site': script('sub.b.test', "fetch('" + B('js') + "') && 0"),
  'fetch no-cors, other site': script('a.test', "fetch('" + B('js') + "', { mode: 'no-cors', credentials: 'include' }) && 0"),
  'XHR with credentials, other site': script('a.test', "{ const x = new XMLHttpRequest(); x.open('GET', '" + B('js') + "'); x.withCredentials = true; x.send(); 0 }"),
  'XHR with credentials, same site': script('sub.b.test', "{ const x = new XMLHttpRequest(); x.open('GET', '" + B('js') + "'); x.withCredentials = true; x.send(); 0 }"),
  'sendBeacon, other site': script('a.test', "navigator.sendBeacon('" + B() + "', 'x') && 0"),
  'sendBeacon, same site': script('sub.b.test', "navigator.sendBeacon('" + B() + "', 'x') && 0"),
  'EventSource with credentials, other site': script('a.test', "new EventSource('" + B('events') + "', { withCredentials: true }) && 0"),
  'EventSource with credentials, same site': script('sub.b.test', "new EventSource('" + B('events') + "', { withCredentials: true }) && 0"),
  'WebSocket, other site': script('a.test', "new WebSocket('" + B().replace('https:', 'wss:') + "') && 0"),
  'WebSocket, same site': script('sub.b.test', "new WebSocket('" + B().replace('https:', 'wss:') + "') && 0"),
  'WebSocket, same origin': script('b.test', "new WebSocket('" + B().replace('https:', 'wss:') + "') && 0"),
  'WebSocket, same-origin frame of another site page': inFrame('a.test', 'b.test', '', f => f.evaluate("new WebSocket('" + B().replace('https:', 'wss:') + "') && 0")),
  'fetch in a worker, other site': worker('a.test', F),
  'fetch in a worker, same site': worker('sub.b.test', F),
  'fetch in a worker, same origin': worker('b.test', F),
  'fetch in a shared worker, same origin': worker('b.test', F, 'SharedWorker'),
  'fetch in a same-origin frame of another site page': inFrame('a.test', 'b.test', '', f => f.evaluate(F + ' && 0')),
  'form POST inside a frame, other site page': inFrame('a.test', 'b.test', '<form method=post action="' + B() + '"><button id=l>s</button></form>', f => f.click('#l')),
  'link in a frame on another site to the top': inFrame('a.test', 'b.test', '<a id=l target=_top href="' + B() + '">l</a>', f => f.click('#l')),
  'link in another site\'s frame on our page to the top': inFrame('b.test', 'a.test', '<a id=l target=_top href="' + B() + '">l</a>', f => f.click('#l')),
  'other site\'s frame on our page navigates itself here': inFrame('b.test', 'a.test', '<a id=l href="' + B() + '">l</a>', f => f.click('#l')),
  'our page sends a frame inside another site\'s frame here': async p => { await p.goto(page('b.test', frame(page('a.test', frame(page('b.test', '')))))); seen = []; await p.evaluate("frames[0].frames[0].location = '" + B() + "'; 0"); await settle(p); },
  'our page sends another site\'s frame here': async p => { await p.goto(page('b.test', frame(page('a.test', '')))); seen = []; await p.evaluate("frames[0].location = '" + B() + "'; 0"); await settle(p); },
  'link on a sandboxed page of our own': async p => { await p.goto(page('b.test', '<iframe sandbox="allow-top-navigation" srcdoc="' + ('<a id=l target=_top href="' + B() + '">l</a>').replaceAll('"', '&quot;') + '"></iframe>')); seen = []; await p.frames()[1].click('#l'); await settle(p); },
  'link on a blob page of our own': async p => { await p.goto(page('b.test', '')); await p.evaluate(h => { location.href = URL.createObjectURL(new Blob([h], { type: 'text/html' })); }, '<a id=l href="' + B() + '">l</a>'); await settle(p); seen = []; await p.click('#l'); await settle(p); },
});
const post = form('a.test', 'post', B());
const wait = (p, s) => p.waitForTimeout(s * 1000);
const again = (p, c) => p.goto(at('b.test', '/again?c=' + encodeURIComponent(c)));
const grace = {
  'after 110 s': async p => { await wait(p, 110); await post(p); },
  'after 130 s': async p => { await wait(p, 130); await post(p); },
  'after 130 s, set again with the same value': async p => { await wait(p, 130); await again(p, 'plain=1; Path=/'); await post(p); },
  'after 130 s, set again with another value': async p => { await wait(p, 130); await again(p, 'plain=2; Path=/'); await post(p); },
};
const stored = async p => { seen = []; await p.goto(B()); return seen.at(-1); };
const keeps = {
  'top-level response': async p => { await p.goto(at('b.test', '/set?insecure')); },
  'image on another site': sub('a.test', img(at('b.test', '/set?img&insecure'))),
  'image on our own site': sub('sub.b.test', img(at('b.test', '/set?img&insecure'))),
  'frame on another site': sub('a.test', frame(at('b.test', '/set?insecure'))),
  'link from another site': link('a.test', at('b.test', '/set?insecure')),
  'form POST from another site': form('a.test', 'post', at('b.test', '/set?insecure')),
  'script in a frame on another site': async p => { await p.goto(page('a.test', frame(page('b.test', '')))); await p.frames()[1].evaluate(k => k.forEach(([n, a]) => { document.cookie = n + '=1' + a + '; Path=/'; }), [...KINDS, ['insecure', '; SameSite=None']]); },
  'script in the page': async p => { await p.goto(page('b.test', '')); await p.evaluate(k => k.forEach(([n, a]) => { document.cookie = n + '=1' + a + '; Path=/'; }), [...KINDS, ['insecure', '; SameSite=None']]); },
};
const script_reads = {
  'page': async p => { await p.goto(page('b.test', '')); return p.mainFrame(); },
  'page reached from another site': async p => { await link('a.test', page('b.test', ''))(p); return p.mainFrame(); },
  'frame on another site': async p => { await p.goto(page('a.test', frame(page('b.test', '')))); return p.frames()[1]; },
  'frame b in a in b': async p => { await p.goto(page('b.test', frame(page('a.test', frame(page('b.test', '')))))); return p.frames()[2]; },
};

const out = { chrome: '', sends: {}, keeps: {}, script_reads: {}, grace: {} };
async function fresh(run) {
  const profile = mkdtempSync(join(dir, 'p-'));
  const context = await chromium.launchPersistentContext(profile, {
    executablePath: process.env.PARITY_CHROME_PATH, headless: true, ignoreHTTPSErrors: true,
    args: ['--host-resolver-rules=MAP *.test 127.0.0.1'],
  });
  try {
    const p = await context.newPage();
    out.chrome = (await (await context.newCDPSession(p)).send('Browser.getVersion')).product;
    return await run(p);
  } finally { await context.close(); }
}
for (const [name, drive] of Object.entries(sends)) {
  out.sends[name] = await fresh(async p => { await p.goto(at('b.test', '/set')); await drive(p); return seen.at(-1) ?? null; });
  console.log('sends  ' + name + ': ' + (out.sends[name] || ['NO REQUEST']).join(' '));
}
for (const [name, drive] of Object.entries(keeps)) {
  out.keeps[name] = await fresh(async p => { await drive(p); await settle(p); return stored(p); });
  console.log('keeps  ' + name + ': ' + out.keeps[name].join(' '));
}
for (const [name, drive] of Object.entries(script_reads)) {
  out.script_reads[name] = await fresh(async p => { await p.goto(at('b.test', '/set')); const f = await drive(p); return (await f.evaluate(() => document.cookie)).split('; ').filter(Boolean).map(c => c.split('=')[0]).sort(); });
  console.log('reads  ' + name + ': ' + out.script_reads[name].join(' '));
}
for (const [name, drive] of Object.entries(grace)) {
  out.grace[name] = await fresh(async p => { await p.goto(at('b.test', '/set')); await drive(p); return seen.at(-1) ?? null; });
  console.log('grace  ' + name + ': ' + (out.grace[name] || ['NO REQUEST']).join(' '));
}
server.close(); plain.close(); rmSync(dir, { recursive: true });
console.log('chrome ' + out.chrome);
if (process.argv.includes('--write')) writeFileSync(new URL('./samesite_cases.json', import.meta.url), JSON.stringify(out, null, 1) + '\n');
process.exit(0);
