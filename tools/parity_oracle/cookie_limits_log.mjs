// How many cookies Chrome keeps for a site and in all, which go first, and how long one may live.
//
// Local http and https servers answer for `*.test`, mapped to 127.0.0.1. Each case starts from a new profile; cookies are set by
// script, in order, and the jar is read over the DevTools protocol. Names are `<kind><number>`.
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node cookie_limits_log.mjs [--write]
import { createServer } from 'node:https';
import { createServer as createPlain } from 'node:http';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright';

const dir = mkdtempSync(join(tmpdir(), 'cookie-limits-'));
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=a.test', '-keyout', join(dir, 'k'), '-out', join(dir, 'c')], { stdio: 'ignore' });
const handler = (req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end('<!doctype html><body>ok</body>'); };
const listen = s => new Promise(r => s.listen(0, '127.0.0.1', () => r(s.address().port)));
const secure = createServer({ key: readFileSync(join(dir, 'k')), cert: readFileSync(join(dir, 'c')) }, handler), plain = createPlain(handler);
const [S, P] = [await listen(secure), await listen(plain)];
const at = url => { const u = new URL(url); u.port = u.protocol === 'https:' ? S : P; return u.href; };

// A step sets cookies `from`..`to` of a kind on a page: [url, kind, from, to, attributes].
const B = 'https://b.test/', SUB = 'https://sub.b.test/', H = 'http://b.test/';
const cases = {
  '150 on one host': [[B, 'c', 1, 150, '']],
  '180 on one host': [[B, 'c', 1, 180, '']],
  '181 on one host': [[B, 'c', 1, 181, '']],
  '240 on one host': [[B, 'c', 1, 240, '']],
  '100 on a host and 100 on its subdomain': [[B, 'c', 1, 100, ''], [SUB, 's', 1, 100, '']],
  'Secure ones, then others over https': [[B, 'x', 1, 100, '; Secure'], [B, 'c', 1, 100, '']],
  'Secure ones, then others over http': [[B, 'x', 1, 100, '; Secure'], [H, 'c', 1, 100, '']],
  '100 Secure ones, then 300 others over http': [[B, 'x', 1, 100, '; Secure'], [H, 'c', 1, 300, '']],
  '180 Secure ones, then 300 others over http': [[B, 'x', 1, 180, '; Secure'], [H, 'c', 1, 300, '']],
  '180 Secure ones, then 60 others over https': [[B, 'x', 1, 180, '; Secure'], [B, 'c', 1, 60, '']],
  '300 Secure ones': [[B, 'x', 1, 300, '; Secure']],
  'others, then Secure ones': [[B, 'c', 1, 100, ''], [B, 'x', 1, 100, '; Secure']],
  '180 Secure ones, then others over http': [[B, 'x', 1, 180, '; Secure'], [H, 'c', 1, 60, '']],
  '20 sites of 150': Array.from({ length: 20 }, (_, i) => ['https://s' + i + '.test/', 'c', 1, 150, '']),
  '30 sites of 150': Array.from({ length: 30 }, (_, i) => ['https://s' + i + '.test/', 'c', 1, 150, '']),
  'persistent, then session': [[B, 'p', 1, 100, '; Max-Age=86400'], [B, 'c', 1, 100, '']],
};
const lives = {
  'Max-Age of 399 days': '; Max-Age=' + 399 * 86400, 'Max-Age of 401 days': '; Max-Age=' + 401 * 86400, 'Max-Age of ten years': '; Max-Age=315360000',
  'largest Max-Age': '; Max-Age=9223372036854775807', 'Max-Age past 64 bits': '; Max-Age=99999999999999999999', 'smallest Max-Age': '; Max-Age=-9223372036854775808',
  'Expires in 2099': '; Expires=Thu, 01 Jan 2099 00:00:00 GMT',
};

async function fresh(run) {
  const context = await chromium.launchPersistentContext(mkdtempSync(join(dir, 'p-')), {
    executablePath: process.env.PARITY_CHROME_PATH, headless: true, ignoreHTTPSErrors: true,
    args: ['--host-resolver-rules=MAP *.test 127.0.0.1', '--disable-features=HttpsUpgrades,HttpsFirstBalancedModeAutoEnable'],
  });
  try {
    const p = await context.newPage(), cdp = await context.newCDPSession(p);
    out.chrome = (await cdp.send('Browser.getVersion')).product;
    await run(p, cdp);
    await settled(p, cdp);
    return (await cdp.send('Network.getAllCookies')).cookies;
  } finally { await context.close(); }
}
// Script's writes reach the jar later than the call returns: wait until it has stopped changing for half a second.
async function settled(p, cdp) {
  for (let last = '', same = 0; same < 5;) {
    await p.waitForTimeout(100);
    const now = (await cdp.send('Network.getAllCookies')).cookies.map(c => c.domain + c.name).sort().join();
    same = now === last ? same + 1 : 0; last = now;
  }
}
// `c1-150 (150)`: runs of consecutive numbers, by domain and kind.
function runs(cookies) {
  const by = {};
  for (const c of cookies) { const [, kind, n] = /^([a-z]+)(\d+)$/.exec(c.name); (by[c.domain + ' ' + kind] ||= []).push(Number(n)); }
  return Object.fromEntries(Object.entries(by).sort().map(([k, ns]) => {
    ns.sort((a, b) => a - b);
    const parts = []; let start = ns[0];
    ns.forEach((n, i) => { if (ns[i + 1] !== n + 1) { parts.push(start === n ? String(n) : start + '-' + n); start = ns[i + 1]; } });
    return [k, parts.join(',') + ' (' + ns.length + ')'];
  }));
}
const out = { chrome: '', kept: {}, lives: {} };
for (const [name, steps] of Object.entries(cases)) {
  const cookies = await fresh(async (p, cdp) => {
    for (const [url, kind, from, to, attrs] of steps) {
      if (p.url() !== at(url)) await p.goto(at(url));
      await p.evaluate(([kind, from, to, attrs]) => { for (let i = from; i <= to; i++) document.cookie = kind + i + '=1' + attrs; }, [kind, from, to, attrs]);
      await settled(p, cdp);
    }
  });
  out.kept[name] = { total: cookies.length, ...runs(cookies) };
  console.log(name + ': ' + JSON.stringify(out.kept[name]));
}
for (const [name, attrs] of Object.entries(lives)) {
  const [cookie] = await fresh(async p => { await p.goto(at(B)); await p.evaluate(a => { document.cookie = 'a=1' + a; }, attrs); });
  out.lives[name] = !cookie ? 'not kept' : cookie.session ? 'session' : Math.round((cookie.expires - Date.now() / 1000) / 86400) + ' days';
  console.log(name + ': ' + out.lives[name]);
}
secure.close(); plain.close(); rmSync(dir, { recursive: true });
console.log('chrome ' + out.chrome);
if (process.argv.includes('--write')) writeFileSync(new URL('./cookie_limits_cases.json', import.meta.url), JSON.stringify(out, null, 1) + '\n');
process.exit(0);
