// Chrome side of web_trusted_types_tests.rs: node trusted-types-probe.mjs OUT.json, with puppeteer-core
// and CHROME_148 set to Chrome for Testing 148.0.7778.216.
import puppeteer from "puppeteer-core";
import fs from "fs";
const cases = [
 ["typeof factory", "typeof trustedTypes"],
 ["factory tag", "Object.prototype.toString.call(trustedTypes)"],
 ["ctor names", "[typeof TrustedTypePolicyFactory, typeof TrustedTypePolicy, typeof TrustedHTML, typeof TrustedScript, typeof TrustedScriptURL].join()"],
 ["factory proto keys", "Object.getOwnPropertyNames(TrustedTypePolicyFactory.prototype).sort().join()"],
 ["policy proto keys", "Object.getOwnPropertyNames(TrustedTypePolicy.prototype).sort().join()"],
 ["html proto keys", "Object.getOwnPropertyNames(TrustedHTML.prototype).sort().join()"],
 ["script url proto keys", "Object.getOwnPropertyNames(TrustedScriptURL.prototype).sort().join()"],
 ["createHTML", "var p = trustedTypes.createPolicy('p1', {createHTML: s => s + '!'}); var h = p.createHTML('x'); [p.name, String(h), h instanceof TrustedHTML, trustedTypes.isHTML(h), trustedTypes.isHTML('x'), trustedTypes.isScript(h), JSON.stringify(h), Object.prototype.toString.call(h), Object.prototype.toString.call(p)].join('|')"],
 ["missing creator", "var p = trustedTypes.createPolicy('p2', {createHTML: s => s}); try { p.createScript('x'); 'no throw' } catch (e) { e.name }"],
 ["no options", "var p = trustedTypes.createPolicy('p3'); try { p.createHTML('x'); 'no throw' } catch (e) { e.name }"],
 ["dup name", "trustedTypes.createPolicy('dup', {}); try { trustedTypes.createPolicy('dup', {}); 'no throw' } catch (e) { e.name }"],
 ["default policy", "var before = trustedTypes.defaultPolicy; var d = trustedTypes.createPolicy('default', {createHTML: s => s}); [before, d.name, trustedTypes.defaultPolicy === d].join('|')"],
 ["default twice", "try { trustedTypes.createPolicy('default', {}); } catch (e) {} try { trustedTypes.createPolicy('default', {}); 'no throw' } catch (e) { e.name }"],
 ["empty", "[JSON.stringify(String(trustedTypes.emptyHTML)), trustedTypes.isHTML(trustedTypes.emptyHTML), trustedTypes.isScript(trustedTypes.emptyScript), String(trustedTypes.emptyScript)].join('|')"],
 ["attr types", "[trustedTypes.getAttributeType('script','src'), trustedTypes.getAttributeType('img','src'), trustedTypes.getAttributeType('iframe','srcdoc'), trustedTypes.getAttributeType('div','onclick')].join('|')"],
 ["prop types", "[trustedTypes.getPropertyType('div','innerHTML'), trustedTypes.getPropertyType('div','outerHTML'), trustedTypes.getPropertyType('script','text'), trustedTypes.getPropertyType('script','src'), trustedTypes.getPropertyType('div','id')].join('|')"],
 ["illegal ctor", "try { new TrustedHTML(); 'no throw' } catch (e) { e.name + ':' + e.message }"],
 ["extra args", "var seen; var p = trustedTypes.createPolicy('p4', {createHTML: function() { seen = [].slice.call(arguments).join(','); return 'r' }}); p.createHTML('a', 1, 2); seen"],
 ["callback throws", "var p = trustedTypes.createPolicy('p5', {createHTML: () => { throw new RangeError('boom') }}); try { p.createHTML('a') } catch (e) { e.name }"],
 ["callback returns null", "var p = trustedTypes.createPolicy('p6', {createHTML: () => null}); String(p.createHTML('a')) + '|' + typeof p.createHTML('a')"],
 ["callback returns number", "var p = trustedTypes.createPolicy('p7', {createHTML: () => 5}); String(p.createHTML('a'))"],
 ["bad option", "try { trustedTypes.createPolicy('p8', {createHTML: 1}); 'no throw' } catch (e) { e.name }"],
 ["innerHTML trusted", "var p = trustedTypes.createPolicy('p9', {createHTML: s => '<b>' + s + '</b>'}); var d = document.createElement('div'); d.innerHTML = p.createHTML('q'); d.innerHTML"],
 ["innerHTML object", "var d = document.createElement('div'); d.innerHTML = {toString() { return '<i>o</i>' }}; d.innerHTML"],
 ["script text", "var p = trustedTypes.createPolicy('p10', {createScript: s => s}); var s = document.createElement('script'); s.text = p.createScript('window.__ran = 1'); document.head.appendChild(s); String(window.__ran)"],
 ["name types", "[typeof trustedTypes.createPolicy('n1', {}).name, trustedTypes.createPolicy('', {}).name === ''].join()"],
 ["policy frozen", "var p = trustedTypes.createPolicy('fz', {createHTML: s => s}); [Object.isFrozen(p), Object.isFrozen(p.createHTML('a')), Object.getOwnPropertyNames(p).join()].join('|')"],
 ["factory toString", "String(trustedTypes)"],
 ["createPolicy len", "[trustedTypes.createPolicy.length, TrustedTypePolicy.prototype.createHTML.length].join()"],
 ["window.trustedTypes desc", "var d = Object.getOwnPropertyDescriptor(window, 'trustedTypes'); [typeof d.get, d.enumerable, d.configurable, d.set === undefined].join()"],
 ["callback this", "var o = {createHTML: function() { 'use strict'; return String(this === o) }}; var p = trustedTypes.createPolicy('th1', o); String(p.createHTML('a'))"],
 ["callback this undefined", "var p = trustedTypes.createPolicy('th2', {createHTML: function() { 'use strict'; return typeof this }}); String(p.createHTML('a'))"],
 ["more prop types", "[trustedTypes.getPropertyType('script','textContent'), trustedTypes.getPropertyType('script','innerText'), trustedTypes.getPropertyType('iframe','srcdoc'), trustedTypes.getPropertyType('iframe','src'), trustedTypes.getPropertyType('embed','src'), trustedTypes.getPropertyType('object','data'), trustedTypes.getPropertyType('div','textContent'), trustedTypes.getPropertyType('SCRIPT','src'), trustedTypes.getPropertyType('div','INNERHTML')].join('|')"],
 ["more attr types", "[trustedTypes.getAttributeType('SCRIPT','SRC'), trustedTypes.getAttributeType('script','href'), trustedTypes.getAttributeType('iframe','src'), trustedTypes.getAttributeType('a','onclick'), trustedTypes.getAttributeType('div','ONCLICK'), trustedTypes.getAttributeType('div','innerHTML')].join('|')"],
 ["svg script", "[trustedTypes.getAttributeType('script','href','http://www.w3.org/2000/svg'), trustedTypes.getAttributeType('script','href','http://www.w3.org/2000/svg','http://www.w3.org/1999/xlink'), trustedTypes.getAttributeType('script','src','http://www.w3.org/2000/svg')].join('|')"],
 ["name coercion", "var p = trustedTypes.createPolicy(12, {}); p.name + '|' + typeof p.name"],
 ["insertAdjacentHTML", "var d = document.createElement('div'); d.insertAdjacentHTML('beforeend', trustedTypes.createPolicy('iah', {createHTML: s => s}).createHTML('<u>z</u>')); d.innerHTML"],
 ["valueOf identity", "var p = trustedTypes.createPolicy('vo', {createHTML: s => s}); var h = p.createHTML('a'); [h.valueOf() === h, h == 'a', h === 'a', ('' + h) === 'a'].join()"],
 ["isHTML of fake", "trustedTypes.isHTML({toString() { return 'x' }}) + '|' + trustedTypes.isHTML(null) + '|' + trustedTypes.isHTML(undefined)"],
 ["emptyHTML identity", "String(trustedTypes.emptyHTML === trustedTypes.emptyHTML)"],
 ["embed object attr", "[trustedTypes.getAttributeType('embed','src'), trustedTypes.getAttributeType('object','data'), trustedTypes.getAttributeType('object','codebase'), trustedTypes.getAttributeType('base','href')].join('|')"],
 ["toJSON", "var p = trustedTypes.createPolicy('tj', {createScriptURL: s => s}); var u = p.createScriptURL('https://x/y.js'); [u.toJSON(), u.toString(), typeof u.valueOf(), '' + u].join('|')"],
 ["getTypeMapping", "String(trustedTypes.getTypeMapping('div'))"],
];
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.goto("http://127.0.0.1:1/", {}).catch(()=>{}); await p.setContent("<html><body></body></html>");
const out = { chrome: await b.version(), cases: [] };
for (const [name, src] of cases) {
  const value = await p.evaluate(src => { try { return String((function(s){ return eval(s); })(src)); } catch (e) { return "THREW " + e.name + ": " + e.message; } }, src);
  out.cases.push({ name, src, value });
}
await b.close();
fs.writeFileSync(process.argv[2], JSON.stringify(out, null, 1) + "\n");
for (const c of out.cases) console.log(c.name.padEnd(24), c.value.slice(0, 200));
