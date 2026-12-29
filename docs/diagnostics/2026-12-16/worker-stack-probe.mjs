import puppeteer from "puppeteer-core";
import http from "http";
const files = {
 "/c.js": "function f(){return f()+1} try{f()}catch(e){postMessage(e.name+'|'+(e instanceof RangeError)+'|'+e.message)}",
 "/u.js": "function f(){return f()+1} f()",
 "/t.js": "var o={}; o.toString=function(){return String(o)}; try{String(o)}catch(e){postMessage(e.name)}",
};
const srv = http.createServer((q, s) => { if (q.url === "/") { s.setHeader("content-type","text/html"); s.end("<!doctype html><title>t</title>"); } else if (files[q.url]) { s.setHeader("content-type","text/javascript"); s.end(files[q.url]); } else { s.statusCode=404; s.end(); } }).listen(0);
const port = srv.address().port;
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.goto("http://127.0.0.1:"+port+"/");
const r = await p.evaluate(() => new Promise(res => {
  const out = {};
  const w1 = new Worker("/c.js"); w1.onmessage = e => { out.caught = e.data; };
  const w2 = new Worker("/u.js"); w2.onerror = e => { out.uncaught = [e.message, e.defaultPrevented, typeof e.lineno]; e.preventDefault(); };
  const w3 = new Worker("/t.js"); w3.onmessage = e => { out.viaToString = e.data; };
  setTimeout(() => res(out), 3000);
}));
console.log(await b.version(), JSON.stringify(r)); await b.close(); srv.close();
