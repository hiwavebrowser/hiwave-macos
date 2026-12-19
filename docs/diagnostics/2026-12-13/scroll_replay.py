"""Compare frames, actions and individual SVG pieces across paint batching changes."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "2026-12-12"))
import scripted_replay


def unpack(path):
    """Expand only the new debug variant. Keep all points and colors verbatim."""
    data = json.loads(path.read_bytes())
    commands = []
    assert data["count"] == len(data["commands"])
    for i, cmd in enumerate(data["commands"]):
        assert cmd["index"] == i
        if cmd["op"] != "fill_quads":
            commands.append(dict(cmd, index=len(commands)))
            continue
        match = re.fullmatch(r"FillQuads \{ quads: \[(.*)\], color: (.*) \}", cmd["debug"])
        assert match and not cmd["modelled"]
        pieces, color = match.groups()
        quads = re.findall(r"\[[^\[\]]+\]", pieces)
        assert quads and ", ".join(quads) == pieces
        for points in quads:
            commands.append(dict(cmd, index=len(commands), op="fill_polygon",
                                 debug=f"FillPolygon {{ points: {points}, color: {color} }}"))
    print(f"{path.parent.name}: {len(data['commands'])} commands, {len(commands)} unpacked")
    return dict(data, commands=commands, count=len(commands))


def run(pages, root, binary, name, steps, count):
    result = scripted_replay.capture(binary, root, name, steps, count)
    result["list.json"] = unpack(root / name / "list.json")
    for page in ("svg-inline-load-2x", "svg-use-load-2x"):
        source = (pages / (page + ".html")).read_text(encoding="utf-8")
        html = root / (page + ".html")
        html.write_text(re.sub(r"<script\b[^>]*>.*?</script>", "", source, flags=re.S), encoding="utf-8")
        frame = root / name / (page + ".ppm")
        subprocess.run([binary.resolve(), "--html-file", html, "--width", "1280", "--height", "1500",
                        "--dump-frame", frame], check=True, stdout=subprocess.PIPE)
        result[page] = frame.read_bytes()
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("pages", "control", "candidate"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        steps, count = scripted_replay.prepare(args.pages, root)
        a = run(args.pages, root, args.control, "control", steps, count)
        b = run(args.pages, root, args.candidate, "candidate", steps, count)
        differences = [key for key in a if a[key] != b[key]]
        if differences:
            raise SystemExit("Replay differed in " + ", ".join(differences))
        print(f"Matched {count} elements, {len(steps)} action results, frames, unpacked list and SVG pages")


if __name__ == "__main__":
    main()
