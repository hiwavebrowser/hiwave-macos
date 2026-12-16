"""LIVE-VARIANT-LIST: the live-variant sites live in scripts/gate/live_variant.txt (or the gate store's
live-variant.txt), outside the batch config, so editing them never changes the config digest the run state
is bound to (batch 230 had to re-point its state after adding sites to ab_flakes). Run by CI's
script-guards job (python3 and pytest) and the gate's pscripts stage.
"""

import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "gate"))
import config  # noqa: E402
import live_variant  # noqa: E402
import rs_pair  # noqa: E402
import stages  # noqa: E402

TOML = """number = 9
base = "%s"
base_tree = "%s"
worktree = "/nonexistent/wt"
[[member]]
pr = 1
head = "%s"
""" % ("a" * 40, "b" * 40, "a" * 40)


def test_parse_skips_comments_blanks_and_repeats():
    assert live_variant.parse("# c\nyahoo\n\n walmart  # why\nyahoo\n") == ("yahoo", "walmart")


def test_repo_list_keeps_the_old_union():
    old_ab = {"walmart", "netflix", "linkedin", "yahoo", "facebook", "youtube"}
    old_rs = old_ab | {"x", "microsoft"}
    assert set(live_variant.load(Path("/nonexistent"))) == old_rs
    assert isinstance(rs_pair.FLAKES, tuple) and rs_pair.FLAKES


def test_store_override_replaces_the_repo_list_and_the_digest_does_not_move():
    root = Path(tempfile.mkdtemp())
    before = config.parse(TOML).digest
    assert live_variant.source(root) == live_variant.DEFAULT
    (root / live_variant.STORE_NAME).write_text("instagram\nwikipedia\n")
    assert live_variant.source(root) == root / live_variant.STORE_NAME
    assert live_variant.load(root) == ("instagram", "wikipedia")
    assert config.parse(TOML).digest == before


def test_batch_config_no_longer_carries_a_default_list():
    assert config.parse(TOML).ab_flakes == []
    assert config.parse('ab_flakes = ["cnn"]\n' + TOML).ab_flakes == ["cnn"]


def test_ab_stage_uses_the_file_plus_the_batch_extras():
    root = Path(tempfile.mkdtemp())
    (root / live_variant.STORE_NAME).write_text("instagram\n")
    notes = []
    ctx = SimpleNamespace(store=SimpleNamespace(root=root), batch=config.parse('ab_flakes = ["cnn"]\n' + TOML),
                          note=notes.append)
    assert stages.ab_flakes(ctx) == {"instagram", "cnn"}
    assert "live-variant.txt" in notes[0] and "batch ab_flakes" in notes[0]


if __name__ == "__main__":
    failed = 0
    for name, fn in sorted(globals().items()):
        if name.startswith("test_") and callable(fn):
            try:
                fn()
                print("ok", name)
            except Exception as e:  # noqa: BLE001
                failed += 1
                print("FAIL", name, repr(e))
    sys.exit(1 if failed else 0)
