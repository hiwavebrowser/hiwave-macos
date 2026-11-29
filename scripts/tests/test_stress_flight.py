"""
test_stress_flight.py: tools/stress/run.py records the FLIGHT-RECORDER timeline of a headless run.

FLIGHT-RECORDER follow-up (Atlas, 2026-11-29): with HIWAVE_FLIGHT_RECORDER=1 a hiwave-headless
run passes parity-capture `--flight-log <work>/flight.jsonl`, and the run's record carries a
`flight` summary (events by kind, dropped, the dump's path); the gate read it from app.log by hand.
Without the switch nothing changes. Run as `python3 scripts/tests/test_stress_flight.py` (CI's
script-guards job runs every scripts/tests/test_*.py; nothing in CI runs tools/stress/tests/).
"""

import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUN = ROOT / "tools" / "stress" / "run.py"


def load_run():
    sys.path.insert(0, str(RUN.parent))
    spec = importlib.util.spec_from_file_location("stress_run", RUN)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class FlightLog(unittest.TestCase):
    def setUp(self):
        self.run = load_run()
        self.work = pathlib.Path(tempfile.mkdtemp())

    def argv(self, flight):
        return self.run.headless_argv("parity-capture", "http://127.0.0.1:1/", self.work, 10, None, flight=flight)

    def test_the_flag_is_passed_only_while_recording(self):
        on = self.argv(True)
        self.assertIn("--flight-log", on)
        self.assertEqual(on[on.index("--flight-log") + 1], str(self.work / "flight.jsonl"))
        self.assertNotIn("--flight-log", self.argv(False))

    def test_the_switch_is_read_from_the_engine_environment(self):
        self.assertTrue(self.run.flight_on({"HIWAVE_FLIGHT_RECORDER": "1"}))
        for env in ({}, {"HIWAVE_FLIGHT_RECORDER": "0"}, {"HIWAVE_FLIGHT_RECORDER": "yes"}):
            self.assertFalse(self.run.flight_on(env))

    def test_the_record_summarises_the_dump(self):
        lines = [
            {"seq": 0, "thread": "page", "wall_ns": 1, "virtual_us": -1, "kind": "relayout_start", "a": 1, "b": 1, "detail": "initial_load"},
            {"seq": 1, "thread": "page", "wall_ns": 2, "virtual_us": -1, "kind": "relayout_end", "a": 1, "b": 900, "detail": ""},
            {"seq": 2, "thread": "page", "wall_ns": 3, "virtual_us": 0, "kind": "timer_fired", "a": 4, "b": 0, "detail": "script"},
            {"seq": 3, "thread": "worker", "wall_ns": 4, "virtual_us": 0, "kind": "timer_fired", "a": 5, "b": 0, "detail": "script"},
            {"dropped": 7, "thread": "page"},
        ]
        (self.work / "flight.jsonl").write_text("".join(json.dumps(l) + "\n" for l in lines))
        summary = self.run.flight_summary(self.work / "flight.jsonl")
        self.assertEqual(summary["events"], 4)
        self.assertEqual(summary["by_kind"], {"relayout_end": 1, "relayout_start": 1, "timer_fired": 2})
        self.assertEqual(summary["dropped"], 7)
        self.assertEqual(summary["threads"], ["page", "worker"])
        self.assertEqual(summary["path"], "flight.jsonl")

    def test_no_dump_is_no_summary(self):
        self.assertIsNone(self.run.flight_summary(self.work / "flight.jsonl"))


if __name__ == "__main__":
    unittest.main()
