# CSS custom-property oracle

`pages.txt`: the 100 testharness pages of WPT `css/css-variables` and `css/css-properties-values-api` at the WPT pin
in `trench/wpt/MANIFEST.json` (a6f29b0be). `chrome148.jsonl`: Chrome for Testing 148.0.7778.216 on those pages
(Windows, 2026-12-15): 1621 subtests, 1543 PASS, 2 pages ERROR. Run it with `scripts/css_variables_oracle.py`.

**Font-dependent subtests.** `css-properties-values-api/font-property-unit-cycles.tentative.html` tests `cap`, `ch`,
`ic` and `ex` units inside `font-*` calc(), which depend on the installed fonts. On the Windows machine that made
this file, 30 of its 95 subtests FAIL; on Aftermath's Chrome for Testing 148 nine of those PASS (comment
7753304036 on #1929). Everything else reproduced. For the engine arms, run Chrome on the same machine as the engine
(regenerate `chrome148.jsonl` there with `scripts/css_variables_oracle.py chrome`); numbers across machines differ by
at most those nine subtests.

#1929 measured on Aftermath (Chrome and engine on the same machine): develop `079f14506` matches 613 of Chrome's
1543 passing subtests, the branch `42e22b037` 686; the branch gains 73 and loses none.
