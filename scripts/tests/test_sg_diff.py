"""sg-diff reports a disagreement between two engines.

`typeof Error.isError` is undefined on Node and a function on the Boa fork.
The runner must print that as one JSON difference. The live test re-measures
both engines when sg-boa is built.

    python scripts/tests/test_sg_diff.py
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TOOL = REPO / "tools" / "sg-diff"
sys.path.insert(0, str(TOOL))

import corpus  # noqa: E402
import sg_diff  # noqa: E402

# Measured: Node prints "undefined", the Boa fork prints "function".
KNOWN_JS = "typeof Error.isError"
NODE_ERROR_ISERROR = "undefined"
BOA_ERROR_ISERROR = "function"


def engine_that_prints(text: str, directory: Path) -> list[str]:
    path = directory / "engine.py"
    # Distinct files when both engines share a directory: the caller passes one dir per engine.
    path.write_text(
        "import pathlib, sys\n"
        "pathlib.Path(sys.argv[1]).read_text(encoding='utf-8')\n"
        f"sys.stdout.write({text!r})\n",
        encoding="utf-8",
    )
    return [sys.executable, str(path)]


def sg_boa() -> Path | None:
    name = "sg-boa.exe" if os.name == "nt" else "sg-boa"
    roots = []
    if os.environ.get("CARGO_TARGET_DIR"):
        roots.append(Path(os.environ["CARGO_TARGET_DIR"]))
    roots.append(REPO / "target")
    for root in roots:
        path = root / "debug" / name
        if path.is_file():
            return path
    return None


class Corpus(unittest.TestCase):
    def test_keeps_js_programs_and_counts_the_rest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "nums_cases.json").write_text(
                json.dumps(
                    {
                        "cases": [
                            {"name": "add", "js": "1+1"},
                            {"name": "paint", "script": "not a program"},
                        ]
                    }
                ),
                encoding="utf-8",
            )
            (root / "notes.json").write_text('{"cases":[{"name":"nope","js":"1"}]}', encoding="utf-8")
            programs, skipped = corpus.load_corpus(root)
        self.assertEqual(skipped, 1)
        self.assertEqual(programs, [{"source": "nums_cases.json", "name": "add", "js": "1+1"}])

    def test_generator_writes_only_the_given_file(self):
        committed = REPO / "tools" / "parity_oracle" / "eval_order_cases.json"
        before = committed.read_bytes()
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / "out.json"
            programs = corpus.generate_eval_order(3, dest)
        self.assertEqual(committed.read_bytes(), before)
        self.assertEqual([p["name"] for p in programs], ["fuzz-000", "fuzz-001", "fuzz-002"])
        self.assertTrue(all(p["js"] and p["source"] == "gen_eval_order_cases.py" for p in programs))

    def test_real_corpus_has_programs_and_skips(self):
        programs, skipped = corpus.load_corpus(REPO / "tools" / "parity_oracle")
        self.assertGreater(len(programs), 0)
        self.assertGreater(skipped, 0)
        self.assertTrue(any(p["source"] == "eval_order_cases.json" for p in programs))


class Report(unittest.TestCase):
    def test_known_disagreement_is_one_json_difference(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "L").mkdir()
            (root / "R").mkdir()
            left = engine_that_prints(NODE_ERROR_ISERROR, root / "L")
            right = engine_that_prints(BOA_ERROR_ISERROR, root / "R")
            rows, summary = sg_diff.compare_programs(
                [{"source": "known", "name": "error-iserror", "js": KNOWN_JS}],
                left,
                right,
                timeout=5,
            )
        self.assertEqual(summary, {"compared": 1, "differences": 1, "engine_errors": 0})
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["name"], "error-iserror")
        self.assertEqual(rows[0]["left"], NODE_ERROR_ISERROR)
        self.assertEqual(rows[0]["right"], BOA_ERROR_ISERROR)
        self.assertEqual(json.loads(json.dumps(rows[0]))["source"], "known")

    def test_agreement_prints_nothing_but_the_summary(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "E").mkdir()
            (root / "one_cases.json").write_text(
                json.dumps({"cases": [{"name": "n", "js": "1"}]}), encoding="utf-8"
            )
            cmd = engine_that_prints("same", root / "E")
            script = TOOL / "sg_diff.py"
            proc = subprocess.run(
                [sys.executable, str(script), "--left", *cmd, "--right", *cmd,
                 "--corpus", str(root), "--timeout", "5"],
                capture_output=True, text=True, encoding="utf-8",
            )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(
            json.loads(proc.stdout),
            {"compared": 1, "differences": 0, "engine_errors": 0, "skipped": 0},
        )

    def test_engine_failure_is_a_difference(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "E").mkdir()
            good = engine_that_prints("ok", root / "E")
            bad = [sys.executable, "-c", "import sys; sys.exit(3)"]
            rows, summary = sg_diff.compare_programs(
                [{"source": "known", "name": "boom", "js": "1"}],
                bad,
                good,
                timeout=5,
            )
        self.assertEqual(summary["engine_errors"], 1)
        self.assertEqual(summary["differences"], 1)
        self.assertEqual(rows[0]["left_error"], "exit 3")
        self.assertEqual(rows[0]["right"], "ok")


class Live(unittest.TestCase):
    def test_error_iserror_differs_between_node_and_boa(self):
        boa = sg_boa()
        node = shutil.which("node")
        if boa is None or node is None:
            self.skipTest("node and sg-boa are both required")
        rows, summary = sg_diff.compare_programs(
            [{"source": "known", "name": "error-iserror", "js": KNOWN_JS}],
            [node, str(TOOL / "node_eval.mjs")],
            [str(boa)],
            timeout=30,
        )
        self.assertEqual(summary["engine_errors"], 0, rows)
        self.assertEqual(summary["differences"], 1, rows)
        self.assertEqual(rows[0]["left"], NODE_ERROR_ISERROR)
        self.assertEqual(rows[0]["right"], BOA_ERROR_ISERROR)


if __name__ == "__main__":
    unittest.main()
