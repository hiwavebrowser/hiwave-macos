// What an https page asks for when its markup or script names http: URLs, in Chrome for Testing 148:
// each kind of request, the hosts that count as trustworthy, and redirects. Nothing reaches the network.
//   PARITY_CHROME_PATH=... node mixed_content_log.mjs > ../../docs/diagnostics/2026-12-21/mixed_content_cft148.json
import { chromium } from 'playwright';

const TYPES = { js: 'text/javascript', css: 'text/css', svg: 'image/svg+xml', html: 'text/html', vtt: 'text/vtt', mp4: 'video/mp4' };
const SVG = '<svg xmlns="http://www.w3.org/2000/svg" width="3" height="3"/>';
let doc = { url: '', html: '' }, asked = [];
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
if (browser.version() !== '148.0.7778.216') throw new Error('not the pinned Chrome: ' + browser.version());
const context = await browser.newContext({ serviceWorkers: 'block' });
let page, cdp;
async function fresh() {
  await page?.close();
  page = await context.newPage();
  cdp = await context.newCDPSession(page);
  await cdp.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  const mine = cdp;
  cdp.on('Fetch.requestPaused', (e) => {
    const url = e.request.url, u = new URL(url);
    const reply = (responseCode, headers, body = '') => mine.send('Fetch.fulfillRequest', { requestId: e.requestId, responseCode, body: Buffer.from(body).toString('base64'), responseHeaders: Object.entries(headers).map(([name, value]) => ({ name, value })) }).catch(() => {});
    if (url === doc.url) return reply(200, { 'Content-Type': 'text/html' }, doc.html);
    if (u.pathname === '/favicon.ico') return reply(404, {});
    asked.push(url);
    const to = u.searchParams.get('to');
    if (to) return reply(302, { Location: to, 'Access-Control-Allow-Origin': '*' });
    const type = TYPES[u.pathname.split('.').pop()] ?? 'text/plain';
    reply(200, { 'Content-Type': type, 'Access-Control-Allow-Origin': '*' }, type === 'image/svg+xml' ? SVG : '');
  });
}
async function open(url, html, act) {
  await fresh();
  doc = { url, html: `<!doctype html><body>${html}</body>` };
  asked = [];
  await page.goto(url, { waitUntil: 'load' }).catch(() => {});
  if (act) await page.evaluate(`(async () => { ${act}; })()`).catch(() => {});
  await page.waitForTimeout(150);
  return [...new Set(asked)];
}

const H = 'http://a.test';
const MARKUP = {
  script: `<script src="${H}/k.js"></script>`, 'module script': `<script type=module src="${H}/k.js"></script>`, stylesheet: `<link rel=stylesheet href="${H}/k.css">`, img: `<img src="${H}/k.svg">`, 'img srcset': `<img srcset="${H}/k.svg 1x">`,
  'picture source': `<picture><source srcset="${H}/k.svg"><img></picture>`, 'input image': `<input type=image src="${H}/k.svg">`, 'svg image': `<svg><image href="${H}/k.svg"></svg>`, 'svg use': `<svg><use href="${H}/k.svg#a"></svg>`, 'video poster': `<video poster="${H}/k.svg"></video>`,
  background: `<div style="width:9px;height:9px;background:url(${H}/k.svg)"></div>`, mask: `<div style="width:9px;height:9px;background:red;mask-image:url(${H}/k.svg)"></div>`, 'list-style-image': `<li style="list-style-image:url(${H}/k.svg)">x`, 'border-image': `<div style="border:9px solid;border-image-source:url(${H}/k.svg)">x</div>`, 'content image': `<style>p::before{content:url(${H}/k.svg)}</style><p>`,
  video: `<video src="${H}/k.mp4"></video>`, audio: `<audio src="${H}/k.mp4" preload=auto></audio>`, source: `<video><source src="${H}/k.mp4"></video>`, track: `<video><track default src="${H}/k.vtt"></video>`,
  font: `<style>@font-face{font-family:F;src:url(${H}/k.woff2)}</style><p style="font-family:F">x`, iframe: `<iframe src="${H}/k.html"></iframe>`, object: `<object data="${H}/k.html"></object>`, 'object image': `<object type="image/svg+xml" data="${H}/k.svg"></object>`, embed: `<embed src="${H}/k.html">`,
  import: `<style>@import url(${H}/k.css);</style>`, 'preload image': `<link rel=preload as=image href="${H}/k.svg">`, 'preload script': `<link rel=preload as=script href="${H}/k.js">`, 'preload style': `<link rel=preload as=style href="${H}/k.css">`, prefetch: `<link rel=prefetch href="${H}/k.js">`,
};
const SCRIPT = {
  'fetch no-cors': `fetch('${H}/k', { mode: 'no-cors' }).catch(() => {})`, fetch: `fetch('${H}/k').catch(() => {})`, xhr: `const x = new XMLHttpRequest(); x.open('GET', '${H}/k'); x.send()`, beacon: `navigator.sendBeacon('${H}/k', 'x')`, eventsource: `new EventSource('${H}/k')`,
  'made script': `const s = document.createElement('script'); s.src = '${H}/k.js'; document.body.append(s)`, 'made link': `const s = document.createElement('link'); s.rel = 'stylesheet'; s.href = '${H}/k.css'; document.head.append(s)`, 'made image': `new Image().src = '${H}/k.svg'`,
  'dynamic import': `import('${H}/k.js').catch(() => {})`, 'importScripts': `new Worker(URL.createObjectURL(new Blob(['importScripts("${H}/k.js")'])))`, 'fetch in a worker': `new Worker(URL.createObjectURL(new Blob(['fetch("${H}/k").catch(() => {})'])))`,
};
const out = { chrome: browser.version(), kinds: {}, hosts: {}, redirects: {}, pages: {}, events: {} };
for (const [name, html] of Object.entries(MARKUP)) out.kinds[name] = await open('https://page.test/', html);
for (const [name, act] of Object.entries(SCRIPT)) out.kinds[name] = await open('https://page.test/', '', act);

const HOSTS = ['http://localhost:81', 'http://LOCALHOST:81', 'http://sub.localhost:81', 'http://localhost.:81', 'http://127.0.0.1:81', 'http://127.9.9.9:81', 'http://[::1]:81', 'http://10.0.0.1', 'http://8.8.8.8', 'http://[2001:db8::1]', 'http://a.test:80', 'http://a.test:81', 'http://a.test:8080', 'ftp://a.test'];
for (const host of HOSTS) out.hosts[host] = { script: await open('https://page.test/', `<script src="${host}/k.js"></script>`), img: await open('https://page.test/', `<img src="${host}/k.svg">`), srcset: await open('https://page.test/', `<img srcset="${host}/k.svg">`), video: await open('https://page.test/', `<video src="${host}/k.mp4"></video>`) };

const via = (to, ext) => `https://a.test/r.${ext}?to=${encodeURIComponent(to)}`;
for (const to of ['http://a.test', 'http://b.test', 'http://b.test:81', 'http://127.0.0.1:81', 'http://10.0.0.1', 'https://b.test']) {
  out.redirects[to] = {
    script: await open('https://page.test/', `<script src="${via(to + '/k.js', 'js')}"></script>`), stylesheet: await open('https://page.test/', `<link rel=stylesheet href="${via(to + '/k.css', 'css')}">`), img: await open('https://page.test/', `<img src="${via(to + '/k.svg', 'svg')}">`),
    video: await open('https://page.test/', `<video src="${via(to + '/k.mp4', 'mp4')}"></video>`), iframe: await open('https://page.test/', `<iframe src="${via(to + '/k.html', 'html')}"></iframe>`), fetch: await open('https://page.test/', '', `fetch('${via(to + '/k', 'txt')}', { mode: 'no-cors' }).catch(() => {})`),
  };
}
out.redirects['localhost, then http'] = { script: await open('https://page.test/', `<script src="http://127.0.0.1:81/r.js?to=${encodeURIComponent('http://b.test/k.js')}"></script>`), img: await open('https://page.test/', `<img src="http://127.0.0.1:81/r.svg?to=${encodeURIComponent('http://b.test/k.svg')}">`) };
// Which pages have the rules at all.
for (const from of ['http://page.test/', 'http://localhost:82/', 'http://127.0.0.1:82/', 'https://page.test/', 'https://localhost:82/']) out.pages[from] = await open(from, `<script src="${H}/k.js"></script><img src="${H}/k.svg">`);
out.pages['about:blank in an https page'] = await open('https://page.test/', '', `const f = document.createElement('iframe'); document.body.append(f); f.contentDocument.write('<script src="${H}/k.js"></' + 'script><img src="${H}/k.svg">')`);
out.pages['data: in an https page'] = await open('https://page.test/', `<iframe src='data:text/html,<script src="${H}/k.js"></script><img src="${H}/k.svg">'></iframe>`);
out.pages['srcdoc in an https page'] = await open('https://page.test/', `<iframe srcdoc='<script src="${H}/k.js"></script><img src="${H}/k.svg">'></iframe>`);
// Script inside those frames.
const ASK = `fetch("${H}/f", { mode: "no-cors" }).catch(() => {}); const x = new XMLHttpRequest(); x.open("GET", "${H}/x"); x.send(); import("${H}/m.js").catch(() => {})`;
out.pages['script in a data: frame'] = await open('https://page.test/', `<iframe src='data:text/html,<script>${ASK}</script>'></iframe>`);
out.pages['script in a srcdoc frame'] = await open('https://page.test/', `<iframe srcdoc='<script>${ASK}</script>'></iframe>`);
out.pages['script in a blob: frame'] = await open('https://page.test/', '', `const f = document.createElement('iframe'); f.src = URL.createObjectURL(new Blob(['<script>${ASK}</' + 'script>'], { type: 'text/html' })); document.body.append(f); await new Promise((r) => setTimeout(r, 200))`);
out.pages['script in a data: frame of an http page'] = await open('http://page.test/', `<iframe src='data:text/html,<script>${ASK}</script>'></iframe>`);
// What a page hears.
for (const [name, act] of Object.entries({
  script: `const s = document.createElement('script'); s.src = '${H}/k.js'; s.onerror = () => L.push('error'); s.onload = () => L.push('load'); document.body.append(s)`, stylesheet: `const s = document.createElement('link'); s.rel = 'stylesheet'; s.href = '${H}/k.css'; s.onerror = () => L.push('error'); s.onload = () => L.push('load'); document.head.append(s)`,
  img: `const i = new Image(); i.onload = () => L.push('load ' + i.src + ' ' + i.currentSrc); i.onerror = () => L.push('error'); i.src = '${H}/k.svg'`, fetch: `await fetch('${H}/k').then(() => L.push('ok'), (e) => L.push(e.name + ': ' + e.message))`, beacon: `L.push(String(navigator.sendBeacon('${H}/k', 'x')))`,
  xhr: `const x = new XMLHttpRequest(); x.open('GET', '${H}/k'); x.onerror = () => L.push('error ' + x.status); x.send()`, 'sync xhr': `const x = new XMLHttpRequest(); x.open('GET', '${H}/k', false); try { x.send(); L.push('sent'); } catch (e) { L.push(e.name); }`,
  eventsource: `const e = new EventSource('${H}/k'); e.onerror = () => L.push('error ' + e.readyState)`, websocket: `try { new WebSocket('ws://a.test/'); L.push('made'); } catch (e) { L.push(e.name); }`,
})) {
  await open('https://page.test/', '', `window.L = []; ${act}`);
  out.events[name] = await page.evaluate('window.L');
}
// A form on an https page that posts to http, submitted by a click: what is asked for, and what is shown.
for (const [name, form] of Object.entries({ post: `<form method=post action="${H}/form"><input name=q value=1><button id=b>go</button></form>`, get: `<form action="${H}/form"><input name=q value=1><button id=b>go</button></form>`, link: `<a id=b href="${H}/form">go</a>` })) {
  await open('https://page.test/', form);
  await page.click('#b').catch(() => {});
  await page.waitForTimeout(500);
  out.events['form ' + name] = { asked: [...asked], url: page.url(), text: await page.evaluate('document.body.innerText.slice(0, 300)').catch((e) => String(e).slice(0, 200)) };
}
await browser.close();
console.log(JSON.stringify(out, null, 1));
