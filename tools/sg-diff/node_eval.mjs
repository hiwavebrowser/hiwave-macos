// Evaluate one JavaScript file and write its completion value to stdout.
// A thrown exception is `ERR` plus the error name. No extra newline.
import { readFileSync } from "node:fs";

const file = process.argv[2];
if (!file) {
  process.stderr.write("usage: node node_eval.mjs <file>\n");
  process.exit(2);
}
const src = readFileSync(file, "utf8");
let text;
try {
  text = String((0, eval)(src));
} catch (e) {
  text = "ERR " + (e && e.name ? e.name : "Error");
}
process.stdout.write(text);
