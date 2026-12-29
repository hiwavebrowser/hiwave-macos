import puppeteer from "puppeteer-core";
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent("<!doctype html><body><input id=outside form=f12 name=out value=O></body>");
const forms = {
 fieldset: "<fieldset disabled><input name=a value=1><legend><input name=inleg value=L></legend></fieldset><fieldset disabled><legend>x<input name=inleg2 value=M></legend><input name=b value=2></fieldset><input name=c value=3>",
 fieldsetNested: "<fieldset disabled><fieldset><input name=n value=1></fieldset></fieldset><fieldset><input name=ok value=2></fieldset>",
 dirname: "<input name=a value=x dirname=a.dir><input name=b value=y dirname=b.dir dir=rtl><textarea name=t dirname=t.dir>tx</textarea><input type=checkbox name=ck dirname=ck.dir checked><input name=nn dirname=>",
 selects: "<select name=m multiple><option value=m1 selected>1<option value=m2>2<option value=m3 selected>3</select><select name=s><option value=o1 selected disabled>1<option value=o2>2</select><select name=d><option value=d1>1<option value=d2>2</select><select name=l size=3><option value=l1>1<option value=l2>2</select><select name=e></select><select name=od><optgroup disabled><option selected value=g1>g</optgroup><option value=g2>h</option></select>",
 optionText: "<select name=t><option selected>  a   b\n c </option></select><select name=u multiple><option selected>x</option><option selected value=''>y</option></select>",
 checks: "<input type=checkbox name=c1><input type=checkbox name=c2 checked><input type=checkbox name=c3 checked value=v><input type=radio name=r checked><input type=radio name=r2 value=q checked><input type=radio name=r3>",
 files: "<input type=file name=f1><input type=file name=f2 multiple>",
 textarea: "<textarea name=t>a\nb\r\nc</textarea><textarea name=u></textarea>",
 skipped: "<input type=submit name=s value=S><input type=button name=b value=B><input type=reset name=r><input type=image name=i><button name=bt value=V>x</button><button name=bt2 type=button>y</button><object name=o></object><output name=ou>z</output><input name=''  value=noname><input value=nn><input name=ok value=ok>",
 types: "<input name=a type=hidden value=h><input name=b type=password value=p><input name=c type=number value=3><input name=d type=color><input name=e type=range><input name=f type=date value=2020-01-02><input name=g type=email value=e@x><input name=h type=BoGuS value=z><input name=i>",
 charset: "<input type=hidden name=_charset_ value=zzz><input type=text name=_charset_ value=t>",
 disabledOwn: "<input name=a value=1 disabled><select name=s disabled><option selected value=x></select><textarea name=t disabled>q</textarea><input name=ok value=2>",
 order: "<div><input name=z value=1></div><input form=f12 name=skipme value=no><input name=a value=2><span><select name=m><option value=3></select></span>",
 formAttr: "<input name=in value=I><input name=moved value=M form=other><input name=in2 value=J>",
};
const out = [];
for (const [k, html] of Object.entries(forms)) {
  const src = "(function(){var f=document.createElement('form');f.id='f12';f.innerHTML=" + JSON.stringify(html) + ";document.body.appendChild(f);var r=Array.from(new FormData(f)).map(function(e){var v=e[1];return e[0]+'='+(typeof v==='string'?JSON.stringify(v):'File('+JSON.stringify(v.name)+','+v.size+','+v.type+')')}).join(';');f.remove();return r})()";
  let v; try { v = String(await p.evaluate(src)); } catch (e) { v = "THREW " + e.message.slice(0, 80); }
  out.push({ name: k, html, value: v });
}
console.log(JSON.stringify({ chrome: await b.version(), cases: out }, null, 1));
await b.close();
