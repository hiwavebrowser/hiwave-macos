#!/usr/bin/env python3
"""REALM-LEAK-FIX: the boa_engine HIWAVE prototype-transition pins must stay in tree.

F2d `vendored-suites` skips boa_engine (upstream suite is huge), so the pure
address-key / no-keep / reuse pins in shared_shape/tests.rs never execute in
CI. This guard at least refuses a silent delete of those pins and of the
patch note that documents them. Run: python3 scripts/tests/test_boa_proto_transition_pins.py
"""
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TESTS = REPO / "third_party/boa_engine/src/object/shape/shared_shape/tests.rs"
PATCH = REPO / "third_party/boa_engine/patches/proto-transition-weak.md"
FORWARD = REPO / "third_party/boa_engine/src/object/shape/shared_shape/forward_transition.rs"

REQUIRED = (
    "test_prototype_transition_does_not_keep_its_prototype",
    "test_prototype_transition_is_reused_while_its_prototype_lives",
    "test_prune_prototype_on_counter_limit",
)


def test_the_hiwave_prototype_transition_pins_exist():
    text = TESTS.read_text(encoding="utf-8")
    missing = [name for name in REQUIRED if f"fn {name}" not in text]
    assert not missing, f"boa shared_shape HIWAVE pins missing: {missing}"


def test_the_address_key_helper_is_present():
    text = FORWARD.read_text(encoding="utf-8")
    assert "fn prototype_key(" in text, "prototype_key (address key) is gone from forward_transition.rs"
    assert "prototype_key" in text


def test_the_patch_note_names_the_pins():
    text = PATCH.read_text(encoding="utf-8").lower()
    for needle in (
        "prototype_key",
        "reused while its prototype lives",
        "does not keep its prototype",
    ):
        assert needle.lower() in text, f"patches/proto-transition-weak.md does not mention {needle!r}"


if __name__ == "__main__":
    failed = 0
    for name, fn in sorted(globals().items()):
        if name.startswith("test_") and callable(fn):
            try:
                fn()
                print(f"ok  {name}")
            except AssertionError as exc:
                failed = 1
                print(f"FAIL {name}: {exc}")
    if failed:
        raise SystemExit(1)
    print("PASS: boa prototype-transition HIWAVE pins remain in tree")
