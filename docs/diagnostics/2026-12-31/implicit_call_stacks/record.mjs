// node record.mjs <chrome.sh>: writes cft148.txt, which crates/sg-store/tests/implicit_calls.rs reads: after the first line four
// for each case, its name, lines 2 and 4 of its script, and the frames of its Error as "function line:column". own148.txt: the
// same for the errors that the engine makes itself. And
// pairs148.json: for two scripts each, the frames as "function script line:column", the scripts being 1 and 2.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { cases, own, pairs, script } from './cases.mjs';

const scripts = [...[...cases, ...own].map(([, declared, does]) => [script(declared, does)]), ...pairs.map(([, first, second]) => [first, second])];
const seen = {};
let browser;
const place = /\(?http:\/\/[^/]*\/s\d+\.(\d)\.js:(\d+:\d+)\)?/;
const page = `<!doctype html><body><script>
var heard, all = {};
addEventListener('error', function (e) { heard = e.error.stack; e.preventDefault(); });
addEventListener('unhandledrejection', function (e) { heard = e.reason.stack; e.preventDefault(); });
(async function () {
  for (var i = 0; i < ${scripts.length}; i++) {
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
</script>${scripts[i].map((_, k) => `<script src="/s${i}.${k + 1}.js"></script>`).join('')}`;
const server = http.createServer((request, response) => {
  const url = request.url;
  if (url === '/done') {
    let body = '';
    request.on('data', (d) => (body += d)).on('end', () => {
      response.end();
      const { ua, all } = JSON.parse(body);
      [...cases, ...own].forEach(([name], i) => {
        const lines = (all[i] || '').split('\n').slice(1).map((l) => l.trim().replace(/^at /, ''));
        seen[name] = lines.map((l) => l.replace(place, '$2'));
      });
      const two = pairs.map(([name, first, second], i) => {
        const lines = (all[cases.length + own.length + i] || '').split('\n').slice(1).map((l) => l.trim().replace(/^at /, ''));
        return { name, first, second, frames: lines.map((l) => l.replace(place, '$1 $2')) };
      });
      writeFileSync(new URL('./pairs148.json', import.meta.url), JSON.stringify({ chrome: ua, pairs: two }, null, 1) + '\n');
      for (const [file, list] of [['./cft148.txt', cases], ['./own148.txt', own]]) {
        const text = list.map(([name, declared, does]) => [name, declared, does, seen[name].join(' | ')].join('\n') + '\n');
        writeFileSync(new URL(file, import.meta.url), `Chrome ${ua}\n${text.join('')}`);
      }
      browser.kill('SIGTERM');
      server.close();
      server.closeAllConnections();
    });
    return;
  }
  const js = /^\/s(\d+)\.(\d)\.js$/.exec(url);
  response.setHeader('content-type', js ? 'text/javascript' : 'text/html');
  response.end(js ? scripts[js[1]][js[2] - 1] : url === '/' ? page : url.startsWith('/frame/') ? frame(url.slice(7)) : '');
});
server.listen(0, '127.0.0.1', () => {
  browser = spawn(process.argv[2], ['--headless=new', '--use-mock-keychain', '--password-store=basic', `http://127.0.0.1:${server.address().port}/`], { stdio: 'ignore' });
});
