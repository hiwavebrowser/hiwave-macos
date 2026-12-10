/**
 * IN-SITE-NAV-SWEEP Chrome side: what Chrome does when a user clicks the same links.
 *
 *   node tools/nav_sweep/chrome_clicks.mjs <in.json> <out.json>
 *
 * in.json: { home, har (Chrome's HAR of the home load, or null for live), width, height,
 *            gap_ms (pause between hops' home loads; the sweep sets it for live), hops: [{ n, href, x, y }] }
 * For each hop: a fresh page loads `home` (from the HAR, requests it does not hold go to the
 * network: the pages a click leads to are never in it), finds the visible <a> whose href is the
 * hop's and that a click at its centre hits (else the hop's RustKit point), clicks it with the
 * mouse, and waits up to 6 s. Recorded: `navigated` "document" (a new document committed),
 * "same-document" (the URL changed, pushState), "popup" (a new tab) or "none"; the final URL and
 * the document's HTTP status. Headless Chromium from tools/parity_oracle (the board's launch
 * options; Chrome 148 is the pinned baseline where installed).
 */
import { readFileSync, writeFileSync } from 'fs';
import { settleAfterHomeMs } from './pacing.mjs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(join(here, '..', 'parity_oracle', 'package.json'));
const { chromium } = require('playwright');
const { oracleLaunchOptions } = await import(join(here, '..', 'parity_oracle', 'realsite_launch.mjs'));

const [inPath, outPath] = process.argv.slice(2);
const input = JSON.parse(readFileSync(inPath, 'utf8'));
const width = input.width || 1280, height = input.height || 800;
const browser = await chromium.launch(oracleLaunchOptions(width, height));
const out = { version: browser.version(), hops: [] };

const FIND = ({ href, x, y }) => {
  const want = new URL(href, location.href).href;
  for (const a of document.querySelectorAll('a[href]')) {
    if (a.href !== want) continue;
    const r = a.getBoundingClientRect();
    if (!(r.width > 2 && r.height > 2)) continue;
    const cx = r.left + Math.min(r.width / 2, 40), cy = r.top + r.height / 2;
    if (cx < 1 || cy < 1 || cx >= innerWidth - 1 || cy >= innerHeight - 1) continue;
    const hit = document.elementFromPoint(cx, cy);
    if (hit && (hit === a || a.contains(hit))) return { x: cx, y: cy, found: true };
  }
  return { x, y, found: false };
};

let first = true;
for (const hop of input.hops) {
  // Live (no HAR): the sweep's per-host gap between this side's home loads too.
  if (!first && input.gap_ms) await new Promise((r) => setTimeout(r, input.gap_ms));
  first = false;
  const rec = { n: hop.n, href: hop.href };
  const context = await browser.newContext({
    viewport: { width, height }, deviceScaleFactor: 1, colorScheme: 'light', locale: 'en-US',
    extraHTTPHeaders: { 'Sec-CH-Prefers-Color-Scheme': 'light' },
  });
  try {
    if (input.har) await context.routeFromHAR(input.har, { notFound: 'fallback' });
    const page = await context.newPage();
    await page.goto(input.home, { waitUntil: 'load', timeout: 45000 }).catch((e) => { rec.home_error = String(e).slice(0, 200); });
    // Live home: a full gap before the click's page loads from the same host (pacing.mjs).
    await page.waitForTimeout(settleAfterHomeMs(input));
    const point = await page.evaluate(FIND, hop).catch(() => ({ x: hop.x, y: hop.y, found: false }));
    rec.link_found = point.found;
    await page.evaluate(() => { window.__navSweepMark = 1; }).catch(() => {});
    const before = page.url();
    let status = null;
    page.on('response', (r) => { if (r.request().isNavigationRequest() && r.frame() === page.mainFrame()) status = r.status(); });
    const popup = context.waitForEvent('page', { timeout: 6000 }).catch(() => null);
    await page.mouse.click(point.x, point.y);
    const pop = await Promise.race([popup, page.waitForTimeout(6000).then(() => null)]);
    await page.waitForLoadState('load', { timeout: 15000 }).catch(() => {});
    const marked = await page.evaluate(() => window.__navSweepMark === 1).catch(() => false);
    if (pop) {
      await pop.waitForLoadState('load', { timeout: 15000 }).catch(() => {});
      Object.assign(rec, { navigated: 'popup', url: pop.url() });
    } else if (!marked) {
      Object.assign(rec, { navigated: 'document', url: page.url(), status });
    } else if (page.url() !== before) {
      Object.assign(rec, { navigated: 'same-document', url: page.url() });
    } else {
      Object.assign(rec, { navigated: 'none', url: page.url() });
    }
  } catch (e) {
    rec.error = String(e).slice(0, 300);
  } finally {
    await context.close().catch(() => {});
  }
  out.hops.push(rec);
}
await browser.close();
writeFileSync(outPath, JSON.stringify(out, null, 1));
