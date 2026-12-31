// node record.mjs <chrome.sh>: writes cft148.txt, what cases.js says in Chrome. crates/rustkit-bindings/tests/dom_exception.rs reads it.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';

const page = `<!doctype html><body><script src="cases.js"></script><script>
navigator.userAgentData.getHighEntropyValues(['uaFullVersion']).then(function (ua) {
  fetch('/done', { method: 'POST', body: 'Chrome ' + ua.uaFullVersion + '\\n' + lines });
});
</script>`;
let browser;
const server = http.createServer((request, response) => {
  if (request.url === '/done') {
    let body = '';
    request.on('data', (d) => (body += d)).on('end', () => {
      writeFileSync(new URL('./cft148.txt', import.meta.url), body.replace(/http:\/\/[^/]*\//g, '') + '\n');
      response.end();
      browser.kill('SIGTERM');
      server.close();
      server.closeAllConnections();
    });
    return;
  }
  const js = request.url === '/cases.js';
  response.setHeader('content-type', js ? 'text/javascript' : 'text/html');
  response.end(js ? readFileSync(new URL('./cases.js', import.meta.url)) : request.url === '/' ? page : '');
});
server.listen(0, '127.0.0.1', () => {
  browser = spawn(process.argv[2], ['--headless=new', '--use-mock-keychain', '--password-store=basic', `http://127.0.0.1:${server.address().port}/`], { stdio: 'ignore' });
});
