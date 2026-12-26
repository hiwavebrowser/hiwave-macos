// parser_script_load_event_probe.mjs <out.json>: parser_script_load_event.html in the pinned Chrome (PARITY_CHROME_PATH).
import http from 'http';
import { readFileSync, writeFileSync } from 'fs';
import { createRequire } from 'module';
const { chromium } = createRequire(new URL('../../../tools/parity_oracle/package.json', import.meta.url))('playwright');
const PAGE = readFileSync(new URL('parser_script_load_event.html', import.meta.url));
const server = http.createServer((req, res) => {
  const name = req.url.split('?')[0].slice(1).replace(/\.js$/, '');
  if (req.url === '/') { res.writeHead(200, { 'content-type': 'text/html' }); return res.end(PAGE); }
  if (name === 'missing' || !req.url.includes('.js')) { res.writeHead(404); return res.end(); }
  res.writeHead(200, { 'content-type': 'text/javascript' });
  res.end(`ran('${name}');` + ({ throws: "throw new Error('thrown');", syntax: ' var = 1;' }[name] || ''));
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const p = await browser.newPage();
await p.goto(`http://127.0.0.1:${server.address().port}/`, { waitUntil: 'load' });
await p.waitForTimeout(500);
const result = { chrome: browser.version(), log: await p.evaluate(() => log), asyncLog: await p.evaluate(() => asyncLog) };
await browser.close();
server.close();
writeFileSync(process.argv[2], JSON.stringify(result, null, 1) + '\n');
