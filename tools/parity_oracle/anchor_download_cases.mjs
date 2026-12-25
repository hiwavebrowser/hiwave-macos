// `<a download>` and attachment navigations in Chrome for Testing: the file each case leaves in the
// download directory, and where the page went. Chrome runs with its own profile and its own download
// code (no CDP download behaviour set), so the names on disk are the browser's.
// (scripts/chrome.sh gives no profile of the caller's, and Playwright saves downloads itself: hence the start here.)
//   PARITY_CHROME_PATH=<chrome> node tools/parity_oracle/anchor_download_cases.mjs [--write]
import { spawn } from 'child_process';
import { createServer } from 'http';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'fs';
import { tmpdir } from 'os';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';

const OUT = join(dirname(fileURLToPath(import.meta.url)), 'anchor_download_cases.json');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const attr = (s) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;');

// {A} is the page's origin, {B} another one. `r`: what the link's URL answers.
const link = (name, href, download, r = {}, extra = {}) => ({ name, href, download, r, ...extra });
const text = { type: 'text/plain' };
const CASES = [
  link('same origin, attribute name', '{A}/f/data.bin', 'report.txt', text),
  link('same origin, empty attribute', '{A}/f/data.bin', '', text),
  link('same origin, empty attribute, no name in the URL', '{A}/f/', '', text),
  link('same origin, disposition name and attribute name', '{A}/f/d.bin', 'attr.txt', { ...text, cd: 'attachment; filename="header.txt"' }),
  link('same origin, inline disposition name and attribute name', '{A}/f/d.bin', 'attr.txt', { ...text, cd: 'inline; filename="header.txt"' }),
  link('same origin, disposition without a name', '{A}/f/d.bin', 'attr.txt', { ...text, cd: 'attachment' }),
  link('cross origin, attribute name, a page', '{B}/f/page.html', 'attr.txt', { type: 'text/html' }),
  link('cross origin, attribute name, attachment', '{B}/f/d.bin', 'attr.txt', { ...text, cd: 'attachment' }),
  link('cross origin, attribute name, attachment with a name', '{B}/f/d.bin', 'attr.txt', { ...text, cd: 'attachment; filename=header.txt' }),
  link('cross origin, octet-stream', '{B}/f/d.bin', 'attr.txt', { type: 'application/octet-stream' }),
  link('same origin redirected cross origin', '{A}/r/x', 'attr.txt', { type: 'text/html', redirect: '{B}/f/page.html' }),
  link('same origin redirected same origin', '{A}/r/x', 'attr.txt', { type: 'text/html', redirect: '{A}/f/page.html' }),
  link('same origin 404', '{A}/f/d.bin', 'attr.txt', { ...text, status: 404 }),
  link('same origin 500', '{A}/f/d.bin', 'attr.txt', { ...text, status: 500 }),
  link('same origin 204', '{A}/f/d.bin', 'attr.txt', { status: 204 }),
  link('blob', 'blob', 'export.csv', { type: 'text/csv' }),
  link('blob, revoked in the same turn', 'blob', 'export.csv', { type: 'text/csv' }, { revoke: true }),
  link('blob, empty attribute', 'blob', '', { type: 'text/csv' }),
  link('data', 'data:text/plain,hello', 'd.txt'),
  link('data, empty attribute', 'data:text/plain,hello', ''),
  link('data, empty attribute, json', 'data:application/json,{}', ''),
  link('new tab target', '{A}/f/data.bin', 'attr.txt', text, { target: '_blank' }),
  link('two clicks from script', '{A}/f/data.bin', 'attr.txt', text, { times: 2 }),
  link('on load without a click', '{A}/f/data.bin', 'attr.txt', text, { onload: true }),
  // No download attribute: the response decides.
  ...[
    ['attachment', { ...text, cd: 'attachment; filename=n.txt' }],
    ['attachment, html', { type: 'text/html', cd: 'attachment' }],
    ['inline with a name', { type: 'text/html', cd: 'inline; filename=n.html' }],
    ['name only', { type: 'text/html', cd: 'filename=n.html' }],
    ['unknown disposition', { type: 'text/html', cd: 'weird; filename=n.html' }],
    ['attachment, 404', { type: 'text/html', cd: 'attachment; filename=n.txt', status: 404 }],
    ['zip', { type: 'application/zip' }],
    ['octet-stream', { type: 'application/octet-stream' }],
    ['text/csv', { type: 'text/csv' }],
    ['application/xml', { type: 'application/xml' }],
    ['no type', {}],
    ['font', { type: 'font/woff2' }],
    ['zip in a new tab', { type: 'application/zip' }, { target: '_blank' }],
  ].map(([n, r, extra]) => link('plain link, ' + n, '{A}/f/thing', null, r, extra)),
  // Content-Disposition forms.
  ...[
    'attachment; filename="a b.txt"', "attachment; filename*=UTF-8''na%C3%AFve.txt", 'attachment; filename=plain.txt; filename*=UTF-8\'\'star.txt',
    'attachment; filename="q\\"uote.txt"', 'attachment; filename="semi;colon.txt"', 'attachment; filename="../../up.txt"', 'attachment; filename="%41%2Fb.txt"',
    'ATTACHMENT; FILENAME=UP.txt', "attachment; filename*=UTF-8''..%2F..%2Fup.txt", 'attachment; filename=""', 'attachment; filename="na\u00c3\u00afve.txt"',
    'attachment; filename=one.txt; filename=two.txt', "attachment; filename*=iso-8859-1''%E9.txt", 'attachment; filename="=?UTF-8?Q?enc.txt?="', 'attachment; filename=a b c.txt',
  ].map((cd) => link('header ' + cd, '{A}/f/url.bin', null, { ...text, cd })),
  // Names a page may ask for.
  ...[
    '../../etc/passwd', '/etc/passwd', '..', '.', '.bashrc', '...hidden', 'a/b.txt', 'a\\b.txt', 'C:\\x.txt', 'tab\there.txt', 'nl\nhere.txt', 'nul\u0001x.txt',
    'cod\u202etxt.exe', 'zero\u200bwidth.txt', 'x\u2066y\u2069.txt', 'soft\u00adhyphen.txt', ' lead.txt', 'trail.txt ', 'trail.txt.', 'trail.txt...', 'CON', 'con.txt', 'desktop.ini', 'q?*:|<>"~.txt', '%2e%2e%2fup.txt',
    '%41.txt', 'noext', 'photo.png', 'photo.png.txt', 'two  spaces.txt', 'x'.repeat(300) + '.txt', '\u00e9'.repeat(200) + '.txt', 'emoji\u{1F600}.txt', 'a'.repeat(10) + '.' + 'b'.repeat(300), '~', '-rf', 'file.txt/', 'dir/.hidden', 'e\u0301.txt', 'x.local', 'x.lnk', 'a:b.txt', '\u00a0', '   ', '_', 'app.html', 'x.tar.gz',
  ].map((n) => link('name ' + JSON.stringify(n.length > 60 ? n.slice(0, 12) + '\u2026' + n.length : n), '{A}/f/url.bin', n, text)),
  // The type and the name's extension.
  ...[
    ['noext', 'image/png'], ['noext', 'application/pdf'], ['noext', 'text/html'], ['noext', 'application/octet-stream'], ['noext', undefined], ['x.txt', 'image/png'], ['x.html', 'image/png'], ['x.jpg', 'image/jpeg'],
    ['x.command', 'text/plain'], ['x.pdf', 'application/octet-stream'], ['noext', 'application/json'], ['noext', 'text/csv'], ['noext', 'application/zip'], ['noext', 'image/jpeg'], ['noext', 'audio/mpeg'], ['noext', 'video/mp4'], ['noext', 'image/svg+xml'], ['noext', 'text/javascript'],
  ].map(([n, type]) => link(`name ${n} type ${type}`, '{A}/f/url.bin', n, { type })),
  ...['/f/a%20b.txt', '/f/%2e%2e%2fup.txt', '/f/x.php?file=q.zip', '/f/caf%C3%A9.txt', '/f/.hidden', '/f/a%2Fb.txt', '/f/x.bin#frag', '/f/dir/', '/f/%E9.txt']
    .map((u) => link('url ' + u, '{A}' + u, '', { type: 'application/octet-stream' })),
  // Names already taken in the directory.
  link('taken once', '{A}/f/d', 'taken.txt', text, { existing: ['taken.txt'] }),
  link('taken twice', '{A}/f/d', 'taken.txt', text, { existing: ['taken.txt', 'taken (1).txt'] }),
  link('taken, two extensions', '{A}/f/d', 'taken.tar.gz', { type: 'application/gzip' }, { existing: ['taken.tar.gz'] }),
  link('taken, no extension', '{A}/f/d', 'taken', { type: 'application/octet-stream' }, { existing: ['taken'] }),
  link('taken in another case', '{A}/f/d', 'taken.txt', text, { existing: ['TAKEN.txt'] }),
];

const BODY = 'file-body';
let current, log = [], A, B;
const fill = (s) => s.replaceAll('{A}', A).replaceAll('{B}', B);
function page(c) {
  const href = c.href === 'blob' ? '#' : fill(c.href);
  const d = c.download === null ? '' : ` download="${attr(c.download)}"`;
  const go = `(function () { var a = document.getElementById('a');
    ${c.href === 'blob' ? `var u = URL.createObjectURL(new Blob(['${BODY}'], { type: ${JSON.stringify(c.r.type)} })); a.href = u;` : ''}
    for (var i = 0; i < ${c.times || 1}; i++) a.click(); ${c.revoke ? 'URL.revokeObjectURL(u);' : ''} })()`;
  return { go, html: `<!doctype html><meta charset=utf-8><title>start</title><body style="margin:0"><a id=a href="${attr(href)}"${d}${c.target ? ` target=${c.target}` : ''} style="display:block;width:200px;height:40px">go</a>${c.onload ? `<script>onload = function () { ${go} }</script>` : ''}` };
}
function serve(origin) {
  const s = createServer((req, res) => {
    if (req.url === '/start') { res.setHeader('content-type', 'text/html'); return res.end(page(current).html); }
    if (req.url === '/favicon.ico') { res.statusCode = 404; return res.end(); }
    const h = req.headers;
    log.push([origin() === A ? 'A' : 'B', req.method, req.url, h['sec-fetch-dest'], h['sec-fetch-mode'], h['sec-fetch-site'], h['sec-fetch-user'] || '-', h['accept-encoding'] || '-', h.accept, h.referer ? h.referer.replace(A, '{A}') : '-', 'uir=' + (h['upgrade-insecure-requests'] || '-')].join(' | '));
    const r = current.r;
    if (r.redirect && req.url.startsWith('/r/')) { res.statusCode = 302; res.setHeader('location', fill(r.redirect)); return res.end(); }
    res.statusCode = r.status || 200;
    if (r.type) res.setHeader('content-type', r.type);
    if (r.cd) res.setHeader('content-disposition', r.cd);
    res.end(r.status === 204 ? undefined : BODY);
  });
  return new Promise((ok) => s.listen(0, '127.0.0.1', () => ok([s, `http://127.0.0.1:${s.address().port}`])));
}
let sa, sb;
[sa, A] = await serve(() => A);
[sb, B] = await serve(() => B);

const root = mkdtempSync(join(tmpdir(), 'anchor-download-'));
const profile = join(root, 'profile'), dir = join(root, 'dl');
mkdirSync(join(profile, 'Default'), { recursive: true });
mkdirSync(dir);
writeFileSync(join(profile, 'Default', 'Preferences'), JSON.stringify({ download: { default_directory: dir, prompt_for_download: false }, safebrowsing: { enabled: false } }));
const chrome = spawn(process.env.PARITY_CHROME_PATH, ['--headless=new', `--user-data-dir=${profile}`, '--remote-debugging-port=0', '--no-first-run', '--no-default-browser-check', '--disable-background-networking', '--use-mock-keychain', '--password-store=basic', 'about:blank'], { stdio: 'ignore' });
process.on('exit', () => chrome.kill());   // whatever ends this script ends Chrome
setTimeout(() => { console.error('not done after 15 minutes'); process.exit(1); }, 15 * 60 * 1000).unref();
const portFile = join(profile, 'DevToolsActivePort');
for (let i = 0; i < 100 && !existsSync(portFile); i++) await sleep(100);
const [port, path] = readFileSync(portFile, 'utf8').split('\n');
const ws = new WebSocket(`ws://127.0.0.1:${port}${path}`);
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
let next = 0;
const waiting = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && waiting.has(d.id)) { waiting.get(d.id)(d.result || { error: d.error }); waiting.delete(d.id); } };
const cdp = (method, params = {}, sessionId) => new Promise((ok) => { const id = ++next; waiting.set(id, ok); ws.send(JSON.stringify({ id, method, params, sessionId })); });
const version = (await cdp('Browser.getVersion')).product;

const only = process.argv.find((a) => a.startsWith('--only='))?.slice(7);
const results = [];
for (const c of CASES.filter((c) => !only || c.name.includes(only))) {
  current = c; log = [];
  for (const f of readdirSync(dir)) rmSync(join(dir, f));
  for (const f of c.existing || []) writeFileSync(join(dir, f), 'old');
  const { targetId } = await cdp('Target.createTarget', { url: A + '/start' });
  const { sessionId } = await cdp('Target.attachToTarget', { targetId, flatten: true });
  const read = async (e) => (await cdp('Runtime.evaluate', { expression: e, returnByValue: true, userGesture: false }, sessionId)).result?.value;
  for (let i = 0; i < 50 && (await read('document.readyState')) !== 'complete'; i++) await sleep(20);
  if (!c.onload) {
    // The person's click for a plain link and an attribute one; script's click() where the case needs script.
    if (c.href === 'blob' || c.times) await read(page(c).go);
    else for (const type of ['mousePressed', 'mouseReleased']) await cdp('Input.dispatchMouseEvent', { type, x: 20, y: 20, button: 'left', clickCount: 1 }, sessionId);
  }
  // Settled: the listing is the same, with nothing in progress, for 400 ms (at most 3 s).
  let last = '', same = 0;
  for (let i = 0; i < 30 && same < 8; i++) { await sleep(100); const now = readdirSync(dir).sort().join('\n'); same = now === last && (i > 5 || now) ? same + 1 : 0; last = now; }
  const files = readdirSync(dir).filter((f) => !(c.existing || []).includes(f)).sort()
    .map((f) => (f.endsWith('.crdownload') ? '(unconfirmed)' : f) + '=' + readFileSync(join(dir, f), 'utf8').length);
  const kept = (c.existing || []).every((f) => readFileSync(join(dir, f), 'utf8') === 'old');
  const at = (await read('location.href')) || '';
  const pages = (await cdp('Target.getTargets')).targetInfos.filter((t) => t.type === 'page' && t.url.startsWith('http')).length;
  results.push({ name: c.name, href: c.href, download: c.download, response: c.r, ...(c.existing ? { existing: c.existing, kept } : {}),
    chrome: { files, page: at.replace(A, '{A}').replace(B, '{B}'), tabs: pages, requests: log } });
  console.log(JSON.stringify([c.name, files, at.replace(A, '{A}').replace(B, '{B}'), pages, log.length]));
  for (const t of (await cdp('Target.getTargets')).targetInfos) if (t.type === 'page' && t.url.startsWith('http')) await cdp('Target.closeTarget', { targetId: t.targetId });
}
if (process.argv.includes('--write')) writeFileSync(OUT, JSON.stringify({ chrome_version: version, cases: results }, null, 1) + '\n');
console.log(version);
ws.close(); chrome.kill(); sa.close(); sb.close();
await new Promise((ok) => (chrome.exitCode === null ? chrome.on('exit', ok) : ok()));
rmSync(root, { recursive: true, force: true });
