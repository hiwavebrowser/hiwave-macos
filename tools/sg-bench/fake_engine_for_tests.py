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
elif mode == "counters":
    print(json.dumps({
        "engine": "fake",
        "iteration_ms": [12.0, 4.0, 5.0],
        "gc_final_live_bytes": 4096,
        "work_counters": {
            "bytecode_ops": 120,
            "calls": 14,
            "opcodes": {"Add": 40, "GetPropertyByName": 20},
            "ic_hits": 17,
            "ic_misses": 3,
            "ic_by_site": {"GetPropertyByName": 3},
            "gc_allocations": 5,
            "gc_allocated_bytes": 512,
            "gc_collections": 1,
            "gc_survivor_bytes": 256,
            "gc_peak_survivor_bytes": 256,
        },
        "load_work_counters": {
            "bytecode_ops": 30,
            "calls": 2,
            "gc_allocations": 1,
            "gc_allocated_bytes": 64,
            "gc_collections": 0,
            "gc_survivor_bytes": 0,
            "gc_peak_survivor_bytes": 0,
        },
    }))
