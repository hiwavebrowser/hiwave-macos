// stay_offline_check.mjs [--browser]: checks stay_offline.mjs. Without a browser: the arguments, and what
// counts as stray traffic. With --browser (CHROME_PATH or PARITY_CHROME_PATH): a page that opens WebRTC to a
// server by name and by address, replayed; nothing may leave, and the page still has the constructor.
import assert from 'assert/strict';
import http from 'http';
import { quietLaunch, replayLaunch, strayTraffic } from './stay_offline.mjs';

const types = { TCP_CONNECT_ATTEMPT: 1, UDP_BYTES_SENT: 2, UDP_SEND_ERROR: 3, HOST_RESOLVER_SYSTEM_TASK: 4, DNS_TRANSACTION: 5, UDP_CONNECT: 6 };
const log = (...events) => JSON.stringify({ constants: { logEventTypes: types }, events: events.map(([name, params]) => ({ type: types[name], params })) });
assert.deepEqual(strayTraffic(log(['TCP_CONNECT_ATTEMPT', { address: '127.0.0.1:80' }], ['TCP_CONNECT_ATTEMPT', { address: '[::1]:80' }],
  ['UDP_CONNECT', { address: '[2001:4860:4860::8888]:443' }], ['UDP_BYTES_SENT', { address: '127.0.0.1:9' }])), []);
for (const event of [['TCP_CONNECT_ATTEMPT', { address: '192.0.2.1:443' }], ['UDP_BYTES_SENT', { address: '224.0.0.251:5353' }], ['UDP_BYTES_SENT', {}],
  ['UDP_SEND_ERROR', { net_error: -10 }], ['HOST_RESOLVER_SYSTEM_TASK', { hostname: 'a.example' }], ['DNS_TRANSACTION', { hostname: 'a.example' }]]) {
  assert.equal(strayTraffic(log(event)).length, 1, event[0]);
}
assert.equal(strayTraffic(log(['UDP_SEND_ERROR', {}]).slice(0, -2) + ',\n').length, 1, 'a log cut short');
assert.throws(() => strayTraffic(JSON.stringify({ constants: { logEventTypes: {} }, events: [] })), /no TCP_CONNECT_ATTEMPT/);
const off = (l) => l.args.filter((a) => a.startsWith('--disable-features='));
assert.deepEqual(off(quietLaunch({ args: ['--x', '--disable-features=One,Two'] })), ['--disable-features=One,Two,WebRtcHideLocalIpsWithMdns']);
assert.deepEqual(quietLaunch(quietLaunch({ args: ['--disable-features=One'] })).args.filter((a) => a.includes('Mdns')).length, 1);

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
    return { candidates, state: pc.iceGatheringState };
  });
  await browser.close();
  server.close();
  replay.finish();
  assert.deepEqual(got, { candidates: [], state: 'complete' });
}
console.log('stay_offline ok');
