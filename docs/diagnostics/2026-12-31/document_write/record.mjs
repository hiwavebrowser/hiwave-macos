// node record.mjs <chrome>: loads every case as a page of its own and keeps what it logged and its tree.
import http from 'node:http'; import { spawn } from 'node:child_process'; import { writeFileSync } from 'node:fs';
import { cases, files, page, file } from './cases.mjs';
const out = []; const asked = []; let t0 = Date.now(), end;
const first = (n, own) => `<!doctype html><script>var L = []; function log(x) { L.push(String(x)) }
var sent = false; function done() { if (sent) return; sent = true; const h = document.documentElement; const tree = (h ? h.outerHTML : '').replace(new RegExp('^[^]*?<!--st' + 'art-->'), '…'); fetch('/r/${n}', { method: 'POST', body: JSON.stringify({ log: L, tree }) }).then(() => location.replace('/c/${n + 1}')) }
${own ? '' : "addEventListener('load', () => setTimeout(done, 100))"}</script><!--start-->`;
const server = http.createServer((q, r) => {
  const u = new URL(q.url, 'http://x'); const m = /^\/(c|r)\/(\d+)/.exec(u.pathname);
  const send = (t, b, s = 200) => { r.writeHead(s, { 'content-type': t, 'cache-control': 'no-store' }); r.end(b); };
  if (m && m[1] === 'c') { const n = +m[2]; if (n >= cases.length) { send('text/html', 'end'); return end(); } t0 = Date.now(); asked.length = 0;
    if (cases[n][1] === null) return send('application/xhtml+xml', `<html xmlns="http://www.w3.org/1999/xhtml"><body><script>var L=[]; for (const m of ['write','writeln','open','close']) { try { document[m]('a'); L.push(m) } catch (e) { L.push(e.name + ': ' + e.message) } } fetch('/r/${n}', { method: 'POST', body: JSON.stringify({ log: L, tree: '' }) }).then(() => location.replace('/c/${n + 1}'))</script></body></html>`);
    return send('text/html; charset=utf-8', page(cases[n][1], first(n, /setTimeout\(done/.test(cases[n][1])))); }
  if (m) { let b = ''; q.on('data', (d) => b += d); q.on('end', () => { const g = JSON.parse(b); out.push({ name: cases[+m[2]][0], page: cases[+m[2]][1] && page(cases[+m[2]][1], ''), log: g.log, tree: g.tree, asked: asked.map(([p, t]) => p) }); send('text/plain', 'ok'); }); return; }
  const name = u.pathname.split('/').pop(); if (name !== 'favicon.ico') asked.push([u.pathname + u.search, Date.now() - t0]);
  const wait = +u.search.slice(1) || 0;
  setTimeout(() => { if (name === 's.css') send('text/css', '#w{color:rgb(4,5,6)}'); else if (files[name]) send('text/javascript', file(name)); else send('text/plain', '', 404); }, wait);
}).listen(0, '127.0.0.1', async () => {
  const url = `http://127.0.0.1:${server.address().port}/c/0`;
  const chrome = spawn(process.argv[2], ['--headless=new', '--use-mock-keychain', '--password-store=basic', '--enable-logging=stderr', '--v=0', url], { stdio: ['ignore', 'ignore', 'pipe'] });
  const console_ = []; chrome.stderr.on('data', (d) => { for (const l of String(d).split('\n')) { const m = /CONSOLE[^\]]*\] "(.*)", source: (\S*)/.exec(l); if (m) console_.push([out.length, m[1]]); } });
  const cap = setTimeout(() => { console.log('stopped at case', out.length, cases[out.length]?.[0]); end(); }, 60000);
  await new Promise((r) => { end = r; }); clearTimeout(cap);
  for (const [n, text] of console_) if (out[n]) (out[n].console ??= []).push(text);
  writeFileSync(new URL('cft148.json', import.meta.url), JSON.stringify({ browser: 'Chrome for Testing 148.0.7778.216', files: Object.fromEntries(Object.keys(files).map((n) => [n, file(n)])), pages: out }, null, 1) + '\n'); chrome.kill(); server.close(); server.closeAllConnections(); setTimeout(() => process.exit(0), 1500);
});
