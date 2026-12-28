#!/usr/bin/env python3
"""Records what the pinned Chrome prints for every program of the sg-engine tests.

    python3 tools/sg/oracle/record.py            # every list
    python3 tools/sg/oracle/record.py OBJECTS  # one list

The tests in crates/sg-engine/tests/sg_against_boa/ write their programs out when SG_CORPUS_DIR is set
(one JSON array per list). Each list is then run in Chrome for Testing by chrome_contract.mjs, under the
rules of sg-engine-api, and the answers go to crates/sg-engine/tests/chrome148/<LIST>.txt: for each
program a line `==== sg-case <fnv-1a 64 of the source>`, then what Chrome printed. The tests compare
against these files and refuse an entry whose source has changed since it was recorded.

Needs: PARITY_CHROME_PATH (the pinned Chrome), node on PATH, and tools/parity_oracle's node_modules.
No network is used: every program runs on about:blank, or is served from memory.
"""
import json
import os
import pathlib
import platform
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
OUT = ROOT / "crates" / "sg-engine" / "tests" / "chrome148"
PINNED = "148.0.7778.216"


def fnv64(text: str) -> str:
    h = 0xCBF29CE484222325
    for b in text.encode("utf-8", "surrogatepass"):
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


def render(programs, answers) -> str:
    parts = []
    for source, answer in zip(programs, answers):
        if answer is None:
            raise SystemExit(f"Chrome gave no answer for:\n{source[:400]}")
        parts.append(f"==== sg-case {fnv64(source)}\n{answer}")
    return "".join(parts)


# Lists whose answers are the platform's: Chrome takes `tanh` and `pow` from the system's library.
PER_PLATFORM = {"MATH_PLATFORM"}


# Lists whose answers depend on the local time zone. Chrome takes it from TZ; every other list is recorded in UTC.
ZONES = {
    "DATE_PARSE": "Asia/Kolkata",
    "DATE_PARSE_RANDOM": "Asia/Kolkata",
    "DATE_IN_NEW_YORK": "America/New_York",
    "DATE_IN_KOLKATA": "Asia/Kolkata",
    "DATE_IN_LORD_HOWE": "Australia/Lord_Howe",
    "DATE_IN_APIA": "Pacific/Apia",
    "DATE_IN_CASABLANCA": "Africa/Casablanca",
    "DATE_CHANGES_NEW_YORK": "America/New_York",
    "DATE_CHANGES_KOLKATA": "Asia/Kolkata",
    "DATE_CHANGES_LORD_HOWE": "Australia/Lord_Howe",
    "DATE_CHANGES_APIA": "Pacific/Apia",
    "DATE_CHANGES_CASABLANCA": "Africa/Casablanca",
}


# Lists of programs of several files, which chrome_modules.mjs loads as modules.
MODULES = {"MODULES", "MODULES_GENERATED", "NAMESPACES", "NAMESPACES_GENERATED"}


def own_platform(name: str) -> str:
    """The suffix of a per-platform list's file: `.linux-x86_64`, `.macos-aarch64`, `.windows-x86_64`."""
    if name not in PER_PLATFORM:
        return ""
    system = {"Linux": "linux", "Darwin": "macos", "Windows": "windows"}[platform.system()]
    machine = {"x86_64": "x86_64", "AMD64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}[platform.machine()]
    return f".{system}-{machine}"


def main() -> int:
    chrome = os.environ.get("PARITY_CHROME_PATH")
    if not chrome:
        raise SystemExit("set PARITY_CHROME_PATH to the pinned Chrome for Testing")
    wanted = set(sys.argv[1:])
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, SG_CORPUS_DIR=tmp)
        subprocess.run(["cargo", "test", "-p", "sg-engine", "--test", "sg_against_boa"], cwd=ROOT, env=env, check=True)
        lists = sorted(pathlib.Path(tmp).glob("*.json"))
        if not lists:
            raise SystemExit("the tests wrote no programs")
        for path in lists:
            name = path.stem
            if wanted and name not in wanted:
                continue
            answers_path = pathlib.Path(tmp) / f"{name}.answers"
            zone = ZONES.get(name, "UTC")
            tool = "chrome_modules.mjs" if name in MODULES else "chrome_contract.mjs"
            subprocess.run(
                ["node", str(ROOT / "tools" / "sg" / "oracle" / tool), str(ROOT / "tools" / "parity_oracle"), str(path), str(answers_path)],
                env=dict(os.environ, TZ=zone),
                check=True,
            )
            reply = json.loads(answers_path.read_text(encoding="utf-8"))
            if reply["chrome"] != PINNED:
                raise SystemExit(f"this is Chrome {reply['chrome']}, not the pinned {PINNED}")
            if not reply["inZone"]:
                raise SystemExit(f"{name}: Chrome's time zone is {reply['zone']}, not {zone}")
            programs = json.loads(path.read_text(encoding="utf-8"))
            text = render(programs, reply["results"])
            (OUT / f"{name}{own_platform(name)}.txt").write_bytes(text.encode("utf-8", "surrogatepass"))
            print(f"{name}: {len(programs)} programs")
    return 0


if __name__ == "__main__":
    sys.exit(main())
