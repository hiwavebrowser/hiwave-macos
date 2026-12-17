// The oracle side of sg-engine's contract (crates/sg-engine/src/lib.rs): run one program by indirect eval in a fresh context with a
// global `print`, and print the normalized output. `node tools/sg/node_shell.js FILE`. The message of an exception is never compared.
'use strict';
const fs = require('fs');
const vm = require('vm');

const source = fs.readFileSync(process.argv[2] === '-' ? 0 : process.argv[2], 'utf8');
const lines = [];
const context = vm.createContext({});
context.print = function print(...args) {
  lines.push(args.map((a) => { try { return String(a); } catch (e) { return '<unprintable>'; } }).join(' '));
};
context.__source = source;
// Indirect eval inside a try, as the contract says: the exception's `name` is read in the program's own realm.
const name = vm.runInContext(
  "(function () { try { (0, eval)(__source); return ''; } catch (e) { " +
    "return (e !== null && typeof e === 'object' && typeof e.name === 'string') ? e.name : 'Uncaught'; } })()",
  context
);
const end = name === '' ? '# ok' : '# throw ' + name;
process.stdout.write(lines.map((l) => l + '\n').join('') + end + '\n');
