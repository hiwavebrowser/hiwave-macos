# Monolith Split & Feature-Flag Retirement Plan (2026-12)

**Status:** Approved by owner (with Atlas review notes) — execution started on `develop` at `e9e4b9832` (after `#2090` / `batch/265c`)  
**Governing rules:** [`docs/REFACTOR_PLAN.md`](../REFACTOR_PLAN.md) & [`CLAUDE.md`](../../CLAUDE.md)

This document records the planned modularization of the three monolith files (`crates/rustkit-layout/src/lib.rs`, `crates/rustkit-bindings/src/dom.rs`, and `crates/rustkit-engine/src/lib.rs`) and the retirement/default-ON roadmap for runtime and Cargo feature flags so all workers can track exact module locations and rebase cleanly.

---

## 1. Locked-In Decisions & Architecture Overview

| Decision | Finalized Choice |
|---|---|
| **PR Granularity** | **One PR per monolith file split** (3 split PRs total, structured as clean internal commits so `git log --follow` stays intact). Flag retirement, syntax simplification, test-folder moves, and behavioral default flips stay in **separate** PRs. |
| **Dead-Flag Ordering** | **Retire verified already-ON dead flags BEFORE splitting** each crate so dead `Off` branches are abandoned and never carried into new modules. |
| **`WRAPPERS_JS` (5,510L)** | Split into **9 focused files** (`crates/rustkit-bindings/src/dom/js/01..09_*.js`) assembled once via `OnceLock<String>` (`&'static str`) inside a single IIFE — every file ≤ 1,100L, zero closure changes, preserves `PARSES_OF_A_LATER_REALM == 6`. |
| **`REQUEST_PATHS` (`replayset.py`)** | **Add `crates/rustkit-engine/src/engine_resources.rs`** once extracted — aligns with REPLAY-FIRST v2 (live A/B when subresource fetch logic changes) without falsely triggering live A/B on layout/style/JS edits. |
| **`rustkit-engine` Tests** | Create `crates/rustkit-engine/src/tests/` and move all 68 inline test modules there via `#[path = "tests/<name>.rs"] mod <name>;` at `lib.rs` root (preserving `use super::*;`). Follow up with a dedicated PR moving/auditing the existing 430 `*_tests.rs` files into `src/tests/`. |
| **WRY Fallback & `boa` Feature** | **Drop the WRY fallback entirely** in `hiwave-app` (remove `HIWAVE_RUSTKIT_CHROME=0`, `HIWAVE_CONTENT_THREAD=0` in `hiwave-app`, `hiwave-app`'s `rustkit` feature, `wry` dependency, and WRY-only checks in `tools/real_window/driver.py`). Keep `rustkit-js`'s `boa` Cargo feature intact while `sg-engine` is in progress. |

---

## 2. PR Roadmap

1. **PR 1 — `refactor(flags): retire verified already-default-on flags + save refactor plan doc`** *(in progress)*
2. **PR 2 — `refactor(split): modularize crates/rustkit-layout/src/lib.rs`** (25,850L → ~1,200L)
3. **PR 3 — `refactor(split): modularize crates/rustkit-bindings/src/dom.rs`** (10,450L → ~200L `dom/mod.rs` + `dom/js/01..09_*.js`)
4. **PR 4 — `refactor(split): modularize crates/rustkit-engine/src/lib.rs`** (66,093L → ~3,650L + `src/tests/`)
5. **PR 5 — `refactor(simplify): behavior-preserving syntax reduction & deduplication across layout, bindings, and engine`** (~1,700–2,160L removed)
6. **PR 6 — `chore(engine): move 430 *_tests.rs into src/tests/ and audit antiquated tests`**
7. **PR 7 — `feat(engine): make HIWAVE_RAF_ONE_ROUND always on and remove switch`**
8. **PR 8 — `feat(canvas): make HIWAVE_GPU_CANVAS always on and remove env switch`**
9. **PR 9 — `perf(engine): reconcile and enable RUSTKIT_RETAINED_STYLES + RUSTKIT_INCREMENTAL_LAYOUT + RUSTKIT_FORCED_REUSE by default`**
10. **PR 10 — `feat(media): thoroughly test and enable media-avf unconditionally on macOS`** (requires full macOS real-window playback & teardown testing before flip)
11. **PR 11 — `feat(app): wire hiwave-profile encrypted cookie persistence`**
12. **PR 12 — `feat(app): drop WRY fallback, HIWAVE_RUSTKIT_CHROME=0, and hiwave-app rustkit feature`**

### Open-PR Rebase Map (Checked at `#2090` landing)

| Open PR(s) | Monolith Overlap | Target File After Split |
|---|---|---|
| `#1809`, `#2020`, `#2041`, `#2043`, `#2068`, `#2083`, `#2089` | None | Zero conflict before or after split |
| `#1749` (`fix/placeholder-default-color`) | `crates/rustkit-layout/src/lib.rs` (1 fn) | `crates/rustkit-layout/src/paint/form.rs` (`render_form_control`) |
| `#2084` (`fix/805-replacewith-validate`) | `crates/rustkit-bindings/src/dom.rs` | `crates/rustkit-bindings/src/dom/mutate.rs` + `crates/rustkit-bindings/src/dom/js/03_node_element_mutation.js` |
| `#2085` (`fix/990-enter-shift`) | `crates/rustkit-engine/src/lib.rs` | `crates/rustkit-engine/src/engine_input.rs` / `crates/rustkit-engine/src/engine_forms.rs` |
| `#1986` (`talos/intl-on`) | `crates/rustkit-engine/src/lib.rs` | `crates/rustkit-engine/src/lib.rs` root (`mod intl_default_locale_tests;`, stays in `lib.rs`) |

---

## 3. Hard Invariants & Five Repo/CI Guards

Every pure-refactor PR (PRs 1–6) enforces [`docs/REFACTOR_PLAN.md`](../REFACTOR_PLAN.md):
- **Zero external API breakage:** Every `pub` item at `rustkit_bindings::dom::*`, `rustkit_layout::*`, and `rustkit_engine::*` remains re-exported at the exact same path.
- **Exact test-count parity:** Record `--list` count before and verify `after == before` (zero dropped tests). *Exception for PR 1:* retiring dead env-var parsers removes 7 pure env-parser unit tests (declared explicitly in #2091; workspace `#[test]` count 8,470 → 8,463).
- **26/26 byte-identical parity campaign** (`scripts/parity_test.py`) and identical WPT Tier-1 pass/fail set (`scripts/wpt_tier1.py`).
- **Zero new compiler/clippy warnings** (`scripts/gate0/warnings.py`).
- **Preserve `use super::*;`:** Keep `#[cfg(...test...)] mod *_tests;` at crate root in `lib.rs` (using `#[path = "tests/<name>.rs"]` for tests in `src/tests/`) and `pub(crate) use` re-exports in `lib.rs` for moved internal symbols.

Five repo/CI guards updated in lockstep with their split PR:
1. `crates/rustkit-bindings/src/host_object_tests.rs:52` — walks `src/` recursively in **PR 3** instead of `["lib.rs", "dom.rs"]`.
2. `crates/rustkit-bindings/src/binding_parse_once_tests.rs` — `dom/js/01..09_*.js` assembled once via `OnceLock<String>` -> `&'static str` passed to `runtime.install_with_host(...)` in **PR 3**, preserving `PARSES_OF_A_LATER_REALM == 6` and `dom::wrappers_js()`.
3. `scripts/gate/stages.py:1090` & `scripts/tests/test_gate_rw_smoke.py:30-44` — add `engine_input.rs` and `engine_forms.rs` to `RW_FULL_PATHS` and update `RW_ENGINE_LIB` in **PR 4**.
4. `scripts/gate0/baseline-engine-app.txt` — update moved file paths in **PR 4** (and clean up unused warnings in **PR 5**).
5. `scripts/gate/replayset.py:46-55` (`REQUEST_PATHS`) & `scripts/tests/test_gate_replayset.py` — add `crates/rustkit-engine/src/engine_resources.rs` in **PR 4**.

---

## 4. Detailed PR Specifications

### PR 1 — Retire Verified Already-Default-ON Flags (Behavior-Preserving)
- **`rustkit-engine` (12 already-ON flags):** `RUSTKIT_RULE_INDEX_PARTS`, `RUSTKIT_SHEET_CACHE` (keep `#[cfg(test)]` override for equivalence tests), `RUSTKIT_INCREMENTAL_RESTYLE`, `RUSTKIT_TREE_REUSE`, `RUSTKIT_STYLE_SHARE` (keep `#[cfg(test)]` override for equivalence tests), `RUSTKIT_ANIMATION_REPAINT`, `RUSTKIT_SCRIPT_RESTYLE`, `RUSTKIT_RESTYLE_REPAINT`, `HIWAVE_WINDOW_SCROLL`, `HIWAVE_NET_RUNTIME` & `HIWAVE_NET_WORKERS` (hardcode 2 workers, keep `#[cfg(test)]` `PAGE_POLLED` test seam), `HIWAVE_FRAME_SPARES`.
- **`rustkit-layout` (5 already-ON flags):** `RUSTKIT_L0`, `RUSTKIT_LAYOUT_MEMO` & `RUSTKIT_LAYOUT_MEMO_MIN` (keep per-thread overrides for tests), `RUSTKIT_WORD_SHAPE`, `RUSTKIT_TEXT_PASS_MEMO` (keep `#[cfg(test)]` verify/off overrides where unit tests assert A/B equivalence).
- **`rustkit-js` / `hiwave-app` / `rustkit-http` (3 already-ON flags):** `HIWAVE_BINDINGS_PARSE_ONCE`, `HIWAVE_RUSTKIT_CHROME_ALPHA`, and `rustkit-http`'s rollback `native-tls` Cargo feature.

### PR 2 — Split `crates/rustkit-layout/src/lib.rs` (25,850L → ~1,200L)
1. Inline tests (9 modules, 292 tests, ~8,895L) → sibling `*_tests.rs` files (`layout_core_tests.rs`, `paint_list_tests.rs`, `inline_float_tests.rs`, `hit_stack_tests.rs`, plus the 8 named modules).
2. Leaf subsystems → `float_ctx.rs`, `text_measure.rs`, `hit_test.rs`.
3. `paint/` directory module → `paint/{mod,command,clip,background,border_outline,text,form}.rs`.
4. `replaced_forms.rs` & `positioned.rs`.
5. `inline_layout.rs`, `baseline.rs`, `block_layout.rs`, `block_sizing.rs`.

### PR 3 — Split `crates/rustkit-bindings/src/dom.rs` (10,450L → ~200L `dom/mod.rs`)
1. `src/dom.rs` → `src/dom/mod.rs`, `src/dom/tests.rs`, update `host_object_tests.rs`.
2. Leaf modules → `dom/{types,serialize,dirty_reach,query,controls,node_info}.rs`.
3. Core host & mutation → `dom/{host,layout_sync,mutate,host_fns}.rs`.
4. `WRAPPERS_JS` → `dom/js/01_prelude_events_registry.js` through `09_event_target_doc_bridges.js` assembled once via `OnceLock<String>`.

### PR 4 — Split `crates/rustkit-engine/src/lib.rs` (66,093L → ~3,650L)
1. 68 inline test modules → `crates/rustkit-engine/src/tests/<name>.rs` registered at `lib.rs` root via `#[path = "tests/<name>.rs"]`.
2. `css_values/{mod,color_gradient,box_layout,transform_grid}.rs` + `var()`/`light-dark()` into `custom_properties.rs`.
3. `selector_match.rs`, `selector_index.rs`, `rule_index.rs`.
4. `style_share.rs`, `style_memo_restyle.rs`.
5. `style_apply.rs`, `style_cascade.rs`.
6. `layout_build.rs`, `box_build.rs`, `svg_layout.rs`.
7. `computed_snapshot.rs`, `export_json.rs`.
8. `engine_input.rs`, `engine_forms.rs` (+ `scripts/gate/stages.py` & `test_gate_rw_smoke.py`).
9. `engine_live.rs`, `engine_anim_frame.rs`.
10. `script_budget.rs`, `engine_scripts.rs`, `engine_nav.rs`.
11. `engine_resources.rs`, `engine_fonts.rs`, `engine_render.rs` (+ `scripts/gate/replayset.py` & `test_gate_replayset.py` & Gate 0 baseline).

### PR 5 — Behavior-Preserving Syntax Reduction & Deduplication
- `rustkit-layout`: unify `layout_block_children` / `layout_block_children_with_collapse_run`, extract `font_size_px` / `resolve_height_length` / `resolve_non_percent_px` / `content_size_for_box_sizing`, unify float search & polygon clip helpers.
- `rustkit-bindings`: `HostReg` + `register_control_writer` in `dom/host_fns.rs`, `currentSlot(node)` in `09_event_target_doc_bridges.js`.
- `rustkit-engine`: unify 3× view constructors, generic `TlsCellGuard`/`TlsRefCellGuard`, `env_once!` helper, sub-dispatch `apply_style_property_with_weight`, clean up Gate 0 baseline warnings.

### PR 6 — Move & Audit Existing 430 `*_tests.rs` Into `crates/rustkit-engine/src/tests/`
- Audit relative fixture paths (`include_str!`/`include_bytes!`/`Path`), relocate active test files via `#[path = "tests/<name>.rs"]`, and explicitly flag any superseded/antiquated tests.

### PRs 7–12 — Standalone Behavioral Flips & WRY Removal
- One feature per PR, each fully gated (real-site / real-window / MotionMark / playback): `HIWAVE_RAF_ONE_ROUND` (PR 7, including narrowing the `paint_animation_frame` double-count guard to presampled views and resetting `PRESAMPLED_FRAME` via a Drop guard), `HIWAVE_GPU_CANVAS` (PR 8), `RUSTKIT_RETAINED_STYLES` + `RUSTKIT_INCREMENTAL_LAYOUT` + `RUSTKIT_FORCED_REUSE` (PR 9), macOS playback-verified `media-avf` (PR 10), `hiwave-profile` cookie wiring + `persist_cookies` Settings toggle (default on, deletes stored cookies when off, skips Keychain on unattended harnesses) (PR 11), full WRY fallback & `hiwave-app/rustkit` feature removal (PR 12).

---

## 5. Flags Explicitly Deferred or Kept

- **Deferred (need feature completion before flipping):** `HIWAVE_NESTED_CONTEXTS`, `HIWAVE_WEBASSEMBLY`, `HIWAVE_LAZY_FN`, `HIWAVE_VIEW_PER_TAB`.
- **Kept (diagnostic, profiling, test-harness & build switches):**
  - Cargo: `rustkit-engine/headless`, `hiwave-app/test-hooks`, `flight-recorder`, `rustkit-js/boa`, `rustkit-http/test-hooks`, `rustkit-image/test-hooks`, `rustkit-compositor/test-support`, `script-phase-tracing`.
  - Env vars: `HIWAVE_TEST_*`, `HIWAVE_RUSTKIT_CHROME_EVAL`, `HIWAVE_RUSTKIT_PANEL_PROBE`, `HIWAVE_REPLAY_PROXY`, `HIWAVE_STRESS_TURN_BUDGET_MS`, `HIWAVE_CONSOLE_LOG`, `HIWAVE_BENCH_HOOKS`, `HIWAVE_FLIGHT_RECORDER`, `HIWAVE_FRAME_LOG*`, `HIWAVE_STALL_LOG`, `HIWAVE_RELAYOUT_LOG`, `HIWAVE_DEBUG`, `HIWAVE_DIAG`, `HIWAVE_SHIELD_OFF`, `HIWAVE_CONTENT_STACK_MB`, `HIWAVE_DEVTOOLS_*`, `RUSTKIT_VM_STATS*`, `RUSTKIT_WORK_COUNTERS`, `RUSTKIT_CASCADE_TIMING`, `RUSTKIT_PAINT_PROBE`, `RUSTKIT_HIDE_SCROLLBARS`/`RUSTKIT_SHOW_SCROLLBARS`, `REALSITE_HAR_KEEP_IMAGES`, `RK_NO_POS`/`RK_NO_PSEUDO_POS`.

---

## 6. Completed Module Map (Updated As Each Split PR Lands)

### PR 2 (`#2092`) — `crates/rustkit-layout/src/lib.rs` (25,850 → 1,672 lines)
- **Production modules (16 files):** `float_ctx.rs`, `text_measure.rs`, `hit_test.rs`, `paint/{mod,command,clip,background,border_outline,text,form}.rs`, `replaced_forms.rs`, `positioned.rs`, `inline_layout.rs`, `baseline.rs`, `block_layout.rs`, `block_sizing.rs`.
- **Test files (12 sibling `*_tests.rs`):** `layout_core_tests.rs`, `paint_list_tests.rs`, `inline_float_tests.rs`, `hit_stack_tests.rs`, plus the 8 named inline test modules moved out verbatim.

### PR 3 (`#2093`) — `crates/rustkit-bindings/src/dom.rs` (10,461 → 88 lines in `dom/mod.rs`)
- **Rust modules (10 files + `tests.rs`):** `dom/{mod,types,host,layout_sync,mutate,dirty_reach,query,controls,serialize,node_info,host_fns,tests}.rs`.
- **JS wrapper chunks (9 files, assembled once via `OnceLock<String>` in `dom::wrappers_js()`):** `dom/js/01_prelude_events_registry.js`, `02_slots_interfaces_media.js`, `03_node_element_mutation.js`, `04_forms_adjacent_classlist.js`, `05_geometry_computed_style.js`, `06_inline_style.js`, `07_selectors_range_selection.js`, `08_hittest_resources_input.js`, `09_event_target_doc_bridges.js`.

### PR 4 — `crates/rustkit-engine/src/lib.rs` (66,694 → 5,780 lines, ~3,870 production lines + `src/tests/` declarations)
- **CSS & custom properties (5 files):** `css_values/{mod,color_gradient,box_layout,transform_grid}.rs`, `var_resolve.rs`.
- **Selectors, style cascade & memoization (8 files):** `selector_match.rs`, `selector_index.rs`, `rule_index.rs`, `style_cascade.rs`, `style_apply.rs`, `style_share.rs`, `restyle_plan.rs`, `style_memo.rs`.
- **Layout, SVG & snapshots (5 files):** `layout_build.rs`, `box_build.rs`, `svg_layout.rs`, `computed_snapshot.rs`, `export_json.rs`.
- **Engine runtime, input, forms, live loop, scripts, nav, resources, fonts & render (11 files):** `engine_input.rs`, `engine_forms.rs`, `engine_live.rs`, `engine_anim_frame.rs`, `script_budget.rs`, `engine_scripts.rs`, `engine_script_flush.rs`, `engine_nav.rs`, `engine_resources.rs`, `engine_fonts.rs`, `engine_render.rs`.
- **Extracted inline test modules (73 files in `crates/rustkit-engine/src/tests/`):** all 71 inline `#[cfg(...test...)] mod ...` blocks extracted verbatim via `#[path = "tests/<name>.rs"]`, with `mod tests` split across `tests/lib_tests.rs` + `lib_tests_part1.rs` + `lib_tests_part2.rs` so every file stays ≤ 2,500 lines.
- **Gate guards updated in lockstep:** `scripts/gate/stages.py` (`RW_FULL_PATHS` + `RW_ENGINE_LIB` → `engine_input.rs`), `scripts/gate/replayset.py` (`REQUEST_PATHS` + `engine_resources.rs`), and `scripts/gate0/baseline-engine-app.txt` (moved warning paths only).
