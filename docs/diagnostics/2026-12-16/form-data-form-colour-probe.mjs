import puppeteer from "puppeteer-core";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent("<!doctype html><body><input id=outside form=f12 name=out value=O></body>");
const R = (attrs) => "<input type=range name=r " + attrs + ">";
const forms = {
 colorRgb: "<input type=color name=c value='rgb(1,2,3)'>",
 colorTransparent: "<input type=color name=c value=transparent>",
 colorRebecca: "<input type=color name=c value=RebeccaPurple>",
 colorBad: "<input type=color name=c value=notacolour>",
 colorHsl: "<input type=color name=c value='hsl(120,100%,25%)'>"
};
const out = [];
for (const [k, html0] of Object.entries(forms)) { const html = html0.replace(/\\u05d0/g, '\u05d0');
  const src = "(function(){var f=document.createElement('form');f.id='f12';f.innerHTML=" + JSON.stringify(html) + ";document.body.appendChild(f);var r=Array.from(new FormData(f)).map(function(e){var v=e[1];return e[0]+'='+(typeof v==='string'?JSON.stringify(v):'File('+JSON.stringify(v.name)+','+v.size+','+v.type+')')}).join(';');f.remove();return r})()";
  let v; try { v = String(await p.evaluate(src)); } catch (e) { v = "THREW " + e.message.slice(0, 80); }
  out.push({ name: k, html, value: v });
}
console.log(JSON.stringify({ chrome: await b.version(), cases: out }, null, 1));
await b.close();
