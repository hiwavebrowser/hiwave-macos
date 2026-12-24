# Patch: Intl's DefaultLocale is the embedder's, en-US until set (`intl-default-locale`)

**Why.** INTL-ON (R1 on #1986): `DefaultLocale ( )` was `sys_locale::get_locale()`, the raw OS locale. With the engine's Intl on, the
page's Collator, PluralRules, ListFormat and Segmenter would answer in `fr-CA` or `en-AU` where Chrome says `fr` or `en-GB`, and
disagree with the shim's `en-US`.

**What.** `DefaultLocale ( )` reads a process-wide tag set by `boa_engine::builtins::intl::set_default_locale(tag)` (returns
`false`, and changes nothing, for a tag that is not a well-formed locale identifier) and is `en-US` until then. The OS is no longer
asked. The embedder maps its own host locale (rustkit-common's `host_intl_locale`, Chrome's mapping). Files:
`src/builtins/intl/locale/utils.rs`, `src/builtins/intl/mod.rs`. Marked `HIWAVE PATCH (intl-default-locale)`.

**Tests.** `crates/rustkit-bindings/src/web_intl_native_tests.rs`: the default locale of the engine's Collator, PluralRules and
ListFormat is `en-US` unset and the set tag after; a malformed tag changes nothing.
