import puppeteer from "puppeteer-core";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent("<!doctype html><html><head><title>t</title></head><body><p id=a>x</p><p name=n>y</p></body></html>");
const cases = {
 typeofAll: "typeof document.all",
 falsy: "String(!document.all)",
 eqUndefined: "String(document.all === undefined)",
 looseNull: "String(document.all == null)",
 looseUndef: "String(document.all == undefined)",
 strictNull: "String(document.all === null)",
 sameObject: "String(document.all === document.all)",
 length: "String(document.all.length)",
 item0: "document.all.item(0).tagName",
 namedItem: "document.all.namedItem('a').id",
 tag: "Object.prototype.toString.call(document.all)",
 ctorName: "document.all.constructor.name",
 hasProto: "String(Object.getPrototypeOf(document.all) === HTMLAllCollection.prototype)",
 viaIf: "document.all ? 'truthy' : 'falsy'",
 orFallback: "String(undefined || document.all === undefined)",
 resinShape: "String((function(d){return d||d===document.all})(undefined))",
 nullish: "String(document.all ?? 'fb')",
 qMark: "String(document.all?.length)",
 iter: "String([...document.all].length)",
 live: "(function(){var n=document.all.length; document.body.appendChild(document.createElement('i')); return String(document.all.length-n)})()",
 inOp: "String('length' in document.all)",
 hasOwnAll: "String(Object.getOwnPropertyNames(Document.prototype).includes('all'))",
 allDesc: "(function(){var d=Object.getOwnPropertyDescriptor(Document.prototype,'all'); return String(typeof d.get)+String(d.set)+String(d.enumerable)})()",
 index: "document.all[0].tagName",
 byNameProp: "document.all.a.id",
 call0: "document.all(0).tagName",
 callStr: "document.all('a').id",
 htmlAllCtor: "typeof HTMLAllCollection",
 illegalNew: "(function(){try{new HTMLAllCollection()}catch(e){return e.name}})()",
 jsonStr: "String(JSON.stringify(document.all))",
 strOf: "String(document.all)",
};
const out = {};
for (const [k, src] of Object.entries(cases)) { try { out[k] = String(await p.evaluate(src)); } catch (e) { out[k] = "THREW " + e.message.slice(0,50); } }
const ver = await b.version(); const rows = Object.keys(cases).map(k => ({name: k, src: cases[k], value: out[k]})); console.log(JSON.stringify({chrome: ver, page: "<!doctype html><html><head><title>t</title></head><body><p id=a>x</p><p name=n>y</p></body></html>", cases: rows}, null, 1)); await b.close();
