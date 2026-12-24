import puppeteer from "puppeteer-core";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent("<!doctype html><body><input id=outside form=f12 name=out value=O></body>");
const R = (attrs) => "<input type=range name=r " + attrs + ">";
const forms = {
 range05: R("min=0 max=5"), range110: R("min=1 max=10"), range01any: R("min=0 max=1 step=any"), range01s03: R("min=0 max=1 step=0.3"),
 rangeOver: R("min=0 max=5 value=9"), rangeUnder: R("min=2 max=5 value=-4"), rangeBad: R("min=0 max=10 value=abc"), rangeFrac: R("min=0 max=10 value=2.5"),
 rangeStep3: R("min=0 max=10 step=3 value=5"), rangeStep3Def: R("min=0 max=10 step=3"), rangeInverted: R("min=10 max=0"), rangeNegative: R("min=-5 max=4"),
 rangeAnyVal: R("min=0 max=10 step=any value=2.345"), rangeHalf: R("min=0 max=1 step=0.5"), rangeOdd: R("min=0 max=7"), rangeBigStep: R("min=0 max=100 step=30"),
 colorUpper: "<input type=color name=c value=#ABCDEF>", colorNamed: "<input type=color name=c value=red>", colorShort: "<input type=color name=c value=#abc>", colorMixed: "<input type=color name=c value=#AbC123>",
 dirAutoAncestor: "<div dir=auto><input name=a value=x dirname=a.dir></div>", dirAutoAncestorRtl: "<div dir=auto>\u05d0<input name=a value=x dirname=a.dir></div>", dirAutoAncestorValue: "<div dir=auto><input name=a value=\u05d0 dirname=a.dir></div>",
 dirAutoTextareaEmpty: "<textarea name=t dirname=t.dir dir=auto></textarea>", dirAutoNeutral: "<input name=a value=123 dirname=a.dir dir=auto>",
};
const out = [];
for (const [k, html0] of Object.entries(forms)) { const html = html0.replace(/\\u05d0/g, '\u05d0');
  const src = "(function(){var f=document.createElement('form');f.id='f12';f.innerHTML=" + JSON.stringify(html) + ";document.body.appendChild(f);var r=Array.from(new FormData(f)).map(function(e){var v=e[1];return e[0]+'='+(typeof v==='string'?JSON.stringify(v):'File('+JSON.stringify(v.name)+','+v.size+','+v.type+')')}).join(';');f.remove();return r})()";
  let v; try { v = String(await p.evaluate(src)); } catch (e) { v = "THREW " + e.message.slice(0, 80); }
  out.push({ name: k, html, value: v });
}
console.log(JSON.stringify({ chrome: await b.version(), cases: out }, null, 1));
await b.close();
