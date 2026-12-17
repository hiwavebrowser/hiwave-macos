import puppeteer from "puppeteer-core";
import fs from "fs";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const a = JSON.parse(fs.readFileSync("fd.json","utf8")).cases, c = JSON.parse(fs.readFileSync("fd2.json","utf8")).cases;
const cases = [];
for (const x of a) cases.push({ name: x.name, html: x.html, sub: false });
for (const x of c) {
  if (x.name.startsWith("dir")) cases.push({ name: x.name, html: x.html, sub: false });
  else if (x.html.includes("id=s")) cases.push({ name: x.name, html: x.html, sub: true });
}
const PAGE = "<!doctype html><meta charset=utf-8><body><input id=outside form=f12 name=out value=O><form id=other><button id=ob name=ob>o</button></form></body>";
const out = [];
for (const k of cases) {
  const p = await b.newPage();
  await p.setRequestInterception(true);
  let hit = null;
  p.on("request", r => { if (r.url().startsWith("http://x.test/go")) { hit = r.url(); r.abort(); } else if (r.url().startsWith("http://x.test/")) { r.respond({ status: 200, contentType: "text/html; charset=utf-8", body: PAGE }); } else r.continue(); });
  await p.goto("http://x.test/");
  const err = await p.evaluate((html, sub) => {
    var f = document.createElement("form"); f.id = "f12"; f.method = "get"; f.noValidate = true; f.action = "http://x.test/go"; f.innerHTML = html; document.body.appendChild(f);
    try { var s = sub ? document.getElementById("s") : undefined; f.requestSubmit(s); return ""; } catch (e) { return "THREW " + e.name; }
  }, k.html, k.sub);
  await new Promise(r => setTimeout(r, 150));
  out.push({ name: k.name, html: k.html, sub: k.sub, value: err || (hit ? new URL(hit).search.slice(1) : "NO NAVIGATION") });
  await p.close();
}
console.log(JSON.stringify({ chrome: await b.version(), page: PAGE, cases: out }, null, 1));
await b.close();
