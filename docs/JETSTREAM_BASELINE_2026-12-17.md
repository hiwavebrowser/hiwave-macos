# JetStream 2 baseline on the Boa fork, 2026-12-17

A one-off measurement of the suite under `tools/stress/run.py --suite jetstream`, written down so later engine work has a starting
point. **Linux x86_64 (12 cores) only.** The Mac numbers may differ; a Mac run of the same commands should replace this when it exists.
The run raises the turn budget to 3600 s (`HIWAVE_STRESS_TURN_BUDGET_MS`), so its score is **not a default-engine score**.

Tree: develop `ec0f178da`, `parity-capture` release build, `HIWAVE_NESTED_CONTEXTS=1`, `HIWAVE_WEBASSEMBLY=1`, no other load on the machine.

## What the numbers say

1. **The five tests that had no score are the wasm tests** (`HashSet-wasm`, `tsf-wasm`, `quicksort-wasm`, `gcc-loops-wasm`,
   `richards-wasm`). `EngineConfig.webassembly` defaults off (`HIWAVE_WEBASSEMBLY=1` turns it on), so the Emscripten glue aborts with
   `no binaryen method succeeded`. With the flag each scores in 7 to 65 s at about 430 MB. The nightly arguments need that flag.
2. **`mandreel` needs about 13 minutes in one turn.** Alone it scores 0.52 in 782 s. The default turn budget (600 s) stops it
   (`Job queue execution timeout`). `ML` alone scores 0.80 in 379 s.
3. **The harness itself cuts a long silent test.** `--stall` defaults to 600 s of silence from the page and reports `hung`; the long
   tests above need `--stall 4000`. A `hung` record with `engine_errors=[]` and a `seconds_since_last_request` near 600 is this.
4. **Resident memory climbs past 6 GB and is not given back between tests (the readings after each step stay flat).** The highest reading is 10,506 MB, taken at the start of the last test; memory is sampled only when each test starts, so a true peak inside a test could be higher. It rises in steps with
   plateaus between them: about +1.9 GB during `multi-inspector-code-load`, +5.2 GB during `first-inspector-code-load`, +1.3 GB during
   `bomb-workers` (each measured between this test's start and the next test's start). A 6144 MB cap (`--max-rss-mb 6144`) ends the run at `first-inspector-code-load`.
   What holds that memory is not yet known.

## Commands

```
HIWAVE_STRESS_TURN_BUDGET_MS=3600000 python3 tools/stress/run.py --suite jetstream --engine hiwave-headless \
  --binary <parity-capture> --skip WSL --skip float-mm.c --skip mandreel --timeout 7200 --stall 4000 \
  --env HIWAVE_NESTED_CONTEXTS=1 --env HIWAVE_WEBASSEMBLY=1 --max-rss-mb 16384
python3 tools/stress/run.py ... --only mandreel --timeout 4000 --stall 4000   # mandreel alone
```

Wall time of the first command: 5252 s. All 61 other sub-scores scored; the suite score is partial (4.94) because `mandreel` was not part of it.

## Per test (score, seconds into the run when the test started, resident MB when it started, growth in MB during it)

| test | score | start t s | rss at start MB | grew during MB |
|---|---|---|---|---|
| UniPoker | 9.22 | 5 | 661 | 40.0 |
| uglify-js-wtb | 1.14 | 68 | 701 | 291.5 |
| typescript | 0.56 | 97 | 993 | 6.8 |
| tsf-wasm | 20.47 | 232 | 1000 | 75.9 |
| tagcloud-SP | 7.1 | 235 | 1076 | 23.1 |
| string-unpack-code-SP | 17.18 | 309 | 1099 | -49.6 |
| stanford-crypto-sha256 | 9.89 | 333 | 1049 | 0.2 |
| stanford-crypto-pbkdf2 | 10.56 | 393 | 1049 | 0.0 |
| stanford-crypto-aes | 7.53 | 448 | 1049 | 0.0 |
| splay | 8.81 | 522 | 1049 | 64.4 |
| segmentation | 0.74 | 589 | 1114 | 700.4 |
| richards-wasm | 3.54 | 800 | 1814 | -73.1 |
| richards | 6.32 | 880 | 1741 | 0.0 |
| regexp | 6.67 | 974 | 1741 | -80.0 |
| regex-dna-SP | 33.75 | 1064 | 1661 | 0.8 |
| raytrace | 3.18 | 1077 | 1662 | 0.0 |
| quicksort-wasm | 116.98 | 1260 | 1662 | 64.0 |
| prepack-wtb | 1.84 | 1260 | 1726 | 93.1 |
| pdfjs | 3.78 | 1281 | 1819 | -61.9 |
| OfflineAssembler | 1.96 | 1444 | 1757 | 1.2 |
| octane-zlib | 0.16 | 1645 | 1758 | 129.2 |
| octane-code-load | 74.16 | 2119 | 1887 | -22.0 |
| navier-stokes | 26.47 | 2124 | 1865 | 0.0 |
| n-body-SP | 13.97 | 2147 | 1865 | 0.0 |
| multi-inspector-code-load | 6.25 | 2190 | 1865 | 1866.6 |
| ML | 0.61 | 2278 | 3732 | 0.0 |
| lebab-wtb | 1.32 | 2760 | 3732 | -7.5 |
| json-stringify-inspector | 8.03 | 2787 | 3724 | 18.6 |
| json-parse-inspector | 4.95 | 2801 | 3743 | 83.9 |
| jshint-wtb | 1.43 | 2822 | 3827 | 3.2 |
| HashSet-wasm | 12.05 | 2847 | 3830 | 128.0 |
| hash-map | 3.25 | 2852 | 3958 | 0.0 |
| gcc-loops-wasm | 6.0 | 3011 | 3958 | -64.0 |
| gbemu | 2.89 | 3038 | 3894 | -137.0 |
| gaussian-blur | 4.78 | 3224 | 3757 | -64.0 |
| FlightPlanner | 14.98 | 3349 | 3693 | 42.9 |
| first-inspector-code-load | 6.42 | 3385 | 3736 | 5197.7 |
| espree-wtb | 0.72 | 3474 | 8934 | 316.3 |
| earley-boyer | 4.75 | 3516 | 9250 | 0.7 |
| delta-blue | 6.96 | 3632 | 9251 | 0.0 |
| date-format-xparb-SP | 8.8 | 3711 | 9251 | 0.0 |
| date-format-tofte-SP | 2.89 | 3780 | 9251 | 0.0 |
| crypto-sha1-SP | 5.44 | 3983 | 9251 | 0.0 |
| crypto-md5-SP | 5.71 | 4093 | 9251 | 0.0 |
| crypto-aes-SP | 6.52 | 4198 | 9251 | 0.0 |
| crypto | 10.2 | 4292 | 9251 | 0.0 |
| coffeescript-wtb | 0.83 | 4351 | 9251 | -22.5 |
| chai-wtb | 2.75 | 4389 | 9228 | 0.0 |
| cdjs | 2.9 | 4405 | 9228 | -30.7 |
| Box2D | 9.73 | 4499 | 9198 | 0.0 |
| bomb-workers | 6.51 | 4556 | 9198 | 1308.0 |
| Basic | 10.0 | 4615 | 10506 | 0.0 |
| base64-SP | 6.01 | 4669 | 10506 | 0.0 |
| babylon-wtb | 1.3 | 4769 | 10506 | 0.0 |
| Babylon | 8.96 | 4795 | 10506 | 0.0 |
| async-fs | 2.68 | 4844 | 10506 | 0.0 |
| Air | 7.6 | 4916 | 10506 | 0.0 |
| ai-astar | 6.51 | 4992 | 10506 | 0.0 |
| acorn-wtb | 0.79 | 5077 | 10506 | 0.0 |
| 3d-raytrace-SP | 7.48 | 5116 | 10506 | 0.0 |
| 3d-cube-SP | 10.37 | 5190 | 10506 | None |

`grew during` is the next test's starting resident size minus this test's, so it is what the test left behind, not its peak; the last test has none (`None`). Scores are JetStream's own (higher is better); they are only
comparable with another run made with the same flags and budget on the same kind of machine.
