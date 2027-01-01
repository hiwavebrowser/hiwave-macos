// Which iframe URLs Chrome for Testing 148 asks for under a page's `frame-src`: every source against every URL, as
// a string of 1 (asked for) and 0. Every request is answered here (CDP Fetch); nothing reaches the network.
//   PARITY_CHROME_PATH=... node frame_src_log.mjs > frame_src_cases.json
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const PAGES = ['http://page.test/', 'https://page.test/', 'http://page.test:81/'];
const URLS = [
  'http://a.test/', 'http://a.test:81/', 'http://a.test:443/', 'https://a.test/', 'https://a.test:444/', 'https://a.test:80/',
  'http://a.test/dir', 'http://a.test/dir/', 'http://a.test/dir/f.html', 'http://a.test/DIR/f.html', 'http://a.test/dir/f.html?q=1', 'http://a.test/%64ir/f.html', 'http://a.test/dir%2Ff.html',
  'http://sub.a.test/', 'https://x.sub.a.test/', 'http://nota.test/', 'http://a.test./', 'http://under_score.test/', 'http://127.0.0.1/', 'http://[::1]/',
  'http://page.test/', 'http://page.test:81/', 'https://page.test/', 'https://page.test:444/',
];
const SOURCES = [
  '', "'none'", "'self'", "'SELF'", "'unsafe-inline'", '*', 'http:', 'HTTPS:', 'data:', 'a.test', 'A.TEST', 'a.test:80', 'a.test:81', 'a.test:443', 'a.test:*', '*.a.test', '*.a.test:*', '*.test', '*a.test', 'a.*',
  'http://a.test', 'HTTP://A.test', 'https://a.test', 'http://a.test:80', 'http://a.test:443', 'https://a.test:80', 'https://a.test:443', 'https://a.test:444', 'http://a.test:*', 'https://*.a.test', 'http://*', 'https://*', '*:*', '*:81', 'http://*:80',
  'a.test/', 'a.test/dir', 'a.test/dir/', 'a.test/DIR/', 'a.test/dir/f.html', 'a.test/dir/f.html?q=1', 'a.test/dir/#x', 'a.test/%64ir/', 'a.test/dir%2Ff.html', 'https://a.test/dir/', 'a.test:80/dir/',
  'page.test', 'https://page.test', '127.0.0.1', '[::1]', 'under_score.test', 'a.test.', 'a.test:', 'a.test:x', 'a.test:+80', 'a.test:+81', 'a.test:081', 'a.test:-81', 'http://', '//a.test', '/dir/', 'self', 'none', "'none' a.test", "'self' a.test:81", 'a.test,', 'http:a.test', 'a..test', '.a.test', '*.',
];
const b64 = (s) => Buffer.from(s).toString('base64');
const browser = await chromium.launch(getDeterministicLaunchOptions());
if (browser.version() !== '148.0.7778.216') throw new Error('not the pinned Chrome: ' + browser.version());
const rows = [];
for (const from of PAGES) for (const source of SOURCES) rows.push([from, source, null]);
// Several pages at once: a refused frame's error page takes its time.
const waiting = [...rows];
await Promise.all(Array.from({ length: 6 }, async () => {
  const context = await browser.newContext({ serviceWorkers: 'block', ignoreHTTPSErrors: true });
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  let row = null;
  await cdp.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  cdp.on('Fetch.requestPaused', (e) => {
    const top = e.request.url === row[0] + 'top.html';
    cdp.send('Fetch.fulfillRequest', {
      requestId: e.requestId, responseCode: 200, body: b64('<!doctype html>x'),
      responseHeaders: [{ name: 'Content-Type', value: 'text/html' }, ...(top ? [{ name: 'Content-Security-Policy', value: `frame-src ${row[1]}` }] : [])],
    }).catch(() => {});
  });
  while ((row = waiting.shift())) {
    await page.goto(row[0] + 'top.html', { waitUntil: 'load' });
    // The violation is what tells: an http frame of an https page is not asked for anyway (mixed content).
    row[2] = await page.evaluate(async (urls) => {
      let answer = '';
      for (const url of urls) {
        let bad = false;
        const on = () => { bad = true; };
        document.addEventListener('securitypolicyviolation', on);
        const f = document.createElement('iframe');
        // Mixed content that was refused before the policy was asked hears nothing.
        const loaded = new Promise((r) => { f.onload = r; setTimeout(r, 400); });
        f.src = url;
        document.body.append(f);
        await loaded;
        await new Promise((r) => setTimeout(r, 0));
        document.removeEventListener('securitypolicyviolation', on);
        f.remove();
        answer += bad ? '0' : '1';
      }
      return answer;
    }, URLS);
    process.stderr.write('.');
  }
  await context.close();
}));
await browser.close();
console.log(`{"chrome": "148.0.7778.216",\n"urls": ${JSON.stringify(URLS)},\n"rows": [\n${rows.map((r) => JSON.stringify(r)).join(',\n')}\n]}`);
