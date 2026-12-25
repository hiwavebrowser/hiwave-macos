// The properties of a <source> that give back an attribute, read and written. Writes tools/parity_oracle/source_properties_cases.json
// (Chrome for Testing 148) with --write.
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node tools/parity_oracle/source_properties_log.mjs [--write]
import { chromium } from 'playwright';
import { writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { getDeterministicLaunchOptions, getPinnedExecutablePath } from './deterministic.mjs';

const PIN = '148.0.7778.216';
const words = ['', 'a b', ' a.png 2x, b.png ', null, undefined, 7, true];
const numbers = [84, '29', '40.9', 3.7, -1, 0, null, 'abc', '', 2147483647, 2147483648, 4294967297, 1e12, true];
const written = ['84', ' 84 ', '+84', '-84', '84px', '84.9', '', 'x', '2147483647', '2147483648', '0', '\n84'];
const script = `(function () {
  var W = ${JSON.stringify(words).replace('null,null', 'null,undefined')}, N = ${JSON.stringify(numbers)}, A = ${JSON.stringify(written)}, out = [];
  function show(v) { return typeof v + ' ' + JSON.stringify(v); }
  ['src', 'type', 'srcset', 'sizes', 'media', 'width', 'height'].forEach(function (p) {
    var number = p === 'width' || p === 'height', d = Object.getOwnPropertyDescriptor(HTMLSourceElement.prototype, p) || {};
    out.push(p + ' on the prototype: ' + [typeof d.get, typeof d.set, d.enumerable, d.configurable].join());
    var s = document.createElement('source');
    out.push(p + ' without the attribute: ' + show(s[p]));
    (number ? N : W).forEach(function (v) {
      s.removeAttribute(p); s[p] = v;
      out.push(p + ' = ' + show(v) + ': attribute ' + JSON.stringify(s.getAttribute(p)) + ', reads ' + show(s[p]));
    });
    (number ? A : [' x.png ', 'A/B', '//h.example/i.png']).forEach(function (v) {
      s.setAttribute(p, v); out.push(p + ' attribute ' + JSON.stringify(v) + ': reads ' + show(s[p]));
    });
  });
  return out.join('\\n');
})()`;
const browser = await chromium.launch({ ...getDeterministicLaunchOptions(), headless: true, executablePath: getPinnedExecutablePath({ required: true }) });
if (browser.version() !== PIN) throw new Error(`expected ${PIN}, got ${browser.version()}`);
const page = await browser.newPage();
await page.route('**/*', (route) => route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>t</title>' }));
await page.goto('https://page.example/dir/');
const lines = (await page.evaluate(script)).split('\n');
console.log(lines.join('\n'));
await browser.close();
if (process.argv.includes('--write')) {
  writeFileSync(join(dirname(fileURLToPath(import.meta.url)), 'source_properties_cases.json'), JSON.stringify({ chrome: PIN, script, lines }, null, 1) + '\n');
}
