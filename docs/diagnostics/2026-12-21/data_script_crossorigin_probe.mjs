// data_script_crossorigin_probe.mjs <out.json>: a data: script with `crossorigin`, from the parser and inserted,
// in the pinned Chrome (PARITY_CHROME_PATH), headless. Records the order of run, error and load events.
import http from 'http';
import { writeFileSync } from 'fs';
import { createRequire } from 'module';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
const ORACLE = join(dirname(fileURLToPath(import.meta.url)), '../../../tools/parity_oracle');
const { chromium } = createRequire(join(ORACLE, 'package.json'))('playwright');
const PAGE = `<!doctype html><script>
window.log = []; window.onerror = function (msg) { window.log.push(String(msg)); };</script>
<script crossorigin="anonymous" onload="log.push('load parser')" onerror="log.push('error parser')" src="data:application/x-javascript; charset=utf-8;base64,bG9nLnB1c2goJ3JhbiBwYXJzZXInKTsgdGhyb3cgbmV3IEVycm9yKCd0aHJvd24gaW4gcGFyc2VyJyk7"></script>
<script>var s = document.createElement('script'); s.crossOrigin = 'anonymous';
s.onload = function () { log.push('load inserted'); }; s.onerror = function () { log.push('error inserted'); };
s.src = "data:text/javascript,log.push('ran inserted')"; document.head.appendChild(s);</script>`;
const server = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await browser.newPage();
await p.goto(`http://127.0.0.1:${server.address().port}/`, { waitUntil: 'load' });
await p.waitForTimeout(1000);
const result = { chrome: browser.version(), log: await p.evaluate(() => window.log) };
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
