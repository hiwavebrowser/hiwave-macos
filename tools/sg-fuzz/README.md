# sg-fuzz

Build small JavaScript programs from a seed and keep the ones Node finishes
twice in under a second with the same output.

A program is one expression: `let` and `const`, a function, a closure, an
array, an object, a bounded `for` (the limit is a literal 0..3), `try`/`catch`,
and a string operation. The shell file is that expression wrapped in `print`,
which is the wrap `sg-diff` writes, so the saved `*_cases.json` replays there.
Requires Python 3.11 or newer and Node 20 or newer.

```
python tools/sg-fuzz/sg_fuzz.py --seed 1 --count 20 --out tools/sg-fuzz/sample_cases.json
```

`--seed` and `--count` are the whole input. The same pair writes the same
programs. `--count` is how many to try. The file contains only the ones that
were kept. The summary line is `{"seed", "count", "kept"}`.
