// Source nested 200 000 deep, in the shapes the parser reaches without passing an assignment
// expression, a unary expression or a statement (where its depth check already is), and a few it
// does pass, as controls. Chrome throws a catchable RangeError for each, or parses it.
// Usage: node parse_depth_shapes_cases.mjs <chrome.exe> <cases.json> <results.json>
import puppeteer from "puppeteer-core";
import fs from "fs";
const [exe, casesOut, resultsOut] = process.argv.slice(2);
const N = 200000;
const deep = (open, middle, close) => `'${open}'.repeat(${N}) + '${middle}' + '${close}'.repeat(${N})`;
const cases = {
  new_chain: `return typeof eval(${deep("new ", "Object", "")});`,
  new_chain_with_arguments: `return typeof eval(${deep("new ", "Object", "()")});`,
  new_chain_in_function: `return typeof new Function('return ' + ${deep("new ", "Object", "")});`,
  exponent_chain: `return typeof eval('1' + '**1'.repeat(${N}));`,
  var_array_pattern: `return typeof eval('var ' + ${deep("[", "a", "]")} + ' = 0');`,
  var_object_pattern: `return typeof eval('var ' + ${deep("{a:", "b", "}")} + ' = 0');`,
  parameter_array_pattern: `return typeof eval('(function(' + ${deep("[", "a", "]")} + '){})');`,
  parameter_object_pattern: `return typeof eval('(function(' + ${deep("{a:", "b", "}")} + '){})');`,
  arrow_parameter_pattern: `return typeof eval('((' + ${deep("[", "a", "]")} + ') => 0)');`,
  catch_pattern: `return typeof eval('try {} catch (' + ${deep("[", "a", "]")} + ') {}');`,
  for_of_pattern: `return typeof eval('for (var ' + ${deep("[", "a", "]")} + ' of []) {}');`,
  class_heritage_chain: `return typeof eval('(' + ${deep("class extends ", "Object", "{}")} + ')');`,
  class_field_chain: `return typeof eval('(' + ${deep("class { a = ", "0", " }")} + ')');`,
  member_computed: `return typeof eval('var a = []; a' + ${deep("[a", "", "]")});`,
  spread_chain: `return typeof eval(${deep("[...", "[]", "]")});`,
  object_literal: `return typeof eval('(' + ${deep("{a:", "1", "}")} + ')');`,
  call_arguments: `return typeof eval(${deep("String(", "1", ")")});`,
  arrow_chain: `return typeof eval('a=>'.repeat(${N}) + '1');`,
  typeof_chain: `return typeof eval('typeof '.repeat(${N}) + '1');`,
  await_chain: `return typeof eval('(async function(){' + 'await '.repeat(${N}) + '1})');`,
  yield_chain: `return typeof eval('(function*(){' + 'yield '.repeat(${N}) + '1})');`,
  ternary_chain: `return typeof eval(${deep("1?", "1", ":1")});`,
  assign_chain: `return typeof eval('var a; ' + 'a='.repeat(${N}) + '1');`,
  if_chain: `return typeof eval('if(0)'.repeat(${N}) + ';');`,
  else_chain: `return typeof eval('if(0){}else '.repeat(${N}) + ';');`,
  do_chain: `return typeof eval('do '.repeat(${N}) + ';' + ' while(0)'.repeat(${N}));`,
  label_chain: `var s = ''; for (var i = 0; i < 20000; i++) s += 'l' + i + ':'; return typeof eval(s + ';');`,
  optional_chain: `return typeof eval('({})' + '?.a'.repeat(${N}));`,
  shallow_new: `return typeof eval('new '.repeat(10) + 'Object');`,
};
fs.writeFileSync(casesOut, JSON.stringify(cases, null, 1));
const b = await puppeteer.launch({ executablePath: exe, headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const res = {};
for (const [k, src] of Object.entries(cases)) {
  const p = await b.newPage();
  res[k] = await Promise.race([
    p.evaluate((src) => {
      try { return "ok:" + String((new Function(src))()); } catch (e) { return "ERR:" + e.name; }
    }, src),
    new Promise(r => setTimeout(() => r("TIMEOUT"), 30000)),
  ]).catch(e => "CRASH:" + String(e).slice(0, 60));
  await p.close().catch(() => {});
}
fs.writeFileSync(resultsOut, JSON.stringify(res, null, 1));
console.log(await b.version());
await b.close();
