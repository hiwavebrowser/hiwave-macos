// How deep a tree the HTML parser builds from deeply nested markup. Chrome bounds it: past the bound an
// element becomes a sibling of its would-be parent. Each case is `open` repeated n times, the text "x", the
// comment <!--c-->, `close` repeated n times, then <p id=after>y</p>, parsed as a whole document, or, for
// the `inner_` cases, set as the innerHTML of <body> (the fragment parser: one element fewer is open at
// the start).
// Usage: node html_parser_depth_cases.mjs <chrome.exe> <cases.json> <results.json>
import puppeteer from "puppeteer-core";
import fs from "fs";
const [exe, casesOut, resultsOut] = process.argv.slice(2);
const shapes = {
  div: ["<div>", "</div>"],
  span: ["<span>", "</span>"],
  bold: ["<b>", "</b>"],
  list: ["<ul><li>", "</li></ul>"],
  table: ["<table><tbody><tr><td>", "</td></tr></tbody></table>"],
  mixed: ["<section><div><span>", "</span></div></section>"],
  unclosed: ["<div>", ""],
  svg: ["<svg>", "</svg>"],
  svg_group: ["<svg><g>", "</g></svg>"],
  svg_html: ["<svg><foreignObject><div>", "</div></foreignObject></svg>"],
  math: ["<math>", "</math>"],
  math_row: ["<math><mrow>", "</mrow></math>"],
};
const counts = { div: [100, 509, 510, 511, 512, 513, 600, 5000], span: [600], bold: [600], list: [300], table: [200],
  mixed: [250], unclosed: [600], svg: [600], svg_group: [300], svg_html: [250], math: [600], math_row: [300] };
const cases = {};
for (const [shape, [open, close]] of Object.entries(shapes))
  for (const n of counts[shape]) cases[`${shape}_${n}`] = { open, close, n, fragment: false };
for (const n of [511, 512, 513, 514, 600])
  cases[`inner_div_${n}`] = { open: "<div>", close: "</div>", n, fragment: true };
fs.writeFileSync(casesOut, JSON.stringify(cases, null, 1));
const b = await puppeteer.launch({ executablePath: exe, headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
const res = {};
for (const [name, c] of Object.entries(cases)) {
  res[name] = await p.evaluate((c) => {
    const inner = c.open.repeat(c.n) + "x<!--c-->" + c.close.repeat(c.n) + "<p id=after>y</p>";
    const page = "<!doctype html><html><head></head><body>" + (c.fragment ? "" : inner) + "</body></html>";
    const doc = new DOMParser().parseFromString(page, "text/html");
    if (c.fragment) doc.body.innerHTML = inner;
    // Depth of an element: the number of element ancestors up to and not counting <body>.
    const depthOf = (e) => { let d = 0; for (let a = e; a && a !== doc.body; a = a.parentElement) d++; return d; };
    const all = [...doc.body.querySelectorAll("*")].filter((e) => e.id !== "after");
    const depths = all.map(depthOf);
    const max = depths.reduce((m, d) => Math.max(m, d), 0);
    let text = null, comment = null;
    const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_COMMENT);
    for (let t = walker.nextNode(); t; t = walker.nextNode()) {
      if (t.nodeType === 3 && t.data === "x") text = t;
      if (t.nodeType === 8 && t.data === "c") comment = t;
    }
    const after = doc.getElementById("after");
    return {
      elements: all.length,
      depth: max,
      at_depth: depths.filter((d) => d === max).length,
      text_parent_depth: text ? depthOf(text.parentElement) : -1,
      text_parent_children: text ? text.parentNode.childNodes.length : -1,
      comment_parent_depth: comment ? depthOf(comment.parentElement) : -1,
      after_depth: after ? depthOf(after) : -1,
      svg_elements: all.filter((e) => e.namespaceURI === "http://www.w3.org/2000/svg").length,
    };
  }, c);
}
fs.writeFileSync(resultsOut, JSON.stringify(res, null, 1));
console.log(await b.version());
await b.close();
process.exit(0);
