#!/usr/bin/env python3
"""docs/CHROME-DERIVED-CODE.md names every source file that says it is a translation.

- A tracked source file whose opening comment says it is (or holds the tests of) a Rust translation or port of
  something is named in the document: by its full path, or by its folder and file name on one line.
- Every path of ours that the document names (under crates/, third_party/boa_*/ or third_party/regress/) exists.

It reads what a file says about itself. An adaptation that does not say so is not found.
Runs in CI's script guards and the gate's scripts stage (pytest scripts/tests), or: python3 <this file>.
"""
import re
import subprocess
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DOC = REPO / "docs" / "CHROME-DERIVED-CODE.md"
SOURCES = (".rs", ".js", ".mjs", ".wgsl")
HEAD_LINES = 40

COMMENT = re.compile(r"^\s*(?://[/!]?|/\*+!?|\*/?|#)\s?")
SAYS_SO = re.compile(r"\bRust (?:translation|port)\b|\bported from its \w+ source\b", re.I)


def opening_comment(text):
    """The comment lines among the first HEAD_LINES, joined, so a phrase may wrap over a line's end."""
    lines = text.splitlines()[:HEAD_LINES]
    return " ".join(COMMENT.sub("", line).strip() for line in lines if COMMENT.match(line))


def says_it_is_a_translation(text):
    return bool(SAYS_SO.search(opening_comment(text)))


def is_named(path, doc):
    """`path` in full, or its folder (with the slash) and its file name, each in backticks, on one line."""
    folder, _, name = path.rpartition("/")
    return any("`%s`" % path in line or ("`%s/`" % folder in line and "`%s`" % name in line)
               for line in doc.splitlines())


def named_paths(doc):
    return sorted(set(re.findall(r"`((?:crates|third_party/(?:boa_\w+|regress))/[^`\s]+)`", doc)))


def tracked_sources():
    out = subprocess.run(["git", "ls-files", "-z", "crates", "third_party"], cwd=REPO, capture_output=True,
                         text=True, check=True).stdout
    return [p for p in out.split("\0") if p.endswith(SOURCES)]


class TheDocument(unittest.TestCase):
    def test_every_file_that_says_it_is_a_translation_is_named(self):
        doc = DOC.read_text(encoding="utf-8")
        found = [p for p in tracked_sources() if (REPO / p).is_file()
                 and says_it_is_a_translation((REPO / p).read_text(encoding="utf-8", errors="replace"))]
        self.assertIn("crates/sg-builtins/src/glibc/s_sin.rs", found, "the search finds the files known to say so")
        missing = [p for p in found if not is_named(p, doc)]
        self.assertEqual(missing, [], "add these to docs/CHROME-DERIVED-CODE.md")

    def test_every_file_it_names_exists(self):
        paths = named_paths(DOC.read_text(encoding="utf-8"))
        self.assertTrue(paths)
        self.assertEqual([p for p in paths if not (REPO / p).exists()], [])


class TheGuard(unittest.TestCase):
    def test_reads_the_opening_comment(self):
        self.assertTrue(says_it_is_a_translation("// Copyright\n//\n// This file is a Rust translation of x.c.\n"))
        self.assertTrue(says_it_is_a_translation("//! holds the tests of the Rust\n//! translation of x.c\n"))
        self.assertTrue(says_it_is_a_translation("//! V8's sort, ported from its Torque source\n"))
        self.assertFalse(says_it_is_a_translation("//! Our own code; Chrome 148 gives the answers.\n"))
        self.assertFalse(says_it_is_a_translation('const S: &str = "a Rust translation";\n'))
        self.assertFalse(says_it_is_a_translation("//\n" * HEAD_LINES + "// a Rust translation of x.c\n"))

    def test_knows_when_a_file_is_named(self):
        doc = "| a | `crates/a/src/one.rs` |\n| b | `crates/b/src/`: `mod.rs`, `two.rs` |\n| c | `three.rs` |\n"
        for path in ("crates/a/src/one.rs", "crates/b/src/mod.rs", "crates/b/src/two.rs"):
            self.assertTrue(is_named(path, doc), path)
        for path in ("crates/b/src/three.rs", "crates/c/src/two.rs", "crates/a/src/one.r"):
            self.assertFalse(is_named(path, doc), path)

    def test_lists_the_paths_a_document_names(self):
        doc = "`crates/a/x.rs` `third_party/boa_engine/y.rs` V8 `third_party/glibc` `src/z.cc` `crates/a/x.rs`"
        self.assertEqual(named_paths(doc), ["crates/a/x.rs", "third_party/boa_engine/y.rs"])


if __name__ == "__main__":
    unittest.main()
