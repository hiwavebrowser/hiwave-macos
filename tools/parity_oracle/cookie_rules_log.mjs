// Which cookies Chrome keeps: the `__Host-` and `__Secure-` names, Secure and HttpOnly cookies set again, and Domain.
//
// Local http and https servers answer for every host (`*.test`, `co.uk` and `github.io` names are mapped to 127.0.0.1). Each case
// starts from a new profile, does its steps ([url, Set-Cookie] or [url, value, 'script']) and records what the last url is sent.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node cookie_rules_log.mjs [--write]
import { createServer } from 'node:https';
import { createServer as createPlain } from 'node:http';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright';

const dir = mkdtempSync(join(tmpdir(), 'cookie-rules-'));
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=a.test', '-keyout', join(dir, 'k'), '-out', join(dir, 'c')], { stdio: 'ignore' });
let sent = null;
const handler = (req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/favicon.ico') { res.writeHead(404); return res.end(); }
  sent = req.headers.cookie || '';
  const headers = { 'content-type': 'text/html', 'cache-control': 'no-store' };
  if (u.searchParams.has('c')) headers['set-cookie'] = u.searchParams.get('c');
  res.writeHead(200, headers); res.end('<!doctype html><body>ok</body>');
};
const listen = s => new Promise(r => s.listen(0, '127.0.0.1', () => r(s.address().port)));
const secure = createServer({ key: readFileSync(join(dir, 'k')), cert: readFileSync(join(dir, 'c')) }, handler), plain = createPlain(handler);
const [S, P] = [await listen(secure), await listen(plain)];
// 'https://b.test/x' with this run's port.
const at = (url, c) => { const u = new URL(url); u.port = u.protocol === 'https:' ? S : P; if (c !== undefined) u.searchParams.set('c', c); return u.href; };

const B = 'https://b.test/', H = 'http://b.test/', SUB = 'https://sub.b.test/', DEEP = 'https://b.test/shop/cart', LOCAL = 'http://localhost/', LOOP = 'http://127.0.0.1/';
const one = (url, c, read = url) => [[url, c], [read]];
const js = (url, c, read = url) => [[url, c, 'script'], [read]];
const cases = {};
for (const [n, attrs] of Object.entries({
  bare: '', secure: '; Secure', 'secure path': '; Secure; Path=/', 'path only': '; Path=/', 'secure deep path': '; Secure; Path=/shop',
  'secure path domain': '; Secure; Path=/; Domain=b.test', 'secure path empty domain': '; Secure; Path=/; Domain=', 'domain then empty domain': '; Secure; Path=/; Domain=b.test; Domain=',
})) for (const name of ['__Host-a', '__Secure-a', '__hOsT-a', '__sEcUrE-a']) cases[name + ' ' + n] = one(B, name + '=1' + attrs);
Object.assign(cases, {
  '__Host- from a deep url without Path': one(DEEP, '__Host-a=1; Secure'),
  '__Host- on the root url without Path': one(B, '__Host-a=1; Secure'),
  '__Host- from a subdomain for the parent': one(SUB, '__Host-a=1; Secure; Path=/; Domain=b.test', B),
  '__Secure- from a subdomain for the parent': one(SUB, '__Secure-a=1; Secure; Path=/; Domain=b.test', B),
  '__Host- over http': one(H, '__Host-a=1; Secure; Path=/', B),
  '__Secure- over http': one(H, '__Secure-a=1; Secure; Path=/', B),
  '__Host- over http, no Secure': one(H, '__Host-a=1; Path=/', B),
  '__Host- on http localhost': one(LOCAL, '__Host-a=1; Secure; Path=/'),
  '__Secure- on http localhost': one(LOCAL, '__Secure-a=1; Secure'),
  '__Host- on http 127.0.0.1': one(LOOP, '__Host-a=1; Secure; Path=/'),
  'plain Secure on http localhost': one(LOCAL, 'a=1; Secure'),
  '__Host- by script': js(B, '__Host-a=1; Secure; Path=/'),
  '__Host- by script, no Secure': js(B, '__Host-a=1; Path=/'),
  'nameless __Host-a=1': one(B, '=__Host-a=1; Secure; Path=/'),
  'nameless __Secure-a': one(B, '__Secure-a; Secure'),
  'nameless =__Secure-a': one(B, '=__Secure-a; Secure'),
  'nameless with a space': one(B, '= __Host-a=1; Secure; Path=/'),
  'nameless =x=y': one(B, '=x=y'),
  '__Host- name with a space inside': one(B, '__Host -a=1; Path=/'),
  '__Http- plain': one(B, '__Http-a=1'),
  '__Http- secure httponly': one(B, '__Http-a=1; Secure; HttpOnly'),
  '__Http- by script': js(B, '__Http-a=1; Secure'),
  '__Host-Http- secure path': one(B, '__Host-Http-a=1; Secure; Path=/'),
  '__Host-Http- secure path httponly': one(B, '__Host-Http-a=1; Secure; Path=/; HttpOnly'),
  '__Host-Http- by script': js(B, '__Host-Http-a=1; Secure; Path=/'),
  'http over secure, same': [[B, 'a=1; Secure'], [H, 'a=2'], [B]],
  'http over secure, deleting': [[B, 'a=1; Secure'], [H, 'a=; Max-Age=0'], [B]],
  'http over secure, script': [[B, 'a=1; Secure'], [H, 'a=2', 'script'], [B]],
  'http beside secure, parent domain': [[B, 'a=1; Secure'], [H, 'a=2; Domain=b.test'], [B]],
  'http beside secure, from a subdomain': [[B, 'a=1; Secure; Domain=b.test'], ['http://sub.b.test/', 'a=2'], [SUB]],
  'http beside secure, secure on the subdomain': [[SUB, 'a=1; Secure'], [H, 'a=2; Domain=b.test'], [SUB]],
  'http beside secure host-only on the parent': [[B, 'a=1; Secure'], ['http://sub.b.test/', 'a=2; Domain=b.test'], [B]],
  'http beside secure, sibling': [['https://x.b.test/', 'a=1; Secure'], ['http://y.b.test/', 'a=2'], ['https://y.b.test/']],
  'http beside secure, deeper path': [[B, 'a=1; Secure; Path=/'], ['http://b.test/shop/', 'a=2; Path=/shop'], ['https://b.test/shop/']],
  'http beside secure, higher path': [[B, 'a=1; Secure; Path=/shop'], [H, 'a=2; Path=/'], ['https://b.test/shop/']],
  'http beside secure, other name': [[B, 'a=1; Secure'], [H, 'b=2'], [B]],
  'http beside an expired secure': [[B, 'a=1; Secure; Max-Age=1'], ['wait', 1500], [H, 'a=2'], [B]],
  'https without Secure over secure': [[B, 'a=1; Secure'], [B, 'a=2'], [B]],
  'http localhost over secure': [[LOCAL, 'a=1; Secure'], [LOCAL, 'a=2'], [LOCAL]],
  'script over httponly': [[B, 'a=1; HttpOnly'], [B, 'a=2', 'script'], [B]],
  'script deletes httponly': [[B, 'a=1; HttpOnly'], [B, 'a=; Max-Age=0', 'script'], [B]],
  'script beside httponly, other path': [[B, 'a=1; HttpOnly; Path=/'], [B, 'a=2; Path=/shop', 'script'], ['https://b.test/shop/']],
  'script beside httponly, parent domain': [[B, 'a=1; HttpOnly'], [B, 'a=2; Domain=b.test', 'script'], [B]],
  'script over an expired httponly': [[B, 'a=1; HttpOnly; Max-Age=1'], ['wait', 1500], [B, 'a=2', 'script'], [B]],
  'script sets httponly': js(B, 'a=1; HttpOnly'),
  'response over httponly': [[B, 'a=1; HttpOnly'], [B, 'a=2'], [B]],
  'Domain=co.uk': one('https://a.co.uk/', 'a=1; Domain=co.uk'),
  'Domain=.github.io': one('https://a.github.io/', 'a=1; Domain=.github.io'),
  'Domain=github.io by script': js('https://a.github.io/', 'a=1; Domain=github.io'),
  'Domain=github.io on github.io': [['https://github.io/', 'a=1; Domain=github.io'], ['https://a.github.io/'], ['https://github.io/']],
  '__Host- with its own suffix as Domain': one('https://github.io/', '__Host-a=1; Secure; Path=/; Domain=github.io'),
  'Domain=test': one(B, 'a=1; Domain=test'),
  'Domain=GITHUB.IO': one('https://a.github.io/', 'a=1; Domain=GITHUB.IO'),
  'Domain=github.io.': one('https://a.github.io/', 'a=1; Domain=github.io.'),
  'Domain=..b.test': one(B, 'a=1; Domain=..b.test', SUB),
  'Domain=127.0.0.1': one(LOOP, 'a=1; Domain=127.0.0.1'),
  'Domain=0.0.1': one(LOOP, 'a=1; Domain=0.0.1'),
  'bad Domain then a good one': one(B, 'a=1; Domain=c.test; Domain=b.test', SUB),
  'good Domain then a bad one': one(B, 'a=1; Domain=b.test; Domain=c.test'),
});

const out = { chrome: '', cases: {} };
for (const [name, steps] of Object.entries(cases)) {
  const context = await chromium.launchPersistentContext(mkdtempSync(join(dir, 'p-')), {
    executablePath: process.env.PARITY_CHROME_PATH, headless: true, ignoreHTTPSErrors: true,
    args: ['--host-resolver-rules=MAP *.test 127.0.0.1, MAP *.co.uk 127.0.0.1, MAP github.io 127.0.0.1, MAP *.github.io 127.0.0.1', '--disable-features=HttpsUpgrades,HttpsFirstBalancedModeAutoEnable'],
  });
  try {
    const p = await context.newPage();
    out.chrome = (await (await context.newCDPSession(p)).send('Browser.getVersion')).product;
    for (const [url, value, how] of steps) {
      if (url === 'wait') await p.waitForTimeout(value);
      else if (how) { await p.goto(at(url)); await p.evaluate(v => { document.cookie = v; }, value); }
      else await p.goto(at(url, value));
    }
    out.cases[name] = { steps, sent };
  } catch (e) { out.cases[name] = { steps, error: String(e).split('\n')[0] }; } finally { await context.close(); }
  console.log(name + ': ' + (out.cases[name].error || JSON.stringify(out.cases[name].sent)));
}
secure.close(); plain.close(); rmSync(dir, { recursive: true });
console.log('chrome ' + out.chrome);
if (process.argv.includes('--write')) writeFileSync(new URL('./cookie_rules_cases.json', import.meta.url), JSON.stringify(out, null, 1) + '\n');
process.exit(0);
