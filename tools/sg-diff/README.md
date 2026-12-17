# sg-diff

Run each JavaScript program in a corpus on two engines and print one JSON
object per difference. The last line is a summary count.

An engine is a command. The runner appends a file path. The engine evaluates
that file and writes the completion value to stdout, with no extra newline.
`node_eval.mjs` does this for Node. `sg-boa` (package `tools/sg-diff/boa`) does
this for the vendored Boa fork.

```
cargo build -p sg-boa
python tools/sg-diff/sg_diff.py \
  --left node tools/sg-diff/node_eval.mjs \
  --right target/debug/sg-boa \
  --corpus tools/parity_oracle
```

Corpus files are `*_cases.json`. A case is a program when it has a string
`js` field; other cases are skipped. `--generate N` adds N programs from
`tools/parity_oracle/gen_eval_order_cases.py` without rewriting the copy in
the tree. `--limit N` stops after N programs.

Exit 0 when the engines agree. Exit 1 when any difference was reported.
