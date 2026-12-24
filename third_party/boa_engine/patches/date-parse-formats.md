# Patch: `Date.parse` reads the formats browsers read (`date-parse-formats`)

**Why.** The specification fixes one format and leaves others to the implementation. Pages rely on the others:
`new Date('March 10, 2024')`, `'3/10/2024 5:30 PM'`, `'2024/03/10'`, an RFC 2822 date from a feed. All were `Invalid Date`.

**What.** `src/builtins/date/formats.rs`, called by `parse_date` when the formats it knew do not match: V8's rules for
such strings, listed at the top of the file. A string that parsed before gives the same value as before.

**Tests.** `crates/rustkit-js/tests/date_parse_formats.rs` (more than 100 strings, about a third of them no dates).
