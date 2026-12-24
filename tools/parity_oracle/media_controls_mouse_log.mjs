// Chrome 148's media controls after they were used, the mouse away while the video plays: does the bar hide?
// - click: two clicks on the play button (pause, play);   key: Tab to the video, then to the play button;
// - opened: a sound-only MP4 opened as a page, 800x600: the boxes of the element and its bar.
// Writes docs/diagnostics/2026-12-24/media_controls_mouse_cft148.json.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/media_controls_mouse_log.mjs
import { chromium } from 'playwright';
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const dir = join(ROOT, 'fixtures/media/mse/a');
const order = (n) => (n.startsWith('init') ? -1 : Number((/\d+/.exec(n) || [0])[0]));
const SOUND = Buffer.concat(readdirSync(dir).filter((n) => /\.(mp4|m4s)$/.test(n)).sort((a, b) => order(a) - order(b)).map((n) => readFileSync(join(dir, n))));
const PICTURE = readFileSync(join(ROOT, 'fixtures/media/color-steps.mp4'));
const PANEL = '-webkit-media-controls-panel';

const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const cases = {};
for (const label of ['click', 'key', 'opened']) {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 }, deviceScaleFactor: 1 });
  await page.route('http://media.test/**', (route) => {
    const name = new URL(route.request().url()).pathname;
    if (name === '/') return route.fulfill({ contentType: 'text/html', body: '<!doctype html><style>html,body{margin:0;background:#fff}#b{position:absolute;top:500px}</style><button id=b>b</button><video id=m controls loop muted src="/picture.mp4" width=480 height=360></video>' });
    const body = name === '/sound.mp4' ? SOUND : PICTURE;
    const m = /bytes=(\d+)-(\d*)/.exec(route.request().headers()['range'] || '');
    if (!m) return route.fulfill({ contentType: 'video/mp4', headers: { 'accept-ranges': 'bytes' }, body });
    const start = Number(m[1]);
    const end = Math.min(m[2] ? Number(m[2]) : body.length - 1, body.length - 1);
    return route.fulfill({ status: 206, headers: { 'content-type': 'video/mp4', 'accept-ranges': 'bytes', 'content-range': `bytes ${start}-${end}/${body.length}` }, body: body.subarray(start, end + 1) });
  });
  await page.goto('http://media.test' + (label === 'opened' ? '/sound.mp4' : '/'));
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('DOM.enable');
  await cdp.send('CSS.enable');
  const sample = async () => {
    const { root } = await cdp.send('DOM.getDocument', { depth: -1, pierce: true });
    let hit = null;
    (function walk(n) {
      if ((n.attributes || []).includes(PANEL)) hit = n;
      for (const c of [...(n.children || []), ...(n.shadowRoots || [])]) walk(c);
    })(root);
    const { computedStyle } = await cdp.send('CSS.getComputedStyleForNode', { nodeId: hit.nodeId });
    const panel = Object.fromEntries(computedStyle.filter((p) => p.name === 'display' || p.name === 'opacity').map((p) => [p.name, p.value]));
    if (panel.display !== 'none') {
      const { model } = await cdp.send('DOM.getBoxModel', { nodeId: hit.nodeId });
      panel.box = [model.border[0], model.border[1], model.border[4] - model.border[0], model.border[5] - model.border[1]];
    }
    const m = await page.evaluate(() => { const e = document.querySelector('video'), r = e.getBoundingClientRect(); return { paused: e.paused, w: e.videoWidth, box: [r.x, r.y, r.width, r.height] }; });
    return { ...m, panel };
  };
  await page.waitForTimeout(800);
  if (label === 'opened') cases.opened = await sample();
  else {
    await page.evaluate(() => document.getElementById('m').play());
    const steps = [];
    if (label === 'click') {
      await page.mouse.move(24, 312);
      await page.waitForTimeout(300);
      for (const _ of [1, 2]) { await page.mouse.click(24, 312); await page.waitForTimeout(300); steps.push(await sample()); }
    } else {
      await page.focus('#b');
      await page.keyboard.press('Tab');
      await page.keyboard.press('Tab');
    }
    await page.mouse.move(700, 550);
    await page.waitForTimeout(3000);
    cases[label] = { steps, away: await sample() };
  }
  console.log(label, JSON.stringify(cases[label]));
  await page.close();
}
await browser.close();
const out = join(ROOT, 'docs/diagnostics/2026-12-24/media_controls_mouse_cft148.json');
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify({ chrome: PIN, generated_by: 'tools/parity_oracle/media_controls_mouse_log.mjs', cases }, null, 1) + '\n');
