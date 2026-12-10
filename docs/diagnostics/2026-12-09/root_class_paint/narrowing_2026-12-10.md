# #1825 narrowing delta: memory and toggle timings (2026-12-10)

Builds (`parity` profile):
- develop is 1b6b31279;
- loadkeep is bdeaa325a, which kept a tree from the load on;
- new is this head, which keeps a tree only after the first root/body paint-only write.

Load was 10-25 throughout.

## One kept tree on elements-load-2x

The `Declared paint compare` log line reports 50,357 boxes. Boxes and their styles alone come to about 148 MB; text runs and other heap data are not counted.

The compare of the new build with the kept tree (`paint_compare_ms` in the frame stages) takes 68-72 ms.

## Peak RSS, sampled by ps every 100 ms (`rss_sampler.py`)

| page | develop | loadkeep | new |
|---|---|---|---|
| elements-load-2x bench (one toggle), run 1 | 2551 MB | 2721 MB | 2510 MB |
| elements-load-2x bench (one toggle), run 2 | 2333 MB | 2428 MB | 2391 MB |
| five toggles (`toggle5.html`), peak | 2185 MB | 1838 MB | 1972 MB |
| five toggles, steady after toggle 2 | 1580-2190 MB (oscillates) | ~1670-1690 MB | ~1410-1430 MB |

On the five-toggle page, develop oscillates because each toggle builds and lays out a forced tree and a frame tree.

## Board replays: peak RSS from `/usr/bin/time -l`, LIVE 8 s, 2 runs each

| site | develop | new |
|---|---|---|
| github | 1110, 1126 MB | 1095, 1124 MB |
| espn | 799, 787 MB | 733, 767 MB |
| yahoo | 1043, 825 MB | 867, 807 MB |

Relayout totals were too noisy at this load to compare.

## Toggle timings

Census bench, one toggle per load:
- develop: forced layout 756-1039 ms, then frame 93-132 ms;
- new: no forced layout, frame 896-1059 ms. That frame is a full build and layout, which keeps its tree.

Five toggles in one document, frame time per toggle in ms:

| toggle | develop | new |
|---|---|---|
| 1 | 989 (forced 899 + frame 89) | 1067 (full build and layout) |
| 2-5 | 895-957 | 419-461 (layout skipped) |
