// What Chrome does with history.back(), forward() and go() across documents:
// which entry is shown, what the page reads there, which events fire, and what
// is requested. Each case of history_steps_cases.json is a list of steps run in
// a fresh tab:
//   "goto:<path>"   the browser opens the page, as a typed address does
//   "click:<id>"    a real click (it counts as the user using the page)
//   "type:<path>"   the same, and the next step does not wait for the page
//   "back:"         the browser goes back, and the next step does not wait
//   "eval:<js>"     script in the page, with no user behind it
//   "frame:<js>"    script in the page's first frame, the same way
//   "wait:<ms>"     a longer wait than the one after every step
// `pages` puts script into a page; `no_store` has the server forbid keeping pages, so that a step back asks again.
// <path> starting with "//other" is the same server under another site.
//
// The answer after the last step is
//   at=<path> len=<history.length> state=<JSON> [y=<scrollY>] [text=<the input's value>] [frame=<path>]
//   events=<what the pages heard, oldest first: page:event> requests=<path[kind,site]...>
//
//   PARITY_CHROME_PATH=<pinned Chrome for Testing> node history_steps_log.mjs history_steps_cases.json [--write] [--bfcache] [--only <text in the name>]
//
// Without --write a difference from the recorded answer exits 1. Pages are not
// kept alive for Back (no back/forward cache) unless --bfcache is given: that
// answer is recorded beside the first.
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
import { chromium } from 'playwright';
import { getDeterministicLaunchOptions } from './deterministic.mjs';

const path = process.argv[2];
const write = process.argv.includes('--write');
const bfcache = process.argv.includes('--bfcache');
const only = process.argv.includes('--only') ? process.argv[process.argv.indexOf('--only') + 1] : '';
const field = bfcache ? 'chrome_bfcache' : 'chrome';
const doc = JSON.parse(readFileSync(path, 'utf8'));

let requests = [], events = [];
// Every page: links to a..d, a tall body, an input, and a log of what it heard.
// The page's own script comes from the case (`pages`), run where it says.
const page = (name, script) => `<!doctype html><title>${name}</title>
<script>
var NAME=${JSON.stringify(name)};
function say(what){navigator.sendBeacon('/say',NAME+':'+what);}
addEventListener('popstate',function(e){say('popstate='+JSON.stringify(e.state)+'@'+location.pathname.slice(1)+location.hash);});
addEventListener('hashchange',function(){say('hashchange');});
addEventListener('pageshow',function(e){say('pageshow'+(e.persisted?'(kept)':''));});
</script>
<a id=a href=/a>a</a> <a id=b href=/b>b</a> <a id=c href=/c>c</a> <a id=d href=/d>d</a> <a id=slow href=/slow>slow</a>
<a id=hash href=#h>hash</a> <button id=use>use</button><input id=t>
${script || ''}
<div style="height:5000px"></div><p id=h>h</p>`;

const server = createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/say') {
    let sent = '';
    req.on('data', d => { sent += d; });
    req.on('end', () => { events.push(sent); res.writeHead(204); res.end(); });
    return;
  }
  if (u.pathname === '/favicon.ico') { res.writeHead(404); res.end(); return; }
  const h = req.headers;
  const notes = [h['sec-fetch-dest'] === 'iframe' ? 'frame' : '', h['sec-fetch-site'], h['sec-fetch-user'] ? 'user' : '',
    h['cache-control'] ? h['cache-control'] : '', h.referer ? 'ref=' + h.referer.replace(/^http:\/\/127[^/]*/, '').replace(/^http:\/\/localhost[^/]*/, '//other') : '',
    h.cookie ? h.cookie : ''].filter(Boolean);
  requests.push((req.method === 'POST' ? 'POST ' : '') + u.pathname + '[' + notes.join(',') + ']');
  const name = u.pathname.slice(1);
  if (name === 'moved') { res.writeHead(302, { location: '/d' }); res.end(); return; }
  const answer = () => {
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8', 'cache-control': current.no_store ? 'no-store' : 'no-cache',
      'set-cookie': ['strict=1; SameSite=Strict', 'lax=1; SameSite=Lax'] });
    res.end(page(name, current.pages?.[name]));
  };
  if (name === 'slow') setTimeout(answer, 1500); else answer();
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
const port = server.address().port;
const full = p => p.startsWith('//other') ? `http://localhost:${port}${p.slice(7)}` : `http://127.0.0.1:${port}${p}`;

const options = getDeterministicLaunchOptions({ requirePinned: true });
const browser = await chromium.launch({ ...options, headless: true,
  ignoreDefaultArgs: bfcache ? ['--disable-back-forward-cache'] : [] });
let current, bad = 0;
for (const c of doc.cases) {
  if ((bfcache && !c.bfcache) || !c.name.includes(only)) continue;
  current = c; requests = []; events = [];
  const context = await browser.newContext({ viewport: { width: 800, height: 600 } });
  const tab = await context.newPage();
  for (const step of c.steps) {
    const at = step.indexOf(':'), kind = step.slice(0, at), what = step.slice(at + 1);
    if (kind === 'goto') await tab.goto(full(what), { waitUntil: 'load' }).catch(() => {});
    else if (kind === 'type') tab.goto(full(what)).catch(() => {});
    else if (kind === 'back') tab.goBack().catch(() => {});
    else if (kind === 'click') await tab.click('#' + what, { noWaitAfter: true });
    // Playwright's own evaluate() counts as the user acting on the page.
    else if (kind === 'eval') await (await context.newCDPSession(tab)).send('Runtime.evaluate', { expression: what, userGesture: false }).catch(() => {});
    else if (kind === 'frame') await tab.frames()[1].evaluate(what).catch(() => {});
    await tab.waitForTimeout(kind === 'wait' ? Number(what) : 350);
  }
  await tab.waitForTimeout(400);
  const seen = await tab.evaluate(() => ({ len: history.length, state: history.state, y: Math.round(scrollY),
    text: document.getElementById('t')?.value ?? '', frame: frames.length ? frames[0].location.pathname + frames[0].location.hash : '' })).catch(e => ({ error: e.message }));
  const u = new URL(tab.url());
  const where = u.protocol === 'http:' ? (u.hostname === 'localhost' ? '//other' : '') + u.pathname + u.search + u.hash : tab.url();
  const got = `at=${where} len=${seen.len} state=${JSON.stringify(seen.state)}` + (seen.y ? ` y=${seen.y}` : '') +
    (seen.text ? ` text=${seen.text}` : '') + (seen.frame ? ` frame=${seen.frame}` : '') +
    ` events=${events.join(' ')} requests=${requests.join(' ')}`;
  await context.close();
  if (write) c[field] = got;
  else if (got !== c[field]) { bad++; console.log(`DIFF ${c.name}: was ${c[field]}`); }
  console.log(c.name + '\n    ' + got);
}
if (write) {
  doc.chrome_version = 'Chrome for Testing ' + browser.version();
  writeFileSync(path, JSON.stringify(doc, null, 1) + '\n');
}
await browser.close();
server.close();
process.exit(bad ? 1 : 0);
