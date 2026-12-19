// Prints Chrome's value for every case in boa-escaped-class-modifiers-cases.json as JSON.
// Run from a folder where puppeteer-core resolves, with CHROME_148 = the pinned Chrome binary.
import puppeteer from "puppeteer-core";
import { readFileSync } from "node:fs";
const cases = JSON.parse(readFileSync(new URL("./boa-escaped-class-modifiers-cases.json", import.meta.url)));
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox", "--disable-gpu", "--disable-extensions"] });
const p = await b.newPage();
const out = {};
for (const [k, c] of Object.entries(cases)) {
  out[k] = await p.evaluate((c) => {
    const w = (body) => { try { return String((new Function(body))()); } catch (e) { return "THROWN:" + e.name; } };
    w(c.setup);
    return w(c.read);
  }, c);
}
console.log(JSON.stringify(out, null, 2));
await b.close();
