# Patch: a match made by the embedder's own code leaves the RegExp statics alone (`regexp-statics-embedder`)

**Why.** HiWave's bindings are JavaScript the embedder injects into every page realm, and they run
regexes on paths a page triggers: an index test on a style read, CSS.supports, getComputedStyle,
selectors, URL parsing (about 190 lines of the injected scripts). Each successful match updated
the realm's legacy statics (`regexp-legacy-statics`), so a page reading `RegExp.$1` after touching
the DOM read our match: `if (/(\d+)/.test(x)) el.style.left = RegExp.$1 + 'px'` wrote `px`. In
Chrome the DOM is native code and runs no page-visible regex.

**What.** `Context::set_embedder_regexp_statics_quiet(true)` (`context/mod.rs`): from then on
`legacy_statics::record` returns without recording when the innermost frame's code is the
embedder's (`CodeBlock::error_detail() == ErrorDetail::Embedder`, from `error-detail`: code compiled
under no page scope, and `eval`/`Function` code that code makes). Every built-in that matches
(`exec`, `test`, `match`, `matchAll`, `replace`, `replaceAll`, `search`, `split`) records through
`record`, so one check covers them. A page function the embedder calls runs in its own frame and
still records, as do the page's `eval` and `Function` code. Off by default: a plain `Context`
(test262, the boa tests) records every match as before. rustkit-js turns it on for every
`JsRuntime`.

**Cost.** One flag read, and when set one frame read, per successful match.

**Gap (stated).** A page callback handed to a built-in the embedder calls (`replace(re, pageFn)`)
does not see that call's match in the statics (the match was the embedder's).

**Pin.** `crates/rustkit-js/tests/regexp_legacy_statics.rs`
(`the_embedders_own_matches_leave_the_page_statics`,
`the_pages_matches_update_the_statics_wherever_they_run`) and
`crates/rustkit-bindings/src/regexp_statics_tests.rs` (the bindings' paths a page triggers, and a
listener they dispatch to).
