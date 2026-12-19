# INTL-PARITY: where the intl402 gap comes from (2026-12-16)

Measured on develop 822b990a8 with `crates/rustkit-js/examples/test262.rs` (release), test262 at e4a5a93, 3,394 files under `test/intl402` (fyi counts 3,421: its file set is 27 files larger, so numbers here are ours, not fyi's). A file passes when every mode passes. Counts only; no timing was used to judge anything.

## 1. Configuration (what is compiled in)

- `boa_engine`'s `intl` feature is **off**. Boa's defaults are `float16, xsum, temporal`; `rustkit-js` adds only `annex-b`. No ICU4X crate and no locale data is in the build.
- Pages get `Intl` from `crates/rustkit-bindings/src/web_intl.js` (a JS shim, en-US only by its own header; it returns early if `Intl.NumberFormat` already exists) plus CLDR likely-subtags from `web_intl_likely.rs`.
- The test262 runner is a bare Boa context: **it loads neither**, so `Intl` does not exist there. Every NumberFormat, DateTimeFormat, Locale, Collator, ListFormat, Segmenter, PluralRules, DisplayNames, DurationFormat, RelativeTimeFormat and Intl file fails 100% in `trench/test262/expectations.txt`. The 1,951 passes (3,394 - 1,443 listed) are Temporal (1,925) and a few String/Date/BigInt/Number files.

## 2. Three arms (same runner, same files)

| bucket | files | no Intl (today's runner) | web_intl.js shim prepended | Boa `intl_bundled` |
|---|---:|---:|---:|---:|
| Temporal | 2040 | 1925 | 1936 | 1936 |
| NumberFormat | 251 | 0 | 129 | 127 |
| DateTimeFormat | 246 | 0 | 99 | 93 |
| Locale | 190 | 0 | 85 | 107 |
| DurationFormat | 110 | 0 | 0 | 0 |
| ListFormat | 81 | 0 | 64 | 81 |
| RelativeTimeFormat | 80 | 0 | 58 | **0** |
| Segmenter | 79 | 0 | 57 | 79 |
| Intl | 66 | 0 | 20 | 35 |
| Collator | 65 | 0 | 47 | 65 |
| DisplayNames | 57 | 0 | 4 | 4 |
| PluralRules | 53 | 0 | 28 | 50 |
| (root) / String / Date / BigInt / Number / other | 76 | 26 | 42 | 70 |
| **total** | **3394** | **1951** | **2569** | **2647** |

- Method check: the no-Intl arm reproduces the committed expectations exactly (1,951).
- The shim arm prepends `web_intl.js` to each file (module/raw files untouched) with `__rk` stubbed, so `Locale.maximize` has no likely-subtags data there.
- Shim and ICU overlap on 2,403 files; 166 pass only with the shim, 244 only with ICU, 581 with neither. ICU loses no file the baseline passed; the shim loses 10.
- The gap to V8 (3,378 of 3,421 by fyi) is ~1,400 files. Turning `intl_bundled` on closes about half (+696); the rest is missing Intl surface.
- Not run: upstream Boa. This does not say whether fyi's upstream Boa score has `intl` on.

## 3. What Boa's own Intl lacks

A probe of `typeof Intl.X` under `intl_bundled`: present are Collator, DateTimeFormat, ListFormat, Locale, NumberFormat, PluralRules, Segmenter, getCanonicalLocales. **Absent: RelativeTimeFormat, DisplayNames, DurationFormat, supportedValuesOf.** `web_intl.js` has RelativeTimeFormat (58 files). So switching `intl` on while the shim returns early would *remove* RelativeTimeFormat from pages. The shim must fill what Boa lacks, not step aside whole.

## 4. Cost (release test262 runner as the stand-in; the app binary was not measured)

- Binary: 10,790,056 -> 25,952,896 bytes (+15.16 MB; text +15.1 MB). The bundled provider is ~13.7 MB of postcard data for all locales (`boa_icu_provider` 0.22.0, e.g. locale 4.6 MB, segmenter 4.3 MB, datetime 3.7 MB, collator 1.1 MB).
- Startup resident size on a trivial test, 5 paired runs: 11.4-11.8 MB -> 12.4-12.6 MB (+~0.9 MB). Wall time was below the clock's resolution in both.
- After using 5 constructors in 6 locales (de, ja, ar, hi, th, fr): 15.5-15.9 MB (+~3.1 MB over idle). Data loads on use.
- Build: `Cargo.lock` gains ~360 lines (icu_*, postcard, databake, sys-locale...) and `zerofrom` 0.1.6 -> 0.1.8 had to be updated (the vendored boa_engine needs ^0.1.8).
- A trimmed provider (fewer locales) was not built; the per-locale breakdown above is from file sizes, not a measured trim.

## 5. What fails with ICU on (ceilings, not promises)

| bucket | failing | top reasons |
|---|---:|---|
| DateTimeFormat | 153 | 60 "not a callable function" (a missing method; which one is not yet read), 12 Temporal `valueOf` not supported |
| NumberFormat | 124 | 24 not callable, 22 "Magnitude or number of digits exceeded", 18 unimplemented |
| DurationFormat | 110 | constructor absent |
| Temporal (in intl402) | 104 | 27 Temporal objects given to DateTimeFormat (`valueOf` not supported) |
| Locale | 83 | 31+12 not callable |
| RelativeTimeFormat | 80 | constructor absent (shim has 58) |
| DisplayNames | 53 | constructor absent |
| Intl (root) | 31 | 20 not callable |

## 6. Rows, ordered by files gained per change

All are tier full; each needs red tests from test262 itself and a Chrome 148 pin wherever output is pinned. None is started.

1. **INTL-ON** (+696 on the runner; real pages gain every locale instead of en-US): enable `intl_bundled`; make `web_intl.js` install only what is missing (RelativeTimeFormat first) instead of returning early; pin en-US output on the common calls (`toLocaleString`, `Intl.NumberFormat`/`DateTimeFormat` defaults) against Chrome 148 and run the real-site board, because every page that formats a number or date changes engine. The size and data-set choice (+15 MB all locales, or a trimmed set) is the owner's product call.
2. **INTL-DTF-METHODS** (<= 153): read what the 60 "not a callable" files call; likely a short list of missing methods, then Temporal arguments.
3. **INTL-NF** (<= 124): the not-callable and digit-range families.
4. **INTL-DURATIONFORMAT** (<= 110): new constructor; nothing exists today.
5. **INTL-TEMPORAL-FORMAT** (<= 104): DateTimeFormat taking Temporal objects.
6. **INTL-LOCALE** (<= 83).
7. **INTL-RTF** (<= 80, 58 of them already pass under the shim: keep them through row 1, then native if worth it).
8. **INTL-DISPLAYNAMES** (<= 53) and `Intl.supportedValuesOf`.

Raw evidence (per-file arm results, the two runners, the shim suite) is outside the repo in `.talos-evidence/intl-parity/`.
