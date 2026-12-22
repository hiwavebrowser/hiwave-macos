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
// `data:` (a data: document); the last two have an opaque origin.
//
// Header values are written with PORT for the server's port, so the file does
// not depend on the port of one run. Writes frame_embed_policy_cases.json.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node frame_embed_policy_log.mjs [--write]
import { createServer } from 'node:http';
import { writeFileSync } from 'node:fs';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const XFO = 'X-Frame-Options';
const CSP = 'Content-Security-Policy';
const CSPRO = 'Content-Security-Policy-Report-Only';
const AB = ['a.test', 'b.test'];
const AA = ['a.test', 'a.test'];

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
];

const byName = new Map(cases.map(c => [c[0], c]));
let PORT = 0;
// The iframe for the document at `depth`: `sandbox:host` is sandboxed, `data:` is a data: URL that frames the one below it.
function frameFor(name, chain, depth) {
  if (chain[depth] === 'data:') return '<iframe src="data:text/html,' + encodeURIComponent('<!doctype html><body>' + frameFor(name, chain, depth + 1)) + '"></iframe>';
  const sandboxed = chain[depth].startsWith('sandbox:');
  const url = 'http://' + chain[depth].replace('sandbox:', '') + ':' + PORT + '/chain?case=' + encodeURIComponent(name) + '&depth=' + depth;
  return '<iframe' + (sandboxed ? ' sandbox="allow-scripts"' : '') + ' src="' + url + '"></iframe>';
}
const server = createServer((req, res) => {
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
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
PORT = server.address().port;

const launch = getDeterministicLaunchOptions();
launch.args = [...launch.args, '--host-resolver-rules=MAP *.test 127.0.0.1'];
const browser = await chromium.launch({ ...launch, headless: true });
console.log('chrome ' + browser.version());
const out = { chrome: browser.version(), cases: [] };
for (const [name, chain, headers] of cases) {
  const p = await browser.newPage();
  await p.goto('http://' + chain[0] + ':' + PORT + '/chain?case=' + encodeURIComponent(name) + '&depth=0', { waitUntil: 'load' });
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
