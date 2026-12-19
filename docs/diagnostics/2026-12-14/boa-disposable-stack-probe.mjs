// Prints Chrome's value for every case in boa-disposable-stack-cases.json as JSON.
// Run from a folder where puppeteer-core resolves, with CHROME_148 = the pinned Chrome binary.
// A case's setup runs in one evaluation and its read in the next, so the promise callbacks the setup queued have run.
import puppeteer from "puppeteer-core";
import { readFileSync } from "node:fs";
const cases = JSON.parse(readFileSync(new URL("./boa-disposable-stack-cases.json", import.meta.url)));
const b = await puppeteer.launch({ executablePath: process.env.CHROME_148, args: ["--no-sandbox", "--disable-gpu", "--disable-extensions"] });
const out = {};
for (const [k, c] of Object.entries(cases)) {
  const p = await b.newPage();
  await p.goto("about:blank");
  await p.evaluate((c) => { try { (new Function(c.setup))(); } catch (e) { globalThis.__r = "SETUP-THROWN:" + e.name; } }, c);
  out[k] = await p.evaluate((c) => { try { return String((new Function(c.read))()); } catch (e) { return "THROWN:" + e.name; } }, c);
  await p.close();
}
console.log(JSON.stringify(out, null, 2));
await b.close();
