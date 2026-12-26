// Tables nested in each other's only cell: how wide the outermost table comes out and how long the layout
// takes. Each case is <table><tr><td> repeated n times around a 30x10 block, set as the innerHTML of <body>
// with `border-spacing: 0` and `td { padding: 0 }` (the `bare` cases) or with the default table styles.
// Usage: node nested_tables.mjs <chrome.exe> <results.json>
import puppeteer from "puppeteer-core";
import fs from "fs";
const [exe, resultsOut] = process.argv.slice(2);
const b = await puppeteer.launch({ executablePath: exe, headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1280, height: 800 });
const res = { chrome: await b.version() };
for (const bare of [true, false])
  for (const n of [1, 6, 12, 20, 24, 30, 60, 120]) {
    await p.setContent("<!doctype html><style>body{margin:0}" +
      (bare ? "table{border-spacing:0}td{padding:0}" : "") + "</style><body></body>");
    res[`${bare ? "bare" : "default"}_${n}`] = await p.evaluate((n) => {
      const t0 = performance.now();
      document.body.innerHTML = "<table><tr><td>".repeat(n) +
        '<div style="width:30px;height:10px"></div>' + "</td></tr></table>".repeat(n);
      const outer = document.body.firstElementChild.getBoundingClientRect();
      const ms = Math.round(performance.now() - t0);
      return { tables: document.querySelectorAll("table").length, width: outer.width, height: outer.height, ms };
    }, n);
  }
fs.writeFileSync(resultsOut, JSON.stringify(res, null, 1));
await b.close();
process.exit(0);
