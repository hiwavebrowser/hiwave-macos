// Brand checks and the setValidity anchor, measured on Chrome for Testing 148.0.7778.216 (#1968 R1).
import puppeteer from "puppeteer-core";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent("<!doctype html><form id=f></form><div id=host></div>");
const mk = (tag) => "customElements.define('" + tag + "',class extends HTMLElement{static formAssociated=true;constructor(){super();this.i=this.attachInternals()}});var a=document.createElement('" + tag + "');";
const t = (body) => "(function(){try{" + body + "}catch(e){return e.name+':'+e.message}})()";
const cases = {
 forgedSetFormValue: "(function(){" + mk("x-u1") + "try{ElementInternals.prototype.setFormValue.call(a.i.validity,'forged');return 'no throw'}catch(e){return e.name+':'+e.message}})()",
 forgedSetValidity: "(function(){" + mk("x-u2") + "try{ElementInternals.prototype.setValidity.call(a.i.validity,{customError:true},'m');return 'no throw'}catch(e){return e.name+':'+e.message}})()",
 forgedStates: "(function(){" + mk("x-u3") + "try{Object.getOwnPropertyDescriptor(ElementInternals.prototype,'states').get.call(a.i.validity);return 'no throw'}catch(e){return e.name+':'+e.message}})()",
 forgedAria: "(function(){" + mk("x-u4") + "try{Object.getOwnPropertyDescriptor(ElementInternals.prototype,'ariaLabel').set.call(a.i.validity,'x');return 'no throw'}catch(e){return e.name+':'+e.message}})()",
 forgedValidityGetter: "(function(){" + mk("x-u5") + "try{Object.getOwnPropertyDescriptor(ValidityState.prototype,'valid').get.call(a.i);return 'no throw'}catch(e){return e.name+':'+e.message}})()",
 forgedForm: "(function(){" + mk("x-u6") + "try{Object.getOwnPropertyDescriptor(ElementInternals.prototype,'form').get.call(a.i.validity);return 'no throw'}catch(e){return e.name+':'+e.message}})()",
 anchorInShadow: "(function(){customElements.define('x-u7',class extends HTMLElement{static formAssociated=true;constructor(){super();this.i=this.attachInternals();this.s=this.attachShadow({mode:'open'});this.s.innerHTML='<input id=in>'}});var a=document.createElement('x-u7');try{a.i.setValidity({customError:true},'m',a.s.getElementById('in'));return 'ok:'+a.i.validity.customError}catch(e){return e.name+':'+e.message}})()",
 anchorOutside: "(function(){" + mk("x-u8") + "var o=document.createElement('input');try{a.i.setValidity({customError:true},'m',o);return 'ok'}catch(e){return e.name+':'+e.message}})()",
 anchorSelf: "(function(){" + mk("x-u9") + "try{a.i.setValidity({customError:true},'m',a);return 'ok'}catch(e){return e.name+':'+e.message}})()",
};
const out = [];
for (const [k,src] of Object.entries(cases)) { let v; try { v=String(await p.evaluate(src)); } catch(e){ v="THREW "+e.message.slice(0,80);} out.push({name:k,src,value:v}); }
console.log(JSON.stringify({chrome: await b.version(), cases: out}, null, 1));
await b.close();
