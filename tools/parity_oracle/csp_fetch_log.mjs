// What Chrome for Testing 148 lets a page fetch under a Content-Security-Policy: source matching, the
// directive each kind of request answers to, redirects, nonces, and how policies are parsed.
// Every request is answered here (CDP Fetch); nothing reaches the network.
//   PARITY_CHROME_PATH=... node csp_fetch_log.mjs > ../../docs/diagnostics/2026-12-21/csp_fetch_cft148.json
import { chromium } from 'playwright';

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const context = await browser.newContext({ serviceWorkers: 'block' });
const page = await context.newPage();
const cdp = await context.newCDPSession(page);
const b64 = (s) => Buffer.from(s).toString('base64');
let doc = null, seen = [];
const TYPES = { js: 'text/javascript', css: 'text/css', svg: 'image/svg+xml', html: 'text/html', woff2: 'font/woff2', mp4: 'video/mp4' };
await cdp.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
cdp.on('Fetch.requestPaused', async (e) => {
  const url = e.request.url, u = new URL(url);
  const reply = (code, headers, body = '') => cdp.send('Fetch.fulfillRequest', {
    requestId: e.requestId, responseCode: code, body: b64(body),
    responseHeaders: Object.entries(headers).flatMap(([name, v]) => [].concat(v).map((value) => ({ name, value }))),
  }).catch(() => {});
  if (doc && url === doc.url && e.resourceType === 'Document') return reply(200, { 'Content-Type': 'text/html', ...doc.headers }, doc.html);
  if (u.pathname === '/favicon.ico') return reply(404, {});
  seen.push(url);
  const to = u.searchParams.get('to');
  if (to) return reply(302, { Location: to, 'Access-Control-Allow-Origin': '*' });
  const type = TYPES[u.pathname.split('.').pop()] || 'text/plain';
  return reply(200, { 'Content-Type': type, 'Access-Control-Allow-Origin': '*' }, type === 'image/svg+xml' ? '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>' : '');
});

async function open(url, headers, html = '') {
  seen = [];
  doc = { url, headers, html: `<!doctype html><meta charset=utf-8>${html}` };
  await page.goto(url, { waitUntil: 'load' });
}
const out = { chrome: browser.version(), match: [], kinds: [], redirects: [], scripts: [], parse: [] };
if (!out.chrome.startsWith('148.0.7778.216')) throw new Error('not the pinned Chrome: ' + out.chrome);

// 1. One source expression against URLs. The answer is a string of 1 (allowed) and 0.
const URLS = [
  'http://a.test/', 'http://a.test:81/x', 'https://a.test/', 'https://a.test:444/', 'http://a.test/dir/f.js', 'http://a.test/dir', 'http://a.test/dir/',
  'http://a.test/DIR/f.js', 'http://a.test/dir/f.js?q=1', 'http://a.test/dir%2Ff.js', 'http://a.test/%64ir/f.js', 'http://sub.a.test/', 'https://sub.a.test/dir/f.js', 'http://x.sub.a.test/',
  'http://nota.test/', 'http://page.test/', 'http://page.test:81/', 'https://page.test/', 'https://page.test:444/', 'http://page.test:443/', 'https://page.test:80/',
  'http://127.0.0.1/', 'http://127.0.0.1:81/', 'http://[::1]/', 'http://under_score.test/', 'data:text/plain,x', 'blob:SELF',
  'http://a.test./', 'http://sub.a.test./', 'http://page.test./',
];
const SOURCES = [
  '', "'none'", "'self'", "'SELF'", '*', 'http:', 'https:', 'HTTPS:', 'data:', 'blob:', 'ws:', 'a.test', 'A.TEST', 'a.test:80', 'a.test:81', 'a.test:443', 'a.test:444', 'a.test:*', '*.a.test', '*.a.test:*',
  'http://a.test', 'https://a.test', 'HTTP://A.test', 'http://a.test:80', 'https://a.test:443', 'https://a.test:80', 'http://a.test:443', 'http://a.test:*', 'https://a.test:*', 'http://*.a.test', 'https://*.a.test', 'http://*', 'https://*', '*:*', '*:81', 'http://*:*', 'http://*:81',
  'a.test/', 'a.test/dir', 'a.test/dir/', 'a.test/dir/f.js', 'a.test/DIR/', 'a.test/dir/f.js?q=1', 'a.test/dir/#x', 'a.test/%64ir/', 'a.test/dir%2Ff.js', 'https://a.test/dir/', 'a.test:80/dir/',
  'page.test', 'page.test:80', 'https://page.test', '127.0.0.1', '127.0.0.1:*', '[::1]', 'http://[::1]', 'under_score.test', '*.test', '*a.test', 'a.*', 'a.test:', 'a.test:x', 'http://', '//a.test', '/dir/', 'self', 'none', "'none' a.test", "'self' a.test:81",
  "'unsafe-inline'", "'strict-dynamic' a.test", "'nonce-abc'", 'a.test,', 'about:', 'a.test. ', 'mailto:x', 'http:a.test',
  '*.a.test.', '*.test.', 'http://a.test./', 'a.test.:81', 'a.test..', '.a.test', 'a..test', '.', '*.',
];
for (const from of ['http://page.test/', 'https://page.test/', 'https://page.test:444/']) {
  for (const source of SOURCES) {
    await open(from, { 'Content-Security-Policy': `connect-src ${source}` });
    const got = await page.evaluate(async (urls) => {
      const mine = URL.createObjectURL(new Blob(['x']));
      let s = '';
      for (const u of urls) {
        let bad = false;
        const on = () => { bad = true; };
        document.addEventListener('securitypolicyviolation', on);
        await fetch(u === 'blob:SELF' ? mine : u, { mode: 'no-cors' }).catch(() => {});
        await new Promise((r) => setTimeout(r, 0));
        document.removeEventListener('securitypolicyviolation', on);
        s += bad ? '0' : '1';
      }
      return s;
    }, URLS);
    out.match.push([from, source, got]);
  }
}
out.urls = URLS;

// 2. Which directive each kind of request answers to: the violation under a policy that refuses all of them.
const KINDS = {
  fetch: () => fetch('http://a.test/k'), xhr: () => { const x = new XMLHttpRequest(); x.open('GET', 'http://a.test/k'); x.send(); }, beacon: () => navigator.sendBeacon('http://a.test/k', 'x'),
  eventsource: () => new EventSource('http://a.test/k'), img: () => { new Image().src = 'http://a.test/k.svg'; }, 'svg-image': () => { document.body.innerHTML = '<svg><image href="http://a.test/k.svg"></svg>'; },
  background: () => { document.body.style.background = 'url(http://a.test/k.svg)'; }, poster: () => { document.body.innerHTML = '<video poster="http://a.test/k.svg">'; }, 'input-image': () => { document.body.innerHTML = '<input type=image src="http://a.test/k.svg">'; },
  video: () => { document.body.innerHTML = '<video src="http://a.test/k.mp4">'; }, audio: () => { new Audio('http://a.test/k.mp4').load(); }, track: () => { document.body.innerHTML = '<video><track default src="http://a.test/k.vtt"></video>'; document.querySelector('track').track.mode = 'showing'; },
  font: () => new FontFace('F', 'url(http://a.test/k.woff2)').load(), style: () => { const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'http://a.test/k.css'; document.head.append(l); },
  import: () => { const e = document.createElement('style'); e.textContent = '@import url(http://a.test/k.css);'; document.head.append(e); },
  script: () => { const s = document.createElement('script'); s.src = 'http://a.test/k.js'; document.head.append(s); }, module: () => { const s = document.createElement('script'); s.type = 'module'; s.src = 'http://a.test/k.js'; document.head.append(s); },
  'dynamic-import': () => import('http://a.test/k.js'), worker: () => new Worker('/k.js'), 'blob-worker': () => new Worker(URL.createObjectURL(new Blob(['']))), 'shared-worker': () => new SharedWorker('/k.js'),
  iframe: () => { const f = document.createElement('iframe'); f.src = 'http://a.test/k.html'; document.body.append(f); }, 'iframe-blank': () => { document.body.append(document.createElement('iframe')); }, 'iframe-srcdoc': () => { document.body.innerHTML = '<iframe srcdoc="x"></iframe>'; }, 'iframe-data': () => { document.body.innerHTML = '<iframe src="data:text/html,x"></iframe>'; },
  object: () => { document.body.innerHTML = '<object data="http://a.test/k.html"></object>'; }, embed: () => { document.body.innerHTML = '<embed src="http://a.test/k.html">'; },
  'preload-image': () => { document.head.insertAdjacentHTML('beforeend', '<link rel=preload as=image href="http://a.test/k.svg">'); }, 'preload-script': () => { document.head.insertAdjacentHTML('beforeend', '<link rel=preload as=script href="http://a.test/k.js">'); },
  'preload-style': () => { document.head.insertAdjacentHTML('beforeend', '<link rel=preload as=style href="http://a.test/k.css">'); }, 'preload-font': () => { document.head.insertAdjacentHTML('beforeend', '<link rel=preload as=font crossorigin href="http://a.test/k.woff2">'); }, 'preload-fetch': () => { document.head.insertAdjacentHTML('beforeend', '<link rel=preload as=fetch crossorigin href="http://a.test/k">'); },
  modulepreload: () => { document.head.insertAdjacentHTML('beforeend', '<link rel=modulepreload href="http://a.test/k.js">'); }, prefetch: () => { document.head.insertAdjacentHTML('beforeend', '<link rel=prefetch href="http://a.test/k.js">'); },
};
const LADDERS = ['default-src', 'script-src', 'script-src-elem', 'style-src', 'style-src-elem', 'child-src', 'frame-src', 'worker-src', 'connect-src', 'img-src', 'media-src', 'font-src', 'object-src', 'manifest-src'];
for (const [kind, act] of Object.entries(KINDS)) {
  for (const directive of LADDERS) {
    await open('http://page.test/', { 'Content-Security-Policy': `${directive} 'none'` }, '<body></body>');
    // The action goes in through the debugger, which no policy stops.
    const run = await page.evaluate(`(async () => { const got = []; const on = (e) => got.push(e.effectiveDirective + ' ' + e.blockedURI);
      document.addEventListener('securitypolicyviolation', on); let threw = '';
      try { const r = (${act.toString()})(); if (r && r.catch) r.catch(() => {}); } catch (e) { threw = e.name; }
      await new Promise((r) => setTimeout(r, 60)); document.removeEventListener('securitypolicyviolation', on); return { got, threw }; })()`);
    const asked = seen.some((s) => /\/k(\.|$)/.test(s));
    if (run.got.length || run.threw || !asked) out.kinds.push([kind, directive, run.got, run.threw, asked]);
  }
}

// 3. Redirects: the path is not compared after one, the host is.
for (const [source, first] of [
  ['a.test b.test/other/', 'http://a.test/r?to=' + encodeURIComponent('http://b.test/x')], ['a.test', 'http://a.test/r?to=' + encodeURIComponent('http://b.test/x')], ["'self' b.test", 'http://a.test/r?to=' + encodeURIComponent('http://b.test/x')],
  ['a.test/r', 'http://a.test/r?to=' + encodeURIComponent('http://a.test/elsewhere')], ['a.test/r b.test/other', 'http://a.test/r?to=' + encodeURIComponent('http://b.test/x')], ['a.test', 'http://a.test/r?to=' + encodeURIComponent('https://a.test/x')],
]) {
  for (const directive of ['connect-src', 'img-src', 'script-src-elem']) {
    await open('http://page.test/', { 'Content-Security-Policy': `${directive} ${source}` }, '<body></body>');
    const act = { 'connect-src': `fetch(U, { mode: 'no-cors' }).catch(() => {})`, 'img-src': `new Image().src = U`, 'script-src-elem': `{ const s = document.createElement('script'); s.src = U; document.head.append(s); }` }[directive];
    const got = await page.evaluate(`(async () => { const got = []; const U = ${JSON.stringify(first)}; document.addEventListener('securitypolicyviolation', (e) => got.push(e.effectiveDirective + ' ' + e.blockedURI)); ${act}; await new Promise((r) => setTimeout(r, 80)); return got; })()`);
    out.redirects.push([directive, source, first, got, seen]);
  }
}

// 4. External scripts and sheets: nonces, integrity, 'strict-dynamic', by who inserted them.
const HASH = 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=', OTHER = 'sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=';
const LISTS = ["'nonce-n1'", "'nonce-n1' 'strict-dynamic'", "'nonce-n1' 'strict-dynamic' a.test", "'strict-dynamic'", "'strict-dynamic' a.test", "'strict-dynamic' * 'self' http: https:", `'${HASH}'`, `'${HASH}' 'strict-dynamic'`, "'NONCE-n1'", "'nonce-N1'", "a.test 'nonce-n1'", "'unsafe-inline' 'nonce-n1'", "'nonce-'", "'nonce-n1!'", "'nonce-n1=='"];
const TAGS = {
  plain: '<script src="http://a.test/s.js"></script>', nonce: '<script nonce="n1" src="http://a.test/s.js"></script>', 'wrong-nonce': '<script nonce="n2" src="http://a.test/s.js"></script>', 'empty-nonce': '<script nonce="" src="http://a.test/s.js"></script>',
  integrity: `<script crossorigin integrity="${HASH}" src="http://a.test/s.js"></script>`, 'integrity-two': `<script crossorigin integrity="${HASH} ${OTHER}" src="http://a.test/s.js"></script>`, 'integrity-other': `<script crossorigin integrity="${OTHER}" src="http://a.test/s.js"></script>`,
  'nonce-module': '<script type=module nonce="n1" src="http://a.test/s.js"></script>', module: '<script type=module src="http://a.test/s.js"></script>',
  'nonce-link': '<link rel=stylesheet nonce="n1" href="http://a.test/s.css">', link: '<link rel=stylesheet href="http://a.test/s.css">', 'integrity-link': `<link rel=stylesheet crossorigin integrity="${HASH}" href="http://a.test/s.css">`,
};
for (const list of LISTS) {
  for (const directive of ['script-src', 'style-src', 'default-src']) {
    for (const [name, tag] of Object.entries(TAGS)) {
      const css = name.includes('link');
      if ((directive === 'script-src' && css) || (directive === 'style-src' && !css)) continue;
      await open('http://page.test/', { 'Content-Security-Policy': `${directive} ${list}` }, `<head>${tag}</head><body>`);
      await page.waitForTimeout(15);
      out.scripts.push([directive, list, name, seen.length > 0 ? 1 : 0]);
    }
    if (directive === 'style-src') continue;
    // The same without a parser: a script made by script, a module, and import().
    for (const [name, act] of Object.entries({
      'made': `{ const s = document.createElement('script'); s.src = 'http://a.test/s.js'; document.head.append(s); }`, 'made-nonce': `{ const s = document.createElement('script'); s.nonce = 'n1'; s.src = 'http://a.test/s.js'; document.head.append(s); }`,
      'made-module': `{ const s = document.createElement('script'); s.type = 'module'; s.src = 'http://a.test/s.js'; document.head.append(s); }`, 'import()': `import('http://a.test/s.js').catch(() => {})`, 'worker': `try { new Worker('/s.js') } catch (e) {}`, 'written': `document.write('<script src="http://a.test/s.js"></' + 'script>')`,
    })) {
      await open('http://page.test/', { 'Content-Security-Policy': `${directive} ${list}` }, '<head></head><body>');
      await page.evaluate(`(async () => { ${act}; await new Promise((r) => setTimeout(r, 40)); })()`).catch(() => {});
      out.scripts.push([directive, list, name, seen.length > 0 ? 1 : 0]);
    }
  }
}

// 5. Parsing: which policies hold. `[1 when the request to a.test went out, 1 when the one to b.test did]`.
const H = 'Content-Security-Policy', R = H + '-Report-Only';
const meta = (p, equiv = H) => `<meta http-equiv="${equiv}" content="${p}">`;
const PARSE = {
  'unknown directive': [{ [H]: 'no-such-directive x; connect-src a.test' }], 'only unknown': [{ [H]: 'no-such-directive x' }], 'case of the name': [{ [H]: 'CONNECT-SRC a.test' }], 'first of two': [{ [H]: 'connect-src a.test; connect-src b.test' }],
  'comma in one header': [{ [H]: 'connect-src a.test b.test, connect-src b.test' }], 'two headers': [{ [H]: ['connect-src a.test', 'connect-src a.test b.test'] }], 'report-only': [{ [R]: "connect-src 'none'" }], 'both': [{ [H]: 'connect-src a.test', [R]: "connect-src 'none'" }],
  'meta in head': [{}, `<head>${meta('connect-src a.test')}</head>`], 'meta in body': [{}, `<body><p>x${meta('connect-src a.test')}`], 'meta report-only': [{}, `<head>${meta("connect-src 'none'", R)}</head>`], 'header and meta': [{ [H]: 'connect-src a.test' }, `<head>${meta('connect-src b.test')}</head>`],
  'two metas': [{}, `<head>${meta('connect-src a.test')}${meta('connect-src b.test')}</head>`], 'meta with a comma': [{}, `<head>${meta('connect-src a.test b.test, connect-src a.test')}</head>`], 'meta, case and spaces': [{}, `<head><meta http-equiv="content-SECURITY-policy" content="  connect-src   a.test ;; "></head>`],
  'tabs and newlines': [{}, `<head><meta http-equiv="${H}" content="connect-src\ta.test\n;\nimg-src x"></head>`], 'non-ascii value': [{}, `<head>${meta('connect-src a.test é.test')}</head>`], 'non-ascii directive': [{}, `<head>${meta('connect-src é; default-src b.test')}</head>`], 'empty': [{ [H]: '' }], 'only semicolons': [{ [H]: ';;' }],
  'no value': [{ [H]: 'connect-src' }], 'default stands in': [{ [H]: 'default-src a.test' }], 'own beats default': [{ [H]: "default-src 'none'; connect-src b.test" }], 'X- name': [{ 'X-Content-Security-Policy': "connect-src 'none'" }],
};
for (const [name, [headers, html]] of Object.entries(PARSE)) {
  await open('http://page.test/', headers, html || '');
  await page.evaluate(async () => { for (const h of ['a', 'b']) await fetch(`http://${h}.test/p`, { mode: 'no-cors' }).catch(() => {}); });
  out.parse.push([name, headers, html || '', ['a', 'b'].map((h) => +seen.includes(`http://${h}.test/p`))]);
}
// A meta that script puts in, takes out or changes; and one after what it would refuse.
const LIVE = {
  inserted: `document.head.append(M('connect-src a.test'))`, 'inserted then removed': `{ const m = M('connect-src a.test'); document.head.append(m); m.remove(); }`, 'inserted in body': `document.body.append(M('connect-src a.test'))`,
  'content set later': `{ const m = document.createElement('meta'); m.httpEquiv = 'Content-Security-Policy'; document.head.append(m); m.content = 'connect-src a.test'; }`, 'http-equiv set later': `{ const m = document.createElement('meta'); m.content = 'connect-src a.test'; document.head.append(m); m.httpEquiv = 'Content-Security-Policy'; }`,
  'content changed': `{ const m = M('connect-src a.test'); document.head.append(m); m.content = 'connect-src b.test'; }`, 'innerHTML': `document.head.innerHTML = '<meta http-equiv=Content-Security-Policy content="connect-src a.test">'`, 'in a head child': `{ const d = document.createElement('div'); d.append(M('connect-src a.test')); document.head.append(d); }`,
};
for (const [name, act] of Object.entries(LIVE)) {
  await open('http://page.test/', {}, '<head></head><body></body>');
  await page.evaluate(`{ const M = (c) => { const m = document.createElement('meta'); m.httpEquiv = 'Content-Security-Policy'; m.content = c; return m; }; ${act}; }`);
  await page.evaluate(async () => { for (const h of ['a', 'b']) await fetch(`http://${h}.test/p`, { mode: 'no-cors' }).catch(() => {}); });
  out.parse.push(['script: ' + name, {}, act, ['a', 'b'].map((h) => +seen.includes(`http://${h}.test/p`))]);
}
for (const [name, html] of Object.entries({
  'script before the meta': `<head><script src="http://a.test/s.js"></script>${meta("script-src 'none'")}<script src="http://b.test/s.js"></script></head>`,
  'sheet before the meta': `<head><link rel=stylesheet href="http://a.test/s.css">${meta("style-src 'none'")}<link rel=stylesheet href="http://b.test/s.css"></head>`,
  'deferred script before the meta': `<head><script defer src="http://a.test/s.js"></script>${meta("script-src 'none'")}<script defer src="http://b.test/s.js"></script></head>`,
})) {
  await open('http://page.test/', {}, html);
  out.parse.push([name, {}, html, ['a', 'b'].map((h) => +seen.some((s) => s.startsWith(`http://${h}.test/s.`)))]);
}
await browser.close();
const lines = (rows) => '[\n' + rows.map((r) => JSON.stringify(r)).join(',\n') + '\n]';
console.log('{' + Object.entries(out).map(([k, v]) => JSON.stringify(k) + ': ' + (Array.isArray(v) && k !== 'urls' ? lines(v) : JSON.stringify(v))).join(',\n') + '}');
