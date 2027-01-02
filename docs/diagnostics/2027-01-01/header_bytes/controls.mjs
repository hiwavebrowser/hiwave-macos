// node controls.mjs <chrome> <key.pem> <cert.pem>: ASCII control characters in a cookie, each alone in every place of it, set by a
// server (HTTP/1.1; HTTP/2 has no such header) and by a script (both protocols): the `Cookie` that comes back, beside `other=1`,
// and document.cookie. An answer Chrome does not take is `no answer`.
import http from 'node:http'; import http2 from 'node:http2'; import { createHash, X509Certificate } from 'node:crypto'; import { spawn } from 'node:child_process'; import { readFileSync, writeFileSync } from 'node:fs';
const codes = [...Array(32).keys(), 127];
const places = { 'in the name': 'aCb=1; Path=/', 'before the name': 'Cab=1; Path=/', 'behind the name': 'abC=1; Path=/', 'before the value': 'ab=C1; Path=/', 'in the value': 'ab=1C2; Path=/', 'behind the value': 'ab=1C; Path=/', 'before an attribute': 'ab=1;C Path=/', 'in an attribute': 'ab=1; x=1C2; Path=/', 'behind it all': 'ab=1; Path=/C' };
const cases = Object.entries(places).flatMap(([place, text]) => codes.map((code) => [place, code, text.replace('C', String.fromCharCode(code))]));
const page = (h2) => `<script>(async () => { const out = { script: [], server: [] }; const text = async (u) => (await fetch(u)).text();
const cases = ${JSON.stringify(cases)};
const seen = async () => { const script = document.cookie, sent = await text('/cookie');
  for (const c of script.split('; ')) document.cookie = (c.includes('=') ? c.split('=')[0] : '') + '=; Max-Age=0'; if (document.cookie) throw new Error('not cleared: ' + document.cookie); return sent === script ? sent : { sent, script } };
for (const [place, code, cookie] of cases) { document.cookie = 'other=1'; document.cookie = cookie; out.script.push(await seen()) }
if (!${h2}) for (let i = 0; i < cases.length; i++) { document.cookie = 'other=1'; let failed = false; try { await text('/set/' + i) } catch { failed = true } const found = await seen(); out.server.push(failed ? 'no answer' : found) }
return out })().catch((e) => ({ failed: String(e) })).then((o) => fetch('/end', { method: 'POST', body: JSON.stringify(o) }))</script>`;
let end;
const handler = (h2) => (q, r) => {
  const [, kind, n] = q.url.split('/');
  const answer = (body, headers = '') => h2 ? r.end(body) : q.socket.end(Buffer.from(`HTTP/1.1 200 OK\r\n${headers}Content-Type: ${kind === 'page' ? 'text/html' : 'text/plain'}; charset=utf-8\r\nContent-Length: ${Buffer.byteLength(body)}\r\nConnection: close\r\n\r\n${body}`, 'latin1'));
  if (h2) r.setHeader('content-type', kind === 'page' ? 'text/html; charset=utf-8' : 'text/plain; charset=utf-8');
  if (kind === 'page') return answer(page(h2));
  if (kind === 'set') return answer('', `Set-Cookie: ${cases[n][2]}\r\n`);
  if (kind === 'cookie') return answer(q.headers.cookie ?? '');
  if (kind === 'end') { let b = ''; q.on('data', (d) => (b += d)); return q.on('end', () => { answer(''); end(JSON.parse(b)); }); }
  answer('');
};
const key = createHash('sha256').update(new X509Certificate(readFileSync(process.argv[4])).publicKey.export({ type: 'spki', format: 'der' })).digest('base64');
const out = { browser: 'Chrome for Testing 148.0.7778.216', places };
// By place, what comes of each code; codes with the same outcome stand together.
const byPlace = (found) => Object.fromEntries(Object.keys(places).map((place, p) => {
  const same = {};
  codes.forEach((code, i) => (same[JSON.stringify(found[p * codes.length + i]).replaceAll(JSON.stringify(String.fromCharCode(code)).slice(1, -1), 'C')] ??= []).push(code));
  return [place, Object.entries(same).map(([outcome, codes]) => ({ codes, outcome: JSON.parse(outcome) }))];
}));
for (const version of ['HTTP/1.1', 'HTTP/2']) {
  const h2 = version === 'HTTP/2', server = h2 ? http2.createSecureServer({ key: readFileSync(process.argv[3]), cert: readFileSync(process.argv[4]) }, handler(h2)) : http.createServer(handler(h2));
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const chrome = spawn(process.argv[2], ['--headless=new', '--use-mock-keychain', '--password-store=basic', `--ignore-certificate-errors-spki-list=${key}`, '--host-resolver-rules=MAP *.test 127.0.0.1', `${h2 ? 'https' : 'http'}://a.test:${server.address().port}/page`], { stdio: 'ignore' });
  const o = await new Promise((done) => { end = done; setTimeout(() => done({ failed: 'stopped' }), 60000).unref(); });
  if (o.failed) console.log(version, o.failed); else { out[version] = { script: byPlace(o.script) }; if (!h2) out[version].server = byPlace(o.server); }
  chrome.kill(); server.close(); server.closeAllConnections?.(); await new Promise((done) => setTimeout(done, 1500));
}
writeFileSync(new URL('controls148.json', import.meta.url), JSON.stringify(out, null, 1) + '\n'); process.exit(0);
