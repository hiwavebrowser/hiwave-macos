"""sg-fuzz builds the same programs from a seed, and keeps only fast stable ones.

    python scripts/tests/test_sg_fuzz.py
"""

import json
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tools" / "sg-fuzz"))

import sg_fuzz  # noqa: E402


class Generate(unittest.TestCase):
    def test_same_seed_builds_the_same_programs(self):
        first = sg_fuzz.generate(7, 6)
        second = sg_fuzz.generate(7, 6)
        self.assertEqual(first, second)
        self.assertNotEqual(first, sg_fuzz.generate(8, 6))
        self.assertEqual(len(first), 6)

    def test_program_is_a_printed_expression(self):
        src = sg_fuzz.generate(1, 1)[0]
        self.assertIn("function", src)
        self.assertIn("for (let i = 0; i <", src)
        self.assertIn("try {", src)
        self.assertNotIn("print(", src)
        wrapped = sg_fuzz.shell_program(src)
        self.assertTrue(wrapped.startswith("print((\n"))
        self.assertTrue(wrapped.endswith("\n))\n"))
        bounds = []
        for line in src.splitlines():
            if "for (let i = 0; i <" in line:
                bounds.append(int(line.split("<", 1)[1].split(";", 1)[0].strip()))
        self.assertTrue(bounds)
        self.assertTrue(all(0 <= n <= 3 for n in bounds))


class Filter(unittest.TestCase):
    def test_drops_slow_and_nondeterministic_programs(self):
        flips = {"n": 0}

        def run(src, timeout):
            self.assertEqual(timeout, 1.0)
            if src == "slow":
                return None, 1.2
            if src == "edge":
                return "same", 1.0
            if src == "flip":
                flips["n"] += 1
                return ("one" if flips["n"] == 1 else "two"), 0.01
            return "same", 0.01

        kept = sg_fuzz.select(["ok", "slow", "edge", "flip"], run, 1.0)
        self.assertEqual(kept, ["ok"])

    def test_corpus_file_is_replayable_cases(self):
        programs = sg_fuzz.generate(3, 2)
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / "sample_cases.json"
            sg_fuzz.write_corpus(dest, programs)
            data = json.loads(dest.read_text(encoding="utf-8"))
        self.assertEqual(
            [case["name"] for case in data["cases"]],
            ["fuzz-000", "fuzz-001"],
        )
        self.assertEqual([case["js"] for case in data["cases"]], programs)


if __name__ == "__main__":
    unittest.main()
