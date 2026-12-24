// stay_offline_check.mjs [--browser]: checks stay_offline.mjs. Without a browser: the arguments, and what
// counts as stray traffic. With --browser (CHROME_PATH or PARITY_CHROME_PATH): a page that opens WebRTC to a
// server by name and by address, replayed; nothing may leave, and the page still has the constructor. While it is
// open, no process of that browser may hold UDP port 5353 (mDNS): the network log cannot show that one.
import assert from 'assert/strict';
import { execFileSync } from 'child_process';
import dgram from 'dgram';
import http from 'http';
import { quietLaunch, replayLaunch, strayTraffic } from './stay_offline.mjs';

const types = { TCP_CONNECT_ATTEMPT: 1, UDP_BYTES_SENT: 2, UDP_SEND_ERROR: 3, HOST_RESOLVER_SYSTEM_TASK: 4, DNS_TRANSACTION: 5, UDP_CONNECT: 6 };
const log = (...events) => JSON.stringify({ constants: { logEventTypes: types, logEventPhase: { PHASE_NONE: 0, PHASE_BEGIN: 1, PHASE_END: 2 } },
  events: events.map(([name, params, phase = 1]) => ({ type: types[name], phase, params })) });
assert.deepEqual(strayTraffic(log(['TCP_CONNECT_ATTEMPT', { address: '127.0.0.1:80' }], ['TCP_CONNECT_ATTEMPT', { address: '[::1]:80' }],
  ['TCP_CONNECT_ATTEMPT', {}, 2], ['UDP_CONNECT', { address: '[2001:4860:4860::8888]:443' }], ['UDP_BYTES_SENT', { address: '127.0.0.1:9' }])), []);
for (const event of [['TCP_CONNECT_ATTEMPT', { address: '192.0.2.1:443' }], ['TCP_CONNECT_ATTEMPT', {}], ['UDP_BYTES_SENT', { address: '224.0.0.251:5353' }], ['UDP_BYTES_SENT', {}],
  ['UDP_SEND_ERROR', { net_error: -10 }], ['HOST_RESOLVER_SYSTEM_TASK', { hostname: 'a.example' }], ['DNS_TRANSACTION', { hostname: 'a.example' }]]) {
  assert.equal(strayTraffic(log(event)).length, 1, event[0]);
}
assert.throws(() => strayTraffic(log(['UDP_CONNECT', {}]).slice(0, -2) + ',\n'), /cut short/);
assert.throws(() => strayTraffic(JSON.stringify({ constants: { logEventTypes: {} }, events: [] })), /no TCP_CONNECT_ATTEMPT/);
const off = (l) => l.args.filter((a) => a.startsWith('--disable-features='));
assert.deepEqual(off(quietLaunch({ args: ['--x', '--disable-features=One,Two'] })), ['--disable-features=One,Two,WebRtcHideLocalIpsWithMdns,MediaRouter,DialMediaRouteProvider']);
const once = quietLaunch({ args: ['--disable-features=One'] });
assert.deepEqual(quietLaunch(once), once);
assert.equal(once.args.filter((a) => /^--(force-)?webrtc-ip-handling-policy=/.test(a)).length, 2, 'Chrome and the headless shell');

/** The local ends of the UDP sockets that this process and all its children hold; null without lsof. */
function udpSockets() {
  const run = (command, args) => {
    try { return execFileSync(command, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }); } catch (e) {
      if (typeof e.status !== 'number') throw e; // both end with 1 when they find nothing, or a process has gone
      return String(e.stdout || '');
    }
  };
  const ours = [process.pid];
  for (let i = 0; i < ours.length; i++) ours.push(...run('pgrep', ['-P', String(ours[i])]).split('\n').filter(Boolean).map(Number));
  let out;
  try { out = run('lsof', ['-nP', '-a', '-p', ours.join(','), '-iUDP', '-Fn']); } catch (e) {
    if (e.code === 'ENOENT') return null;
    throw e;
  }
  return out.split('\n').filter((l) => l.startsWith('n')).map((l) => l.slice(1));
}

if (process.argv.includes('--browser')) {
  const { chromium } = await import('playwright-core');
  assert.match(off(quietLaunch({}))[0], /MediaRouter.*WebRtcHideLocalIpsWithMdns/, "Playwright's own list is kept");
  const server = http.createServer((_, r) => { r.setHeader('content-type', 'text/html'); r.end('<h1>local</h1>'); });
  await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
  const replay = replayLaunch({ executablePath: process.env.CHROME_PATH || process.env.PARITY_CHROME_PATH, proxy: { server: `http://127.0.0.1:${server.address().port}` } });
  const browser = await chromium.launch(replay.launch);
  const page = await browser.newPage();
  await page.goto('http://page.example/');
  const got = await page.evaluate(async () => {
    const candidates = [];
    const pc = new RTCPeerConnection({ iceServers: [{ urls: 'stun:stun.example:3478' }, { urls: 'stun:192.0.2.1:3478' }] });
    pc.onicecandidate = (e) => e.candidate && candidates.push(e.candidate.candidate);
    pc.createDataChannel('x');
    await pc.setLocalDescription(await pc.createOffer());
    for (let i = 0; i < 100 && pc.iceGatheringState !== 'complete'; i++) await new Promise((ok) => setTimeout(ok, 100));
    window.keep = pc;
    return { candidates, state: pc.iceGatheringState };
  });
  const seen = dgram.createSocket('udp4');
  await new Promise((ok) => seen.bind(0, '127.0.0.1', ok));
  const sockets = udpSockets();
  if (sockets) {
    assert.ok(sockets.includes(`127.0.0.1:${seen.address().port}`), 'the look at the sockets sees one of ours');
    assert.deepEqual(sockets.filter((s) => /:5353\b/.test(s)), [], 'mDNS');
  } else console.error('stay_offline_check: no lsof, so port 5353 was not looked at');
  seen.close();
  await browser.close();
  server.close();
  replay.finish();
  assert.deepEqual(got, { candidates: [], state: 'complete' });
}
console.log('stay_offline ok');
