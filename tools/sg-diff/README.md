# sg-diff

Run each JavaScript program in a corpus on two shells and print one JSON
object per difference. The last line is a summary count.

An engine is a command. The runner appends a file path. The file is the
corpus expression wrapped in `print`, so the shell records the value. Each
shell runs that program with indirect eval in a fresh global and writes the
print entries, then `# ok` or `# throw <Name>`. Messages are not compared.

`sg-shell` (package `sg-engine`) is one shell. `node tools/sg/node_shell.js`
is the other. Requires Python 3.11 or newer and Node 20 or newer
(`toWellFormed`).

```
cargo build -p sg-engine
python tools/sg-diff/sg_diff.py \
  --left target/debug/sg-shell \
  --right node tools/sg/node_shell.js \
  --corpus tools/parity_oracle
```

Corpus files are `*_cases.json`. A case is a program when it has a string
`js` field; other cases are skipped. `--generate N` adds N programs from
`tools/parity_oracle/gen_eval_order_cases.py` and deletes that temporary
directory when the run ends. `--limit N` stops after N programs. `--out DIR`
writes each differing program as `<source>-<name>.js`, at most 200 files and
64 KB each. The summary counts how many were saved and how many were dropped.

A shell that exits non-zero, times out, writes more than a megabyte, or
finishes without a final `# ok` or `# throw <Name>` line is an engine error.
The cap is applied while reading, and that process is killed. The same error
on both sides is `both_errors`, not a difference. Reported stdout longer than
4 KB is cut, with a `…(N bytes)` marker.

`--unsupported-exit N`: a program that makes either shell exit with status N is
counted as `unsupported` and is not compared. `sg-shell --engine sg` exits 3 for
a program that needs something the engine does not have yet, so
`--left sg-shell --right env SG_ENGINE=sg sg-shell --unsupported-exit 3` compares
what both can run. It never hides a wrong answer.

Exit 0 only when every program ran on both shells and agreed. Exit 1 when any
difference was reported. Exit 2 when no program was compared, or when
`both_errors` or `engine_errors` is above 0.

The tool lives under `tools/sg-diff/`, which the `tools/sg-*/` gitignore
exception already keeps. CI runs `scripts/tests/test_sg_diff.py` without
building `sg-shell`. The live shell check in that file is lane-only.

## Triage

`triage.py` buckets difference rows by kind and by the first differing token
or error name. It prints a top-N table and one example per bucket.

Kinds are `output`, `throw`, `error-class`, `timeout`, and `crash`. A timeout
on either side is `timeout`. Any other engine error is `crash`, keyed by that
error. One side ending `# ok` and the other `# throw <Name>` is `throw`. Two
different throw names are `error-class`. Every other pair is `output`, keyed
by the first token that differs.

```
python tools/sg-diff/triage.py --in diffs.jsonl --top 10
```

The input is one JSON object per line. Each object has `left` and `right`
stdout, and may have `left_error` or `right_error`. When a row has a `js`
string and a `differs` check is supplied, the example is reduced to a
1-minimal line subsequence that still differs.

The tool lives under `tools/sg-diff/`, which the `tools/sg-*/` gitignore
exception already keeps. CI runs `scripts/tests/test_sg_triage.py`.

## Nightly

`nightly.sh` builds `sg-shell`, runs the corpus against Node, and writes
`diffs.jsonl`, `triage.json`, and `summary.json` into a dated folder under
`--out-root`. That folder must sit outside the repo. The first run saves the
difference names. A later run exits 1 when a name is absent from that last
saved table.

```
bash tools/sg-diff/nightly.sh --out-root /tmp/sg-diff-nightly
```

`--corpus` defaults to `tools/parity_oracle`. `--skip-build` uses the existing
`sg-shell`. CI runs `scripts/tests/test_sg_nightly.py` with fake engines.
