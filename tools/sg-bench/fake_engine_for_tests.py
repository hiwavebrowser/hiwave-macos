"""A stand-in engine for test_bench.py: `fake_engine_for_tests.py MODE FILE` prints what a real harness would."""
import json
import sys

mode = sys.argv[1]
if mode == "ok":
    print(json.dumps({"engine": "fake", "iteration_ms": [100, 10, 30, 20], "work_counters": {"opcodes": 7}}))
elif mode == "slow":
    print(json.dumps({"engine": "fake", "iteration_ms": [200, 60, 40, 50]}))
elif mode == "crash":
    sys.stderr.write("panicked\nboom\n")
    sys.exit(2)
elif mode == "notjson":
    print("hello")
elif mode == "nokey":
    print(json.dumps({"engine": "fake"}))
