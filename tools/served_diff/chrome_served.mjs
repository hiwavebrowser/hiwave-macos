/**
 * chrome_served.mjs - the Chrome arms of the served-content diff (tools/served_diff/served_diff.py).
 *
 *   node chrome_served.mjs load <url> <out.har|-> <out.png|-> <profile.json|-> [settleMs]
 *
 * Loads <url> in the pinned Chrome for Testing (PARITY_CHROME_PATH), headless, with the real-site
 * board's launch options (realsite_launch.mjs) and context (1280x800, light, en-US), lets it settle,
 * and prints one JSON object: the navigation's status, final URL, title, the main-document request
 * headers Chrome sent, and (with out.har) a HAR of the load with embedded bodies.
 *
 * <profile.json> names the identity the browser presents, set with CDP
 * Emulation.setUserAgentOverride before the first request:
 *   {"userAgent": "...", "userAgentMetadata": {brands, fullVersionList, platform, platformVersion,
 *    architecture, model, mobile, bitness, wow64}}
 * The metadata drives the Sec-CH-UA* request headers and navigator.userAgentData; a UA override
 * without it would make Chrome send no client hints at all, so both are always set together.
 * served_diff.py builds two profiles: "chrome" (this Chrome's own identity with HeadlessChrome/
 * read as Chrome/, as realsite_launch.mjs oracleUserAgent does) and "chrome-as-hiwave" (the exact
 * UA and client hints the HiWave capture binary sends, read from the binary by a loopback probe).
 * This is a measurement arm only: it changes what the measuring Chrome says, never what HiWave says.
 * "-" for no profile: Chrome's own headless identity (used once, to read that identity).
 */

import { readFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { createRequire } from 'module';

const HERE = dirname(fileURLToPath(import.meta.url));
const ORACLE = join(HERE, '..', 'parity_oracle');
// playwright lives in tools/parity_oracle/node_modules.
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');
const { oracleLaunchOptions } = await import(join(ORACLE, 'realsite_launch.mjs'));

const NAV_TIMEOUT_MS = 30000;
const KEPT_REQUEST_HEADERS = /^(user-agent|sec-ch-ua.*|accept|accept-language|accept-encoding)$/;

async function load(url, harPath, pngPath, profile, settleMs, width = 1280, height = 800) {
  const started = Date.now();
  const launch = oracleLaunchOptions(width, height, { ...process.env, REALSITE_ORACLE_HEADED: '' });
  const browser = await chromium.launch(launch);
  const result = { url, status: 'ok', error: null, nav_error: null, http_status: null, redirects: [] };
  let context = null;
  try {
    context = await browser.newContext({
      viewport: { width, height },
      deviceScaleFactor: 1,
      colorScheme: 'light',
      locale: 'en-US',
      // As the real-site board's oracle (realsite.mjs): Google themes from this hint.
      extraHTTPHeaders: { 'Sec-CH-Prefers-Color-Scheme': 'light' },
      ...(harPath ? { recordHar: { path: harPath, mode: 'minimal', content: 'embed' } } : {}),
    });
    const page = await context.newPage();
    if (profile) {
      const cdp = await context.newCDPSession(page);
      await cdp.send('Emulation.setUserAgentOverride', profile);
    }
    page.on('request', async (r) => {
      if (!r.isNavigationRequest() || r.frame() !== page.mainFrame() || result.sent_headers) return;
      result.sent_headers = {};
      try {
        for (const [k, v] of Object.entries(await r.allHeaders())) {
          if (KEPT_REQUEST_HEADERS.test(k)) result.sent_headers[k] = v;
        }
      } catch (_) { /* request gone */ }
    });
    page.on('response', (r) => {
      if (r.request().isNavigationRequest() && r.frame() === page.mainFrame()) {
        result.redirects.push(r.status());
        result.http_status = r.status();
      }
    });
    try {
      await page.goto(url, { waitUntil: 'load', timeout: NAV_TIMEOUT_MS });
    } catch (e) {
      result.nav_error = String(e.message || e).split('\n')[0];
    }
    await page.waitForTimeout(settleMs);
    if (pngPath) await page.screenshot({ path: pngPath, fullPage: false });
    result.final_url = page.url();
    result.title = await page.title();
    result.browser_version = browser.version();
  } catch (e) {
    result.status = 'error';
    result.error = String(e.message || e).split('\n')[0];
  } finally {
    if (context) {
      try {
        await context.close();
        if (harPath) result.har_path = harPath;
      } catch (e) {
        result.har_error = String(e.message || e).split('\n')[0];
      }
    }
    await browser.close();
  }
  result.elapsed_ms = Date.now() - started;
  return result;
}

const [mode, url, har = '-', png = '-', profileArg = '-', settle = '5000'] = process.argv.slice(2);
if (mode !== 'load' || !url) {
  console.error('usage: chrome_served.mjs load <url> <out.har|-> <out.png|-> <profile.json|-> [settleMs]');
  process.exit(2);
}
const profile = profileArg === '-' ? null : JSON.parse(readFileSync(profileArg, 'utf8'));
const out = await load(url, har === '-' ? null : har, png === '-' ? null : png, profile, Number(settle));
console.log(JSON.stringify(out));
