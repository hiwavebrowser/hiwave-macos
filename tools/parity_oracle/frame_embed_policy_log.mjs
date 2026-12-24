// Which framed documents Chrome refuses because of the response's own headers
// (CROSS_ORIGIN_FRAMES section 5, checks 3 and 4): `X-Frame-Options` and CSP
// `frame-ancestors`.
//
// One local server answers for every host (`*.test` is mapped to 127.0.0.1), so
// the hosts differ and the port is the same. A case is a chain of hosts, top
// document first: each document frames the next, and the last one (the leaf) is
// served with the case's headers. The leaf is "loaded" when its own document is
// in the frame; a refused one is Chrome's error document.
//
// A chain entry is a host, `sandbox:<host>` (framed with a sandbox attribute) or
// `data:` (a data: document); the last two have an opaque origin. A host alone
// is `http://<host>:PORT`. An entry may also be written as an origin,
// `https://a.test` or `http://a.test:8443`: the server answers both protocols
// on its one port and every port of a `.test` host is mapped to it, so default
// and other ports can be told apart. The certificate is made for the run and
// its errors are ignored. An `http` document inside an `https` one is mixed
// content, which Chrome blocks before it reads any header; those cases run
// with `--allow-running-insecure-content`, and `mixed-no-headers` shows that
// the document then loads.
//
// Header values are written with PORT for the server's port, so the file does
// not depend on the port of one run. Writes frame_embed_policy_cases.json.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node frame_embed_policy_log.mjs [--write]
import { createServer } from 'node:http';
import { createServer as createSecureServer } from 'node:https';
import { createServer as createSocketServer } from 'node:net';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const XFO = 'X-Frame-Options';
const CSP = 'Content-Security-Policy';
const CSPRO = 'Content-Security-Policy-Report-Only';
const AB = ['a.test', 'b.test'];
const AA = ['a.test', 'a.test'];
const SB = ['https://a.test', 'https://b.test'];
const SPB = ['https://a.test:8443', 'https://b.test'];
const MIX = ['https://a.test', 'http://a.test'];

// [name, chain of hosts, headers of the leaf]
const cases = [
  ['no-headers', AB, []],

  // X-Frame-Options
  ['xfo-deny', AB, [[XFO, 'DENY']]],
  ['xfo-deny-same-origin', AA, [[XFO, 'DENY']]],
  ['xfo-deny-lowercase', AB, [[XFO, 'deny']]],
  ['xfo-deny-spaces', AB, [[XFO, '  DENY  ']]],
  ['xfo-sameorigin-cross', AB, [[XFO, 'SAMEORIGIN']]],
  ['xfo-sameorigin-same', AA, [[XFO, 'SAMEORIGIN']]],
  ['xfo-sameorigin-mixed-case', AB, [[XFO, 'SameOrigin']]],
  ['xfo-sameorigin-subdomain-parent', ['sub.a.test', 'a.test'], [[XFO, 'SAMEORIGIN']]],
  ['xfo-sameorigin-nested-a-b-a', ['a.test', 'b.test', 'a.test'], [[XFO, 'SAMEORIGIN']]],
  ['xfo-sameorigin-nested-b-a-a', ['b.test', 'a.test', 'a.test'], [[XFO, 'SAMEORIGIN']]],
  ['xfo-sameorigin-nested-a-a-a', ['a.test', 'a.test', 'a.test'], [[XFO, 'SAMEORIGIN']]],
  ['xfo-allow-from', AB, [[XFO, 'ALLOW-FROM http://a.test:PORT']]],
  ['xfo-allow-from-other', AB, [[XFO, 'ALLOW-FROM http://c.test:PORT']]],
  ['xfo-allowall', AB, [[XFO, 'ALLOWALL']]],
  ['xfo-unknown', AB, [[XFO, 'banana']]],
  ['xfo-empty', AB, [[XFO, '']]],
  ['xfo-deny-semicolon', AB, [[XFO, 'DENY;']]],
  ['xfo-deny-quoted', AB, [[XFO, '"DENY"']]],
  ['xfo-list-deny-sameorigin', AA, [[XFO, 'DENY, SAMEORIGIN']]],
  ['xfo-list-sameorigin-deny', AA, [[XFO, 'SAMEORIGIN, DENY']]],
  ['xfo-list-sameorigin-twice-same', AA, [[XFO, 'SAMEORIGIN, SAMEORIGIN']]],
  ['xfo-list-sameorigin-twice-cross', AB, [[XFO, 'SAMEORIGIN, SAMEORIGIN']]],
  ['xfo-list-deny-twice', AA, [[XFO, 'DENY,DENY']]],
  ['xfo-list-sameorigin-unknown-same', AA, [[XFO, 'SAMEORIGIN, banana']]],
  ['xfo-list-sameorigin-unknown-cross', AB, [[XFO, 'SAMEORIGIN, banana']]],
  ['xfo-list-unknown-deny', AB, [[XFO, 'banana, DENY']]],
  ['xfo-list-deny-allowall', AB, [[XFO, 'DENY, ALLOWALL']]],
  ['xfo-list-sameorigin-allowall-same', AA, [[XFO, 'SAMEORIGIN, ALLOWALL']]],
  ['xfo-list-unknown-twice', AB, [[XFO, 'banana, apple']]],
  ['xfo-list-empty-item-deny', AB, [[XFO, ', DENY']]],
  ['xfo-two-headers-deny-sameorigin', AA, [[XFO, 'DENY'], [XFO, 'SAMEORIGIN']]],
  ['xfo-two-headers-sameorigin-twice', AA, [[XFO, 'SAMEORIGIN'], [XFO, 'SAMEORIGIN']]],

  // X-Frame-Options beside a policy
  ['xfo-deny-csp-allows', AB, [[XFO, 'DENY'], [CSP, 'frame-ancestors http://a.test:PORT']]],
  ['xfo-deny-csp-refuses', AB, [[XFO, 'DENY'], [CSP, "frame-ancestors 'none'"]]],
  ['xfo-deny-csp-without-frame-ancestors', AB, [[XFO, 'DENY'], [CSP, "img-src 'self'"]]],
  ['xfo-deny-report-only-frame-ancestors', AB, [[XFO, 'DENY'], [CSPRO, 'frame-ancestors *']]],
  ['xfo-sameorigin-csp-star-cross', AB, [[XFO, 'SAMEORIGIN'], [CSP, 'frame-ancestors *']]],

  // frame-ancestors
  ['fa-none', AB, [[CSP, "frame-ancestors 'none'"]]],
  ['fa-none-same-origin', AA, [[CSP, "frame-ancestors 'none'"]]],
  ['fa-empty', AB, [[CSP, 'frame-ancestors']]],
  ['fa-self-cross', AB, [[CSP, "frame-ancestors 'self'"]]],
  ['fa-self-same', AA, [[CSP, "frame-ancestors 'self'"]]],
  ['fa-self-unquoted', AA, [[CSP, 'frame-ancestors self']]],
  ['fa-star', AB, [[CSP, 'frame-ancestors *']]],
  ['fa-exact', AB, [[CSP, 'frame-ancestors http://a.test:PORT']]],
  ['fa-exact-other', AB, [[CSP, 'frame-ancestors http://c.test:PORT']]],
  ['fa-exact-trailing-slash', AB, [[CSP, 'frame-ancestors http://a.test:PORT/']]],
  ['fa-exact-with-path', AB, [[CSP, 'frame-ancestors http://a.test:PORT/chain']]],
  ['fa-exact-with-other-path', AB, [[CSP, 'frame-ancestors http://a.test:PORT/elsewhere/']]],
  ['fa-host-no-port', AB, [[CSP, 'frame-ancestors http://a.test']]],
  ['fa-host-no-scheme-no-port', AB, [[CSP, 'frame-ancestors a.test']]],
  ['fa-host-no-scheme-port', AB, [[CSP, 'frame-ancestors a.test:PORT']]],
  ['fa-host-port-star', AB, [[CSP, 'frame-ancestors a.test:*']]],
  ['fa-host-wrong-port', AB, [[CSP, 'frame-ancestors http://a.test:1']]],
  ['fa-https-host', AB, [[CSP, 'frame-ancestors https://a.test:PORT']]],
  ['fa-host-uppercase', AB, [[CSP, 'frame-ancestors HTTP://A.TEST:PORT']]],
  ['fa-scheme-http', AB, [[CSP, 'frame-ancestors http:']]],
  ['fa-scheme-https', AB, [[CSP, 'frame-ancestors https:']]],
  ['fa-scheme-uppercase', AB, [[CSP, 'frame-ancestors HTTP:']]],
  ['fa-wildcard-tld', AB, [[CSP, 'frame-ancestors *.test:*']]],
  ['fa-wildcard-own-host', AB, [[CSP, 'frame-ancestors *.a.test:*']]],
  ['fa-wildcard-subdomain', ['sub.a.test', 'b.test'], [[CSP, 'frame-ancestors *.a.test:*']]],
  ['fa-wildcard-deep-subdomain', ['x.sub.a.test', 'b.test'], [[CSP, 'frame-ancestors *.a.test:*']]],
  ['fa-wildcard-scheme', ['sub.a.test', 'b.test'], [[CSP, 'frame-ancestors http://*.a.test:PORT']]],
  ['fa-wildcard-inner', AB, [[CSP, 'frame-ancestors a.*.test:*']]],
  ['fa-star-port', AB, [[CSP, 'frame-ancestors *:PORT']]],
  ['fa-star-wrong-port', AB, [[CSP, 'frame-ancestors *:1']]],
  ['fa-two-sources', AB, [[CSP, 'frame-ancestors http://c.test:PORT http://a.test:PORT']]],
  ['fa-none-with-source', AB, [[CSP, "frame-ancestors 'none' http://a.test:PORT"]]],
  ['fa-unknown-keyword-with-source', AB, [[CSP, "frame-ancestors 'unsafe-inline' http://a.test:PORT"]]],
  ['fa-unknown-keyword-only', AB, [[CSP, "frame-ancestors 'unsafe-inline'"]]],
  ['fa-directive-mixed-case', AB, [[CSP, "Frame-Ancestors 'none'"]]],
  ['fa-after-other-directive', AB, [[CSP, "img-src 'self'; frame-ancestors 'none'"]]],
  ['fa-duplicate-first-none', AB, [[CSP, "frame-ancestors 'none'; frame-ancestors *"]]],
  ['fa-duplicate-first-star', AB, [[CSP, "frame-ancestors *; frame-ancestors 'none'"]]],
  ['fa-default-src-none-only', AB, [[CSP, "default-src 'none'"]]],
  ['fa-frame-src-none-only', AB, [[CSP, "frame-src 'none'"]]],
  ['fa-report-only-none', AB, [[CSPRO, "frame-ancestors 'none'"]]],
  ['fa-two-headers-allow-refuse', AB, [[CSP, 'frame-ancestors *'], [CSP, "frame-ancestors 'none'"]]],
  ['fa-two-headers-refuse-allow', AB, [[CSP, "frame-ancestors 'none'"], [CSP, 'frame-ancestors *']]],
  ['fa-comma-list-allow-refuse', AB, [[CSP, "frame-ancestors *, frame-ancestors 'none'"]]],
  ['fa-comma-list-other-then-refuse', AB, [[CSP, "img-src *, frame-ancestors 'none'"]]],

  // every ancestor, not only the parent
  ['fa-nested-parent-only', ['a.test', 'b.test', 'c.test'], [[CSP, 'frame-ancestors http://b.test:PORT']]],
  ['fa-nested-top-only', ['a.test', 'b.test', 'c.test'], [[CSP, 'frame-ancestors http://a.test:PORT']]],
  ['fa-nested-both', ['a.test', 'b.test', 'c.test'], [[CSP, 'frame-ancestors http://a.test:PORT http://b.test:PORT']]],
  ['fa-nested-self-a-b-a', ['a.test', 'b.test', 'a.test'], [[CSP, "frame-ancestors 'self'"]]],
  ['fa-nested-self-a-a-a', ['a.test', 'a.test', 'a.test'], [[CSP, "frame-ancestors 'self'"]]],
  // an ancestor with an opaque origin: a sandboxed document, a data: document
  ['opaque-sandbox-no-headers', ['a.test', 'sandbox:b.test', 'c.test'], []],
  ['opaque-sandbox-fa-star', ['a.test', 'sandbox:b.test', 'c.test'], [[CSP, 'frame-ancestors *']]],
  ['opaque-sandbox-fa-scheme', ['a.test', 'sandbox:b.test', 'c.test'], [[CSP, 'frame-ancestors http:']]],
  ['opaque-sandbox-fa-hosts', ['a.test', 'sandbox:b.test', 'c.test'], [[CSP, 'frame-ancestors http://a.test:PORT http://b.test:PORT']]],
  ['opaque-sandbox-fa-self', ['a.test', 'sandbox:a.test', 'a.test'], [[CSP, "frame-ancestors 'self'"]]],
  ['opaque-sandbox-xfo-sameorigin', ['a.test', 'sandbox:a.test', 'a.test'], [[XFO, 'SAMEORIGIN']]],
  ['opaque-data-no-headers', ['a.test', 'data:', 'c.test'], []],
  ['opaque-data-fa-star', ['a.test', 'data:', 'c.test'], [[CSP, 'frame-ancestors *']]],
  ['opaque-data-fa-star-and-data', ['a.test', 'data:', 'c.test'], [[CSP, 'frame-ancestors * data:']]],
  ['opaque-data-xfo-sameorigin', ['a.test', 'data:', 'a.test'], [[XFO, 'SAMEORIGIN']]],
  // a sandboxed leaf: its own document is opaque, its response is not
  ['sandboxed-leaf-fa-self', ['a.test', 'sandbox:a.test'], [[CSP, "frame-ancestors 'self'"]]],
  ['sandboxed-leaf-xfo-sameorigin', ['a.test', 'sandbox:a.test'], [[XFO, 'SAMEORIGIN']]],

  ['fa-nested-self-and-parent', ['a.test', 'b.test', 'a.test'], [[CSP, "frame-ancestors 'self' http://b.test:PORT"]]],
  ['xfo-sameorigin-trailing-comma', AA, [[XFO, 'SAMEORIGIN,']]],

  // an https ancestor on the default port: an http source covers it only where the port can be upgraded too
  ['tls-no-headers', SB, []],
  ['tls-http-source', SB, [[CSP, 'frame-ancestors http://a.test']]],
  ['tls-http-source-any-port', SB, [[CSP, 'frame-ancestors http://a.test:*']]],
  ['tls-http-source-port-80', SB, [[CSP, 'frame-ancestors http://a.test:80']]],
  ['tls-http-source-port-443', SB, [[CSP, 'frame-ancestors http://a.test:443']]],
  ['tls-https-source', SB, [[CSP, 'frame-ancestors https://a.test']]],
  ['tls-https-source-port-443', SB, [[CSP, 'frame-ancestors https://a.test:443']]],
  ['tls-https-source-port-80', SB, [[CSP, 'frame-ancestors https://a.test:80']]],
  ['tls-host-only', SB, [[CSP, 'frame-ancestors a.test']]],
  ['tls-host-port-443', SB, [[CSP, 'frame-ancestors a.test:443']]],
  ['tls-host-port-80', SB, [[CSP, 'frame-ancestors a.test:80']]],
  ['tls-scheme-http', SB, [[CSP, 'frame-ancestors http:']]],
  ['tls-scheme-https', SB, [[CSP, 'frame-ancestors https:']]],
  ['tls-star', SB, [[CSP, 'frame-ancestors *']]],
  ['tls-self-cross', SB, [[CSP, "frame-ancestors 'self'"]]],
  ['tls-self-same', ['https://a.test', 'https://a.test'], [[CSP, "frame-ancestors 'self'"]]],
  ['tls-xfo-sameorigin-same', ['https://a.test', 'https://a.test'], [[XFO, 'SAMEORIGIN']]],
  // an https ancestor on another port
  ['tls-port-http-source-same-port', SPB, [[CSP, 'frame-ancestors http://a.test:8443']]],
  ['tls-port-https-source-same-port', SPB, [[CSP, 'frame-ancestors https://a.test:8443']]],
  ['tls-port-http-source', SPB, [[CSP, 'frame-ancestors http://a.test']]],
  ['tls-port-https-source', SPB, [[CSP, 'frame-ancestors https://a.test']]],
  ['tls-port-http-source-any-port', SPB, [[CSP, 'frame-ancestors http://a.test:*']]],
  ['tls-port-host-same-port', SPB, [[CSP, 'frame-ancestors a.test:8443']]],
  ['tls-port-host-only', SPB, [[CSP, 'frame-ancestors a.test']]],
  // an http ancestor on the default port
  ['plain-http-source', ['http://a.test', 'http://b.test'], [[CSP, 'frame-ancestors http://a.test']]],
  ['plain-http-source-port-80', ['http://a.test', 'http://b.test'], [[CSP, 'frame-ancestors http://a.test:80']]],
  ['plain-https-source', ['http://a.test', 'http://b.test'], [[CSP, 'frame-ancestors https://a.test']]],
  ['plain-host-only', ['http://a.test', 'http://b.test'], [[CSP, 'frame-ancestors a.test']]],
  ['plain-host-port-443', ['http://a.test', 'http://b.test'], [[CSP, 'frame-ancestors a.test:443']]],
  // an http response under an https ancestor: the source takes the response's scheme, and 'self' is a source too
  ['mixed-no-headers', MIX, []],
  ['mixed-self', MIX, [[CSP, "frame-ancestors 'self'"]]],
  ['mixed-host-only', MIX, [[CSP, 'frame-ancestors a.test']]],
  ['mixed-host-port-80', MIX, [[CSP, 'frame-ancestors a.test:80']]],
  ['mixed-host-port-443', MIX, [[CSP, 'frame-ancestors a.test:443']]],
  ['mixed-xfo-sameorigin', MIX, [[XFO, 'SAMEORIGIN']]],
  ['mixed-port-no-headers', ['https://a.test:8443', 'http://a.test:8443'], []],
  ['mixed-port-self', ['https://a.test:8443', 'http://a.test:8443'], [[CSP, "frame-ancestors 'self'"]]],
  ['mixed-port-host-only', ['https://a.test:8443', 'http://a.test:8080'], [[CSP, 'frame-ancestors a.test']]],
  ['mixed-other-host-only', ['https://a.test', 'http://b.test'], [[CSP, 'frame-ancestors a.test']]],
  ['mixed-other-host-port-80', ['https://a.test', 'http://b.test'], [[CSP, 'frame-ancestors a.test:80']]],
];

const byName = new Map(cases.map(c => [c[0], c]));
let PORT = 0;
// The origin a chain entry names: its own when it is written as one, else `http` on the server's port.
function originOf(entry) {
  const host = entry.replace('sandbox:', '');
  return host.includes('://') ? host : 'http://' + host + ':' + PORT;
}
// The iframe for the document at `depth`: `sandbox:host` is sandboxed, `data:` is a data: URL that frames the one below it.
function frameFor(name, chain, depth) {
  if (chain[depth] === 'data:') return '<iframe src="data:text/html,' + encodeURIComponent('<!doctype html><body>' + frameFor(name, chain, depth + 1)) + '"></iframe>';
  const sandboxed = chain[depth].startsWith('sandbox:');
  const url = originOf(chain[depth]) + '/chain?case=' + encodeURIComponent(name) + '&depth=' + depth;
  return '<iframe' + (sandboxed ? ' sandbox="allow-scripts"' : '') + ' src="' + url + '"></iframe>';
}
const answer = (req, res) => {
  const u = new URL(req.url, 'http://x');
  const c = byName.get(u.searchParams.get('case'));
  const depth = Number(u.searchParams.get('depth') || 0);
  if (u.pathname !== '/chain' || !c) { res.writeHead(404); res.end(); return; }
  const chain = c[1];
  if (depth === chain.length - 1) {
    const raw = [];
    for (const [k, v] of c[2]) raw.push(k, v.replaceAll('PORT', String(PORT)));
    res.writeHead(200, ['content-type', 'text/html', 'cache-control', 'no-store', ...raw]);
    res.end('<!doctype html><body data-leaf="1">leaf</body>');
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><body>' + frameFor(c[0], chain, depth + 1) + '</body>');
};
// One port for both protocols: a TLS connection starts with a handshake record (0x16).
const keys = mkdtempSync(join(tmpdir(), 'frame-embed-'));
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=test', '-keyout', join(keys, 'key.pem'), '-out', join(keys, 'cert.pem')], { stdio: 'ignore' });
const plain = createServer(answer);
const secure = createSecureServer({ key: readFileSync(join(keys, 'key.pem')), cert: readFileSync(join(keys, 'cert.pem')) }, answer);
rmSync(keys, { recursive: true });
const server = createSocketServer(socket => {
  socket.once('data', first => {
    socket.pause();
    socket.unshift(first);
    (first[0] === 0x16 ? secure : plain).emit('connection', socket);
    process.nextTick(() => socket.resume());
  });
  socket.on('error', () => {});
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
PORT = server.address().port;

const launch = getDeterministicLaunchOptions();
launch.args = [...launch.args, '--host-resolver-rules=MAP *.test 127.0.0.1:' + PORT, '--ignore-certificate-errors', '--allow-running-insecure-content'];
const browser = await chromium.launch({ ...launch, headless: true });
console.log('chrome ' + browser.version());
const out = { chrome: browser.version(), cases: [] };
for (const [name, chain, headers] of cases) {
  const p = await browser.newPage();
  await p.goto(originOf(chain[0]) + '/chain?case=' + encodeURIComponent(name) + '&depth=0', { waitUntil: 'load' });
  // The leaf is the frame at the chain's depth.
  let frame = p.mainFrame();
  for (let d = 1; d < chain.length && frame; d++) frame = frame.childFrames()[0];
  let loaded = false;
  if (frame) {
    try { loaded = await frame.evaluate(() => !!document.body && document.body.dataset.leaf === '1'); } catch (e) { loaded = false; }
  }
  console.log((loaded ? 'loaded   ' : 'REFUSED  ') + name);
  out.cases.push({ name, chain, headers, loaded });
  await p.close();
}
await browser.close(); server.close();
if (process.argv.includes('--write')) writeFileSync(new URL('./frame_embed_policy_cases.json', import.meta.url), JSON.stringify(out, null, 1) + '\n');
