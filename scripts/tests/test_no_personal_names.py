#!/usr/bin/env python3
"""SCRUB-NAMES (coordinator 2026-12-17): no person's name, home folder or personal account in repo text.

The owner is "the owner" in repo text (rules, decisions, hand tests), never by name; paths are `~/...` or found at
run time, never a home folder with an account name in it; a test's reviewer login is a made-up one. Two public
credits are the owner's own call and are listed below (ALLOWED). Third-party copyright notices (THIRD_PARTY_NOTICES.md,
vendored code) name their authors as their licences require and are not read here.

Pure Python standard library plus git (script-guards CI lane).
Run: python3 scripts/tests/test_no_personal_names.py
"""
import os
import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# The patterns are built from parts so this file does not name anyone either.
FIRST, LAST, HANDLE = "Pe" + "te", "Cope" + "land", "pe" + "tec" + "4244"
PATTERN = re.compile(r"\b%s\b|%s|%s" % (FIRST, LAST, HANDLE), re.I)
# (file, the line's text): credits that stay until the owner decides otherwise.
ALLOWED = {
    ("MISSION.md", "> — %s %s, founder" % (FIRST, LAST)),
    ("crates/hiwave-app/src/ui/about.html", '<div class="member-name">%s %s</div>' % (FIRST, LAST)),
}
# A line allowed in any file: MDN's loop samples (websuite/js-ladder/01-mdn) name five cats, one of them this one.
ALLOWED_LINES = {"const cats = ['Bill', 'Jeff', '%s', 'Biggles', 'Jasmin'];" % FIRST}
SKIP_PREFIXES = ("third_party/", "THIRD_PARTY_NOTICES.md", "tools/parity_oracle/node_modules/")


def findings(root=ROOT):
    files = subprocess.run(["git", "-C", str(root), "ls-files", "-z"], capture_output=True, check=True).stdout
    out = []
    for name in files.decode().split("\0"):
        if not name or name.startswith(SKIP_PREFIXES):
            continue
        try:
            text = (Path(root) / name).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue  # binary or unreadable: not text
        for n, line in enumerate(text.splitlines(), 1):
            if PATTERN.search(line) and (name, line.strip()) not in ALLOWED and line.strip() not in ALLOWED_LINES:
                out.append("%s:%d: %s" % (name, n, line.strip()[:120]))
    return out


class NoPersonalNames(unittest.TestCase):
    def test_repo_text_names_no_person_home_folder_or_personal_account(self):
        found = findings(Path(os.environ.get("NAMES_ROOT", ROOT)))  # NAMES_ROOT: read another checkout
        self.assertEqual(found, [], "\n" + "\n".join(found[:40]) + ("\n... %d in all" % len(found) if len(found) > 40 else ""))


if __name__ == "__main__":
    unittest.main()
