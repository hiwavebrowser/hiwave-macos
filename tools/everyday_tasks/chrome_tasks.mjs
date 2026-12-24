/**
 * EVERYDAY-TASKS Chrome side: one task's steps in Chromium, as parity-capture's --actions runs them
 * in HiWave, then the task's pass check.
 *
 *   node tools/everyday_tasks/chrome_tasks.mjs <in.json> <out.json>
 *
 * in.json: { url, width, height, settle_ms, steps: [parity-capture action steps], check (a JS
 *            expression), replay_har (Chrome's recording: requests it does not hold are aborted and
 *            counted as misses) | record_har (record this run, live, to that path),
 *            trace_frames (record the steps' frames: PipelineReporter events, for SCROLL-FRAMES) }
 * out.json: { version, pass (true/false/null when the check could not run), steps: [{ type,
 *             status, error? }], misses, frame_events? (trace_frames: the PipelineReporter events,
 *             read by tools/everyday_tasks/frames.py), error? }
 * Headless Chromium from tools/parity_oracle with the board's launch options (Chrome 148 is the
 * pinned baseline where installed). Run by tools/everyday_tasks/run.py.
 */
import { readFileSync, writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(join(here, '..', 'parity_oracle', 'package.json'));
const { chromium } = require('playwright');
const { oracleLaunchOptions } = await import(join(here, '..', 'parity_oracle', 'realsite_launch.mjs'));
const { replayLaunch } = await import(join(here, '..', 'parity_oracle', 'stay_offline.mjs'));

const [inPath, outPath] = process.argv.slice(2);
const input = JSON.parse(readFileSync(inPath, 'utf8'));
const width = input.width || 1280, height = input.height || 800;
const WHEEL_STEP = 400, WHEEL_STEPS_MAX = 400;

// The selector list's first element that matches, as parity-capture's click/hover: its centre when it
// has a box, else null (the caller falls back to a synthetic click, as parity-capture does).
const POINT = (sel) => {
  for (const s of sel.split(/,(?![^(\[]*[)\]])/).map((x) => x.trim()).filter(Boolean)) {
    let el;
    try { el = document.querySelector(s); } catch (e) { continue; }
    if (!el) continue;
    const r = el.getBoundingClientRect();
    if (r.width > 0 && r.height > 0) return { s, x: r.left + r.width / 2, y: r.top + r.height / 2 };
    try { el.focus(); } catch (e) {}
    try { el.click(); } catch (e) {}
    return { s, fallback: true };
  }
  return null;
};

async function step(page, a) {
  const r = { type: a.type, status: 'ok' };
  switch (a.type) {
    case 'wait':
      if (a.selector) {
        await page.waitForSelector(a.selector, { state: 'attached', timeout: a.timeout_ms || 5000 })
          .catch(() => { r.status = 'timeout'; });
      } else {
        await page.waitForTimeout(a.ms || 0);
      }
      break;
    case 'live':
      await page.waitForTimeout(a.ms ?? 1000);
      break;
    case 'click':
    case 'hover': {
      const p = a.selector ? await page.evaluate(POINT, a.selector) : { x: a.x, y: a.y };
      if (!p) { r.status = 'selector_not_found'; break; }
      if (p.fallback) { r.method = 'synthetic_fallback'; break; }
      if (a.type === 'click') await page.mouse.click(p.x, p.y);
      else await page.mouse.move(p.x, p.y);
      break;
    }
    case 'key': {
      if (a.selector) await page.evaluate((s) => { const el = document.querySelector(s); if (el && el.focus) el.focus(); }, a.selector);
      if (a.text != null) await page.keyboard.type(a.text);
      else if (a.key) await page.keyboard.press([...(a.modifiers || []), a.key].join('+'));
      break;
    }
    case 'scroll': {
      const cx = a.x ?? width / 2, cy = a.y ?? height / 2;
      await page.mouse.move(cx, cy);
      // SCROLL-FRAMES: the gesture's window in the trace (frames.py counts the frames presented inside it).
      if (input.trace_frames) await page.evaluate(() => console.timeStamp('everyday-scroll-begin'));
      if (a.text === 'end') {
        // The stop rule, the same as parity-capture's `scroll` step: the end is two wheels in a row that
        // move nothing, each after a pause (`ms`) in which a page that grows at its bottom can grow; an
        // infinite feed is stopped by the WHEEL_STEPS_MAX cap and the task's check decides.
        let still = 0;
        for (let i = 0; i < WHEEL_STEPS_MAX && still < 2; i++) {
          const before = await page.evaluate(() => scrollY);
          await page.mouse.wheel(0, WHEEL_STEP);
          await page.waitForTimeout(a.ms ?? 50);
          still = (await page.evaluate(() => scrollY)) === before ? still + 1 : 0;
        }
      } else if (a.delta_x != null || a.delta_y != null) {
        await page.mouse.wheel(a.delta_x || 0, a.delta_y || 0);
        await page.waitForTimeout(a.ms ?? 50);
      } else {
        r.status = 'error';
      }
      if (input.trace_frames) await page.evaluate(() => console.timeStamp('everyday-scroll-end'));
      break;
    }
    case 'back':
    case 'forward': {
      const res = await (a.type === 'back' ? page.goBack({ waitUntil: 'load', timeout: 15000 })
        : page.goForward({ waitUntil: 'load', timeout: 15000 })).catch((e) => { r.error = String(e).slice(0, 200); return undefined; });
      if (res === undefined && r.error) r.status = 'error';
      await page.waitForTimeout(a.ms ?? 1000);
      break;
    }
    case 'follow':
      // A click or submit navigates by itself in Chrome; wait for the page it went to.
      await page.waitForLoadState('load', { timeout: 15000 }).catch(() => {});
      await page.waitForTimeout(a.ms ?? 2000);
      break;
    default:
      r.status = 'error';
      r.error = 'unknown step ' + a.type;
  }
  return r;
}

const replay = input.replay_har ? replayLaunch(oracleLaunchOptions(width, height)) : null;
const browser = await chromium.launch(replay ? replay.launch : oracleLaunchOptions(width, height));
const out = { version: browser.version(), pass: null, steps: [], misses: 0 };
const context = await browser.newContext({
  viewport: { width, height }, deviceScaleFactor: 1, colorScheme: 'light', locale: 'en-US',
  extraHTTPHeaders: { 'Sec-CH-Prefers-Color-Scheme': 'light' },
  ...(input.record_har ? { recordHar: { path: input.record_har, content: 'embed' } } : {}),
});
try {
  if (input.replay_har) await context.routeFromHAR(input.replay_har, { notFound: 'abort' });
  const page = await context.newPage();
  page.on('requestfailed', () => { out.misses += 1; });
  await page.goto(input.url, { waitUntil: 'load', timeout: 45000 }).catch((e) => { out.load_error = String(e).slice(0, 200); });
  await page.waitForTimeout(input.settle_ms ?? 2000);
  if (input.trace_frames) await browser.startTracing(page, { categories: ['cc', 'benchmark', 'devtools.timeline'] });
  for (const a of input.steps) out.steps.push(await step(page, a));
  if (input.trace_frames) {
    const trace = JSON.parse((await browser.stopTracing()).toString());
    out.frame_events = (trace.traceEvents || [])
      .filter((e) => e.name === 'PipelineReporter' || (e.name === 'TimeStamp' && /^everyday-scroll-/.test(e.args?.data?.message || '')))
      .map(({ name, ph, cat, pid, id, id2, ts, args }) => ({ name, ph, cat, pid, id, id2, ts, args }));
  }
  const v = await page.evaluate(`(function(){ try { return !!(${input.check}); } catch (e) { return 'error: ' + e; } })()`)
    .catch((e) => 'error: ' + String(e).slice(0, 200));
  if (typeof v === 'boolean') out.pass = v;
  else out.check_error = String(v).slice(0, 200);
} catch (e) {
  out.error = String(e).slice(0, 300);
} finally {
  await context.close().catch(() => {});
}
await browser.close();
try {
  replay?.finish();
} catch (e) {
  out.pass = null;
  out.error = e.message;
}
writeFileSync(outPath, JSON.stringify(out, null, 1));
