// node spaces.mjs <chrome.sh> <key.pem> <cert.pem>: spaces beyond ASCII, and the ASCII ones, around a cookie's name, value and
// attributes, set by a server (HTTP/1.1) and by a script, beside `other=1`: the `Cookie` that comes to /x/cookie, and document.cookie
// of /page. Then the same with a cookie that is not UTF-8 beside `other=1`. In a header a character is a byte.
import http from 'node:http'; import https from 'node:https'; import { createHash, X509Certificate } from 'node:crypto'; import { spawn } from 'node:child_process'; import { readFileSync, writeFileSync } from 'node:fs';
const spaces = { 'U+0085': '\x85', 'U+00A0': '\xa0', 'U+2000': '\u2000', 'U+3000': '\u3000', 'U+FEFF': '\ufeff', 'space': ' ', 'tab': '\t', 'form feed': '\f', 'vertical tab': '\v' };
// `~` is the space. https://sub.site.test for names, as a prefix needs Secure.
const names = ['~__Host-a=1', '~__Secure-a=1', '~__hOsT-a=1', '~__SECURE-a=1', '__Host~-a=1', '__Host-~a=1', '~__Host-a', '=~__Host-a', '~=__Host-a', '~a=1', 'a~=1', 'a=~1', 'a=1~'];
const given = ['; Path=/; Secure', '; Path=/; Secure; Domain=site.test', '; Path=/', '; Path=/; Domain=site.test'];
// http://sub.site.test, where a cookie is refused that is Secure, or that is SameSite=None and not Secure.
const attributes = ['SameSite=None~', 'SameSite=~None', '~SameSite=None', 'SameSite~=None', 'Secure~', '~Secure', 'HttpOnly~', '~HttpOnly', 'Max-Age=0~', 'Max-Age=~0', 'Max-Age~=0',
  'Expires=Thu, 01 Jan 1970 00:00:00 GMT~', 'Expires=~Thu, 01 Jan 1970 00:00:00 GMT', 'Domain=site.test~', 'Domain=~site.test', 'Domain=other.test~', 'Domain~=other.test'].map((a) => `a=1; Path=/; ${a}`).concat(['a=1; Path=/x~', 'a=1; Path=~/x', 'a=1; ~Path=/x']);
const lines = { https: names.flatMap((name) => given.map((more) => name + more)), http: attributes };
const mixed = ['a=\xe9; Path=/', '\xe9=1; Path=/', 'a=\xe9; Path=/; HttpOnly', 'a=\xc3\xa9; Path=/'];
const utf8 = (s) => Buffer.from(s, 'utf8').toString('latin1');
const cases = (scheme) => lines[scheme].flatMap((line) => Object.entries(spaces).map(([name, space]) => ({ line, name, cookie: line.replace('~', space) })));
const page = (scheme) => `<script>(async () => { const text = async (u) => (await fetch(u)).text(); const cases = ${JSON.stringify(cases(scheme).map((c) => c.cookie))};
const seen = async () => { const script = document.cookie, sent = await text('/x/cookie'); await text('/x/clear'); const left = await text('/x/cookie'); if (left) throw new Error('not cleared: ' + left); return { sent, script } };
const out = { script: [], server: [], mixed: [] };
for (const c of cases) { document.cookie = 'other=1; Path=/'; document.cookie = c; out.script.push(await seen()) }
for (let i = 0; i < cases.length; i++) { document.cookie = 'other=1; Path=/'; await text('/set/' + i); out.server.push(await seen()) }
for (let i = 0; i < ${mixed.length}; i++) { document.cookie = 'other=1; Path=/'; await text('/mixed/' + i); out.mixed.push(await seen()) }
return out })().catch((e) => ({ failed: String(e) })).then((o) => fetch('/end', { method: 'POST', body: JSON.stringify(o) }))</script>`;
let end;
const handler = (scheme) => (q, r) => {
  const [, kind, n] = q.url.split('/');
  const answer = (body, headers = []) => q.socket.end(Buffer.concat([Buffer.from(`HTTP/1.1 200 OK\r\n${headers.map((h) => h + '\r\n').join('')}Content-Type: ${kind === 'page' ? 'text/html' : 'text/plain'}; charset=utf-8\r\nContent-Length: ${Buffer.byteLength(body)}\r\nConnection: close\r\n\r\n`, 'latin1'), Buffer.from(body)]));
  if (kind === 'page') return answer(page(scheme));
  if (kind === 'set') return answer('', [`Set-Cookie: ${utf8(cases(scheme)[n].cookie)}`]);
  if (kind === 'mixed') return answer('', [`Set-Cookie: ${mixed[n]}`]);
  if (kind === 'x' && n === 'cookie') return answer(q.headers.cookie ?? '');
  if (kind === 'x') return answer('', (q.headers.cookie ?? '').split('; ').flatMap((c) => ['', '; Domain=site.test'].flatMap((d) => ['/', '/x'].flatMap((p) => (scheme === 'https' ? ['', '; Secure'] : ['']).map((s) => `Set-Cookie: ${c.includes('=') ? c.split('=')[0] : ''}=x; Path=${p}; Max-Age=0${d}${s}`)))));
  if (kind === 'end') { let b = ''; q.setEncoding('utf8'); q.on('data', (d) => (b += d)); return q.on('end', () => { answer(''); end(JSON.parse(b)); }); }
  answer('');
};
const key = createHash('sha256').update(new X509Certificate(readFileSync(process.argv[4])).publicKey.export({ type: 'spki', format: 'der' })).digest('base64');
const out = { browser: 'Chrome for Testing 148.0.7778.216', spaces };
// By line, what comes of each space; one beyond ASCII is `~` again. Spaces with the same outcome stand together.
const byLine = (scheme, found) => {
  const all = {};
  cases(scheme).forEach(({ line, name }, i) => {
    const space = spaces[name], back = (text, as) => (space < '\x7f' ? text : text.replaceAll(as, '~')), { sent, script } = found[i];
    const outcome = JSON.stringify({ sent: back(sent, utf8(space)), script: back(script, space) });
    ((all[line] ??= {})[outcome] ??= []).push(name);
  });
  return Object.fromEntries(Object.entries(all).map(([line, same]) => [line, Object.entries(same).map(([outcome, spaces]) => ({ spaces, ...JSON.parse(outcome) }))]));
};
for (const scheme of ['https', 'http']) {
  const server = scheme === 'https' ? https.createServer({ key: readFileSync(process.argv[3]), cert: readFileSync(process.argv[4]) }, handler(scheme)) : http.createServer(handler(scheme));
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const chrome = spawn(process.argv[2], ['--headless=new', '--use-mock-keychain', '--password-store=basic', `--ignore-certificate-errors-spki-list=${key}`, '--host-resolver-rules=MAP *.test 127.0.0.1', `${scheme}://sub.site.test:${server.address().port}/page`], { stdio: 'ignore' });
  const o = await new Promise((done) => { end = done; setTimeout(() => done({ failed: 'stopped' }), 120000).unref(); });
  if (o.failed) console.log(scheme, o.failed); else out[scheme] = { script: byLine(scheme, o.script), server: byLine(scheme, o.server), mixed: Object.fromEntries(mixed.map((line, i) => [line, o.mixed[i]])) };
  chrome.kill(); server.close(); server.closeAllConnections?.(); await new Promise((done) => setTimeout(done, 1500));
}
writeFileSync(new URL('spaces148.json', import.meta.url), JSON.stringify(out, null, 1) + '\n'); process.exit(0);
