import puppeteer from "puppeteer-core";
import fs from "fs";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const a = JSON.parse(fs.readFileSync("fd.json","utf8")).cases, c = JSON.parse(fs.readFileSync("fd2.json","utf8")).cases;
const cases = [];
const R = (attrs) => "<input type=range name=r " + attrs + ">";
const extra = {
 range05: R("min=0 max=5"), range110: R("min=1 max=10"), range01any: R("min=0 max=1 step=any"), range01s03: R("min=0 max=1 step=0.3"),
 rangeOver: R("min=0 max=5 value=9"), rangeUnder: R("min=2 max=5 value=-4"), rangeBad: R("min=0 max=10 value=abc"), rangeFrac: R("min=0 max=10 value=2.5"),
 rangeStep3: R("min=0 max=10 step=3 value=5"), rangeStep3Def: R("min=0 max=10 step=3"), rangeInverted: R("min=10 max=0"), rangeNegative: R("min=-5 max=4"),
 rangeAnyVal: R("min=0 max=10 step=any value=2.345"), rangeHalf: R("min=0 max=1 step=0.5"), rangeOdd: R("min=0 max=7"), rangeBigStep: R("min=0 max=100 step=30"),
 colorUpper: "<input type=color name=c value=#ABCDEF>", colorNamed: "<input type=color name=c value=red>", colorShort: "<input type=color name=c value=#abc>", colorMixed: "<input type=color name=c value=#AbC123>",
 dirAutoAncestor: "<div dir=auto><input name=a value=x dirname=a.dir></div>", dirAutoAncestorRtl: "<div dir=auto>\u05d0<input name=a value=x dirname=a.dir></div>", dirAutoAncestorValue: "<div dir=auto><input name=a value=\u05d0 dirname=a.dir></div>",
 dirAutoTextareaEmpty: "<textarea name=t dirname=t.dir dir=auto></textarea>", dirAutoNeutral: "<input name=a value=123 dirname=a.dir dir=auto>",
};
for (const [k, html] of Object.entries(extra)) cases.push({ name: k, html: html.replace(/\\u05d0/g, "\u05d0"), sub: false });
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
