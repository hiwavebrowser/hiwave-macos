// node record.mjs <chrome> <key.pem> <cert.pem>: header values with bytes beyond ASCII, over HTTP/1.1 and HTTP/2: what comes back
// as `Cookie` and in document.cookie, what a script reads of an answer's header, and what it can send. In here a character is a
// byte (Latin-1), but in `read` by a script, where it is a character.
import http from 'node:http'; import http2 from 'node:http2'; import { createHash, X509Certificate } from 'node:crypto'; import { spawn } from 'node:child_process'; import { readFileSync, writeFileSync } from 'node:fs';
const utf8 = (s) => Buffer.from(s, 'utf8').toString('latin1');
export const cookies = {
  'plain': 'a=1', 'value, UTF-8': utf8('a=é日'), 'value, Latin-1': 'a=\xe9', 'value, half a character': 'a=\xc3', 'value, every kind': 'a=\x80\xa0\xad\xff',
  'name, UTF-8': utf8('é=1'), 'name, Latin-1': '\xe9=1', 'quoted, UTF-8': utf8('a="é"'), 'a tab in it': 'a=1\t2', 'a no-break space behind it': 'a=1\xa0',
  'an attribute nobody knows, Latin-1': 'a=1; x=\xe9', 'Max-Age, Latin-1 in it': 'a=1; Max-Age=6\xe90', 'domain, UTF-8': utf8('a=1; Domain=é.test'),
  'name only, Latin-1': '\xe9', 'HttpOnly behind Latin-1': 'a=\xe9; HttpOnly',
};
export const values = { 'plain': 'x', 'UTF-8': utf8('é日'), 'Latin-1': '\xe9', 'every kind': '\x80\xa0\xad\xff', 'a no-break space around it': '\xa0x\xa0', 'a tab in it': 'x\ty' };
export const sent = ['x', 'é', '\x80\xff', 'x\ty', ' é ', '日', '\x01', '\x7f'];
const page = `<script>(async () => { const o = { cookies: {}, read: {}, sent: [], written: {} }; const text = async (u, i) => (await fetch(u, i)).text();
const clear = async () => { await text('/clear'); };
for (let i = 0; i < ${Object.keys(cookies).length}; i++) { await text('/set/' + i); const d = document.cookie; o.cookies[i] = { sent: await text('/cookie'), script: d }; await clear() }
for (const v of ['a=é', 'a=日', 'é=1', 'a=\\x80']) { document.cookie = v; o.written[v] = { sent: await text('/cookie'), script: document.cookie }; await clear() }
for (let i = 0; i < ${Object.keys(values).length}; i++) { const r = await fetch('/value/' + i), x = new XMLHttpRequest(); x.open('GET', '/value/' + i, false); x.send();
  o.read[i] = { fetch: r.headers.get('x-a'), xhr: x.getResponseHeader('x-a'), all: (x.getAllResponseHeaders().split('\\r\\n').find((l) => l.startsWith('x-a')) ?? null) } }
for (const v of ${JSON.stringify(sent)}) { const one = { value: v }; try { one.fetch = await text('/echo', { headers: { 'x-a': v } }) } catch (e) { one.fetch = e.name + ': ' + e.message }
  try { const x = new XMLHttpRequest(); x.open('GET', '/echo', false); x.setRequestHeader('x-a', v); x.send(); one.xhr = x.responseText } catch (e) { one.xhr = e.name + ': ' + e.message } o.sent.push(one) }
fetch('/end', { method: 'POST', body: JSON.stringify(o) }) })()</script>`;
let end;
const got = new Set();
const handler = (h2) => (q, r) => {
  const [, kind, n] = q.url.split('/');
  const answer = (headers, body = '') => {
    if (h2) { const out = { ':status': 200 }; for (const [k, v] of headers) (out[k] ??= []).push(v); for (const k in out) if (Array.isArray(out[k]) && k !== 'set-cookie') out[k] = out[k][0]; r.stream.respond(out); return r.stream.end(body); }
    q.socket.end(Buffer.concat([Buffer.from(`HTTP/1.1 200 OK\r\n${headers.map(([k, v]) => `${k}: ${v}\r\n`).join('')}Content-Length: ${Buffer.byteLength(body)}\r\nConnection: close\r\n\r\n`, 'latin1'), Buffer.from(body)]));
  };
  const plain = ['content-type', 'text/plain; charset=utf-8'];
  const raw = (name) => q.headers[name] ?? null;
  if (kind === 'page') return answer([['content-type', 'text/html; charset=utf-8']], page);
  if (kind === 'set') return answer([['set-cookie', `${Object.values(cookies)[n]}; Path=/`]]);
  if (kind === 'cookie') { for (const c of (raw('cookie') ?? '').split('; ')) got.add(c.split('=')[0]); return answer([plain], JSON.stringify(raw('cookie'))); }
  if (kind === 'clear') return answer([...got, 'a', '\xe9', utf8('é'), ''].map((c) => ['set-cookie', `${c}=x; Path=/; Max-Age=0`]));
  if (kind === 'value') return answer([['x-a', Object.values(values)[n]]]);
  if (kind === 'echo') return answer([plain], JSON.stringify(raw('x-a')));
  if (kind === 'end') { let b = ''; q.setEncoding('utf8'); q.on('data', (d) => (b += d)); return q.on('end', () => { answer([]); end(JSON.parse(b)); }); }
  answer([]);
};
const key = createHash('sha256').update(new X509Certificate(readFileSync(process.argv[4])).publicKey.export({ type: 'spki', format: 'der' })).digest('base64');
const out = { browser: 'Chrome for Testing 148.0.7778.216', cookies, values };
for (const version of ['HTTP/1.1', 'HTTP/2']) {
  const h2 = version === 'HTTP/2', server = h2 ? http2.createSecureServer({ key: readFileSync(process.argv[3]), cert: readFileSync(process.argv[4]) }, handler(h2)) : http.createServer(handler(h2));
  server.on('sessionError', (e) => console.log(version, e.message));
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const chrome = spawn(process.argv[2], ['--headless=new', '--use-mock-keychain', '--password-store=basic', `--ignore-certificate-errors-spki-list=${key}`, '--host-resolver-rules=MAP *.test 127.0.0.1', `${h2 ? 'https' : 'http'}://a.test:${server.address().port}/page`], { stdio: 'ignore' });
  const o = await new Promise((done) => { end = done; setTimeout(() => done(null), 40000).unref(); });
  if (!o) console.log(version, 'stopped'); else { const named = (from, by) => Object.fromEntries(Object.keys(by).map((n, i) => [n, from[i]])); out[version] = { cookies: named(o.cookies, cookies), written: o.written, read: named(o.read, values), sent: o.sent }; }
  chrome.kill(); server.close(); server.closeAllConnections?.(); await new Promise((done) => setTimeout(done, 1500));
}
writeFileSync(new URL('cft148.json', import.meta.url), JSON.stringify(out, null, 1) + '\n'); process.exit(0);
