import puppeteer from "puppeteer-core";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent("<!doctype html><body><input id=outside form=f12 name=out value=O><form id=other><button id=ob name=ob>o</button></form></body>");
const forms = {
 subSubmitInput: ["<input name=a value=1><input type=submit id=s name=sn><input name=z value=2>", "s"],
 subSubmitInputValue: ["<input name=a value=1><input type=submit id=s name=sn value=Go>", "s"],
 subButton: ["<input name=a value=1><button id=s name=bn value=B>x</button><input name=z value=2>", "s"],
 subButtonNoValue: ["<button id=s name=bn>x</button>", "s"],
 subNoName: ["<input name=a value=1><button id=s>x</button>", "s"],
 subImage: ["<input name=a value=1><input type=image id=s name=im><input name=z value=2>", "s"],
 subImageNoName: ["<input type=image id=s>", "s"],
 subDisabled: ["<input name=a value=1><button id=s name=bn disabled>x</button>", "s"],
 subInFieldsetDisabled: ["<fieldset disabled><button id=s name=bn>x</button></fieldset>", "s"],
 subNotSubmit: ["<input name=a value=1><button id=s type=button name=bn>x</button>", "s"],
 subTextInput: ["<input id=s name=t value=1>", "s"],
 subOtherForm: ["<input name=a value=1>", "document.getElementById('ob')"],
 subFormAttr: ["<input name=a value=1>", "(function(){var x=document.createElement('button');x.setAttribute('form','f12');x.name='fx';x.value='V';document.body.appendChild(x);return x})()"],
 subNull: ["<input name=a value=1>", "null"],
 subUndefined: ["<input name=a value=1>", "undefined"],
 subDiv: ["<input name=a value=1>", "document.createElement('div')"],
 subResetButton: ["<button id=s type=reset name=r>x</button>", "s"],
 subTwiceNamed: ["<button id=s name=n value=1>x</button><button name=n value=2>y</button>", "s"],
};
const dir = {
 dirPassword: "<input type=password name=a value=x dirname=a.dir>",
 dirHidden: "<input type=hidden name=a value=x dirname=a.dir>",
 dirButton: "<input type=button name=a value=x dirname=a.dir>",
 dirNumber: "<input type=number name=a value=3 dirname=a.dir>",
 dirDate: "<input type=date name=a value=2020-01-02 dirname=a.dir>",
 dirCheckbox: "<input type=checkbox name=a checked dirname=a.dir>",
 dirRadio: "<input type=radio name=a checked dirname=a.dir>",
 dirColor: "<input type=color name=a dirname=a.dir>",
 dirRange: "<input type=range name=a dirname=a.dir>",
 dirSearch: "<input type=search name=a value=x dirname=a.dir>",
 dirTel: "<input type=tel name=a value=x dirname=a.dir>",
 dirUrl: "<input type=url name=a value=x dirname=a.dir>",
 dirEmail: "<input type=email name=a value=x dirname=a.dir>",
 dirFile: "<input type=file name=a dirname=a.dir>",
 dirDirAuto: "<input name=a value=x dirname=a.dir dir=auto>",
 dirDirAutoRtl: "<input name=a value='\u05d0' dirname=a.dir dir=auto>",
 dirInherited: "<div dir=rtl><input name=a value=x dirname=a.dir></div>",
 dirInheritedBad: "<div dir=bogus><input name=a value=x dirname=a.dir></div>",
 dirTextareaAuto: "<textarea name=t dirname=t.dir dir=auto>\u05d0</textarea>",
};
const run = `function(){}`;
const out = [];
const fmt = "Array.from(fd).map(function(e){var v=e[1];return e[0]+'='+(typeof v==='string'?JSON.stringify(v):'File')}).join(';')";
for (const [k, [html, sub]] of Object.entries(forms)) {
  const src = "(function(){var f=document.createElement('form');f.id='f12';f.innerHTML=" + JSON.stringify(html) + ";document.body.appendChild(f);var s=document.getElementById('s');var sub=" + sub + ";try{var fd=new FormData(f,sub);var r=" + fmt + "}catch(e){r='THREW '+e.name}f.remove();return r})()";
  let v; try { v = String(await p.evaluate(src)); } catch (e) { v = "PUP " + e.message.slice(0, 80); }
  out.push({ name: k, html, sub, src, value: v });
}
for (const [k, html] of Object.entries(dir)) {
  const src = "(function(){var f=document.createElement('form');f.id='f12';f.innerHTML=" + JSON.stringify(html) + ";document.body.appendChild(f);var fd=new FormData(f);var r=" + fmt + ";f.remove();return r})()";
  let v; try { v = String(await p.evaluate(src)); } catch (e) { v = "PUP " + e.message.slice(0, 80); }
  out.push({ name: k, html, src, value: v });
}
console.log(JSON.stringify({ chrome: await b.version(), cases: out }, null, 1));
await b.close();
