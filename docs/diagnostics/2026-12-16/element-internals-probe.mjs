import puppeteer from "puppeteer-core";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent("<!doctype html><form id=f></form><div id=host></div>");
const cases = {
 ctor: "typeof ElementInternals + '|' + typeof CustomStateSet",
 protoNames: "Object.getOwnPropertyNames(ElementInternals.prototype).sort().join()",
 stateNames: "Object.getOwnPropertyNames(CustomStateSet.prototype).sort().join()",
 ctorCall: "(function(){try{new ElementInternals()}catch(e){return e.name+':'+e.message}})()",
 basic: "(function(){customElements.define('x-a',class extends HTMLElement{static formAssociated=true;constructor(){super();this.i=this.attachInternals()}});var a=document.createElement('x-a');var i=a.i;return [Object.prototype.toString.call(i),i.form,i.shadowRoot,i.labels&&i.labels.length,i.willValidate,i.validity&&i.validity.valid,i.validationMessage===''].join('|')})()",
 twice: "(function(){customElements.define('x-b',class extends HTMLElement{});var a=document.createElement('x-b');a.attachInternals();try{a.attachInternals()}catch(e){return e.name+':'+e.message}})()",
 plain: "(function(){var d=document.createElement('div');try{d.attachInternals()}catch(e){return e.name+':'+e.message}return 'ok'})()",
 undefinedCE: "(function(){var d=document.createElement('x-undef');try{d.attachInternals()}catch(e){return e.name+':'+e.message}return 'ok'})()",
 ariaReflect: "(function(){customElements.define('x-c',class extends HTMLElement{});var a=document.createElement('x-c');var i=a.attachInternals();i.ariaLabel='hi';i.role='button';return [i.ariaLabel,i.role,a.getAttribute('aria-label'),a.getAttribute('role'),a.ariaLabel,i.ariaDisabled].join('|')})()",
 states: "(function(){customElements.define('x-d',class extends HTMLElement{});var a=document.createElement('x-d');var i=a.attachInternals();i.states.add('checked');i.states.add('foo');document.body.appendChild(a);var r=[i.states.size,i.states.has('checked'),[...i.states].join()];i.states.delete('checked');r.push(i.states.has('checked'));return r.join('|')})()",
 formAssoc: "(function(){customElements.define('x-e',class extends HTMLElement{static formAssociated=true});var a=document.createElement('x-e');var i=a.attachInternals();var f=document.getElementById('f');f.appendChild(a);return [i.form===f,i.willValidate,a.form===f,typeof a.form].join('|')})()",
 notFormAssoc: "(function(){customElements.define('x-f',class extends HTMLElement{});var a=document.createElement('x-f');var i=a.attachInternals();var r=[];['form','labels','willValidate','validity','validationMessage'].forEach(function(k){try{i[k];r.push(k+':ok')}catch(e){r.push(k+':'+e.name+':'+e.message)}});try{i.checkValidity()}catch(e){r.push('cv:'+e.name)}return r.join('|')+'|'+('form' in a)})()",
 setFormValue: "(function(){customElements.define('x-g',class extends HTMLElement{static formAssociated=true});var a=document.createElement('x-g');a.setAttribute('name','n');var i=a.attachInternals();var f=document.getElementById('f');f.appendChild(a);i.setFormValue('v1');return new URLSearchParams(new FormData(f)).toString()})()",
 setFormValueNotAssoc: "(function(){customElements.define('x-h',class extends HTMLElement{});var a=document.createElement('x-h');var i=a.attachInternals();try{i.setFormValue('v')}catch(e){return e.name+':'+e.message}})()",
 setValidity: "(function(){customElements.define('x-i',class extends HTMLElement{static formAssociated=true});var a=document.createElement('x-i');var i=a.attachInternals();var f=document.getElementById('f');f.appendChild(a);i.setValidity({valueMissing:true},'need');return [i.validity.valid,i.validity.valueMissing,i.validationMessage,i.checkValidity(),f.checkValidity(),i.willValidate].join('|')})()",
 shadowRoot: "(function(){customElements.define('x-j',class extends HTMLElement{});var a=document.createElement('x-j');var i=a.attachInternals();var before=i.shadowRoot;var s=a.attachShadow({mode:'closed'});return [before, i.shadowRoot===s, a.shadowRoot].join('|')})()",
 upgradeInternals: "(function(){var a=document.createElement('x-k');var r;try{a.attachInternals()}catch(e){r=e.name}customElements.define('x-k',class extends HTMLElement{});return r+'|'+typeof a.attachInternals})()",
 disabledFA: "(function(){var log=[];customElements.define('x-l',class extends HTMLElement{static formAssociated=true;formDisabledCallback(d){log.push('d'+d)}formAssociatedCallback(f){log.push('a'+(f&&f.id))}});var a=document.createElement('x-l');var f=document.getElementById('f');f.appendChild(a);a.setAttribute('disabled','');return log.join()})()",
};
const out = [];
for (const [k,src] of Object.entries(cases)) { let v; try { v=String(await p.evaluate(src)); } catch(e){ v="THREW "+e.message.slice(0,80);} out.push({name:k,src,value:v}); }
console.log(JSON.stringify({chrome: await b.version(), cases: out}, null, 1));
await b.close();
