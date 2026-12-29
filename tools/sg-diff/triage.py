"""Bucket sg-diff disagreements and keep one minimized example per bucket.

Kinds: output, throw, error-class, timeout, crash. Within a kind, the key is
the first differing token, or the error name.

    python tools/sg-diff/triage.py --in diffs.jsonl --top 10
"""

import argparse
import json
import sys
from pathlib import Path


def _end(text: str) -> str:
    lines = [line for line in text.splitlines() if line]
    return lines[-1] if lines else ""


def _throw_name(end: str) -> str | None:
    if end.startswith("# throw "):
        return end[len("# throw ") :]
    return None


def _first_token(left: str, right: str) -> str:
    left_tokens = left.split()
    right_tokens = right.split()
    for a, b in zip(left_tokens, right_tokens):
        if a != b:
            return a
    if len(left_tokens) != len(right_tokens):
        longer = left_tokens if len(left_tokens) > len(right_tokens) else right_tokens
        return longer[min(len(left_tokens), len(right_tokens))]
    return "(same)"


def classify(row: dict) -> tuple[str, str]:
    """Kind and bucket key for one difference row."""
    left_error = row.get("left_error")
    right_error = row.get("right_error")
    if left_error == "timeout" or right_error == "timeout":
        return "timeout", "timeout"
    if left_error or right_error:
        return "crash", left_error or right_error
    left_end = _end(row.get("left", ""))
    right_end = _end(row.get("right", ""))
    left_throw = _throw_name(left_end)
    right_throw = _throw_name(right_end)
    if (left_end == "# ok") != (right_end == "# ok") and (left_throw or right_throw):
        return "throw", left_throw or right_throw
    if left_throw and right_throw and left_throw != right_throw:
        return "error-class", left_throw
    return "output", _first_token(row.get("left", ""), row.get("right", ""))


def bucket(rows: list[dict]) -> list[dict]:
    """Buckets sorted by count, then kind and key."""
    counts: dict[tuple[str, str], int] = {}
    for row in rows:
        key = classify(row)
        counts[key] = counts.get(key, 0) + 1
    items = [
        {"kind": kind, "key": key, "count": count}
        for (kind, key), count in counts.items()
    ]
    items.sort(key=lambda item: (-item["count"], item["kind"], item["key"]))
    return items


def _minimize(src: str, differs) -> str:
    lines = src.splitlines()
    changed = True
    while changed and len(lines) > 1:
        changed = False
        for i in range(len(lines)):
            candidate = lines[:i] + lines[i + 1 :]
            if candidate and differs("\n".join(candidate) + ("\n" if src.endswith("\n") else "")):
                lines = candidate
                changed = True
                break
    text = "\n".join(lines)
    if src.endswith("\n"):
        text += "\n"
    return text


def report(rows: list[dict], top: int = 10, differs=None) -> dict:
    """Top-N table and one example per shown bucket."""
    table = bucket(rows)[:top]
    examples = []
    for item in table:
        match = next(row for row in rows if classify(row) == (item["kind"], item["key"]))
        example = {"kind": item["kind"], "key": item["key"], "name": match.get("name", "")}
        src = match.get("js")
        if isinstance(src, str) and differs is not None:
            example["js"] = _minimize(src, differs)
        elif isinstance(src, str):
            example["js"] = src
        examples.append(example)
    return {"table": table, "examples": examples}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Bucket sg-diff disagreements")
    parser.add_argument("--in", dest="source", type=Path, required=True)
    parser.add_argument("--top", type=int, default=10)
    args = parser.parse_args(argv)
    rows = []
    for line in args.source.read_text(encoding="utf-8").splitlines():
        if line.strip():
            rows.append(json.loads(line))
    print(json.dumps(report(rows, args.top), indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
