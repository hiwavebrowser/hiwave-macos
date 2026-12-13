"""Compare the generated nodes, DOM, edits and frames of two parity-capture builds."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile


def evaluate(code):
    return {"type": "eval", "text": code}


def prepare(pages, root):
    html = (pages / "elements-script-2x.html").read_text(encoding="utf-8")
    config, _ = json.JSONDecoder().raw_decode(html.split("C2X.config(", 1)[1])
    inputs = {k: config[k] for k in ("page", "seed", "n", "depth", "classes", "cols")}
    # Drive the pinned generator ourselves so the benchmark cannot advance
    # to the next phase while the capture is reading back the previous one.
    page = re.sub(r"<script\b[^>]*>.*?</script>", "", html, flags=re.S)
    (root / "page.html").write_text(page, encoding="utf-8")
    edits = Path(__file__).with_name("elements-2x-actions.json")
    steps = [
        evaluate((pages / "gen.js").read_text(encoding="utf-8") + '\n"ready"'),
        evaluate("var d=C2XGen.generate(" + json.dumps(inputs) + "); JSON.stringify(d.nodes)"),
        evaluate("var f=C2XGen.build(document,d.nodes); String(f.querySelectorAll('*').length)"),
        evaluate("var root=document.getElementById('c2x-root');root.appendChild(f);root.innerHTML"),
        *json.loads(edits.read_text(encoding="utf-8")),
    ]
    (root / "actions.json").write_text(json.dumps(steps), encoding="utf-8")
    return steps, config["checks"]["elements"]


def capture(binary, root, name, steps, count):
    out = root / name
    out.mkdir()
    run = subprocess.run(
        [binary.resolve(), "--html-file", root / "page.html", "--actions", root / "actions.json",
         "--actions-out-dir", out, "--dump-display-list", out / "list.json"],
        check=True, stdout=subprocess.PIPE,
    )
    result = json.loads(run.stdout.splitlines()[-1])
    actions = result["action_results"]
    if result["status"] != "ok" or len(actions) != len(steps) or any(a["status"] != "ok" for a in actions):
        raise SystemExit(f"{name} failed to complete the scripted replay")
    if actions[2]["value"] != f'String("{count}")':
        raise SystemExit(f"{name} generated an unexpected number of elements")
    files = [s["frame"] for s in steps if s["type"] == "capture"] + ["list.json"]
    outputs = {f: hashlib.sha256((out / f).read_bytes()).hexdigest() for f in files}
    outputs.update({f"step {i}": a.get("value") for i, a in enumerate(actions)})
    return outputs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("pages", "control", "candidate"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        steps, count = prepare(args.pages, root)
        before = capture(args.control, root, "control", steps, count)
        after = capture(args.candidate, root, "candidate", steps, count)
        differences = [k for k in before if before[k] != after[k]]
        if differences:
            raise SystemExit("Replay differed in " + ", ".join(differences))
        print(f"Matched {count} elements, {len(steps)} action results, frames and display list")


if __name__ == "__main__":
    main()
