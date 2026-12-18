# sg-diff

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
