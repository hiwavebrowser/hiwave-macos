# sg-fuzz

Build JavaScript programs from a seed and keep the ones Node finishes
twice in under a second with the same output.

A program is one expression, larger than a single block. It has `let` and
`const`, functions, a closure, arrays, objects, bounded `for` loops (each
limit is a literal 0..3), `try`/`catch`, string operations, `switch`,
labelled `break` and `continue`, destructuring, spread, a template literal,
a getter and a setter, a class, a generator, number formatting
(`toFixed`, `toPrecision`, `toString` with a radix), including the
out-of-range `toFixed` and `toPrecision` throws, `-0`, `1e21`, `5e-324`,
`NaN`, the `2**53` neighbours, and `(1.005).toFixed(2)`, `JSON.stringify`
of ordinary values and of a lone surrogate, strings with surrogate pairs,
a stable `Array` sort plus a comparator that always returns 1, and `Date`
from a fixed timestamp via `toISOString`, including a timestamp outside
the valid range. The shell file is that
expression wrapped in `print`, which is the wrap `sg-diff` writes, so the
saved `*_cases.json` replays there.
Requires Python 3.11 or newer and Node 20 or newer.

```
python tools/sg-fuzz/sg_fuzz.py --seed 1 --count 20 --out tools/sg-fuzz/sample_cases.json
```

`--seed` and `--count` are the whole input. The same pair writes the same
programs. `--count` is how many to try. The file contains only the ones that
were kept. The summary line is `{"seed", "count", "kept"}`. `--stats` adds
`dropped` (`slow`, `error`, `unstable`) and the `size` distribution of the
kept programs (`min`, `median`, `max` source length).

`minimize(src, differs)` drops lines until the text is 1-minimal and `differs`
is still true. A program that does not differ is returned unchanged.
`repro_text` returns that text, or nothing when it is still over 10 KB.
