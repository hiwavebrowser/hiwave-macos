// Recorded sites under their own Content-Security-Policy: what the engine refuses and Chrome 148 does not.
//   PARITY_CHROME_PATH=... node csp_sites.mjs <recordings: DIR/<site>/{chrome,rustkit}.har.gz> <parity-capture> <out> [site...]
// Both load the recording, no network. Exit 1 when the engine refused anything Chrome let through.
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { replayLaunch } from './stay_offline.mjs';

const [root, capture, out, ...only] = process.argv.slice(2);
const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
fs.mkdirSync(out, { recursive: true });
const recording = (site) => ['chrome.har.gz', 'rustkit.har.gz'].map((f) => path.join(root, site, f)).find((f) => fs.existsSync(f));
const place = (url) => { try { const u = new URL(url); return u.protocol.startsWith('http') ? u.origin + u.pathname : u.protocol; } catch { return url; } };
const header = (list, name) => list.filter((h) => h.name.toLowerCase() === name).map((h) => h.value);

function mainDocument(har) {
  const pages = har.log.entries.filter((e) => header(e.response.headers, 'content-type').some((t) => t.includes('html')) && e.response.status === 200);
  return pages[0]?.request.url;
}

async function chrome(har, url) {
  const byUrl = new Map();
  for (const e of har.log.entries) if (!byUrl.has(e.request.url)) byUrl.set(e.request.url, e.response);
  const offline = replayLaunch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
  const browser = await chromium.launch(offline.launch);
  if (browser.version() !== '148.0.7778.216') throw new Error('not the pinned Chrome: ' + browser.version());
  const context = await browser.newContext({ serviceWorkers: 'block', viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  const refused = new Set();
  await context.exposeFunction('__refused', (directive, blocked) => refused.add(directive + ' ' + place(blocked)));
  await context.addInitScript(() => document.addEventListener('securitypolicyviolation', (e) => {
    if (e.disposition === 'enforce') window.__refused(e.effectiveDirective, e.blockedURI);
  }, true));
  const cdp = await context.newCDPSession(page);
  cdp.on('Fetch.requestPaused', (e) => {
    const r = byUrl.get(e.request.url);
    const skip = /^(content-encoding|content-length|transfer-encoding)$/i;
    cdp.send('Fetch.fulfillRequest', r && r.status > 0
      ? { requestId: e.requestId, responseCode: r.status, responseHeaders: r.headers.filter((h) => !skip.test(h.name) && !h.name.startsWith(':')).flatMap((h) => h.value.split('\n').map((value) => ({ name: h.name, value }))),
          body: r.content.encoding === 'base64' ? r.content.text : Buffer.from(r.content.text ?? '').toString('base64') }
      : { requestId: e.requestId, responseCode: 404 }).catch(() => {});
  });
  await cdp.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  await page.goto(url, { waitUntil: 'load', timeout: 45000 }).catch((e) => console.log('  Chrome:', String(e).split('\n')[0]));
  await page.waitForTimeout(4000);
  await browser.close();
  offline.finish();
  return refused;
}

function engine(site, har) {
  const dir = path.join(out, site), log = path.join(dir, 'stderr.log'), wrapped = path.join(out, 'capture.sh');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(log, '');
  fs.writeFileSync(wrapped, '#!/bin/bash\nexec "$CSP_CAPTURE" "$@" 2>> "$CSP_LOG"\n', { mode: 0o755 });
  try {
    execFileSync('python3', [path.join(repo, 'scripts/realsite_har.py'), 'replay', '--har', har, '--capture-bin', wrapped, '--out', dir],
      { env: { ...process.env, CSP_CAPTURE: capture, CSP_LOG: log, RUST_LOG: 'rustkit_net::csp=warn' }, stdio: ['ignore', 'pipe', 'pipe'] });
  } catch (e) { console.log('  engine:', e.status); }
  const refused = new Set();
  for (const line of fs.readFileSync(log, 'utf8').replace(/\x1b\[[0-9;]*m/g, '').split('\n')) {
    const m = line.match(/Refused by the Content Security Policy.*?directive="?([\w-]+)"?.*?url=(\S+)/);
    if (m) refused.add(m[1] + ' ' + place(m[2]));
  }
  return { refused, status: JSON.parse(fs.readFileSync(path.join(dir, 'replay.json'))).status };
}

const report = {};
let extra = 0;
for (const site of fs.readdirSync(root).filter((s) => recording(s) && (!only.length || only.includes(s)))) {
  const file = recording(site);
  const har = JSON.parse(zlib.gunzipSync(fs.readFileSync(file)));
  const url = mainDocument(har);
  if (!url) { console.log(site, 'no document'); continue; }
  const theirs = await chrome(har, url), { refused, status } = engine(site, file);
  const ours = [...refused].filter((r) => !theirs.has(r)), missed = [...theirs].filter((r) => !refused.has(r));
  extra += ours.length;
  report[site] = { url, status, engine: [...refused].sort(), chrome: [...theirs].sort(), engineOnly: ours, chromeOnly: missed };
  console.log(`${site}: engine ${status}, refused ${refused.size}; Chrome refused ${theirs.size}; engine only: ${ours.length}${ours.map((r) => '\n    ' + r).join('')}`);
}
fs.writeFileSync(path.join(out, 'report.json'), JSON.stringify(report, null, 1));
console.log(`engine only, all sites: ${extra}`);
process.exit(extra ? 1 : 0);
