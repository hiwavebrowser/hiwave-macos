// The bits Chrome gives for every approximated function of `Math`, over the same inputs on every machine: a table
// to compare an implementation with, and one platform's Chrome with another's.
//
//   node math_table.mjs <dir with node_modules/playwright> <n> <out.json>
//   PARITY_CHROME_PATH=<the pinned Chrome for Testing>
//
// The inputs come from a fixed generator: <n> doubles of any bits, then <n> each spread over [-1, 1], [-10, 10],
// [-1000, 1000] and [-0.001, 0.001]. Two-argument functions take input i with input (7 i + 3) mod length. The
// result is { chrome, n, out: { <function>: <16 hex digits a value>, ..., inputs } }, and one line a function goes
// to standard output: its name and the first 16 hex digits of the SHA-256 of its values, which is enough to tell
// whether two machines agree on it. Every NaN is written as one NaN: processors differ in the bits of theirs, and
// a program cannot tell them apart. No network is used.
import { createRequire } from 'node:module';
import { writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
const require = createRequire(process.argv[2] + '/');
const { chromium } = require('playwright');
const n = Number(process.argv[3]);

const program = String.raw`
function makeInputs(n) {
  var s = 0x9E3779B9 >>> 0;
  function next() { s ^= s << 13; s >>>= 0; s ^= s >>> 17; s ^= s << 5; s >>>= 0; return s; }
  var f64 = new Float64Array(1), u32 = new Uint32Array(f64.buffer);
  var xs = [];
  for (var i = 0; i < n; i++) { u32[0] = next(); u32[1] = next(); xs.push(f64[0]); }           // any bits
  var ranges = [1, 10, 1000, 1e-3];
  for (var r = 0; r < ranges.length; r++) for (var i = 0; i < n; i++) { var u = next(); xs.push((u / 4294967296 * 2 - 1) * ranges[r]); }
  return xs;
}
function hex(x) { if (x !== x) return '7ff8000000000000'; var f64 = new Float64Array(1), u32 = new Uint32Array(f64.buffer); f64[0] = x; return ('00000000' + u32[1].toString(16)).slice(-8) + ('00000000' + u32[0].toString(16)).slice(-8); }
function run(n) {
  var xs = makeInputs(n), out = {};
  var one = ['acos', 'acosh', 'asin', 'asinh', 'atan', 'atanh', 'cbrt', 'cos', 'cosh', 'exp', 'expm1', 'log', 'log1p', 'log10', 'log2', 'sin', 'sinh', 'sqrt', 'tan', 'tanh'];
  for (var k = 0; k < one.length; k++) { var f = Math[one[k]], a = []; for (var i = 0; i < xs.length; i++) a.push(hex(f(xs[i]))); out[one[k]] = a.join(''); }
  var two = ['atan2', 'pow', 'hypot'];
  for (var k = 0; k < two.length; k++) { var f = Math[two[k]], a = []; for (var i = 0; i < xs.length; i++) a.push(hex(f(xs[i], xs[(i * 7 + 3) % xs.length]))); out[two[k]] = a.join(''); }
  var a = []; for (var i = 0; i < xs.length; i++) a.push(hex(Math.hypot(xs[i], xs[(i * 7 + 3) % xs.length], xs[(i * 11 + 5) % xs.length]))); out.hypot3 = a.join('');
  a = []; for (var i = 0; i < xs.length; i++) a.push(hex(xs[i])); out.inputs = a.join('');
  return JSON.stringify(out);
}
`;

const browser = await chromium.launch({ executablePath: process.env.PARITY_CHROME_PATH, headless: true });
const page = await browser.newPage();
const session = await page.context().newCDPSession(page);
const reply = await session.send('Runtime.evaluate', { expression: program + '\nrun(' + n + ')', returnByValue: true, timeout: 600000 });
if (reply.exceptionDetails) {
  console.error(JSON.stringify(reply.exceptionDetails).slice(0, 500));
  process.exit(1);
}
const out = JSON.parse(reply.result.value);
writeFileSync(process.argv[4], JSON.stringify({ chrome: browser.version(), n, out }));
console.log(`chrome ${browser.version()} n ${n}`);
for (const name of Object.keys(out).sort()) {
  console.log(`${name} ${createHash('sha256').update(out[name]).digest('hex').slice(0, 16)}`);
}
await browser.close();
