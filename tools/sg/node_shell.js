// The oracle side of sg-engine's contract (crates/sg-engine/src/lib.rs): run one program by indirect eval in a fresh context with a
// global `print`, run promise jobs to completion, and print the normalized output. `node tools/sg/node_shell.js FILE`.
// The message of an exception is never compared; a job cannot change the end (rejections and job exceptions are ignored).
'use strict';
const fs = require('fs');
const vm = require('vm');

// A rejection nobody handles, or an exception inside a job, must not end this process or the program's end.
process.on('unhandledRejection', () => {});
process.on('uncaughtException', () => {});

const source = fs.readFileSync(process.argv[2] === '-' ? 0 : process.argv[2], 'utf8');
const lines = [];
const context = vm.createContext({});
context.print = function print(...args) {
  const parts = args.map((a) => { try { return String(a); } catch (e) { return '<unprintable>'; } });
  lines.push(parts.join(' ').toWellFormed());
};
context.__source = source;
// Indirect eval inside a try, as the contract says: the exception's `name` is read in the program's own realm, once, and a
// throwing getter is `Uncaught`. The end is null when the program ends normally.
const end = vm.runInContext(
  "(function () { try { (0, eval)(__source); return null; } catch (e) { " +
    "var name = 'Uncaught'; " +
    "try { if (e !== null && typeof e === 'object') { var n = e.name; if (typeof n === 'string') name = n.toWellFormed(); } } catch (_) {} " +
    "return name; } })()",
  context
);
// Promise jobs of the context run on this process's microtask queue; a macrotask runs after they have all drained.
setImmediate(() => {
  const last = end === null ? '# ok' : '# throw ' + end;
  process.stdout.write(lines.map((l) => l + '\n').join('') + last + '\n');
});
