"""Time window and element scrolls on the same static page and check every offset."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import statistics
import subprocess
import tempfile


def run(binary, root, html, vary, capture):
    # Keep the inner scroll contents tiny and the large document outside it.
    panel = ('<div id="panel" style="height:90px;width:160px;overflow:auto">'
             '<div style="height:500px;background:linear-gradient(red,blue)"></div></div>')
    (root / "page.html").write_text(html.replace("<body>", "<body>" + panel, 1), encoding="utf-8")
    actions = []
    offsets = []
    steps = [1, 50, 251, 410, 201, 5, 390, 0] if vary else [80, 0] * 4
    for i, y in enumerate(steps * 2):
        expr = f"window.scrollTo(0,{y})" if i < 8 else f"document.getElementById('panel').scrollTop={y}"
        actions.append({"type": "eval", "text": expr})
        actions.append({"type": "eval", "text": "String(window.scrollY+','+document.getElementById('panel').scrollTop)"})
        offsets.append(f"{y},0" if i < 8 else f"0,{y}")
        if capture:
            actions.append({"type": "capture", "frame": f"{i}.ppm"})
    (root / "steps.json").write_text(json.dumps(actions), encoding="utf-8")
    result = subprocess.run(
        [binary.resolve(), "--html-file", root / "page.html", "--actions", root / "steps.json",
         "--actions-out-dir", root], check=True, capture_output=True,
    )
    data = json.loads(result.stdout.splitlines()[-1])
    rows = data["action_results"]
    assert data["status"] == "ok" and len(rows) == len(actions)
    assert all(r["status"] == "ok" for r in rows)
    stride = 3 if capture else 2
    for row, expected in zip(rows[1::stride], offsets):
        assert row["value"] == f'String("{expected}")', (expected, row)
    times = [r["elapsed_ms"] for r in rows[::stride]]
    print(binary.name)
    for name, samples in [("window", times[:8]), ("inner", times[8:])]:
        print(name, "ms", samples, "median", statistics.median(samples))
    for line in result.stderr.decode(errors="replace").splitlines():
        if "thread hold entry=script " in line:
            print(*re.findall(r"\b(?:ms|layout_ms|display_list_ms|render_ms|list_builds)=[^ ]+", line))
    if capture:
        frames = [hashlib.sha256((root / f"{i}.ppm").read_bytes()).digest() for i in range(8, 16)]
        assert len(set(frames)) > 1, "panel never moved"
        return frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("static_page", type=Path)
    parser.add_argument("binaries", type=Path, nargs="+")
    parser.add_argument("--extra-lines", type=int, default=0,
                        help="Add unrelated text after the panel to test scaling")
    parser.add_argument("--vary", action="store_true", help="Scroll to distinct positions up to the edge")
    parser.add_argument("--capture", action="store_true", help="Compare panel pixels separately from timing")
    args = parser.parse_args()
    html = args.static_page.read_text(encoding="utf-8")
    assert "<body>" in html and "<script" not in html
    if args.extra_lines:
        html = html.replace("<body>", "<body>" + "<div>extra</div>" * args.extra_lines, 1)
    reference = None
    for binary in args.binaries:
        with tempfile.TemporaryDirectory() as directory:
            frames = run(binary, Path(directory), html, args.vary, args.capture)
            if reference is not None:
                assert frames == reference, "panel frames differ"
                print("Matched all eight panel frames")
            reference = frames


if __name__ == "__main__":
    main()
