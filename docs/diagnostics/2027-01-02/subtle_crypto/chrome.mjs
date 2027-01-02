// What Chrome answers for a probe of crypto.subtle, in a secure context (https://a.test/ served by the route) and,
// with `insecure`, on http://a.test/.
//   node chrome.mjs <dir with node_modules/playwright> <probe.js> <out.json> [insecure]
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
const require = createRequire(process.argv[2] + '/');
const { chromium } = require('playwright');
const probe = readFileSync(process.argv[3], 'utf8');
const origin = process.argv[5] === 'insecure' ? 'http://a.test' : 'https://a.test';
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const context = await browser.newContext({ ignoreHTTPSErrors: true });
const page = await context.newPage();
// Each case says its name before it runs (`console.debug('case', label)`), so a case that ends the page is known.
let running = '';
page.on('console', (m) => { if (m.text().startsWith('case ')) running = m.text().slice(5); });
page.on('crash', () => { console.log('THE PAGE CRASHED in the case: ' + running); });
await page.route(origin + '/**', (route) => route.fulfill({ status: 200, contentType: 'text/html', body: '<!doctype html><title>t</title>' }));
await page.goto(origin + '/');
let log;
if (process.argv[5] === 'insecure') {
  log = await page.evaluate("['secure=' + isSecureContext, 'crypto=' + typeof crypto, 'subtle=' + typeof crypto.subtle, 'getRandomValues=' + typeof crypto.getRandomValues, 'randomUUID=' + typeof crypto.randomUUID, 'SubtleCrypto=' + typeof SubtleCrypto, 'CryptoKey=' + typeof CryptoKey, \"'subtle' in crypto=\" + ('subtle' in crypto)]");
} else {
  // The probe is started, not awaited: a promise of it that never settles shows as the last line logged.
  await page.evaluate('void ' + probe);
  await page.waitForFunction('window.cryptoDone === true', null, { timeout: 60000 }).catch(() => {});
  log = await page.evaluate('window.cryptoLog');
  if (!(await page.evaluate('window.cryptoDone === true'))) log.push('NOT DONE: the case after the last line never settled');
}
const chrome = browser.version();
await browser.close();
writeFileSync(process.argv[4], JSON.stringify({ chrome, origin, log }, null, 1) + '\n');
console.log(chrome); for (const l of log) console.log(l);
