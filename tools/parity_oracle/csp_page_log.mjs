// What whole pages ask for under a Content-Security-Policy in Chrome for Testing 148, and what they hear.
// The pages are csp_page_cases.json; rustkit-engine's page_csp_tests loads the same ones. Nothing reaches the network.
//   PARITY_CHROME_PATH=... node csp_page_log.mjs > ../../docs/diagnostics/2026-12-21/csp_page_cft148.json
import fs from 'node:fs';
import { chromium } from 'playwright';

const cases = JSON.parse(fs.readFileSync(new URL('csp_page_cases.json', import.meta.url)));
const FILES = JSON.parse(fs.readFileSync(new URL('csp_page_files.json', import.meta.url)));
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
if (browser.version() !== '148.0.7778.216') throw new Error('not the pinned Chrome: ' + browser.version());
const out = {};
for (const one of cases) {
  const context = await browser.newContext({ serviceWorkers: 'block' });
  const page = await context.newPage();
  const asked = new Set();
  const answer = (cdp) => async (e) => {
    const url = e.request.url, file = FILES[new URL(url).pathname];
    if (url !== 'https://page.test/' && !url.endsWith('/favicon.ico')) asked.add(url);
    const headers = url === 'https://page.test/' ? { ...one.headers, 'Content-Type': 'text/html' }
      : { 'Access-Control-Allow-Origin': '*', ...file?.headers, ...(file?.to ? { Location: file.to } : { 'Content-Type': file?.type ?? 'text/plain' }) };
    await cdp.send('Fetch.fulfillRequest', {
      requestId: e.requestId, responseCode: url.endsWith('/favicon.ico') ? 404 : file?.to ? 302 : 200,
      responseHeaders: Object.entries(headers).map(([name, value]) => ({ name, value })),
      body: Buffer.from(url === 'https://page.test/' ? one.html : file?.body ?? 'x').toString('base64'),
    }).catch(() => {});
  };
  const cdp = await context.newCDPSession(page);
  cdp.on('Fetch.requestPaused', answer(cdp));
  await cdp.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  await page.goto('https://page.test/', { waitUntil: 'load' });
  await page.waitForTimeout(400);
  out[one.name] = { asked: [...asked].sort(), log: (await page.evaluate('log')).sort() };
  await context.close();
}
await browser.close();
console.log(JSON.stringify(out, null, 1));
