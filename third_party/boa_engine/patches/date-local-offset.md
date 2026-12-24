# Patch: local dates near a daylight-saving change (`date-local-offset`)

**Why.** `UTC(t)` takes a local time, but the host was asked for the offset as if that time were UTC, so for the hours
between the two, `new Date(2024, 2, 10, 5)` in New York was an hour off. `toString` and `toTimeString` asked for their
`GMT-0400` part the same way.

**What.** `src/builtins/date/utils.rs`: `utc_t` asks for the offsets a day before and a day after and picks the one that
holds. A local time that occurs twice is the earlier one; one that is skipped is read with the offset before the change,
as the specification says. `time_zone_string` gets the UTC time.

**Tests.** `crates/rustkit-js/tests/date_local_offset.rs` (five zones, against Chrome).
