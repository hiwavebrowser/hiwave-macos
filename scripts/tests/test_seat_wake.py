"""
test_seat_wake.py: tools/seat/seat_wake.py wakes a seat when a peer posts something for it.

SEAT-WAKE (process rules, 2026-11-29): a seat runs seat_wake.py in the background; it returns when
a post for the seat lands in the local exchange clone (the null daemon fetches on a doorbell ring),
or after an hour. It keeps its own position per stream and never touches `null attend`'s cursor.
Run as `python3 scripts/tests/test_seat_wake.py` (CI's script-guards job runs every test_*.py here).
"""

import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
TOOL = ROOT / "tools" / "seat" / "seat_wake.py"


def load_tool():
    spec = importlib.util.spec_from_file_location("seat_wake", TOOL)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


OWN = "box-1.talos"
ATLAS = "mac-2.atlas"
ATHENA = "pc-3.athena"


class Exchange:
    """A throwaway exchange clone: streams/<writer>.jsonl."""

    def __init__(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.dir.name)
        (self.root / "streams").mkdir()
        self.seq = 0

    def post(self, writer, data, kind="broadcast", ident=None, newline=True):
        self.seq += 1
        entry = {"seq": self.seq, "writer": writer, "ts": "2026-11-29T15:00:%02dZ" % (self.seq % 60),
                 "kind": kind, "id": ident or "id%04d" % self.seq, "scope": "org", "data": data}
        with open(self.root / "streams" / (writer + ".jsonl"), "a") as f:
            f.write(json.dumps(entry) + ("\n" if newline else ""))
        return entry


class Classify(unittest.TestCase):
    def setUp(self):
        self.tool = load_tool()
        self.own = {"ids": {"mine01"}, "seqs": {7}}

    def mine(self, data):
        return self.tool.is_for_seat({"writer": ATLAS, "data": data}, "talos", self.own)

    def test_addressed_by_to_or_cc_or_heading_or_reply(self):
        self.assertTrue(self.mine({"to": ["talos"], "message": "x"}))
        self.assertTrue(self.mine({"to": "talos", "message": "x"}))
        self.assertTrue(self.mine({"to": [OWN], "message": "x"}))
        self.assertTrue(self.mine({"message": "BATCH 144 LANDED. TALOS: drop the mut in your next PR."}))
        self.assertTrue(self.mine({"subject": "TALOS -> review", "message": "x"}))
        self.assertTrue(self.mine({"message": "Correction (my 22:15 note to Talos): it scores 5.17"}))
        self.assertTrue(self.mine({"in_reply_to": "mine01", "message": "x"}))
        self.assertTrue(self.mine({"reply_to": {"seq": 7, "id": "other"}, "message": "x"}))
        self.assertTrue(self.mine({"in_reply_to": ["zz", "mine01"], "message": "x"}))

    def test_not_addressed(self):
        self.assertFalse(self.mine({"to": ["athena"], "message": "ATHENA: your PR"}))
        # A cc is for information: listed with the next wake, not a wake of its own.
        self.assertFalse(self.mine({"to": ["atlas"], "cc": ["pete", "talos"], "message": "x"}))
        self.assertFalse(self.mine({"message": "talos mentioned in passing, lower case"}))
        self.assertFalse(self.mine({"message": "PROTALOS is not the seat"}))
        self.assertFalse(self.mine({"in_reply_to": "someone-else"}))
        self.assertFalse(self.mine("a bare string payload"))


class Scan(unittest.TestCase):
    def setUp(self):
        self.tool = load_tool()
        self.ex = Exchange()

    def tearDown(self):
        self.ex.dir.cleanup()

    def test_history_does_not_wake_and_only_new_peer_posts_are_read(self):
        self.ex.post(ATLAS, {"to": ["talos"], "message": "old"})
        self.ex.post(OWN, {"message": "mine"}, ident="mine01")
        state = self.tool.initial_state(self.ex.root, OWN)
        new, state = self.tool.scan(self.ex.root, OWN, state)
        self.assertEqual(new, [])
        self.ex.post(ATHENA, {"to": ["atlas"], "message": "for atlas"})
        self.ex.post(OWN, {"message": "my own new post"})
        reply = self.ex.post(ATLAS, {"in_reply_to": "mine01", "message": "a reply to me"})
        new, state = self.tool.scan(self.ex.root, OWN, state)
        self.assertEqual([e["data"]["message"] for e in new], ["for atlas", "a reply to me"])
        own = self.tool.own_refs(self.ex.root, OWN)
        self.assertEqual([self.tool.is_for_seat(e, "talos", own) for e in new], [False, True])
        self.assertEqual(new[-1]["id"], reply["id"])

    def test_a_line_still_being_written_waits_for_its_newline(self):
        state = self.tool.initial_state(self.ex.root, OWN)
        self.ex.post(ATLAS, {"to": ["talos"], "message": "half"}, newline=False)
        new, state = self.tool.scan(self.ex.root, OWN, state)
        self.assertEqual(new, [])
        with open(self.ex.root / "streams" / (ATLAS + ".jsonl"), "a") as f:
            f.write("\n")
        new, state = self.tool.scan(self.ex.root, OWN, state)
        self.assertEqual([e["data"]["message"] for e in new], ["half"])

    def test_a_new_stream_is_read_from_its_start(self):
        state = self.tool.initial_state(self.ex.root, OWN)
        self.ex.post("new-4.pollux", {"to": ["talos"], "message": "first post of a new seat"})
        new, _ = self.tool.scan(self.ex.root, OWN, state)
        self.assertEqual(len(new), 1)


class CommandLine(unittest.TestCase):
    def setUp(self):
        self.ex = Exchange()
        self.state = self.ex.root / "wake-state.json"

    def tearDown(self):
        self.ex.dir.cleanup()

    def run_tool(self, *extra, timeout=20):
        args = [sys.executable, str(TOOL), "--exchange", str(self.ex.root), "--own-stream", OWN,
                "--state", str(self.state), "--poll", "0.05", "--sync-every", "0", *extra]
        return subprocess.run(args, capture_output=True, text=True, timeout=timeout)

    def test_wakes_for_a_post_for_the_seat_and_resumes_after_it(self):
        self.run_tool("--timeout", "0.2")  # first run: records where the streams stand, falls back
        self.ex.post(ATHENA, {"to": ["atlas"], "message": "not for me"})
        self.ex.post(ATLAS, {"message": "TALOS: new row for you"})
        out = self.run_tool("--timeout", "5")
        self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
        self.assertIn("WAKE mine=1 others=1", out.stdout)
        self.assertIn("TALOS: new row for you", out.stdout)
        again = self.run_tool("--timeout", "0.2")
        self.assertEqual(again.returncode, 3, again.stdout)
        self.assertIn("WAKE fallback mine=0 others=0", again.stdout)

    def test_posts_for_others_wait_for_the_fallback_unless_any_is_asked(self):
        self.run_tool("--timeout", "0.2")
        self.ex.post(ATHENA, {"to": ["atlas"], "message": "for atlas"})
        out = self.run_tool("--timeout", "0.3")
        self.assertEqual(out.returncode, 3, out.stdout)
        self.assertIn("WAKE fallback mine=0 others=1", out.stdout)
        self.ex.post(ATHENA, {"to": ["atlas"], "message": "for atlas again"})
        anyway = self.run_tool("--timeout", "5", "--wake", "any")
        self.assertEqual(anyway.returncode, 0, anyway.stdout)
        self.assertIn("WAKE mine=0 others=1", anyway.stdout)

    def test_the_persona_comes_from_the_own_stream_name(self):
        tool = load_tool()
        self.assertEqual(tool.persona_of("legion5-6bc8ef.talos"), "talos")


if __name__ == "__main__":
    unittest.main()
