// What the pinned Chrome answers under browser zoom (its default zoom, set as chrome://settings
// sets it), and for the CSS `zoom` property. Fixtures: page_zoom_page.html, css_zoom_page.html.
// usage: PARITY_CHROME_PATH=... node page_zoom_log.mjs <out dir>
// Writes page_zoom_cft148.json and one PNG per zoom.
import { chromium } from 'playwright';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'fs';
import { tmpdir } from 'os';
import { dirname, join } from 'path';
import { fileURLToPath, pathToFileURL } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const HERE = dirname(fileURLToPath(import.meta.url));
const OUT = process.argv[2];
const profile = mkdtempSync(join(tmpdir(), 'page-zoom-'));
const ctx = await chromium.launchPersistentContext(profile, {
  ...getDeterministicLaunchOptions(),
  executablePath: getPinnedExecutablePath({ required: true }),
  viewport: null,
});
const version = ctx.browser()?.version() ?? null;
const settings = await ctx.newPage();
await settings.goto('chrome://settings/appearance');
const ua = await settings.evaluate(() => navigator.userAgentData?.getHighEntropyValues(['fullVersionList']).then((v) => v.fullVersionList));
if (!JSON.stringify(ua ?? '').includes(PIN) && version !== PIN) throw new Error(`expected ${PIN}, got ${version} ${JSON.stringify(ua)}`);
const setZoom = (z) => settings.evaluate((z) => new Promise((r) => chrome.settingsPrivate.setDefaultZoom(z, r)), z);
const steps = await settings.evaluate(async () => {
  const find = (root) => {
    for (const el of root.querySelectorAll('*')) {
      if (el.id === 'zoomLevel') return el;
      const hit = el.shadowRoot && find(el.shadowRoot);
      if (hit) return hit;
    }
    return null;
  };
  for (let i = 0; i < 50; i++) {
    const el = find(document);
    if (el && el.options.length) return [...el.options].map((o) => [o.value, o.textContent.trim()]);
    await new Promise((r) => setTimeout(r, 100));
  }
  return null;
});

const probe = `${readFileSync(join(HERE, 'page_zoom_probe.js'), 'utf8')}()`;

const zooms = [];
const page = await ctx.newPage();
for (const zoom of [0.25, 0.5, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 2, 3]) {
  await setZoom(zoom);
  await page.goto(pathToFileURL(join(HERE, 'page_zoom_page.html')).href);
  await page.waitForTimeout(150);
  const at = await page.evaluate(probe);
  await page.evaluate(() => {
    window.seen = [];
    addEventListener('mousedown', (e) => seen.push(['down', e.clientX, e.clientY, e.pageX, e.pageY, e.offsetX, e.offsetY, e.target.id]));
    addEventListener('wheel', (e) => seen.push(['wheel', e.deltaY, e.clientX, e.clientY]));
    addEventListener('resize', () => seen.push(['resize', innerWidth, devicePixelRatio]));
  });
  // Playwright's mouse goes through Input.dispatchMouseEvent.
  await page.mouse.click(301, 101);
  await page.mouse.wheel(0, 120);
  await page.waitForTimeout(300);
  at.scrolledByWheel = await page.evaluate(() => scrollY);
  await page.evaluate(() => scrollTo(0, 100.5));
  at.scrollTo100_5 = await page.evaluate(() => scrollY);
  await page.evaluate(() => scrollTo(0, 1e6));
  at.scrollMax = await page.evaluate(() => scrollY);
  at.fixAtMax = await page.evaluate(() => { const b = fix.getBoundingClientRect(); return [b.x, b.y, b.width, b.height]; });
  await page.evaluate(() => scrollTo(0, 0));
  at.seen = await page.evaluate(() => seen);
  await page.screenshot({ path: join(OUT, `chrome-zoom-${Math.round(zoom * 100)}.png`), scale: 'device' });
  zooms.push({ zoom, ...at });
}
// A live zoom change: which events the page hears, and where a scrolled page stays.
await setZoom(1);
await page.goto(pathToFileURL(join(HERE, 'page_zoom_page.html')).href);
const live = [];
await page.evaluate(() => {
  scrollTo(0, 500);
  window.seen = [];
  addEventListener('resize', () => seen.push(['resize', innerWidth, devicePixelRatio, scrollY]));
  addEventListener('scroll', () => seen.push(['scroll', scrollY]));
  visualViewport.addEventListener('resize', () => seen.push(['vv-resize', visualViewport.width, visualViewport.scale]));
  const m = matchMedia('(resolution:1dppx)'); m.onchange = () => seen.push(['mq', m.matches]);
  new ResizeObserver((es) => es.forEach((e) => seen.push(['ro', e.contentRect.width, e.devicePixelContentBoxSize?.[0].inlineSize]))).observe(document.getElementById('pct'));
});
for (const z of [1.5, 2, 1]) {
  await page.evaluate(() => { seen.length = 0; });
  await setZoom(z);
  await page.waitForTimeout(400);
  live.push({ to: z, scrollY: await page.evaluate(() => scrollY), seen: await page.evaluate(() => seen) });
}
await page.goto(pathToFileURL(join(HERE, 'css_zoom_page.html')).href);
const css = await page.evaluate(probe);
await page.screenshot({ path: join(OUT, 'chrome-css-zoom.png'), scale: 'device' });
const cssParse = await page.evaluate(() => {
  const d = document.createElement('div'); document.body.append(d);
  const out = {};
  for (const v of ['2', '200%', '1.5', 'normal', 'reset', 'document', '0', '0%', '-1', 'calc(1 + 1)', '1e1', 'auto', '2px']) {
    d.style.zoom = ''; d.style.zoom = v; out[v] = [d.style.zoom, getComputedStyle(d).zoom];
  }
  return { out, supports: [CSS.supports('zoom', '2'), 'zoom' in d.style] };
});
writeFileSync(join(OUT, 'page_zoom_cft148.json'), JSON.stringify({ chrome: PIN, steps, zooms, live, css, cssParse }, null, 1) + '\n');
await ctx.close();
rmSync(profile, { recursive: true, force: true });
console.log('ok', steps?.length, zooms.map((z) => [z.zoom, z.inner, z.dpr].join(' ')).join(' | '));
