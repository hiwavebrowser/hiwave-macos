// VIEW-PER-TAB VT2 (docs/plans/VIEW-PER-TAB.md section 5): what Chrome 148 does to a page whose tab
// is hidden behind another one. The receipt for the hidden-tab bounds in hiwave-app's
// tab_views_tests and the engine's hidden-page tests.
// Page A runs a 10 ms setInterval, a setTimeout(0) chain and a rAF loop, and logs
// visibilitychange. A is shown 3 s, hidden behind tab B for HIDE_S s, shown again 2 s. Once silent,
// once playing a WebAudio tone (Chrome exempts audible pages from timer throttling).
// Playwright turns background throttling off by default; those switches are dropped here so the
// page is throttled as in a user's Chrome.
// Usage: PARITY_CHROME_PATH=<Chrome for Testing 148.0.7778.216> [HIDE=tab|minimize] node hidden_tab_timers_log.mjs [--headed]
// --headed opens real windows: run it only under the real-window lock (serial queue).
import { chromium } from 'playwright';

const WANT = '148.0.7778.216';
const HIDE_S = Number(process.env.HIDE_S || 8);
const HIDE = process.env.HIDE || 'tab';
if (!process.env.PARITY_CHROME_PATH) {
  console.error('PARITY_CHROME_PATH must name Chrome for Testing ' + WANT);
  process.exit(2);
}
const headed = process.argv.includes('--headed');
const browser = await chromium.launch({
  executablePath: process.env.PARITY_CHROME_PATH,
  headless: !headed,
  ignoreDefaultArgs: ['--disable-background-timer-throttling', '--disable-renderer-backgrounding',
                      '--disable-backgrounding-occluded-windows'],
  args: ['--autoplay-policy=no-user-gesture-required'],
});
if (browser.version() !== WANT) {
  console.error('expected Chrome ' + WANT + ', got ' + browser.version());
  await browser.close();
  process.exit(2);
}

const PAGE = `<!doctype html><body><script>
  const t0 = performance.now();
  window.rec = { vis: [], interval: [], chain: [], raf: [] };
  const now = () => Math.round(performance.now() - t0);
  document.addEventListener('visibilitychange', () =>
    rec.vis.push([now(), document.visibilityState, document.hidden]));
  // The order against the window's focus and blur (a tab switch moves both).
  window.order = [];
  ['focus', 'blur'].forEach((t) => window.addEventListener(t, (e) => {
    if (e.target === window) order.push([now(), t, document.visibilityState]); }));
  document.addEventListener('visibilitychange', () => order.push([now(), 'visibilitychange:' + document.visibilityState]));
  setInterval(() => rec.interval.push(now()), 10);
  (function chain() { rec.chain.push(now()); setTimeout(chain, 0); })();
  (function frame() { rec.raf.push(now()); requestAnimationFrame(frame); })();
  window.tone = () => {
    const ac = new AudioContext(), osc = ac.createOscillator(), gain = ac.createGain();
    gain.gain.value = 0.05; osc.connect(gain).connect(ac.destination); osc.start();
    return ac.state;
  };
</script>`;

// Callbacks per window [from, to) ms, and the longest gap between callbacks inside it.
function window_stats(times, from, to) {
  const xs = times.filter((t) => t >= from && t < to);
  let gap = 0;
  for (let i = 1; i < xs.length; i++) gap = Math.max(gap, xs[i] - xs[i - 1]);
  return { n: xs.length, per_s: +(xs.length / ((to - from) / 1000)).toFixed(1), max_gap_ms: gap };
}

async function run(audible) {
  const context = await browser.newContext();
  await context.route('http://oracle.test/**', (r) => r.fulfill({ contentType: 'text/html', body: PAGE }));
  const a = await context.newPage();
  await a.goto('http://oracle.test/a');
  const toneState = audible ? await a.evaluate(() => window.tone()) : null;
  await a.waitForTimeout(3000);
  // Hidden: tab B in front (headless Chrome gives each page its own window, so A stays visible
  // there), or with HIDE=minimize A's window minimised through CDP.
  const b = await context.newPage();
  await b.goto('http://oracle.test/b');
  let cdp = null, windowId = null;
  if (HIDE === 'minimize') {
    cdp = await context.newCDPSession(a);
    ({ windowId } = await cdp.send('Browser.getWindowForTarget'));
    await cdp.send('Browser.setWindowBounds', { windowId, bounds: { windowState: 'minimized' } });
  } else {
    await b.bringToFront();
  }
  const hiddenState = await a.evaluate(() => document.visibilityState);
  await b.waitForTimeout(HIDE_S * 1000);
  if (cdp) await cdp.send('Browser.setWindowBounds', { windowId, bounds: { windowState: 'normal' } });
  await a.bringToFront();
  await a.waitForTimeout(2000);
  const rec = await a.evaluate(() => ({ rec: window.rec, order: window.order }));
  const vis = rec.rec.vis;
  const hide = vis.find((v) => v[1] === 'hidden');
  const show = vis.find((v) => v[1] === 'visible');
  const out = { audible, tone: toneState, state_after_bringToFront_b: hiddenState, visibilitychange: vis, order: rec.order };
  if (hide && show) {
    // Skip the first second after each change: the alignment settles.
    const [h, s] = [hide[0], show[0]];
    out.shown_before = {
      interval: window_stats(rec.rec.interval, 1000, h), chain: window_stats(rec.rec.chain, 1000, h),
      raf: window_stats(rec.rec.raf, 1000, h) };
    out.hidden = {
      ms: s - h, interval: window_stats(rec.rec.interval, h + 1000, s),
      chain: window_stats(rec.rec.chain, h + 1000, s), raf: window_stats(rec.rec.raf, h, s) };
    out.first_raf_after_show_ms = (rec.rec.raf.find((t) => t >= s) ?? -1) - s;
    out.first_interval_after_show_ms = (rec.rec.interval.find((t) => t >= s) ?? -1) - s;
    out.shown_after = { interval: window_stats(rec.rec.interval, s + 500, s + 1500) };
  }
  await context.close();
  return out;
}

console.log(JSON.stringify({ chrome: browser.version(), headed, hide: HIDE, hide_s: HIDE_S,
                             silent: await run(false), audible: await run(true) }, null, 1));
await browser.close();
