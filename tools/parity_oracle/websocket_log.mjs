// WebSocket in Chrome for Testing 148: the constructor, what goes on the wire, which servers it refuses,
// the order of events, and how a connection ends. Loopback servers that speak raw frames; no other network.
//   PARITY_CHROME_PATH=... node websocket_log.mjs > ../../docs/diagnostics/2026-12-21/websocket_cft148.json
import http from 'node:http';
import crypto from 'node:crypto';
import { chromium } from 'playwright';

const wire = {}, heads = {};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const accept = (key) => crypto.createHash('sha1').update(key + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
const frame = (b0, payload = Buffer.alloc(0), o = {}) => {
  payload = Buffer.from(payload);
  const n = payload.length, mask = o.mask ? 0x80 : 0;
  let head;
  if (o.len64 || n > 65535) { head = Buffer.alloc(10); head[1] = mask | 127; head.writeBigUInt64BE(BigInt(o.declare ?? n), 2); }
  else if (o.len16 || n > 125) { head = Buffer.alloc(4); head[1] = mask | 126; head.writeUInt16BE(n, 2); }
  else head = Buffer.from([0, mask | n]);
  head[0] = b0;
  return Buffer.concat([head, mask ? Buffer.alloc(4) : Buffer.alloc(0), payload]);
};
const close = (code, reason = '') => frame(0x88, Buffer.concat([Buffer.from([code >> 8, code & 255]), Buffer.from(reason)]));
const text = (s) => frame(0x81, s);

// What the client sent, as [opcode/fin, masked, payload].
function reader(sock, name, on) {
  let buf = Buffer.alloc(0);
  const t0 = Date.now();
  const log = (wire[name] = wire[name] || []);
  let op = 0;
  sock.on('data', (d) => {
    buf = Buffer.concat([buf, d]);
    for (;;) {
      if (buf.length < 2) return;
      let n = buf[1] & 127, at = 2;
      if (n === 126) { if (buf.length < 4) return; n = buf.readUInt16BE(2); at = 4; } else if (n === 127) { if (buf.length < 10) return; n = Number(buf.readBigUInt64BE(2)); at = 10; }
      const masked = !!(buf[1] & 128);
      if (buf.length < at + (masked ? 4 : 0) + n) return;
      op = buf[0];
      const key = masked ? buf.subarray(at, at + 4) : Buffer.alloc(4);
      if (masked) at += 4;
      const p = Buffer.from(buf.subarray(at, at + n)).map((b, i) => b ^ key[i & 3]);
      buf = buf.subarray(at + n);
      if (log.length < 12) log.push(['0x' + op.toString(16), masked, p.length > 60 ? `${p.length} bytes` : p.toString('hex')]);
      on(op, p);
    }
  });
  const ended = (how) => () => { if (log.length < 14) log.push([how, Math.round((Date.now() - t0) / 100) / 10]); };
  sock.on('end', ended('end')); sock.on('close', ended('closed')); sock.on('error', () => {});
}

const SCRIPT = {
  text: (s) => s.write(text('hé€😀')),
  binary: (s) => s.write(frame(0x82, [0, 1, 255])),
  empty: (s) => s.write(Buffer.concat([text(''), frame(0x82)])),
  fragments: (s) => s.write(Buffer.concat([frame(0x01, 'a'), frame(0x89, 'ping'), frame(0x00, 'b'), frame(0x8a, 'pong'), frame(0x80, 'c')])),
  'split-utf8': (s) => { const e = Buffer.from('€'); s.write(frame(0x01, e.subarray(0, 1))); s.write(frame(0x80, e.subarray(1))); },
  'bad-utf8': (s) => s.write(frame(0x81, [0x61, 0xff])),
  'bad-utf8-first-fragment': (s) => s.write(frame(0x01, [0x61, 0xff])),
  'cut-utf8': (s) => s.write(frame(0x81, [0xe2, 0x82])),
  masked: (s) => s.write(frame(0x81, 'x', { mask: true })),
  rsv1: (s) => s.write(frame(0xc1, 'x')),
  'bad-opcode': (s) => s.write(frame(0x83, 'x')),
  'bad-control-opcode': (s) => s.write(frame(0x8b, 'x')),
  'long-ping': (s) => s.write(frame(0x89, Buffer.alloc(126), { len16: true })),
  'fragmented-ping': (s) => s.write(frame(0x09, 'x')),
  'stray-continuation': (s) => s.write(frame(0x80, 'x')),
  'text-in-fragments': (s) => s.write(Buffer.concat([frame(0x01, 'a'), frame(0x81, 'b')])),
  'long-form-16': (s) => s.write(frame(0x81, 'x', { len16: true })),
  'long-form-64': (s) => s.write(frame(0x81, 'x', { len64: true })),
  'len-top-bit': (s) => s.write(frame(0x81, 'x', { len64: true, declare: '9223372036854775809' })),
  'two-then-close': (s) => { s.write(Buffer.concat([text('1'), text('2'), close(1000, 'bye')])); },
  'close-empty': (s) => s.write(frame(0x88)),
  'close-one-byte': (s) => s.write(frame(0x88, [3])),
  'close-1005': (s) => s.write(close(1005)), 'close-1006': (s) => s.write(close(1006)), 'close-1015': (s) => s.write(close(1015)), 'close-999': (s) => s.write(close(999)),
  'close-1004': (s) => s.write(close(1004)), 'close-1011': (s) => s.write(close(1011, 'é')), 'close-1016': (s) => s.write(close(1016)), 'close-2999': (s) => s.write(close(2999)),
  'close-3000': (s) => s.write(close(3000)), 'close-4999': (s) => s.write(close(4999)), 'close-5000': (s) => s.write(close(5000)),
  'close-bad-utf8': (s) => s.write(frame(0x88, [3, 232, 0xff])),
  'data-after-close': (s) => s.write(Buffer.concat([close(1000), text('late')])),
  'close-hold': (s) => { s.hold = true; s.write(close(1000, 'hold')); },
  eof: (s) => s.end(), reset: (s) => s.resetAndDestroy(), 'text-eof': (s) => { s.write(text('last')); s.end(); },
  'half-frame-eof': (s) => { s.write(Buffer.from([0x81, 5, 0x61])); s.end(); },
  'text-with-head': () => {},
};
const refuse = {
  'no-accept': (k, h) => h.filter((l) => !/^sec-websocket-accept/i.test(l)), 'bad-accept': (k, h) => h.map((l) => l.replace(/Accept: .*/, 'Accept: AAAA')),
  'accept-space': (k, h) => h.map((l) => l.replace(/Accept: (.*)/, 'Accept:   $1  ')),
  'no-upgrade': (k, h) => h.filter((l) => !/^upgrade/i.test(l)), 'upgrade-case': (k, h) => h.map((l) => l.replace('websocket', 'WebSocket')),
  'upgrade-other': (k, h) => h.map((l) => l.replace('websocket', 'h2c')), 'no-connection': (k, h) => h.filter((l) => !/^connection/i.test(l)),
  'connection-list': (k, h) => h.map((l) => l.replace('Connection: Upgrade', 'Connection: keep-alive, upgrade')),
  'status-200': (k, h) => ['HTTP/1.1 200 OK', ...h.slice(1)], 'status-404': () => ['HTTP/1.1 404 Not Found', 'Content-Length: 0'], 'status-401': () => ['HTTP/1.1 401 Unauthorized', 'WWW-Authenticate: Basic realm="x"', 'Content-Length: 0'],
  'status-302': () => ['HTTP/1.1 302 Found', 'Location: /ws?n=redirected', 'Content-Length: 0'], 'status-101-http10': (k, h) => ['HTTP/1.0 101 x', ...h.slice(1)],
  'extension-unasked': (k, h) => [...h, 'Sec-WebSocket-Extensions: x-foo'], 'deflate': (k, h) => [...h, 'Sec-WebSocket-Extensions: permessage-deflate'],
  'extension-empty': (k, h) => [...h, 'Sec-WebSocket-Extensions:'],
  'protocol-unasked': (k, h) => [...h, 'Sec-WebSocket-Protocol: zz'], 'protocol-empty': (k, h) => [...h, 'Sec-WebSocket-Protocol:'],
  'accept-twice': (k, h) => [...h, h.find((l) => /Accept:/.test(l))], 'upgrade-twice': (k, h) => [...h, 'Upgrade: websocket'],
  'interim-100': (k, h) => ['HTTP/1.1 100 Continue', '', ...h],
};

function serve(req, res) {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/csp') res.setHeader('Content-Security-Policy', u.searchParams.get('p'));
  res.setHeader('Content-Type', 'text/html');
  res.setHeader('Set-Cookie', ['c=1', 'h=2; HttpOnly', 's=3; SameSite=Strict', 'n=4; Path=/other']);
  res.end('<!doctype html><title>t</title>');
}
function upgrade(req, sock, first) {
  const u = new URL(req.url, 'http://x'), name = u.searchParams.get('n') || '';
  sock.on('error', () => {});
  heads[name] = { line: `${req.method} ${req.url} HTTP/${req.httpVersion}`, headers: req.rawHeaders.map((v, i) => (i % 2 ? null : [v, req.rawHeaders[i + 1]])).filter(Boolean), early: first.length };
  const mode = u.searchParams.get('m') || 'echo';
  if (mode === 'never') { reader(sock, name, () => {}); return; }
  if (mode === 'drop') return sock.destroy();
  let head = ['HTTP/1.1 101 Switching Protocols', 'Upgrade: websocket', 'Connection: Upgrade', `Sec-WebSocket-Accept: ${accept(req.headers['sec-websocket-key'])}`];
  const wanted = u.searchParams.get('p');
  if (wanted !== null) head.push(`Sec-WebSocket-Protocol: ${wanted}`);
  if (u.searchParams.get('cookie')) head.push('Set-Cookie: w=5');
  if (refuse[mode]) head = refuse[mode](req.headers['sec-websocket-key'], head);
  const extra = mode === 'text-with-head' ? text('at once') : Buffer.alloc(0);
  const go = () => {
    reader(sock, name, (op, p) => {
      if (op === 0x88) {
        if (sock.hold || mode === 'close-ignored') return;
        if (mode === 'close-hold-after-reply') { sock.write(close(1000, 'r')); return; }
        if (!sock.said) sock.write(p.length ? frame(0x88, p) : frame(0x88));
        return sock.end();
      }
      if (mode === 'echo' && (op === 0x81 || op === 0x82)) sock.write(frame(op, p));
      if (mode === 'text-then-reply' && op === 0x88) sock.write(text('late'));
    });
    sock.write(Buffer.concat([Buffer.from(head.join('\r\n') + '\r\n\r\n'), extra]));
    if (SCRIPT[mode]) { sock.said = /close/.test(mode); SCRIPT[mode](sock); }
  };
  if (mode === 'late-head') setTimeout(go, 500); else go();
}
const a = http.createServer(serve), b = http.createServer(serve);
for (const s of [a, b]) { s.on('upgrade', upgrade); await new Promise((r) => s.listen(0, '127.0.0.1', r)); }
const port = a.address().port, far = b.address().port;
const origin = `http://127.0.0.1:${port}`;

// Nothing but this file's own servers is reached: every other name and address is "not found".
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, timeout: 60000,
  args: ['--disable-background-networking', '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost'] });
setTimeout(async () => { console.error('took more than 6 minutes'); await browser.close(); process.exit(1); }, 360000).unref();
const page = await browser.newPage();
await page.goto(origin + '/');

const LOGGER = () => {
  window.watch = (ws, log, onopen) => {
    const t0 = performance.now(), at = () => Math.round((performance.now() - t0) / 500) / 2;
    const row = (e, more) => [e.type, ws.readyState, at(), e.constructor.name, e.isTrusted, e.bubbles, e.cancelable, ...more];
    const shown = (d) => (typeof d === 'string' ? (d.length > 60 ? `string ${d.length}` : d) : Object.prototype.toString.call(d) + ':' + (d.byteLength ?? d.size));
    ws.onopen = (e) => { log.push(row(e, [ws.protocol, ws.extensions])); if (onopen) onopen(ws, log); };
    ws.onmessage = (e) => log.push(row(e, [shown(e.data), e.origin.replace(/:\d+$/, ''), e.lastEventId, e.source, e.ports.length]));
    ws.onerror = (e) => log.push(row(e, []));
    ws.onclose = (e) => log.push(row(e, [e.code, e.reason, e.wasClean]));
    return ws;
  };
};
await page.addInitScript(LOGGER);
await page.goto(origin + '/');
const q = encodeURIComponent;
const url = (name, mode, more = '') => `ws://127.0.0.1:${port}/ws?n=${name}&m=${mode}${more}`;
const run = (u, ms, protocols, act) => page.evaluate(async ({ u, ms, protocols, act }) => {
  const log = [];
  let ws;
  try { ws = protocols === null ? new WebSocket(u) : new WebSocket(u, protocols); } catch (e) { return ['threw', e.name, e.message]; }
  watch(ws, log, act ? new Function('ws', 'log', act) : null);
  await new Promise((r) => { const t0 = performance.now(); (function tick() { const last = log[log.length - 1]; if (performance.now() - t0 > ms || (last && last[0] === 'close')) setTimeout(r, 60); else setTimeout(tick, 20); })(); });
  if (ws.readyState < 2) { log.push(['still', ws.readyState]); ws.onclose = ws.onerror = null; ws.close(); }
  return log;
}, { u, ms, protocols, act });

const out = { servers: {}, handshakes: {}, acts: {} };
for (const m of Object.keys(SCRIPT)) out.servers[m] = await run(url('s-' + m, m), 3500, null);
for (const m of [...Object.keys(refuse), 'drop', 'late-head']) out.handshakes[m] = await run(url('h-' + m, m), 1500, null);
out.handshakes['protocol-ok'] = await run(url('h-p-ok', 'echo', '&p=b'), 500, ['a', 'b']);
out.handshakes['protocol-case'] = await run(url('h-p-case', 'echo', '&p=B'), 500, ['a', 'b']);
out.handshakes['protocol-none-back'] = await run(url('h-p-none', 'echo'), 500, ['a', 'b']);
out.handshakes['protocol-two-back'] = await run(url('h-p-two', 'echo', `&p=${q('a, b')}`), 500, ['a', 'b']);
out.handshakes['protocol-other'] = await run(url('h-p-other', 'echo', '&p=c'), 500, 'a');
out.handshakes.refused = await run('ws://127.0.0.1:1/', 1500, null);
out.handshakes['refused-9'] = await run('ws://127.0.0.1:9191/', 1500, null);
out.handshakes['bad-port-25'] = await run('ws://127.0.0.1:25/', 1500, null);
out.handshakes.far = await run(`ws://127.0.0.1:${far}/ws?n=h-far`, 500, null);
out.handshakes['http-url'] = await run(`${origin}/ws?n=h-http`, 500, null);
out.handshakes.relative = await run('/ws?n=h-rel', 500, null);
out.handshakes.userinfo = await run(`ws://u:p@127.0.0.1:${port}/ws?n=h-user`, 500, null);
out.handshakes.cookie = await run(url('h-cookie', 'echo', '&cookie=1'), 500, null);
out.cookieAfter = await page.evaluate(() => document.cookie);

const act = async (name, mode, ms, body) => { out.acts[name] = await run(url('a-' + name, mode), ms, null, body); };
await act('close-plain', 'echo', 2000, 'ws.close(); log.push(["state", ws.readyState]);');
await act('close-code', 'echo', 2000, 'ws.close(3001, "why é");');
await act('close-code-no-reason', 'echo', 2000, 'ws.close(1000);');
await act('close-twice', 'echo', 2000, 'ws.close(3001, "x"); ws.close(3002, "y");');
await act('close-errors', 'echo', 2000, `for (const a of [[999],[1001],[2999],[5000],[1000, 'x'.repeat(124)],[1000,'é'.repeat(62)],[undefined,'r'],[NaN],[66536]]) { try { ws.close(...a); log.push(['ok', String(a[0])]); } catch (e) { log.push([e.name, e.message]); } }`);
await act('close-ignored', 'close-ignored', 25000, 'ws.close(3001, "x");');
await act('close-hold-state', 'close-hold', 4000, 'setTimeout(() => { ws.send("x"); log.push(["state", ws.readyState, ws.bufferedAmount]); }, 500);');
await act('close-hold-after-reply', 'close-hold-after-reply', 8000, 'ws.close(3001, "x");');
await act('send-kinds', 'echo', 700, `ws.binaryType = 'arraybuffer'; ws.send('é\\ud800'); ws.send(new Uint8Array([1,2,3,4]).subarray(1,3)); ws.send(new Uint16Array([258]).buffer); ws.send(new Blob(['blob'])); ws.send(5); ws.send(null); ws.send(''); log.push(['buffered', ws.bufferedAmount]); Promise.resolve().then(() => log.push(['micro', ws.bufferedAmount])); setTimeout(() => log.push(['later', ws.bufferedAmount]), 300);`);
await act('send-blob-type', 'echo', 700, `ws.send(new Uint8Array([1])); ws.onmessage = (e) => log.push([e.data.constructor.name, e.data.size, e.data.type]);`);
await act('blob-order', 'echo', 700, `ws.send(new Blob(['x'.repeat(100000)])); ws.send('after'); ws.close();`);
await act('binary-type', 'echo', 300, `log.push([ws.binaryType]); ws.binaryType = 'arraybuffer'; ws.binaryType = 'nope'; log.push([ws.binaryType]);`);
await act('send-after-close', 'echo', 1500, `ws.close(); ws.send('abc'); ws.send(new Uint8Array(4)); log.push([ws.bufferedAmount]); ws.addEventListener('close', () => { ws.send('d'); log.push(['at close', ws.bufferedAmount]); });`);
await act('send-then-close', 'echo', 1500, `ws.send('abc'); ws.close(); log.push([ws.bufferedAmount]); ws.addEventListener('close', () => log.push(['at close', ws.bufferedAmount]));`);
await act('close-then-message', 'text-then-reply', 4000, 'ws.close();');
await act('close-in-message', 'two-then-close', 1500, `ws.addEventListener('message', () => ws.close(3009, 'mine'));`);
await act('send-in-close', 'echo', 1000, 'ws.send("x".repeat(70000)); ws.send(new Uint8Array(200)); ws.close();');
await act('order', 'text', 700, `queueMicrotask(() => log.push(['micro after open'])); setTimeout(() => log.push(['timeout 0']), 0);`);
await act('stop', 'echo', 1500, 'setTimeout(() => window.stop(), 100);');

// Before the connection is up.
out.connecting = await page.evaluate(async (u) => {
  const log = [], ws = watch(new WebSocket(u), log);
  log.push([ws.readyState, ws.url.replace(/:\d+/, ''), ws.protocol, ws.extensions, ws.bufferedAmount, ws.binaryType]);
  try { ws.send('x'); } catch (e) { log.push([e.name, e.message]); }
  ws.close(3005, 'early'); log.push(['after close', ws.readyState]);
  Promise.resolve().then(() => log.push(['micro'])); setTimeout(() => log.push(['timeout 0']), 0);
  await new Promise((r) => setTimeout(r, 500)); return log;
}, url('a-connecting', 'never'));
out.stopConnecting = await page.evaluate(async (u) => { const log = []; watch(new WebSocket(u), log); setTimeout(() => window.stop(), 100); await new Promise((r) => setTimeout(r, 600)); return log; }, url('a-stopconn', 'never'));

out.constructor = await page.evaluate(() => {
  const t = {};
  const cases = { none: () => new WebSocket(), noNew: () => WebSocket('ws://127.0.0.1:1/'), bad: () => new WebSocket('ws://'), ftp: () => new WebSocket('ftp://a/'), mailto: () => new WebSocket('mailto:a'), about: () => new WebSocket('about:blank'),
    fragment: () => new WebSocket('ws://127.0.0.1:1/#x'), emptyFragment: () => new WebSocket('ws://127.0.0.1:1/#'), http: () => new WebSocket('http://127.0.0.1:1/a?b'), https: () => new WebSocket('https://127.0.0.1:1/a'), rel: () => new WebSocket('x/y'), upper: () => new WebSocket('WS://127.0.0.1:80/'), wss443: () => new WebSocket('wss://127.0.0.1:443/'),
    space: () => new WebSocket('ws://127.0.0.1:1/a b'), protoDup: () => new WebSocket('ws://127.0.0.1:1/', ['a', 'a']), protoCase: () => new WebSocket('ws://127.0.0.1:1/', ['a', 'A']), protoEmpty: () => new WebSocket('ws://127.0.0.1:1/', ''), protoList: () => new WebSocket('ws://127.0.0.1:1/', []), protoComma: () => new WebSocket('ws://127.0.0.1:1/', 'a,b'), protoSpace: () => new WebSocket('ws://127.0.0.1:1/', 'a b'), protoUni: () => new WebSocket('ws://127.0.0.1:1/', 'é'), protoSlash: () => new WebSocket('ws://127.0.0.1:1/', 'a/b'), protoUndef: () => new WebSocket('ws://127.0.0.1:1/', undefined), protoNull: () => new WebSocket('ws://127.0.0.1:1/', null), protoNum: () => new WebSocket('ws://127.0.0.1:1/', 5), protoObj: () => new WebSocket('ws://127.0.0.1:1/', {}), protoSet: () => new WebSocket('ws://127.0.0.1:1/', new Set(['q'])) };
  for (const [k, f] of Object.entries(cases)) { try { const w = f(); t[k] = ['ok', w.url.replace(/:\d{4,}/, ''), w.readyState]; w.close(); } catch (e) { t[k] = [e.constructor.name, e.name, e.message]; } }
  return t;
});
out.shape = await page.evaluate(() => {
  const d = (o, k) => { const p = Object.getOwnPropertyDescriptor(o, k); return p && [typeof (p.value ?? p.get), p.set ? 'set' : '', p.enumerable, p.configurable, p.writable ?? null, typeof p.value === 'function' ? p.value.length : null]; };
  const all = (o) => Object.fromEntries(Reflect.ownKeys(o).map((k) => [String(k), d(o, k)]));
  const ws = new WebSocket('ws://127.0.0.1:1/'); ws.close();
  const call = {};
  for (const [k, f] of Object.entries({ getter: () => Object.getOwnPropertyDescriptor(WebSocket.prototype, 'url').get.call({}), send: () => WebSocket.prototype.send.call({}, 'x'), sendNone: () => ws.send(), closeEvent: () => new CloseEvent(), sendSymbol: () => ws.send(Symbol()) })) { try { f(); call[k] = 'ok'; } catch (e) { call[k] = `${e.name}: ${e.message}`; } }
  const ce = (i) => { const e = new CloseEvent('x', i); return [e.type, e.wasClean, e.code, e.reason, e.bubbles, e.cancelable, e.isTrusted, String(e)]; };
  ws.onopen = 5; const h1 = ws.onopen; ws.onopen = {}; const h2 = typeof ws.onopen; const o = { handleEvent() {} }; ws.onopen = o;
  return { global: d(window, 'WebSocket'), statics: all(WebSocket), proto: all(WebSocket.prototype), protoOf: Object.getPrototypeOf(WebSocket) === EventTarget, own: Object.getOwnPropertyNames(ws), tag: String(ws), call, handlers: [h1, h2],
    closeEvent: all(CloseEvent.prototype), closeEventStatics: all(CloseEvent), ce: [ce(), ce({ wasClean: 1, code: 65537, reason: null, bubbles: true }), ce({ code: 1000, reason: 'é' })] };
});

// Leaving the page.
for (const how of ['navigate', 'close-tab']) {
  const p = await browser.newPage();
  await p.goto(origin + '/');
  await p.evaluate((u) => new Promise((r) => { window.ws = new WebSocket(u); ws.onopen = r; }), url('leave-' + how, 'echo'));
  if (how === 'navigate') await p.goto(origin + '/?2'); else await p.close();
  await sleep(700);
  if (how === 'navigate') await p.close();
}

// CSP connect-src: what a blocked page sees, and which sources match a ws URL.
const csp = await browser.newPage();
await csp.addInitScript(LOGGER);
out.csp = {};
const H = `127.0.0.1:${port}`;
for (const [p, u] of [["'none'", `ws://${H}`], ["'self'", `ws://${H}`], ["'self'", `ws://127.0.0.1:${far}`], ['*', `ws://${H}`], ['ws:', `ws://${H}`], ['wss:', `ws://${H}`], ['http:', `ws://${H}`], ['https:', `ws://${H}`], [`ws://${H}`, `ws://${H}`], [`http://${H}`, `ws://${H}`], [`wss://${H}`, `ws://${H}`], [H, `ws://${H}`], ['127.0.0.1', `ws://${H}`], ['127.0.0.1:*', `ws://${H}`], [`ws://${H}/ws`, `ws://${H}`], [`ws://${H}/other`, `ws://${H}`]]) {
  await csp.goto(`${origin}/csp?p=${q('connect-src ' + p)}`);
  out.csp[`${p.replaceAll(H, 'HOST')} | ${u.replaceAll(H, 'HOST').replace(String(far), 'FAR')}`] = await csp.evaluate(async (u) => {
    const log = [], v = []; document.addEventListener('securitypolicyviolation', (e) => v.push([e.violatedDirective, e.blockedURI.replace(/:\d+/, '')]));
    let ws; try { ws = watch(new WebSocket(u + '/ws?n=csp'), log); } catch (e) { return ['threw', e.name, e.message]; }
    log.push(['sync', ws.readyState]);
    await new Promise((r) => setTimeout(r, 250)); ws.onclose = ws.onerror = null; ws.close(); return [...log, ...v];
  }, u);
}
// An https page (answered here, never by the network): mixed content, and CSP with secure schemes.
const ctx = await browser.newContext();
const secure = await ctx.newPage();
await secure.addInitScript(LOGGER);
await ctx.route('https://page.test/**', (r) => { const p = new URL(r.request().url()).searchParams.get('p'); r.fulfill({ contentType: 'text/html', body: '<title>s</title>', headers: p ? { 'Content-Security-Policy': p } : {} }); });
out.secure = {};
const secureRun = async (p, u) => {
  await secure.goto('https://page.test/' + (p ? '?p=' + q('connect-src ' + p) : ''));
  return secure.evaluate(async (u) => {
    const log = [], v = []; document.addEventListener('securitypolicyviolation', (e) => v.push([e.violatedDirective]));
    let ws; try { ws = watch(new WebSocket(u), log); } catch (e) { return ['threw', e.name, e.message]; }
    log.push(['sync', ws.readyState, ws.url.replace(/:\d+/, '')]);
    await new Promise((r) => setTimeout(r, 400)); return [...log, ...v];
  }, u);
};
for (const u of ['ws://a.test/', 'http://a.test/', `ws://127.0.0.1:${port}/ws?n=mixed-loopback`, `ws://localhost:${port}/ws?n=mixed-localhost`, 'ws://10.0.0.1/', 'ws://192.168.1.1/', 'ws://172.16.0.1/', 'ws://172.32.0.1/', 'ws://169.254.1.1/', 'ws://[fd00::1]/', 'ws://[fe80::1]/', 'ws://printer.local/']) out.secure[u.replace(String(port), 'PORT')] = await secureRun('', u);
for (const p of ["'self'", '*', 'https:', 'wss:', 'ws:', 'http:', 'page.test', 'https://page.test', 'http://page.test', 'wss://page.test', '*.test', 'other.test']) out.secure[`csp ${p}`] = await secureRun(p, 'wss://page.test/');

out.wire = wire; out.heads = heads;
const scrub = JSON.stringify({ version: browser.version(), out }, null, 1).replaceAll(String(port), 'PORT').replaceAll(String(far), 'FAR').replace(/\n\s{4,}/g, ' ').replace(/("Sec-WebSocket-Key", )"[^"]+"/g, '$1"KEY"');
console.log(scrub);
await browser.close(); for (const s of [a, b]) { s.close(); s.closeAllConnections(); }
process.exit(0);
