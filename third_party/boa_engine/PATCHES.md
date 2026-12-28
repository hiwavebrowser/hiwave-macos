# Vendored boa_engine 0.22.0 (and boa_parser, boa_ast), with HiWave's patches

Source: crates.io `boa_engine` 0.22.0 (upstream `boa-dev/boa` at `337a3668`,
`core/engine`), the version `Cargo.lock` pins. The first commit that added this
directory is the crate exactly as published; every change since is marked
`HIWAVE PATCH (<name>)` and described in its own file under `patches/`. Wired in through `[patch.crates-io]`
in the workspace `Cargo.toml`. License as upstream (Unlicense OR MIT, see
`Cargo.toml`).

## Adding a patch

Describe it in a new file, `patches/<name>.md`, named after its `HIWAVE PATCH (<name>)` marker. The
first line is `# Patch: <what it does>`, then **Why**, **What** and **Tests** as the others have
them. Then run `python3 scripts/boa_patches_index.py` to add it to the index below, which is
sorted by file name so two PRs adding patches do not collide. Do not add sections to this file;
`scripts/tests/test_boa_patches_index.py` (CI's script guards and the gate's scripts stage) fails
on a stale index or a `## Patch` section here.

## The patches

<!-- patch index: written by scripts/boa_patches_index.py, sorted by file name; do not edit by hand -->
- [array-length-ic](patches/array-length-ic.md): a write to an array's `length` is never inline-cached (`array-length-ic`)
- [array-like-length](patches/array-like-length.md): an array-like's length does not size a reservation (`array-like-length`)
- [arraybuffer-detach-key](patches/arraybuffer-detach-key.md): an ArrayBuffer made by the host can carry a detach key (`arraybuffer-detach-key`)
- [arraybuffer-external-bytes](patches/arraybuffer-external-bytes.md): an ArrayBuffer can view bytes the host owns (`arraybuffer-external-bytes`)
- [arraybuffer-transfer](patches/arraybuffer-transfer.md): ArrayBuffer transfer without `experimental` (arraybuffer transfer)
- [arrow-this](patches/arrow-this.md): `boa_ast` `this` through nested arrow functions (arrow this)
- [bindings-parse-once](patches/bindings-parse-once.md): an embedder's own script is parsed once per context, analysed and compiled per realm (`bindings-parse-once`)
- [block-function-hoisting](patches/block-function-hoisting.md): a function declared in a block is hoisted whatever else the function declares (`block-function-hoisting`)
- [call-path](patches/call-path.md): `return <expression>` is one opcode when nothing runs on the way out (`call-path`)
- [catchable-stack-overflow](patches/catchable-stack-overflow.md): a catchable stack overflow (STR-10)
- [class-element-eval](patches/class-element-eval.md): a direct eval in a class element keeps the bindings around the class (`class-element-eval`)
- [class-field-borrow](patches/class-field-borrow.md): a class field's initializer may change its class (`class-field-borrow`)
- [class-source-text](patches/class-source-text.md): a class constructor's `toString()` is the class's source text (`class-source-text`)
- [computed-data](patches/computed-data.md): computed writes and reads in JavaScript loops
- [computed-key-patterns](patches/computed-key-patterns.md): a computed key in a pattern that was read as an object literal (`computed-key-patterns`)
- [cyclic-to-primitive](patches/cyclic-to-primitive.md): cyclic ToPrimitive and Array join (cyclic to-primitive)
- [date-local-offset](patches/date-local-offset.md): local dates near a daylight-saving change (`date-local-offset`)
- [date-parse-formats](patches/date-parse-formats.md): `Date.parse` reads the formats browsers read (`date-parse-formats`)
- [digits-without-sign](patches/digits-without-sign.md): digits have no sign of their own (`digits-without-sign`)
- [disposable-stack](patches/disposable-stack.md): `DisposableStack`, `AsyncDisposableStack` and `SuppressedError` (`disposable-stack`)
- [early-errors](patches/early-errors.md): early errors, and what stands beside them (`early-errors`)
- [error-detail](patches/error-detail.md): code blocks carry their script's error-detail flag (`error-detail`)
- [error-stack-getter-this](patches/error-stack-getter-this.md): Error.prototype.stack getter throws on a non-object this (`error-stack-getter-this`)
- [escaped-class-modifiers](patches/escaped-class-modifiers.md): escaped class-element modifiers are names (`escaped-class-modifiers`)
- [escaped-get-set-fields](patches/escaped-get-set-fields.md): escaped get and set are class field names (`escaped-get-set-fields`)
- [eval-function-locals](patches/eval-function-locals.md): a function in eval code keeps its own locals in registers (`eval-function-locals`)
- [eval-order](patches/eval-order.md): a left operand is read before the right one can assign (`eval-order`)
- [eval-var-per-call](patches/eval-var-per-call.md): a var declared by one call's direct eval belongs to that call (`eval-var-per-call`)
- [expression-depth](patches/expression-depth.md): one bound for total expression depth (`expression-depth`)
- [func-env-alloc](patches/func-env-alloc.md): a function environment holds its eval-added lists only when a direct eval added a slot (`func-env-alloc`)
- [function-caller](patches/function-caller.md): `caller` and `arguments` of a sloppy function, as Chrome has them (`function-caller`)
- [gc-buffer-bytes](patches/gc-buffer-bytes.md): an ArrayBuffer's bytes are charged to the collector (`gc-buffer-bytes`)
- [gc-external-bytes](patches/gc-external-bytes.md): compiled code and source text are charged to the collector (`gc-external-bytes`)
- [global-lexical-scope-across-scripts](patches/global-lexical-scope-across-scripts.md): global lexical scope across scripts
- [ic-add-transition](patches/ic-add-transition.md): a property add is cached behind a prototype-chain guard (`chain-guard`, `ic-add-transition`)
- [ic-exotic-get](patches/ic-exotic-get.md): a name-read cache hit only where it is what [[Get]] would do (`ic-exotic-get`)
- [ic-hit-handle](patches/ic-hit-handle.md): a cache hit reads the receiver from its register, no handle clone (`ic-hit-handle`)
- [ic-holder-weak](patches/ic-holder-weak.md): an inline cache holds a prototype slot's holder shape weakly (`ic-holder-weak`)
- [ic-holder](patches/ic-holder.md): an inline cache entry is valid only while its slot is (`ic-holder`)
- [ic-mono-write](patches/ic-mono-write.md): a monomorphic own-property write is one address compare (`ic-mono-write`)
- [ic-mono](patches/ic-mono.md): a monomorphic property read is one address compare, and borrows its receiver (`ic-mono`, `ic-hit`)
- [ic-proto-chain](patches/ic-proto-chain.md): a read found two or more prototype levels up is cached behind a chain guard (`ic-proto-chain`)
- [ic-set-dedupe](patches/ic-set-dedupe.md): one inline cache entry per shape (`ic-set-dedupe`)
- [import-contextual-keywords](patches/import-contextual-keywords.md): contextual keywords `of` and `async` in import specifiers (`import-contextual-keywords`)
- [interrupt](patches/interrupt.md): a cross-thread interrupt word
- [intl-default-locale](patches/intl-default-locale.md): Intl's DefaultLocale is the embedder's, en-US until set (`intl-default-locale`)
- [js-perf1](patches/js-perf1.md): whole-number double keys without a string (`js-perf1`)
- [js-perf2-index-access](patches/js-perf2-index-access.md): `a[i]` and `a[i] = v` without the general path (`js-perf2`, item 2)
- [js-perf2-register-copies](patches/js-perf2-register-copies.md): fewer register copies in the bytecode compiler (`js-perf2`, item 6)
- [label-set-continue](patches/label-set-continue.md): `continue` by an outer label of a stacked label set (`label-set-continue`)
- [lazy-reparse](patches/lazy-reparse.md): function bodies compiled at their first call, from their source text (`lazy-reparse`)
- [map-delete](patches/map-delete.md): a Map or Set delete is O(1) (`map-delete`)
- [module-export-end](patches/module-export-end.md): a module may end with `export { a }`, and `export default async () => 1` (`module-export-end`)
- [namespace-trace](patches/namespace-trace.md): a module namespace's binding cache is traced (`namespace-trace`)
- [native-recursion](patches/native-recursion.md): a native-stack budget for built-ins that recurse in Rust (native recursion)
- [obj-literal](patches/obj-literal.md): an object literal is made from a template of its shape (`obj-literal`)
- [object-rest-comma](patches/object-rest-comma.md): object rest before a trailing comma is a syntax error (`object-rest-comma`)
- [param-default-var](patches/param-default-var.md): a `var` named as a parameter starts with the parameter's value (`param-default-var`)
- [paren-no-clone](patches/paren-no-clone.md): a parenthesized expression is moved, not copied (`paren-no-clone`)
- [parse-count](patches/parse-count.md): a read of how many parses a context has begun (`parse-count`)
- [parse-stack-budget](patches/parse-stack-budget.md): a caller can give one parse its own native-stack budget (`parse-stack-budget`)
- [parseint-precision](patches/parseint-precision.md): `parseInt` of a long digit string is rounded once (`parseint-precision`)
- [parser-binding-list-newline](patches/parser-binding-list-newline.md): `boa_parser` binding list across a newline (STR-5)
- [private-symbols](patches/private-symbols.md): symbols no script can see (`private-symbols`)
- [promise-mark-handled](patches/promise-mark-handled.md): a promise can be marked handled without running page code (`promise-mark-handled`)
- [proto-transition-weak](patches/proto-transition-weak.md): a shape's prototype transitions do not keep the prototype (`proto-transition-weak`)
- [regex-exec-result](patches/regex-exec-result.md): an exec result is built from a cached shape (`regex-exec-result`)
- [regex-input-copy](patches/regex-input-copy.md): native string loops cost what the string is long, and the turn budget stops them (`regex-input-copy`, `string-search`, `native-loop-interrupt`)
- [regex-literal-cache](patches/regex-literal-cache.md): a regex literal compiles once per code block (`regex-literal-cache`)
- [regex-match-fast](patches/regex-match-fast.md): a global match runs the matcher in one loop; a substring reuses the kept input copy (`regex-match-fast`, `regex-input-slice`)
- [regex-memory](patches/regex-memory.md): a match that needs too much memory throws, as in Chrome (`regex-memory`)
- [regex-steps](patches/regex-steps.md): a regular expression reads the interrupt word as it matches (`regex-steps`)
- [regex-sticky](patches/regex-sticky.md): a sticky regex tries one position (`regex-sticky`)
- [regexp-by-caller](patches/regexp-by-caller.md): a caller of the parser can check a literal's pattern itself (`regexp-by-caller`)
- [regexp-legacy-statics](patches/regexp-legacy-statics.md): the legacy RegExp statics (`regexp-legacy-statics`)
- [regexp-slash-escape](patches/regexp-slash-escape.md): regexp source keeps an identity-escaped slash (`regexp-slash-escape`)
- [scope-name-index](patches/scope-name-index.md): name lookups in a scope and in declaration instantiation are not scans (`scope-name-index`)
- [shipped-builtins](patches/shipped-builtins.md): built-ins Chrome 148 ships, without `experimental` (`shipped-builtins`)
- [sort-diff](patches/sort-diff.md): a comparator that is `a - b` is not called for two Numbers (`sort-diff`)
- [sort-v8](patches/sort-v8.md): sort in V8's order (`sort-v8`)
- [source-phase-import](patches/source-phase-import.md): static source phase imports parse and fail at link (`source-phase-import`)
- [statement-box](patches/statement-box.md): the rare large statements are boxed (`statement-box`)
- [string-length-part-2](patches/string-length-part-2.md): the second set of string paths keeps to the maximum length (`string-length`, part 2)
- [string-length](patches/string-length.md): strings are no longer than Chrome's maximum (`string-length`)
- [super-set-receiver](patches/super-set-receiver.md): a name-write cache hit writes a data slot only for the receiver's own property (`super-set-receiver`)
- [switch-default-once](patches/switch-default-once.md): a `switch` statement's `default` clause is walked once (`switch-default-once`)
- [switch-tdz](patches/switch-tdz.md): a dead zone for `let`/`const`/`class` declared in a `switch` case (`switch-tdz`)
- [tdz-assign](patches/tdz-assign.md): assigning a `let` or `const` in its temporal dead zone (`tdz-assign`)
- [typed-array-conversion](patches/typed-array-conversion.md): typed array element conversion wraps (ToInt8 ... ToUint32) and rounds half to even (ToUint8Clamp)
- [uint8array-base64](patches/uint8array-base64.md): `Uint8Array` base64 and hex (`uint8array-base64`)
- [update-conversion](patches/update-conversion.md): `++`/`--` convert their operand, and a throwing conversion keeps it (`update-conversion`)
- [using-as-identifier](patches/using-as-identifier.md): `using` is an identifier when it is not a declaration (`using-as-identifier`)
- [using-bindings](patches/using-bindings.md): `using` declarations outside a block are bound (`using-bindings`)
- [using-runtime](patches/using-runtime.md): `using` declarations dispose their resources (`using-runtime`)
- [value-drop-inline](patches/value-drop-inline.md): a value drop is one inline compare unless the value owns a heap pointer (`value-drop-inline`)
- [vm-stats](patches/vm-stats.md): interpreter statistics (`vm-stats`, JS-PERF2 item 4)
- [weak-symbol-keys](patches/weak-symbol-keys.md): symbols as weak keys (`weak-symbol-keys`)
- [work-count](patches/work-count.md): a count of JavaScript work (`work count`)
- [work-counters-gc](patches/work-counters-gc.md): the garbage collector's work counted for the work-counter gate (`work counters`, boa_gc, P4 part 2)
- [work-counters](patches/work-counters.md): bytecode ops counted for the work-counter gate (`work counters`, P4)
<!-- end of patch index -->
