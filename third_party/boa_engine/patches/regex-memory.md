# Patch: a match that needs too much memory throws, as in Chrome (`regex-memory`)

**What.** `RuntimeLimits::regexp_memory` (`src/vm/runtime_limits.rs`, 512 MiB) is the most a match may take to remember
its way back. `RegExp::find` (`src/builtins/regexp/mod.rs`) passes it to the vendored regress
(`third_party/regress/PATCHES.md`, `regex-memory`) and throws what Chrome 148 throws beyond it: `RangeError: Maximum call
stack size exceeded`. `Context::regexp_memory` keeps what a match worked in for the next one, 1 MiB at most; it is not
counted as the page's.

**Tests.** `crates/rustkit-js/tests/regex_memory.rs`.
