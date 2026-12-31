// node record.mjs <chrome.sh>: writes cft148.txt, which crates/sg-store/tests/implicit_calls.rs reads: after the first line four
// for each case, its name, lines 2 and 4 of its script, and the frames of its Error as "function line:column".
import http from 'node:http';
import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { cases, script } from './cases.mjs';

const seen = {};
let browser;
const page = `<!doctype html><body><script>
var heard, all = {};
addEventListener('error', function (e) { heard = e.error.stack; e.preventDefault(); });
addEventListener('unhandledrejection', function (e) { heard = e.reason.stack; e.preventDefault(); });
(async function () {
  for (var i = 0; i < ${cases.length}; i++) {
    heard = null;
    var f = document.createElement('iframe');
    f.src = '/frame/' + i;
    await new Promise(function (r) { f.onload = r; document.body.append(f); });
    await new Promise(function (r) { setTimeout(r, 20); });
    all[i] = f.contentWindow.heard;
  }
  await fetch('/done', { method: 'POST', body: JSON.stringify({ ua: (await navigator.userAgentData.getHighEntropyValues(['uaFullVersion'])).uaFullVersion, all: all }) });
})();
</script>`;
const frame = (i) => `<!doctype html><body><script>
var heard = null;
addEventListener('error', function (e) { heard = e.error.stack; e.preventDefault(); });
addEventListener('unhandledrejection', function (e) { heard = e.reason.stack; e.preventDefault(); });
</script><script src="/s${i}.js"></script>`;
const server = http.createServer((request, response) => {
  const url = request.url;
  if (url === '/done') {
    let body = '';
    request.on('data', (d) => (body += d)).on('end', () => {
      response.end();
      const { ua, all } = JSON.parse(body);
      cases.forEach(([name], i) => {
        const lines = (all[i] || '').split('\n').slice(1).map((l) => l.trim().replace(/^at /, ''));
        seen[name] = lines.map((l) => l.replace(/\(?http:\/\/[^/]*\/s\d+\.js:(\d+:\d+)\)?/, '$1'));
      });
      const text = cases.map(([name, declared, does]) => [name, declared, does, seen[name].join(' | ')].join('\n') + '\n');
      writeFileSync(new URL('./cft148.txt', import.meta.url), `Chrome ${ua}\n${text.join('')}`);
      browser.kill('SIGTERM');
      server.close();
      server.closeAllConnections();
    });
    return;
  }
  const js = /^\/s(\d+)\.js$/.exec(url);
  response.setHeader('content-type', js ? 'text/javascript' : 'text/html');
  response.end(js ? script(cases[js[1]][1], cases[js[1]][2]) : url === '/' ? page : url.startsWith('/frame/') ? frame(url.slice(7)) : '');
});
server.listen(0, '127.0.0.1', () => {
  browser = spawn(process.argv[2], ['--headless=new', '--use-mock-keychain', '--password-store=basic', `http://127.0.0.1:${server.address().port}/`], { stdio: 'ignore' });
});
