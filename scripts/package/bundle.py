#!/usr/bin/env python3
"""Pieces of the macOS app bundle that build_app.sh puts together: the version, Info.plist, the
placeholder icon, the bundle's layout and the checks run on a built bundle.

    bundle.py version                       print the version: the workspace's Cargo version
    bundle.py plist OUT VERSION BUILD       write Info.plist
    bundle.py source OUT VERSION COMMIT     write the SOURCE file (where the source of this build is)
    bundle.py icon OUT.png                  write the 1024 px placeholder icon
    bundle.py check HiWave.app VERSION      check a built bundle (layout, plist, no test hooks); rc 1 on a problem
    bundle.py scan PATH... [--path P]...    search files, folders and DMGs for the builder's user name, host
                                            name and paths (P: more build paths); rc 1 on a hit

Python standard library only.
"""
from __future__ import annotations

import getpass
import os
import plistlib
import re
import socket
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
# Where the source of a build is (AGPL/MPL "how to obtain the source"); SOURCE adds the commit.
SOURCE_URL = "https://github.com/hiwavebrowser/hiwave-macos"
# Licences shipped in Contents/Resources (and beside the app in the DMG).
LICENCE_FILES = ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICES.md", "COMMERCIAL-LICENSE.md")
LICENCE_DIRS = ("LICENSES",)
# A line of the panel probe, compiled only into debug or `--features test-hooks` builds.
PROBE_MARKER = b"if (!el) { boxes[sel] = null; return; }"


def version() -> str:
    """The workspace's Cargo version ([workspace.package] in Cargo.toml): the one version the
    User-Agent, the About page, Info.plist and the DMG name all carry."""
    text = (REPO / "Cargo.toml").read_text()
    m = re.search(r'^\[workspace\.package\]\s*\n(?:[^\[].*\n)*?version\s*=\s*"(\d+\.\d+\.\d+)"', text, re.M)
    if not m:
        raise SystemExit("no [workspace.package] version in Cargo.toml")
    return m.group(1)


def changelog_release(text: str) -> str:
    """The newest released version in a CHANGELOG (`## [V1.7.0] - ...` gives 1.7.0)."""
    m = re.search(r"^## \[V?(\d+\.\d+\.\d+)\]", text, re.M)
    if not m:
        raise SystemExit("no released version in the CHANGELOG")
    return m.group(1)


def source_text(ver: str, commit: str) -> str:
    return ("HiWave %s is built from the source at\n  %s\ncommit\n  %s\n"
            "Licences: LICENSE, NOTICE and THIRD_PARTY_NOTICES.md in this folder.\n" % (ver, SOURCE_URL, commit))


# What a Mac is called when nobody named it: such a word names no one, and an app for macOS is full of "mac".
GENERIC_HOSTS = {"mac", "macbook", "imac", "macmini", "localhost"}


def personal_terms(paths: list[str]) -> list[str]:
    """What a shipped file must not name: the builder's user name, host name, home folder and the
    given build paths, each as written and as the file system resolves it (a linked folder's real
    path is what the compiler records). Read here, at build time; never written to the repo."""
    host = socket.gethostname()
    terms = [getpass.getuser()] + [h for h in (host, host.split(".")[0]) if h.lower() not in GENERIC_HOSTS]
    for p in [str(Path.home())] + list(paths):
        terms += [p.rstrip("/"), os.path.realpath(p)]
    out = []
    for t in terms:
        if len(t) >= 3 and t not in out:   # shorter matches by chance; "/" is never a term
            out.append(t)
    return out


def scan(paths: list[Path], terms: list[str]) -> list[str]:
    """Every file under `paths` (bundles, folders, DMG files) that names a term, ignoring case."""
    needles = [t.lower().encode() for t in terms]
    hits = []
    files = []
    for p in paths:
        p = Path(p)
        files += [p] if p.is_file() else sorted(f for f in p.rglob("*") if f.is_file() and not f.is_symlink())
    for f in files:
        data = f.read_bytes().lower()
        found = [t for t, n in zip(terms, needles) if n in data]
        if found:
            hits.append("%s names %d personal term(s)" % (f, len(found)))   # the terms themselves stay out of logs
    return hits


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
    src = c / "Resources" / "SOURCE"
    if not src.is_file():
        bad.append("missing Contents/Resources/SOURCE")
    elif not (SOURCE_URL in src.read_text(errors="replace")
                              and re.search(r"(?m)^  [0-9a-f]{40}$", src.read_text(errors="replace"))):
        bad.append("Contents/Resources/SOURCE does not name the source URL and a full commit")
    if exe.is_file() and PROBE_MARKER in exe.read_bytes():
        bad.append("the binary has the test-hooks panel probe (built with test-hooks or as debug)")
    return bad


def main(argv: list[str]) -> int:
    cmd = argv[1] if len(argv) > 1 else ""
    if cmd == "version":
        print(version())
    elif cmd == "plist" and len(argv) == 5:
        Path(argv[2]).write_bytes(plistlib.dumps(info_plist(argv[3], argv[4])))
    elif cmd == "source" and len(argv) == 5:
        Path(argv[2]).write_text(source_text(argv[3], argv[4]))
    elif cmd == "scan" and len(argv) > 2:
        rest, extra, targets = argv[2:], [], []
        while rest:
            a = rest.pop(0)
            if a == "--path" and rest:
                extra.append(rest.pop(0))
            else:
                targets.append(a)
        hits = scan([Path(t) for t in targets], personal_terms(extra))
        for h in hits:
            print("PERSONAL: " + h)
        print("personal data scan: %s" % ("FAIL" if hits else "ok"))
        return 1 if hits else 0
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
