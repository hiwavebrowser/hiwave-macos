#!/usr/bin/env python3
"""Pieces of the macOS app bundle that build_app.sh puts together: the version, Info.plist, the
placeholder icon, the bundle's layout and the checks run on a built bundle.

    bundle.py version                       print the version build_app.sh stamps
    bundle.py plist OUT VERSION BUILD       write Info.plist
    bundle.py icon OUT.png                  write the 1024 px placeholder icon
    bundle.py check HiWave.app VERSION      check a built bundle (layout, plist, no test hooks); rc 1 on a problem

Python standard library only.
"""
from __future__ import annotations

import os
import plistlib
import re
import struct
import sys
import zlib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
# No bundle id or icon existed in the repo before packaging: both are defaults to confirm.
BUNDLE_ID = os.environ.get("HIWAVE_BUNDLE_ID", "com.hiwavebrowser.hiwave")
NAME = "HiWave"
EXECUTABLE = "hiwave"
MIN_MACOS = "12.0"
# What `cargo run` and the tests get from .cargo/config.toml [env]; an app opened from Finder would not.
LS_ENV = {"RUST_MIN_STACK": "8388608"}
# Licences shipped in Contents/Resources (and beside the app in the DMG).
LICENCE_FILES = ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICES.md", "COMMERCIAL-LICENSE.md")
LICENCE_DIRS = ("LICENSES",)
# A line of the panel probe, compiled only into debug or `--features test-hooks` builds.
PROBE_MARKER = b"if (!el) { boxes[sel] = null; return; }"


def version(changelog: str | None = None) -> str:
    """The newest released version in CHANGELOG.md (`## [V1.7.0] - ...` gives 1.7.0); HIWAVE_VERSION overrides.
    The workspace's Cargo version (0.1.0) was never bumped with releases, so it is not used."""
    if os.environ.get("HIWAVE_VERSION"):
        return os.environ["HIWAVE_VERSION"]
    text = changelog if changelog is not None else (REPO / "CHANGELOG.md").read_text()
    m = re.search(r"^## \[V?(\d+\.\d+\.\d+)\]", text, re.M)
    if not m:
        raise SystemExit("no released version in CHANGELOG.md; set HIWAVE_VERSION")
    return m.group(1)


def info_plist(ver: str, build: str, bundle_id: str = BUNDLE_ID) -> dict:
    return {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleDisplayName": NAME,
        "CFBundleExecutable": EXECUTABLE,
        "CFBundleIconFile": NAME,
        "CFBundleIdentifier": bundle_id,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": NAME,
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": ver,
        "CFBundleVersion": build,
        "LSMinimumSystemVersion": MIN_MACOS,
        "LSApplicationCategoryType": "public.app-category.productivity",
        "LSEnvironment": dict(LS_ENV),
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
        "NSHumanReadableCopyright": "HiWave. See LICENSE and THIRD_PARTY_NOTICES.md in the app's Resources.",
        # http/https make it a choice of default browser; html makes it an "Open With" viewer.
        "CFBundleURLTypes": [{"CFBundleURLName": "Web site URL", "CFBundleURLSchemes": ["http", "https"],
                              "CFBundleTypeRole": "Viewer"}],
        "CFBundleDocumentTypes": [{"CFBundleTypeName": "HTML document", "CFBundleTypeRole": "Viewer",
                                   "LSHandlerRank": "Alternate",
                                   "LSItemContentTypes": ["public.html", "public.xhtml"]}],
    }


def _png(w: int, h: int, rows: list[bytes]) -> bytes:
    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    raw = b"".join(b"\0" + r for r in rows)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def icon_png(size: int = 1024) -> bytes:
    """A placeholder: the about page's cyan gradient on a macOS rounded square, with a white wave."""
    import math
    m = size * 100 // 1024                     # the margin macOS icons leave around the body
    body, r = size - 2 * m, size * 185 // 1024  # body side, corner radius
    c0, c1 = (0x08, 0x91, 0xB2), (0x22, 0xD3, 0xEE)
    rows = []
    for y in range(size):
        row = bytearray()
        for x in range(size):
            bx, by = x - m, y - m
            inside = 0 <= bx < body and 0 <= by < body
            if inside:   # rounded corners
                cx = min(max(bx, r), body - 1 - r)
                cy = min(max(by, r), body - 1 - r)
                inside = (bx - cx) ** 2 + (by - cy) ** 2 <= r * r
            if not inside:
                row += b"\0\0\0\0"
                continue
            t = (bx + by) / (2 * body)
            col = [round(a + (b - a) * t) for a, b in zip(c0, c1)]
            u = bx / body
            for k, (amp, off, half) in enumerate(((0.07, 0.48, 0.035), (0.05, 0.64, 0.022))):
                wave = off + amp * math.sin(2 * math.pi * (u * 1.2 + 0.15 * k))
                if abs(by / body - wave) < half:
                    col = [255, 255, 255]
            row += bytes(col) + b"\xff"
        rows.append(bytes(row))
    return _png(size, size, rows)


def check(app: Path, ver: str) -> list[str]:
    """Problems with a built bundle: layout, Info.plist, version, licences, and a binary with test hooks."""
    bad = []
    c = app / "Contents"
    for p in ("Info.plist", "MacOS/" + EXECUTABLE, "Resources/%s.icns" % NAME):
        if not (c / p).is_file():
            bad.append("missing Contents/" + p)
    for f in LICENCE_FILES:
        if not (c / "Resources" / f).is_file():
            bad.append("missing licence Contents/Resources/" + f)
    for d in LICENCE_DIRS:
        if not any((c / "Resources" / d).glob("*")):
            bad.append("missing licence dir Contents/Resources/" + d)
    exe = c / "MacOS" / EXECUTABLE
    if exe.is_file() and not os.access(exe, os.X_OK):
        bad.append("the executable is not executable")
    try:
        pl = plistlib.loads((c / "Info.plist").read_bytes())
    except (OSError, plistlib.InvalidFileException) as e:
        return bad + ["Info.plist unreadable: %s" % e]
    want = info_plist(ver, str(pl.get("CFBundleVersion", "")), str(pl.get("CFBundleIdentifier", "")))
    for k, v in want.items():
        if pl.get(k) != v:
            bad.append("Info.plist %s is %r, want %r" % (k, pl.get(k), v))
    if not re.fullmatch(r"\d+", str(pl.get("CFBundleVersion", ""))):
        bad.append("CFBundleVersion %r is not a build number" % pl.get("CFBundleVersion"))
    if not re.fullmatch(r"[A-Za-z0-9.-]+", str(pl.get("CFBundleIdentifier", ""))):
        bad.append("CFBundleIdentifier %r is not a bundle id" % pl.get("CFBundleIdentifier"))
    if exe.is_file() and PROBE_MARKER in exe.read_bytes():
        bad.append("the binary has the test-hooks panel probe (built with test-hooks or as debug)")
    return bad


def main(argv: list[str]) -> int:
    cmd = argv[1] if len(argv) > 1 else ""
    if cmd == "version":
        print(version())
    elif cmd == "plist" and len(argv) == 5:
        Path(argv[2]).write_bytes(plistlib.dumps(info_plist(argv[3], argv[4])))
    elif cmd == "icon" and len(argv) == 3:
        Path(argv[2]).write_bytes(icon_png())
    elif cmd == "check" and len(argv) == 4:
        bad = check(Path(argv[2]), argv[3])
        for b in bad:
            print("BUNDLE: " + b)
        print("bundle check: %s" % ("FAIL" if bad else "ok"))
        return 1 if bad else 0
    else:
        print(__doc__, file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
