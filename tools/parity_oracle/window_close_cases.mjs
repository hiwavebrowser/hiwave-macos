// Which tabs Chrome lets their own page close with window.close() (WINDOW-CLOSE), with its popup
// blocker on and real clicks. Each case opens a tab one way (typed, New Tab and then a typed address,
// window.open with and without noopener, a target=_blank link, a middle click, restored from the
// session), gives it one or two
// history entries, then calls window.close() in it and records:
//   closed_in_turn  window.closed straight after the call
//   gone            whether the tab closed within 1.5 s
//   console         what the console said
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node window_close_cases.mjs [--write]
//
// Without --write it prints the answers and, when window_close_cases.json exists, exits 1 on a difference.
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const OUT = join(dirname(fileURLToPath(import.meta.url)), 'window_close_cases.json');
const write = process.argv.includes('--write');

// Every page has the openers a case clicks; `/p/<x>` is a plain page.
const PAGE = `<!doctype html><title>t</title><body>
<button id=open onclick="window.open('/p/b')">open</button>
<button id=noopener onclick="window.open('/p/b', '_blank', 'noopener')">noopener</button>
<a id=blank href="/p/b" target=_blank>blank</a>
<a id=blankopener href="/p/b" target=_blank rel=opener>blank opener</a>
<a id=plain href="/p/b">plain</a>
</body>`;
const server = createServer((req, res) => {
  if (req.url === '/favicon.ico') { res.writeHead(404); res.end(); return; }
  res.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' });
  res.end(PAGE);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}`;

// The tab's page calls close(); its history has `entries` entries (a script navigation adds one).
async function closeIn(page, entries) {
  const lines = [];
  // The server has no favicon: its 404 is not the page's.
  page.on('console', (m) => { if (!m.text().startsWith('Failed to load resource')) lines.push(m.text()); });
  for (let n = 1; n < entries; n++) {
    await Promise.all([page.waitForNavigation({ waitUntil: 'load' }), page.evaluate((u) => { location.href = u; }, `${base}/p/n${n}`)]);
  }
  const length = await page.evaluate(() => history.length);
  const closedInTurn = await page.evaluate(() => { window.close(); return window.closed; }).catch(() => 'page went');
  await new Promise((r) => setTimeout(r, 1500));
  return { history_length: length, closed_in_turn: closedInTurn, gone: page.isClosed(), console: lines };
}

// How each kind of tab is opened: the tab whose page will close itself.
// A typed tab is made with its URL by DevTools (`Target.createTarget`), so it has one entry: a
// Playwright newPage() starts at about:blank and goto() adds a second.
async function typedTab(context, path) {
  const helper = context.pages()[0] || await context.newPage();
  const cdp = await context.newCDPSession(helper);
  const next = context.waitForEvent('page', (p) => p.url().endsWith(path) || p.url() === 'about:blank');
  await cdp.send('Target.createTarget', { url: `${base}${path}` });
  const p = await next;
  await p.waitForURL(`${base}${path}`);
  await p.waitForLoadState('load');
  return p;
}
// New Tab (Cmd+T) and then an address typed in it: a tab made at the New Tab page, then a navigation
// the browser starts (CDP Page.navigate, as typing does). `start` says which page it began at.
async function newTabThenTyped(context) {
  const helper = context.pages()[0] || await context.newPage();
  const cdp = await context.newCDPSession(helper);
  const next = context.waitForEvent('page');
  await cdp.send('Target.createTarget', { url: 'chrome://newtab/' });
  const p = await next;
  await p.waitForLoadState('load').catch(() => {});
  p.start = p.url();
  await p.goto(`${base}/p/a`, { waitUntil: 'load' });
  return p;
}
const OPEN = {
  typed: async (context) => typedTab(context, '/p/a'),
  'new tab, then typed': newTabThenTyped,
  ...Object.fromEntries([
    ['window.open', '#open', {}],
    ['window.open noopener', '#noopener', {}],
    ['link target=_blank', '#blank', {}],
    ['link target=_blank rel=opener', '#blankopener', {}],
    ['middle click', '#plain', { button: 'middle' }],
  ].map(([kind, id, click]) => [kind, async (context) => {
    const opener = await OPEN.typed(context);
    const next = context.waitForEvent('page');
    await opener.click(id, click);
    const p = await next;
    await p.waitForLoadState('load');
    return p;
  }])),
};

const options = getDeterministicLaunchOptions({ requirePinned: true });
const cases = [];
const profile = mkdtempSync(join(tmpdir(), 'wclose-'));
for (const kind of Object.keys(OPEN)) {
  for (const entries of [1, 2]) {
    // A persistent context, so Target.createTarget opens its tabs in it.
    const context = await chromium.launchPersistentContext(profile + kind.replace(/\W/g, '') + entries, {
      ...options, headless: true, ignoreDefaultArgs: ['--disable-popup-blocking'] });
    const page = await OPEN[kind](context);
    const start = page.start ? { start: page.start } : {};
    cases.push({ name: `${kind}, ${entries} entr${entries === 1 ? 'y' : 'ies'}`, ...start, ...(await closeIn(page, entries)) });
    await context.close();
    rmSync(profile + kind.replace(/\W/g, '') + entries, { recursive: true, force: true });
  }
}
rmSync(profile, { recursive: true, force: true });

// Restored from the session: a profile whose tabs had one and two entries, reopened with
// --restore-last-session. Playwright closes the restored tabs' starting page itself, so the case
// records what came back.
const dir = mkdtempSync(join(tmpdir(), 'wclose-'));
try {
  let context = await chromium.launchPersistentContext(dir, { ...options, headless: true });
  const start = context.pages()[0];
  await typedTab(context, '/p/one');
  const two = await typedTab(context, '/p/two');
  if (start) await start.close();
  await Promise.all([two.waitForNavigation({ waitUntil: 'load' }), two.evaluate((u) => { location.href = u; }, `${base}/p/two-b`)]);
  await new Promise((r) => setTimeout(r, 1500)); // the session file is written on a timer
  await context.close();
  context = await chromium.launchPersistentContext(dir, { ...options, headless: true, args: [...(options.args || []), '--restore-last-session'] });
  await new Promise((r) => setTimeout(r, 2000));
  // In path order: Chrome restores them in either order.
  const restored = context.pages().filter((p) => p.url().startsWith(base)).sort((x, y) => x.url().localeCompare(y.url()));
  if (!restored.length) cases.push({ name: 'restored from the session', restored: false, urls: context.pages().map((p) => p.url()) });
  for (const p of restored) {
    await p.waitForLoadState('load');
    cases.push({ name: `restored from the session, ${new URL(p.url()).pathname}`, ...(await closeIn(p, 1)) });
  }
  await context.close();
} finally {
  rmSync(dir, { recursive: true, force: true });
}
server.close();

const answer = { chrome: (options.executablePath.match(/\d+\.\d+\.\d+\.\d+/) || ['unpinned'])[0], cases };
const text = JSON.stringify(answer, null, 1) + '\n';
if (write) writeFileSync(OUT, text);
process.stdout.write(text);
if (!write && existsSync(OUT) && JSON.stringify(JSON.parse(readFileSync(OUT, 'utf8')).cases) !== JSON.stringify(cases)) process.exit(1);
