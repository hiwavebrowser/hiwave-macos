// STR-4: fetch and XMLHttpRequest inside a dedicated worker, in the pinned Chrome (CfT 148).
// Serves the page, the worker and a few resources on loopback; prints what the worker saw.
import puppeteer from "puppeteer-core";
import http from "http";
import fs from "fs";
const [exe, casesOut, out] = process.argv.slice(2);
const WORKER = `
var log = {};
log.types = [typeof fetch, typeof Response, typeof Headers, typeof Request, typeof XMLHttpRequest].join();
function done() { postMessage(log); }
fetch('/data.txt').then(function (r) {
  log.text = [r.status, r.ok, r.statusText, r.headers.get('content-type'), r.url.split('/').pop(), r.redirected, r.type].join('|');
  return r.text();
}).then(function (t) {
  log.body = t;
  return fetch('/data.json');
}).then(function (r) { return r.json(); }).then(function (j) {
  log.json = JSON.stringify(j);
  return fetch('/missing');
}).then(function (r) {
  log.missing = [r.status, r.ok].join();
  return r.text();
}).then(function (t) {
  log.missingBody = t;
  return fetch('/bytes.bin').then(function (r) { return r.arrayBuffer(); });
}).then(function (ab) {
  log.bytes = Array.from(new Uint8Array(ab)).join();
  return fetch('/echo', { method: 'POST', headers: { 'X-Test': 'abc', 'Content-Type': 'text/plain' }, body: 'posted' }).then(function (r) { return r.text(); });
}).then(function (t) {
  log.echo = t;
  return fetch('http://127.0.0.1:1/never').then(function () { log.netErr = 'resolved'; }, function (e) { log.netErr = e.name; });
}).then(function () {
  return new Promise(function (resolve) {
    var x = new XMLHttpRequest();
    x.open('GET', '/data.txt');
    x.onload = function () { log.xhr = [x.status, x.responseText, x.getResponseHeader('content-type')].join('|'); resolve(); };
    x.onerror = function () { log.xhr = 'error'; resolve(); };
    x.send();
  });
}).then(function () {
  var c = new AbortController();
  var p = fetch('/slow', { signal: c.signal });
  c.abort();
  return p.then(function () { log.abort = 'resolved'; }, function (e) { log.abort = e.name; });
}).then(done, function (e) { log.fatal = String(e && e.name) + ':' + String(e && e.message); done(); });
`;
const PAGE = `<!doctype html><meta charset=utf-8><body><script>
var w = new Worker('/w.js'), res = null;
w.onmessage = function (e) { res = e.data; window.__out = JSON.stringify(res); };
w.onerror = function (e) { window.__out = JSON.stringify({ workerError: e.message }); };
</script>`;
fs.writeFileSync(casesOut, JSON.stringify({ WORKER }, null, 1));
let echoed = null;
const srv = http.createServer((q, r) => {
  if (q.url === "/w.js") { r.setHeader("content-type", "text/javascript"); r.end(WORKER); }
  else if (q.url === "/data.txt") { r.setHeader("content-type", "text/plain"); r.end("hello worker"); }
  else if (q.url === "/data.json") { r.setHeader("content-type", "application/json"); r.end('{"a":[1,2],"b":"x"}'); }
  else if (q.url === "/bytes.bin") { r.setHeader("content-type", "application/octet-stream"); r.end(Buffer.from([0, 1, 2, 253, 254, 255])); }
  else if (q.url === "/echo") { let b = ""; q.on("data", d => b += d); q.on("end", () => { r.setHeader("content-type", "text/plain"); r.end(q.method + ":" + b + ":" + q.headers["x-test"]); }); }
  else if (q.url === "/slow") { setTimeout(() => r.end("late"), 2000); }
  else if (q.url === "/") { r.setHeader("content-type", "text/html"); r.end(PAGE); }
  else { r.statusCode = 404; r.setHeader("content-type", "text/plain"); r.end("no such file"); }
}).listen(0, "127.0.0.1");
await new Promise(r => srv.on("listening", r));
const b = await puppeteer.launch({ executablePath: exe, headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.goto(`http://127.0.0.1:${srv.address().port}/`);
await p.waitForFunction("window.__out", { timeout: 15000 });
fs.writeFileSync(out, JSON.stringify(JSON.parse(await p.evaluate("window.__out")), null, 1));
console.log(await b.version());
await b.close(); srv.close();
