// The scripts whose error text, position and stack record.mjs asks Chrome for. Each runs as a classic external
// script in a page of its own, `/<name>.js`, unless `module` or `html` says otherwise. The engine's tests quote the
// same sources, so a change here is a change there.
export const DEEP = 'function outer() {\n  middle();\n}\nfunction middle() {\n  inner();\n}\nfunction inner() {\n  null.deep;\n}\nouter();\n';

export const cases = {
  // Property reads and writes.
  read_null: { js: 'var a = 1;\nfunction boom() {\n  null.x;\n}\nboom();\n' },
  read_variable: { js: "var settings = null;\n  settings.theme;\n" },
  read_chain: { js: 'var a = { b: {} };\n  a.b.c.d;\n' },
  read_computed: { js: 'var a = { b: {} };\n  a.c[0];\n' },
  read_computed_name: { js: "var a = {}, k = 'zz';\n  a.c[k + 'y'];\n" },
  read_in_expression: { js: 'var a = {};\nvar y = 1 + a.b.c + 2;\n' },
  read_two_lines: { js: 'var a = {};\na\n  .b\n  .c;\n' },
  read_undefined: { js: 'undefined.boom;' },
  write_null: { js: 'var n = null;\n  n.x = 1;\n' },
  write_computed: { js: 'var n = null;\n  n[0] = 1;\n' },
  write_compound: { js: 'var n = null;\n  n.x += 1;\n' },
  update_null: { js: 'var n = null;\n  n.x++;\n' },
  delete_null: { js: 'var n = null;\n  delete n.x;\n' },
  destructure_null: { js: 'var n = null;\n  var { x } = n;\n' },
  destructure_parameter: { js: 'function f({ x }) {}\n  f(null);\n' },
  getter_throws: { js: "var o = { get x() { throw new Error('g'); } };\n  o.x;\n" },
  setter_throws: { js: "var o = { set x(v) { throw new Error('s'); } };\n  o.x = 1;\n" },
  // Calls.
  call_missing: { js: 'var box = {};\nfunction go() {\n    box.missing(1);\n}\ngo();\n' },
  call_missing_deep: { js: 'var o = { box: {} };\n  o.box.missing(1);\n' },
  call_on_undefined: { js: 'var o = {};\n  o.box.missing(1);\n' },
  call_undeclared: { js: 'undefinedFunctionSECRET();\n' },
  call_void: { js: '(void 0)();\n' },
  call_number: { js: 'var n = 5;\n  n();\n' },
  call_computed: { js: "var o = {}, k = 'q';\n  o[k](1);\n" },
  new_missing: { js: 'var o = {};\n  new o.Thing(1);\n' },
  read_undeclared: { js: '  undefinedName;\n' },
  object_keys_null: {
    js: 'function three() { return Object.keys(null); }\nfunction two() { return three(); }\nfunction one() { return two(); }\none();\n',
  },
  in_operator: { js: "  'a' in 5;\n" },
  instanceof_operator: { js: '  ({}) instanceof 5;\n' },
  const_write: { js: 'const c = 1;\n  c = 2;\n' },
  for_of_number: { js: '  for (var x of 5) {}\n' },
  spread_number: { js: '  Math.max(...5);\n' },
  // Throws.
  deep: { js: DEEP },
  made_then_thrown: { js: "var e = new TypeError('page text'); e.name = 'SECRET_NAME'; throw e;\n" },
  made_in_a_function: { js: "function make() {\n  return new Error('made');\n}\nvar e = make();\n  throw e;\n" },
  throw_symbol: { js: "throw Symbol('SECRET_SYM');\n" },
  throw_number: { js: 'throw 42;\n' },
  throw_dom_exception: { js: "throw new DOMException('m', 'NotFoundError');\n" },
  eval_throws: { js: "var x = 1;\n  eval('null.inEval');\n" },
  eval_function_throws: { js: "eval('function gg(){ throw new Error(\"x\"); }');\n  gg();\n" },
  computed_name: { js: "var o = { ['a b']() { null.deep; } };\no['a b']();\n" },
  caught_native: { js: "  document.createElement('1');\n" },
  // Modules.
  module_throws: { js: 'var a = 1;\nvar b = 2;\n  null.modext;\n', module: true },
  module_throws_error: { js: "  throw new Error('top');\n", module: true },
  module_throws_object: { js: '  throw { a: 1 };\n', module: true },
  module_await_rejected: { js: "  await Promise.reject(new Error('rejected'));\n", module: true },
  module_await_rejected_object: { js: '  await Promise.reject({ a: 1 });\n', module: true },
  module_throws_after_microtask: { js: "await 0;\n  throw new Error('late');\n", module: true },
  module_throws_after_timer: {
    js: "await new Promise(function (r) { setTimeout(r, 5); });\n  throw new Error('later');\n", module: true,
  },
  module_dependency_throws: { js: "import './deep.js';\n", module: true },
  module_does_not_parse: { js: 'var a = 1;\n  var = 2;\n', module: true },
  module_missing_export: { js: "import { nope } from './module_ok.js';\n", module: true },
  module_missing_file: { js: "import './not_there.js';\n", module: true },
  module_bare_specifier: { js: "import 'bare';\n", module: true },
  // import() of modules that fail: the page's own promise.
  dynamic_import: {
    js: "for (const u of ['./not_there.js', 'bare', './module_throws_error.js', './module_does_not_parse.js', './module_missing_export.js'])\n  import(u).catch(function (e) { __log.push('import ' + u + ': ' + e); });\n",
  },
  // A dynamic import() of a module that awaits: the promise waits for it.
  dynamic_import_waits: {
    js: "import('./module_slow.js').then(function (ns) { __log.push('resolved with ' + ns.value + ', done ' + window.slowDone); });\n",
  },
  module_ok: { js: 'export const value = 1;\n', module: true },
  module_slow: {
    js: 'await new Promise(function (r) { setTimeout(r, 30); });\nwindow.slowDone = true;\nexport const value = 7;\n', module: true,
  },
  // A script that does not parse, by tag and inserted.
  does_not_parse: { js: 'var a = 1;\n  var = 2;\n' },
  inserted_does_not_parse: {
    js: "var s = document.createElement('script');\ns.textContent = 'var a = 1;\\n  var = 2;';\n  document.body.appendChild(s);\n",
  },
  inserted_throws: {
    js: "var s = document.createElement('script');\ns.textContent = \"var a = 1;\\n  throw new Error('in');\";\n  document.body.appendChild(s);\n",
  },
  // Console calls.
  console_levels: { js: "console.log('one', 2);\nconsole.info('two');\n  console.warn('three');\nconsole.error('four');\nconsole.debug('five');\nconsole.count('label');\n" },
  console_error_nested: {
    js: "function a() { b(); }\nfunction b() { console.error('x'); console.log('y'); }\na();\n",
  },
  console_error_caught: {
    js: "function three() { return Object.keys(null); }\nfunction two() { return three(); }\nfunction one() { return two(); }\ntry { one(); } catch (e) { console.error('boundary', e); }\nconsole.error('no error argument');\n",
  },
  console_in_eval: { js: "eval(\"console.log('in-eval')\");\n" },
  // An error handed to a timer and thrown there.
  thrown_in_a_timer: { js: "var e = new Error('kept');\nsetTimeout(function () { throw e; }, 0);\n" },
};
