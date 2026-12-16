import puppeteer from "puppeteer-core";
import fs from "fs";
const html = fs.readFileSync("xpath-page.html", "utf8");
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox","--disable-gpu"] });
const p = await b.newPage(); await p.setContent(html);
const E = (e, t, c) => `X(${JSON.stringify(e)}, ${JSON.stringify(t||"")}, ${JSON.stringify(c||"")})`;
const L = [
 ["//li", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[@class='a']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[contains(@class,'a')]", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//li[2]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[last()]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[position()<3]", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["/html/body/div/ul/li[1]", "FIRST_ORDERED_NODE_TYPE"], ["//li/@class", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//@id", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["count(//li)", ""], ["count(//*)", ""], ["count(//node())", ""], ["count(//text())", ""], ["count(//comment())", ""],
 ["string(//li[2])", ""], ["string(//p[1])", ""], ["normalize-space(//p[2])", ""], ["string-length(//p[2])", ""],
 ["concat('a','b',1,true())", ""], ["substring('12345',2,3)", ""], ["substring('12345',0)", ""], ["substring('12345',1.5,2.6)", ""], ["substring-before('a=b','=')", ""], ["substring-after('a=b','=')", ""],
 ["translate('abc','ab','AB')", ""], ["starts-with('abc','ab')", ""], ["contains('abc','bc')", ""], ["name(//li)", ""], ["local-name(/html)", ""], ["namespace-uri(/html)", ""],
 ["1 + 2 * 3", ""], ["10 div 4", ""], ["10 mod 3", ""], ["-5 mod 3", ""], ["5 div 0", ""], ["0 div 0", ""], ["-(3)", ""], ["1 - -1", ""], ["3 > 2", ""], ["'a' = 'a'", ""], ["1 = '1'", ""], ["true() = 'x'", ""],
 ["sum(//span[position()<3])", ""], ["sum(//span)", ""], ["number('  12  ')", ""], ["number('x')", ""], ["number(true())", ""], ["round(2.5)", ""], ["round(-2.5)", ""], ["floor(-1.5)", ""], ["ceiling(1.2)", ""],
 ["boolean(//nothing)", ""], ["boolean(//li)", ""], ["not(1)", ""], ["lang('en')", "", "#p1"], ["lang('en')", "", "#l1"], ["lang('fr')", "", "#p1"],
 ["//li[@id='l1']/following-sibling::li", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[@id='l3']/preceding-sibling::li", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[@id='l3']/preceding-sibling::li[1]", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//b/ancestor::*", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//b/ancestor-or-self::*", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//b/parent::li", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//b/..", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//ul/descendant::*", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//ul/descendant-or-self::*", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[@id='l2']/following::*", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//p[@id='p2']/preceding::li", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//li[@id='l1'] | //li[@id='l3']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[@id='l3'] | //li[@id='l1']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//div/*", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["id('l2')", "ORDERED_NODE_SNAPSHOT_TYPE"], ["id('l1 l3')", "ORDERED_NODE_SNAPSHOT_TYPE"],
 [".//li", "ORDERED_NODE_SNAPSHOT_TYPE", "#list"], ["./li[2]", "ORDERED_NODE_SNAPSHOT_TYPE", "#list"], ["..", "ORDERED_NODE_SNAPSHOT_TYPE", "#list"], ["li", "ORDERED_NODE_SNAPSHOT_TYPE", "#list"], ["/html/body", "FIRST_ORDERED_NODE_TYPE", "#list"], ["self::ul", "ORDERED_NODE_SNAPSHOT_TYPE", "#list"],
 [".//*[@*[ starts-with(name(), \"hx-on:\") or starts-with(name(), \"data-hx-on:\") or starts-with(name(), \"hx-on-\") or starts-with(name(), \"data-hx-on-\") ]]", "", ""],
 [".//*[@*[ starts-with(name(), \"hx-on:\") or starts-with(name(), \"hx-on-\") ]]", "ORDERED_NODE_ITERATOR_TYPE", "#root"],
 ["//*[@data-x]", "UNORDERED_NODE_ITERATOR_TYPE"], ["//li", "ANY_UNORDERED_NODE_TYPE"], ["//li", "FIRST_ORDERED_NODE_TYPE"], ["//nothing", "FIRST_ORDERED_NODE_TYPE"], ["//nothing", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//li", "NUMBER_TYPE"], ["//li", "STRING_TYPE"], ["//li", "BOOLEAN_TYPE"], ["count(//li)", "STRING_TYPE"], ["1", "ORDERED_NODE_SNAPSHOT_TYPE"], ["'a'", "ANY_UNORDERED_NODE_TYPE"], ["1", "ORDERED_NODE_ITERATOR_TYPE"],
 ["//comment()", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//text()[normalize-space()='4']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li/text()", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//processing-instruction()", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//*[local-name()='li']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//LI", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[not(@class)]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[@class and @id='l2']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[@id='l1' or @id='l4']", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//li[. = 'one']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[.='4']", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[. > 3]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//span[. = 20]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[position() mod 2 = 1]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["(//li)[2]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["(//li)[last()]", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//li[@class='a'][2]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//ul/li[@class='a'][last()]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//div//li", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//div/ul//b", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["//", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[", ""], ["foo(", ""], ["unknownfn()", ""], ["$x", ""], ["//li[@]", ""], ["1 +", ""], ["child::", ""], ["bogus::li", ""],
 ["string(//a/@href)", ""], ["string(//div/@title)", ""], ["name(//@data-x)", ""], ["name(//div/@*[1])", ""], ["count(//div/@*)", ""], ["count(//@*)", ""], ["//a/@href/..", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["string(1 div 3)", ""], ["string(1000000)", ""], ["string(1234567)", ""], ["string(123456789)", ""], ["string(1234567.5)", ""], ["string(0.1 + 0.2)", ""], ["string(100000 * 100000)", ""], ["string(100000)", ""], ["string(2.50)", ""], ["string(-1234567)", ""], ["string(0.0001)", ""], ["string(0.00001)", ""], ["string(0.000123456789)", ""], ["string(123.456789)", ""], ["string(1000000000000000000000)", ""], ["string(-0.0000001)", ""], ["string(12345.6789)", ""], ["string(999999.5)", ""], ["string(99999.95)", ""], ["string(1 div 10000000000000000000000000)", ""], ["string(-0)", ""], ["string(0 div 0)", ""], ["string(-1 div 0)", ""],
 ["string(/)", ""], ["name(/)", ""], ["count(/*)", ""], ["name(/*)", ""], ["string(/html/head/title)", ""], ["//title/text()", "FIRST_ORDERED_NODE_TYPE"],
 ["concat(//li[1], '-', //li[2])", ""], ["string(//li[@id='l2']/b)", ""], ["//li[b]", "ORDERED_NODE_SNAPSHOT_TYPE"], ["//li[b/text()='bold']", "ORDERED_NODE_SNAPSHOT_TYPE"],
 ["string-length()", "", "#p2"], ["normalize-space()", "", "#p2"], ["string()", "", "#l1"], ["number()", "", "#s1"], ["name()", "", "#l1"], ["local-name()", "", "#l1"], ["translate('--aaa--','abc-','ABC')", ""], ["floor('3.7')", ""], ["sum(//li)", ""], ["1 div 3", ""], ["1e3", ""], ["0.5 + .5", ""],
];
const cases = [];
for (const [e,t,c] of L) { const src = E(e,t,c); let v; try { v = String(await p.evaluate(src)); } catch(err) { v = "PUPPETEER " + err.message.slice(0,60); } cases.push({expr:e, type:t, ctx:c||"", src, value:v}); }
// the evaluator API itself
const api = {
 ctor: "typeof XPathEvaluator+'|'+typeof XPathExpression+'|'+typeof XPathResult+'|'+typeof document.evaluate+'|'+typeof document.createExpression+'|'+typeof document.createNSResolver",
 evalProto: "Object.getOwnPropertyNames(XPathEvaluator.prototype).sort().join()",
 exprProto: "Object.getOwnPropertyNames(XPathExpression.prototype).sort().join()",
 resultProto: "Object.getOwnPropertyNames(XPathResult.prototype).sort().join()",
 resultConsts: "Object.keys(XPathResult).map(function(k){return k+'='+XPathResult[k]}).join()",
 tag: "[Object.prototype.toString.call(new XPathEvaluator()),Object.prototype.toString.call(document.createExpression('1')),Object.prototype.toString.call(document.evaluate('1',document,null,0,null))].join()",
 createExpr: "(function(){var e=new XPathEvaluator().createExpression('//li');var r=e.evaluate(document);return [r.resultType,r.invalid===undefined?'u':r.invalid,typeof r.iterateNext].join('|')})()",
 iterate: "(function(){var r=document.evaluate('//li',document,null,XPathResult.ORDERED_NODE_ITERATOR_TYPE,null);var a=[],n;while((n=r.iterateNext()))a.push(n.id);return a.join()+'|'+(r.iterateNext()===null)})()",
 snapshotOOR: "(function(){var r=document.evaluate('//li',document,null,7,null);return [r.snapshotItem(-1),r.snapshotItem(99),r.snapshotLength].join('|')})()",
 wrongAccessor: "(function(){var r=document.evaluate('count(//li)',document,null,1,null);var o=[];['stringValue','booleanValue','singleNodeValue','snapshotLength'].forEach(function(k){try{r[k];o.push(k+':ok')}catch(e){o.push(k+':'+e.name)}});try{r.iterateNext()}catch(e){o.push('it:'+e.name)}try{r.snapshotItem(0)}catch(e){o.push('si:'+e.name)}return o.join()})()",
 invalidIter: "(function(){var r=document.evaluate('//li',document,null,5,null);var ul=document.getElementById('list');var n=r.iterateNext();ul.appendChild(document.createElement('li'));try{r.iterateNext();return 'no throw'}catch(e){return e.name+'|'+r.invalidIteratorState}})()",
 nsResolver: "(function(){var r=document.createNSResolver(document.documentElement);return typeof r+'|'+(r===document.documentElement)})()",
 badCtxNull: "(function(){try{document.evaluate('1',null,null,0,null)}catch(e){return e.name}return 'ok'})()",
 badTypeNum: "(function(){try{document.evaluate('1',document,null,99,null)}catch(e){return e.name}return 'ok'})()",
 reuseResult: "(function(){var r=document.evaluate('1',document,null,1,null);var r2=document.evaluate('2',document,null,1,r);return (r===r2)+'|'+r2.numberValue})()",
 syntaxName: "(function(){try{document.evaluate('//li[',document,null,0,null)}catch(e){return e.name+'|'+(e instanceof DOMException)+'|'+e.code}})()",
 prefix: "(function(){try{document.evaluate('//svg:rect',document,null,0,null)}catch(e){return e.name+'|'+e.code}})()",
 prefixResolver: "(function(){var r=document.evaluate('count(//x:li)',document,function(p){return p==='x'?document.documentElement.namespaceURI:null},1,null);return r.numberValue})()",
 exprEval2: "(function(){var e=document.createExpression('count(//li)');return [e.evaluate(document,1).numberValue,e.evaluate(document.getElementById('list'),1).numberValue].join()})()",
 exprBadCtx: "(function(){try{document.createExpression('1').evaluate({})}catch(e){return e.name}})()",
 evaluatorEval: "(function(){var r=new XPathEvaluator().evaluate('count(//li)',document,null,1,null);return r.numberValue})()",
 invAttr: "(function(){var r=document.evaluate('//li',document,null,5,null);document.body.setAttribute('zz','1');try{r.iterateNext();return 'no throw'}catch(e){return e.name+'|'+r.invalidIteratorState}})()",
 invText: "(function(){var r=document.evaluate('//li',document,null,5,null);document.getElementById('l1').firstChild.data='changed';try{r.iterateNext();return 'no throw'}catch(e){return e.name}})()",
 invDetached: "(function(){var d=document.createElement('div');d.innerHTML='<p>q</p>';var r=document.evaluate('.//p',d,null,5,null);document.body.setAttribute('yy','1');try{r.iterateNext();return 'no throw'}catch(e){return e.name}})()",
 invNone: "(function(){var r=document.evaluate('//li',document,null,5,null);var n=r.iterateNext();return n&&n.id+'|'+r.invalidIteratorState})()",
 invAwaitStart: "(function(){window.__ia='pending';var r=document.evaluate('//li',document,null,5,null);document.body.setAttribute('ww','1');Promise.resolve().then(function(){try{r.iterateNext();window.__ia='no throw'}catch(e){window.__ia=e.name+'|'+r.invalidIteratorState}});return 'started'})()",
 invAwaitRead: "String(window.__ia)",
 snapNoArg: "(function(){var s=document.evaluate('//li',document,null,7,null);try{return String(s.snapshotItem())}catch(e){return e.name}})()",
 snapNaN: "(function(){var s=document.evaluate('//li',document,null,7,null);var n=s.snapshotItem(NaN);return n&&n.id})()",
};
for (const [k,src] of Object.entries(api)) { let v; try { v = String(await p.evaluate(src)); } catch(err) { v = "PUPPETEER " + err.message.slice(0,60); } cases.push({expr:"", type:"api:"+k, ctx:"", src, value:v}); }
console.log(JSON.stringify({chrome: await b.version(), cases}, null, 1));
await b.close();
