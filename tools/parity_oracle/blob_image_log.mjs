// A `blob:` picture asked for by its own document and by others, before and after its URL is revoked: the event the `<img>` hears
// and its natural width, or the pixel painted. Writes tools/parity_oracle/blob_image_cases.json (Chrome for Testing 148) with --write.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/blob_image_log.mjs [--write]
import { chromium } from 'playwright';
import { createServer } from 'http';
import { readFileSync, writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const HTML = '<!doctype html><style>body{margin:0}img,div{display:block;width:40px;height:20px}</style><body></body>';
const serve = () => new Promise((done) => {
  const server = createServer((_, res) => res.writeHead(200, { 'content-type': 'text/html' }).end(HTML));
  server.listen(0, '127.0.0.1', () => done(server));
});
const [one, two] = [await serve(), await serve()];
const at = (server, path = '/') => `http://127.0.0.1:${server.address().port}${path}`;
const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);

const make = (kind) => {
  const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="7" height="5"><rect width="7" height="5" fill="#008000"/></svg>';
  if (kind === 'svg') return URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }));
  const c = document.createElement('canvas'); c.width = 7; c.height = 5;
  const g = c.getContext('2d'); g.fillStyle = '#008000'; g.fillRect(0, 0, 7, 5);
  const bytes = Uint8Array.from(atob(c.toDataURL('image/png').split(',')[1]), (x) => x.charCodeAt(0));
  return URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
};
const show = (src) => new Promise((done) => {
  const img = new Image();
  img.onload = () => done(`load ${img.naturalWidth}`); img.onerror = () => done(`error ${img.naturalWidth}`);
  img.src = src; document.body.append(img); window.last = img;
});
const steps = {
  'the same document': async ({ a, url }) => a.evaluate(show, url),
  'another document of the origin': async ({ b, url }) => b.evaluate(show, url),
  'a document of another origin': async ({ c, url }) => c.evaluate(show, url),
  'a document with an opaque origin': async ({ d, url }) => d.evaluate(show, url),
  'revoked, a new image in the same document': async ({ a, url }) => { await a.evaluate((u) => URL.revokeObjectURL(u), url); return a.evaluate(show, url); },
  'revoked, a new image in another document of the origin': async ({ a, b, url }) => { await a.evaluate((u) => URL.revokeObjectURL(u), url); return b.evaluate(show, url); },
  'revoked, the shown image keeps its picture': async ({ a, url }) => a.evaluate(async (u) => {
    URL.revokeObjectURL(u); last.style.width = '50px'; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const c = document.createElement('canvas'); c.width = 7; c.height = 5; const g = c.getContext('2d'); g.drawImage(last, 0, 0);
    return `shown ${last.naturalWidth} ${last.complete} ${[...g.getImageData(1, 1, 1, 1).data]}`;
  }, url),
  'revoked, the shown image gets its src again': async ({ a, url }) => a.evaluate((u) => new Promise((done) => {
    URL.revokeObjectURL(u); last.onload = () => done(`load ${last.naturalWidth}`); last.onerror = () => done(`error ${last.naturalWidth}`); last.src = u;
  }), url),
  'revoked, a clone of the shown image': async ({ a, url }) => a.evaluate((u) => new Promise((done) => {
    URL.revokeObjectURL(u); const c = last.cloneNode();
    c.onload = () => done(`load ${c.naturalWidth}`); c.onerror = () => done(`error ${c.naturalWidth}`); document.body.append(c);
  }), url),
  'revoked, the shown image is moved': async ({ a, url }) => a.evaluate(async (u) => {
    URL.revokeObjectURL(u); const d = document.createElement('div'); document.body.append(d); d.append(last);
    await new Promise((r) => setTimeout(r, 200)); return `shown ${last.naturalWidth}`;
  }, url),
  'the document of the URL has gone': async ({ a, b, url }) => { await a.goto(at(two)); return b.evaluate(show, url); },
};
const poster = (src) => new Promise((done) => {
  document.body.innerHTML = `<video id=v poster="${src}" style="display:block"></video>`;
  setTimeout(() => { const r = document.getElementById('v').getBoundingClientRect(); done(`${r.width}x${r.height}`); }, 500);
});
Object.assign(steps, {
  'a poster in the same document': async ({ a, url }) => a.evaluate(poster, url),
  'a poster in a document of another origin': async ({ c, url }) => c.evaluate(poster, url),
  'revoked, a poster in the same document': async ({ a, url }) => { await a.evaluate((u) => URL.revokeObjectURL(u), url); return a.evaluate(poster, url); },
});
const paint = async (page, { frame, url, revoke, a }) => {
  if (revoke) await a.evaluate((u) => URL.revokeObjectURL(u), url);
  await frame.evaluate((u) => { document.body.innerHTML = '<div id=bg></div>'; document.getElementById('bg').style.background = `url("${u}") 0 0/40px 20px`; }, url);
  await page.waitForTimeout(300);
  return (await page.screenshot({ clip: { x: 0, y: 0, width: 40, height: 20 } })).toString('base64');
};
const cases = [];
for (const kind of ['png', 'svg']) {
  for (const [name, step] of Object.entries(steps)) {
    const context = await browser.newContext();
    const [a, b, c, host] = [await context.newPage(), await context.newPage(), await context.newPage(), await context.newPage()];
    await a.goto(at(one)); await b.goto(at(one, '/b')); await c.goto(at(two)); await host.goto(at(one, '/host'));
    // A sandboxed frame has an origin of its own.
    await host.evaluate((src) => new Promise((r) => { const f = document.createElement('iframe'); f.sandbox = 'allow-scripts'; f.onload = r; f.src = src; document.body.append(f); }), at(one, '/d'));
    const d = host.frames()[1];
    const url = await a.evaluate(make, kind);
    const first = await a.evaluate(show, url);
    const got = await Promise.race([step({ a, b, c, d, url }), new Promise((r) => setTimeout(r, 4000, 'nothing'))]);
    console.log(kind, name.padEnd(56), first, '|', got);
    cases.push({ kind, name, first, got });
    await context.close();
  }
}
const context = await browser.newContext({ viewport: { width: 40, height: 20 } });
const reader = await context.newPage();
for (const [name, other, revoke] of [['a background in the same document', false, false], ['a background in a document of another origin', true, false], ['revoked, a background in the same document', false, true]]) {
  const [a, c] = [await context.newPage(), await context.newPage()];
  await a.goto(at(one)); await c.goto(at(two));
  const url = await a.evaluate(make, 'png'); await a.evaluate(show, url);
  const page = other ? c : a;
  await page.bringToFront();
  const png = await paint(page, { frame: page, url, revoke, a });
  const rgb = await reader.evaluate(async (png) => {
    const i = new Image(); i.src = 'data:image/png;base64,' + png; await i.decode();
    const c = document.createElement('canvas'); c.width = 40; c.height = 20; const g = c.getContext('2d'); g.drawImage(i, 0, 0); return [...g.getImageData(20, 10, 1, 1).data].slice(0, 3).join();
  }, png);
  const got = rgb === '0,128,0' ? 'painted' : `not painted (${rgb})`;
  console.log('png', name.padEnd(56), got);
  cases.push({ kind: 'png', name, got });
}
// Pictures added while the page loads: which are heard before the window's `load`, and which after it.
const loadingPage = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'blob_image_loading.html'));
const three = createServer((_, res) => res.writeHead(200, { 'content-type': 'text/html' }).end(loadingPage));
await new Promise((done) => three.listen(0, '127.0.0.1', done));
let loading;
for (let i = 0; i < 5; i++) {
  const page = await browser.newPage();
  await page.goto(at(three)); await page.waitForTimeout(500);
  const log = await page.evaluate(() => log), at_load = log.indexOf('window load');
  const seen = { before_load: log.slice(0, at_load).sort(), after_load: log.slice(at_load + 1).sort() };
  if (loading && JSON.stringify(seen) !== JSON.stringify(loading)) throw new Error('two loads differ');
  loading = seen;
  await page.close();
}
// Where the picture is a background and a mask: painted, or the page's white.
for (const [name, path] of [['painted', '/'], ['painted_late', '/?late']]) {
  const page = await browser.newPage({ viewport: { width: 40, height: 40 } });
  await page.goto(at(three, path)); await page.waitForTimeout(500);
  const shot = (await page.screenshot()).toString('base64');
  loading[name] = await page.evaluate(async (png) => {
    const i = new Image(); i.src = 'data:image/png;base64,' + png; await i.decode();
    const c = document.createElement('canvas'); c.width = 40; c.height = 40; const g = c.getContext('2d'); g.drawImage(i, 0, 0);
    return { background: [...g.getImageData(20, 10, 1, 1).data].join(), mask: [...g.getImageData(20, 30, 1, 1).data].join() };
  }, shot);
  await page.close();
}
console.log('loading', JSON.stringify(loading));
await browser.close(); one.close(); two.close(); three.close();
if (process.argv.includes('--write')) {
  writeFileSync(join(dirname(fileURLToPath(import.meta.url)), 'blob_image_cases.json'), JSON.stringify({ chrome: PIN, cases, loading }, null, 1) + '\n');
}
