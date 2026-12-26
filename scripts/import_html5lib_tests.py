#!/usr/bin/env python3
"""Copy the html5lib parser tests into crates/rustkit-html/tests/html5lib, without what we do not use.

  git clone https://github.com/html5lib/html5lib-tests && git -C html5lib-tests checkout 9329e6469
  python3 scripts/import_html5lib_tests.py html5lib-tests

Left out: the lists of parse errors (we report none), the tests that need a script to run, and the tokenizer's list of
every named character reference (src/entities.rs has its own). Revision 9329e6469 is the last that has the tree
construction tests before they moved to web-platform-tests, and nearest to Chrome 148: later tests follow later
changes to the standard. Where Chrome 148 differs from these, known_failures.txt says so."""
import json
import re
import shutil
import sys
from pathlib import Path

OUT = Path(__file__).parents[1] / "crates/rustkit-html/tests/html5lib"


def tree_tests(text):
    keep, lines, in_document = True, [], False
    for line in text.split("\n"):
        if line == "#data":
            keep, in_document = True, False
        elif line in ("#errors", "#new-errors") and not in_document:
            keep = False
        elif line in ("#document-fragment", "#script-on", "#script-off", "#document") and not in_document:
            keep, in_document = True, line == "#document"
        if keep:
            lines.append(line)
    return "\n".join(lines).rstrip("\n") + "\n"


def tokenizer_tests(text):
    tests = [{k: v for k, v in t.items() if k not in ("description", "errors")} for t in json.loads(text)["tests"]]
    return "".join(json.dumps(t, ensure_ascii=True, separators=(",", ":")) + "\n" for t in tests)


def read(path):
    # A test may hold a carriage return: no newline translation.
    with open(path, encoding="utf-8", newline="") as f:
        return f.read()


def write(path, text):
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(text)


def main():
    source = Path(sys.argv[1])
    shutil.copy(source / "LICENSE", OUT / "LICENSE")
    for kind in ("tree", "tokenizer"):
        (OUT / kind).mkdir(parents=True, exist_ok=True)
    for path in sorted((source / "tree-construction").glob("*.dat")):
        write(OUT / "tree" / path.name, tree_tests(read(path)))
    for path in sorted((source / "tokenizer").glob("*.test")):
        if path.name not in ("namedEntities.test", "xmlViolation.test"):
            out = OUT / "tokenizer" / (re.sub(r"\.test$", "", path.name) + ".jsonl")
            write(out, tokenizer_tests(read(path)))


if __name__ == "__main__":
    main()
