#!/usr/bin/env python3
"""compare.py <chrome.json> <hiwave.json>...: one row per path and header where a HiWave build differs from Chrome.

Prints `path header chrome | build...`; `-` is a header not sent, `(no request)` a path not requested.
"""
import json
import sys

KEYS = ("accept", "sec-fetch-dest", "sec-fetch-mode", "sec-fetch-site", "sec-fetch-user",
        "upgrade-insecure-requests", "origin")


def main(argv):
    chrome = json.load(open(argv[1]))
    builds = [json.load(open(p)) for p in argv[2:]]
    for path in sorted(chrome):
        if path == "/favicon.ico":
            continue
        for key in KEYS:
            want = chrome[path].get(key, "-")
            got = [b[path].get(key, "-") if path in b else "(no request)" for b in builds]
            if any(g != want for g in got):
                print("%-22s %-26s %s | %s" % (path, key, want, " | ".join(got)))


if __name__ == "__main__":
    main(sys.argv)
