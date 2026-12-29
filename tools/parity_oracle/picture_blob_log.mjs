// A <picture> whose <source srcset> is a `blob:` address, with a width and height of its own, and what a script then changes:
// the image's box, natural size, colour and events. Writes tools/parity_oracle/picture_blob_cases.json (Chrome for Testing 148) with --write.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/picture_blob_log.mjs [--write]
import { chromium } from 'playwright';
import { createServer } from 'http';
import { writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const page = `<!doctype html><style>body{margin:0}img{display:block}</style><body><script>
var heard = [];
function make(kind, w, h, colour) {
  if (kind === 'svg') return URL.createObjectURL(new Blob(['<svg xmlns="http://www.w3.org/2000/svg" width="' + w + '" height="' + h + '"><rect width="' + w + '" height="' + h + '" fill="' + colour + '"/></svg>'], { type: 'image/svg+xml' }));
  var c = document.createElement('canvas'); c.width = w; c.height = h;
  var g = c.getContext('2d'); g.fillStyle = colour; g.fillRect(0, 0, w, h);
  var bytes = Uint8Array.from(atob(c.toDataURL('image/png').split(',')[1]), function (x) { return x.charCodeAt(0); });
  return URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
}
function start(kind) {
  window.green = make(kind, 7, 5, '#008000'); window.blue = make(kind, 9, 6, '#0000ff'); window.red = make(kind, 8, 8, '#ff0000');
  var p = document.createElement('picture');
  window.source = document.createElement('source'); source.setAttribute('width', 84); source.setAttribute('height', 29); source.setAttribute('srcset', green);
  window.img = document.createElement('img'); img.setAttribute('width', 25); img.setAttribute('height', 25);
  img.onload = function () { heard.push('load ' + img.naturalWidth); }; img.onerror = function () { heard.push('error'); };
  p.appendChild(source); p.appendChild(img); img.src = red; document.body.appendChild(p);
}
function read() {
  var r = img.getBoundingClientRect(), c = document.createElement('canvas'); c.width = 7; c.height = 5;
  var g = c.getContext('2d'), pixel = 'none';
  try { g.drawImage(img, 0, 0); pixel = Array.from(g.getImageData(2, 2, 1, 1).data).join(); } catch (e) {}
  var shows = { }; shows[green] = 'green'; shows[blue] = 'blue'; shows[red] = 'red';
  return [r.width + 'x' + r.height, 'natural ' + img.naturalWidth + 'x' + img.naturalHeight, 'pixel ' + pixel, 'names ' + (shows[img.currentSrc] || img.currentSrc), 'last ' + heard[heard.length - 1]].join(' | ');
}
</script></body>`;
const steps = {
  'as made': '',
  'srcset is another blob': "source.setAttribute('srcset', blue);",
  'srcset and size changed': "source.setAttribute('srcset', blue); source.setAttribute('width', 60); source.setAttribute('height', 40);",
  'srcset is another blob, the first revoked': "source.setAttribute('srcset', blue); URL.revokeObjectURL(green);",
  'srcset is another blob and back': "source.setAttribute('srcset', blue); source.setAttribute('srcset', green);",
  'srcset is a revoked blob': "URL.revokeObjectURL(blue); source.setAttribute('srcset', blue);",
  'the source removed': 'source.remove();',
  'srcset is another blob, set as a property': 'source.srcset = blue;',
};
const server = createServer((_, res) => res.writeHead(200, { 'content-type': 'text/html' }).end(page));
await new Promise((done) => server.listen(0, '127.0.0.1', done));
const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const cases = [];
for (const kind of ['png', 'svg']) {
  for (const [name, script] of Object.entries(steps)) {
    const tab = await browser.newPage({ viewport: { width: 300, height: 200 } });
    await tab.goto(`http://127.0.0.1:${server.address().port}/`);
    await tab.evaluate((kind) => start(kind), kind); await tab.waitForTimeout(300);
    const first = await tab.evaluate(() => read());
    await tab.evaluate((script) => (0, eval)(script), script); await tab.waitForTimeout(300);
    const got = await tab.evaluate(() => read());
    // What the screen shows there, not only what the element holds.
    const shot = (await tab.screenshot({ clip: { x: 0, y: 0, width: 100, height: 60 } })).toString('base64');
    const painted = await tab.evaluate(async (png) => {
      const i = new Image(); i.src = 'data:image/png;base64,' + png; await i.decode();
      const c = document.createElement('canvas'); c.width = 100; c.height = 60; const g = c.getContext('2d'); g.drawImage(i, 0, 0);
      return [...g.getImageData(5, 5, 1, 1).data].slice(0, 3).join();
    }, shot);
    console.log(kind, name.padEnd(46), first, '\n'.padEnd(52), got, '| screen', painted);
    cases.push({ kind, name, script, first, got, painted });
    await tab.close();
  }
}
await browser.close(); server.close();
if (process.argv.includes('--write')) {
  writeFileSync(join(dirname(fileURLToPath(import.meta.url)), 'picture_blob_cases.json'), JSON.stringify({ chrome: PIN, page, cases }, null, 1) + '\n');
}
