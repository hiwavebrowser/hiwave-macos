// What Chrome for Testing writes in `Host` (HTTP/1.1) and `:authority` (HTTP/2): default and other ports, IPv6, redirects, a
// user name in the URL, a WebSocket handshake. Local servers only; other names are mapped to them.
//   PARITY_CHROME_PATH=... node tools/parity_oracle/host_header_log.mjs   -> docs/diagnostics/2026-12-24/host_header_cft148.json
// Ports are written as {H} (http), {T} (http, a second one) and {S} (https, HTTP/2).
import http from 'http'; import http2 from 'http2'; import fs from 'fs'; import os from 'os'; import path from 'path';
// Playwright and the pinned Chrome only; nothing leaves the machine.
import { execFileSync } from 'child_process'; import { fileURLToPath } from 'url'; import { chromium } from 'playwright';
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..'), out = path.join(root, 'docs/diagnostics/2026-12-24/host_header_cft148.json');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'host-header-')); let seen = [];
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=local.test', '-keyout', path.join(tmp, 'k'), '-out', path.join(tmp, 'c')], { stdio: 'ignore' });
const answer = (version, value, req, res) => {
  const u = new URL(req.url, 'http://x'); if (u.pathname === '/favicon.ico') { res.writeHead(404); return res.end(); }
  seen.push([version, value, req.headers.authorization ? 'authorization sent' : undefined].filter(x => x !== undefined));
  const to = u.searchParams.get('to'); if (to) { res.writeHead(302, { location: to }); return res.end(); }
  res.writeHead(200, { 'content-type': 'text/html', 'access-control-allow-origin': '*' }); res.end('<title>ok</title>');
};
const plain = () => { const s = http.createServer((q, r) => answer('HTTP/1.1', q.headers.host, q, r)); s.on('upgrade', (q, sock) => { seen.push(['WebSocket', q.headers.host]); sock.end('HTTP/1.1 400 Bad Request\r\n\r\n'); }); return s; };
const H = plain(), T = plain(), S = http2.createSecureServer({ key: fs.readFileSync(path.join(tmp, 'k')), cert: fs.readFileSync(path.join(tmp, 'c')) }, (q, r) => answer('HTTP/2', q.headers[':authority'], q, r));
for (const [s, on] of [[H, '::'], [T, '::'], [S, '::']]) await new Promise(r => s.listen(0, on, r));
const port = { H: H.address().port, T: T.address().port, S: S.address().port };
const fill = s => s.replace(/\{([HTS])\}/g, (_, k) => port[k]), blank = s => Object.entries(port).reduce((t, [k, p]) => t.replaceAll(String(p), `{${k}}`), s);
const CASES = [
  ['default_port', 'http://plain.test/'], ['default_port_written', 'http://plain.test:80/'], ['other_port', 'http://127.0.0.1:{H}/'], ['other_port_name', 'http://localhost:{H}/'],
  ['https_port_on_http', 'http://moved.test:443/'], ['ipv6_other_port', 'http://[::1]:{H}/'], ['ipv6_long_form', 'http://[0:0:0:0:0:0:0:1]:{H}/'],
  ['user_name', 'http://me:secret@127.0.0.1:{H}/'], ['h2_default_port', 'https://plain.test/'], ['h2_other_port', 'https://127.0.0.1:{S}/'], ['h2_user_name', 'https://me:secret@127.0.0.1:{S}/'],
  ['h2_ipv6', 'https://[::1]:{S}/'], ['redirect_same_port', 'http://127.0.0.1:{H}/?to=/b'], ['redirect_other_port', 'http://127.0.0.1:{H}/?to=http://127.0.0.1:{T}/'],
  ['redirect_to_default_port', 'http://127.0.0.1:{H}/?to=http://plain.test/'], ['redirect_from_default_port', 'http://plain.test/?to=http://127.0.0.1:{T}/'], ['redirect_to_h2', 'http://127.0.0.1:{H}/?to=https://127.0.0.1:{S}/'],
];
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, args: ['--ignore-certificate-errors', `--host-resolver-rules=MAP plain.test:80 127.0.0.1:${port.H},MAP moved.test:443 127.0.0.1:${port.H},MAP plain.test:443 127.0.0.1:${port.S}`] });
const result = { chrome: browser.version(), cases: {} }; let bad = 0;
const page = async (name, f) => { const ctx = await browser.newContext({ ignoreHTTPSErrors: true }), p = await ctx.newPage(); seen = []; let error; try { await f(p); } catch (e) { error = String(e).split('\n')[0]; } await p.waitForTimeout(150); result.cases[name] = seen.map(x => x.map(blank)); if (!seen.length) { bad++; console.error('nothing arrived:', name, error); } await ctx.close(); };
for (const [name, url] of CASES) await page(name, p => p.goto(fill(url)));
await page('fetch_other_port', async p => { await p.goto(fill('http://127.0.0.1:{T}/')); seen = []; await p.evaluate(u => fetch(u).then(r => r.text()), fill('http://127.0.0.1:{H}/')); });
for (const [name, url] of [['websocket_other_port', 'ws://127.0.0.1:{H}/'], ['websocket_default_port', 'ws://plain.test/'], ['websocket_ipv6', 'ws://[::1]:{H}/']])
  await page(name, async p => { await p.goto(fill('http://127.0.0.1:{T}/')); seen = []; await p.evaluate(u => new Promise(r => { const w = new WebSocket(u); w.onerror = w.onclose = r; }), fill(url)); });
await browser.close(); H.close(); T.close(); S.close(); fs.rmSync(tmp, { recursive: true, force: true });
if (bad) process.exit(1);
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, '{\n "chrome": ' + JSON.stringify(result.chrome) + ',\n "cases": {\n' + Object.entries(result.cases).map(([k, v]) => `  ${JSON.stringify(k)}: ${JSON.stringify(v)}`).join(',\n') + '\n }\n}\n');
console.log(fs.readFileSync(out, 'utf8'));
