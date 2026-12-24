// Chrome 148's media controls while they play sound without a picture, the mouse away: does the bar hide?
// - video:  <video controls> with a sound-only MP4;   audio: <audio controls> with the same;
// - opened: the sound-only MP4 opened as a page (Chrome makes a <video controls autoplay>);
// - picture: <video controls> with a picture, for comparison.
// Writes docs/diagnostics/2026-12-24/media_controls_sound_only_cft148.json.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/media_controls_sound_only_log.mjs
import { chromium } from 'playwright';
import { readFileSync, readdirSync, writeFileSync } from 'fs';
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

const browser = await chromium.launch({
  ...getDeterministicLaunchOptions(),
  headless: true,
  args: [...(getDeterministicLaunchOptions().args || []), '--autoplay-policy=no-user-gesture-required'],
  executablePath: getPinnedExecutablePath({ required: true }),
});
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);

const cases = {};
for (const [label, path, markup] of [
  ['video', '/', '<video id=m controls loop src="/sound.mp4" width=480 height=360></video>'],
  ['audio', '/', '<audio id=m controls loop src="/sound.mp4"></audio>'],
  ['opened', '/sound.mp4', null],
  ['picture', '/', '<video id=m controls loop muted src="/picture.mp4" width=480></video>'],
]) {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 }, deviceScaleFactor: 1 });
  await page.route('http://media.test/**', (route) => {
    const name = new URL(route.request().url()).pathname;
    if (name === '/') return route.fulfill({ contentType: 'text/html', body: `<!doctype html><style>html,body{margin:0;background:#fff}</style>${markup}` });
    const body = name === '/sound.mp4' ? SOUND : PICTURE;
    const m = /bytes=(\d+)-(\d*)/.exec(route.request().headers()['range'] || '');
    if (!m) return route.fulfill({ contentType: 'video/mp4', headers: { 'accept-ranges': 'bytes' }, body });
    const start = Number(m[1]);
    const end = Math.min(m[2] ? Number(m[2]) : body.length - 1, body.length - 1);
    return route.fulfill({ status: 206, headers: { 'content-type': 'video/mp4', 'accept-ranges': 'bytes', 'content-range': `bytes ${start}-${end}/${body.length}` }, body: body.subarray(start, end + 1) });
  });
  await page.mouse.move(790, 590);
  await page.goto('http://media.test' + path);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('DOM.enable');
  await cdp.send('CSS.enable');
  if (label === 'opened') await page.mouse.move(799, 599);
  await page.evaluate(async () => {
    const m = document.querySelector('video,audio');
    m.loop = true;
    if (m.readyState < 1) await new Promise((r) => { m.addEventListener('loadedmetadata', r, { once: true }); setTimeout(r, 5000); });
    await m.play();
  });
  const t0 = Date.now();
  const samples = [];
  while (Date.now() - t0 < 5000) {
    const { root } = await cdp.send('DOM.getDocument', { depth: -1, pierce: true });
    const find = (n) => ((n.attributes || []).includes(PANEL) ? n : [...(n.children || []), ...(n.shadowRoots || []), ...(n.contentDocument ? [n.contentDocument] : [])].reduce((f, c) => f || find(c), null));
    const n = find(root);
    const style = n && Object.fromEntries((await cdp.send('CSS.getComputedStyleForNode', { nodeId: n.nodeId })).computedStyle.filter((p) => ['display', 'opacity'].includes(p.name)).map((p) => [p.name, p.value]));
    samples.push({ ms: Date.now() - t0, ...(await page.evaluate(() => { const m = document.querySelector('video,audio'); return { tag: m.localName, paused: m.paused, t: +m.currentTime.toFixed(2), rs: m.readyState, w: m.videoWidth || 0 }; })), panel: style });
    await page.waitForTimeout(300);
  }
  cases[label] = samples;
  console.log(label, JSON.stringify(samples[0]), JSON.stringify(samples.at(-1)));
  await page.close();
}
await browser.close();
writeFileSync(join(ROOT, 'docs/diagnostics/2026-12-24/media_controls_sound_only_cft148.json'), JSON.stringify({ chrome: PIN, generated_by: 'tools/parity_oracle/media_controls_sound_only_log.mjs', cases }, null, 1) + '\n');
