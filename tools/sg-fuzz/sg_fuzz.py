"""Seeded generator of JavaScript programs for the shell contract.

Each source is one expression, larger than a single block: extra functions,
bounded loops, and string operations on top of the base shape. The shell file
wraps it in `print`, which is the same wrap sg-diff uses, so a saved
`*_cases.json` replays there. A program is kept only when Node finishes it
twice in under a second with the same output.

    python tools/sg-fuzz/sg_fuzz.py --seed 1 --count 20 --out tools/sg-fuzz/sample_cases.json
"""

import argparse
import json
import os
import random
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
NODE_SHELL = REPO / "tools" / "sg" / "node_shell.js"
REPRO_MAX = 10 * 1024
CORPUS_CAP_BYTES = 2 * 1024 * 1024 * 1024  # 2 GB cap on saved fuzz corpus inputs


def check_corpus_cap(out_path: Path, new_bytes: int, cap_bytes: int = CORPUS_CAP_BYTES) -> str | None:
    """Return a refusal reason when adding `new_bytes` to corpus files under `out_path.parent` would exceed `cap_bytes`."""
    directory = out_path.parent
    used = 0
    if directory.is_dir():
        for entry in directory.rglob("*.json"):
            if entry.is_file() and not entry.is_symlink():
                try:
                    used += entry.stat().st_size
                except OSError:
                    continue
    if used + new_bytes > cap_bytes:
        return f"refusing to write corpus: {used + new_bytes} bytes exceeds {cap_bytes} byte cap in {directory}"
    return None


def shell_program(src: str) -> str:
    """The file the shell runs: print the expression, then the shell records the end."""
    return "print((\n" + src + "\n))\n"


def _fn_block(name: str, a: int, b: int, n: int) -> list[str]:
    return [
        f"  function {name}(x) {{",
        f"    let y = x + {a};",
        "    const z = y;",
        f"    if (z >= {b}) {{",
        f"      y = z + {n};",
        "    }",
        "    return y;",
        "  }",
        f"  acc = {name}(acc);",
    ]


def _for_block(name: str, a: int, b: int, n: int) -> list[str]:
    return [
        f"  let {name} = [{a}, {b}, {n}];",
        f"  for (let i = 0; i < {n}; i++) {{",
        f"    acc = acc + {name}[i % 3];",
        "  }",
    ]


def _extra(rng: random.Random, k: int) -> list[str]:
    """One more block. Loop limits stay a literal 0..3. No clocks."""
    n = rng.randrange(0, 4)
    a = rng.randint(-2, 5)
    b = rng.randint(0, 5)
    word = rng.choice(["ab", "cd", "xy"]) * rng.randint(2, 5)
    cut = rng.randrange(0, 2)
    name = f"p{k}"
    kind = rng.randrange(0, 4)
    if kind == 0:
        return _fn_block(name, a, b, n)
    if kind == 1:
        return _for_block(name, a, b, n)
    if kind == 2:
        return [
            f'  let {name} = "{word}";',
            f"  acc = acc + {name}.slice(0, {cut}).length;",
        ]
    return [
        f'  let {name} = {{k: {a}, s: "{word}"}};',
        "  try {",
        f"    acc = acc + {name}.k + {name}.s.slice(0, {cut}).length;",
        "  } catch (e) {",
        "    acc = acc + 1;",
        "  }",
    ]


def _edge(rng: random.Random) -> bool:
    """About one fifth of programs take each kind's edge path."""
    return rng.randrange(5) == 0


def _kinds(rng: random.Random) -> list[str]:
    """Statements every program carries. Loop limits stay a literal 0..3.

    Number, JSON, surrogate, sort, and Date stay in every program. Each kind
    adds its edge values in about one fifth of programs. Throws from those
    edges are caught, so the program still returns a value.
    """
    n = rng.randrange(0, 4)
    m = rng.randrange(0, 4)
    add = rng.randint(0, 3)
    word = rng.choice(["ab", "cd", "xy"])
    lines = [
        "  switch (acc) {",
        "    case 0:",
        f"      acc = acc + {add};",
        "      break;",
        "    default:",
        "      acc = acc + 0;",
        "  }",
        f"  outer: for (let i = 0; i < {n}; i++) {{",
        f"    for (let j = 0; j < {m}; j++) {{",
        "      if (j === 0) {",
        "        continue outer;",
        "      }",
        "      if (i === 0) {",
        "        break outer;",
        "      }",
        "      acc = acc + 1;",
        "    }",
        "  }",
        "  let [d0, d1] = [acc, 1];",
        "  acc = d0 + d1;",
        "  let {k: dk} = {k: acc};",
        "  acc = dk;",
        "  let spread = [...arr, acc];",
        "  acc = acc + spread.length;",
        f"  let templ = `{word}${{acc}}`;",
        "  acc = acc + templ.length;",
        "  let gs = {",
        "    _v: acc,",
        "    get v() { return this._v; },",
        "    set v(x) { this._v = x; },",
        "  };",
        "  gs.v = gs.v + 1;",
        "  acc = gs.v;",
        "  class Box {",
        "    constructor(n) { this.n = n; }",
        "    add(x) { return x + this.n; }",
        "  }",
        f"  acc = new Box({add}).add(acc);",
        "  function* gen(n) {",
        "    yield n;",
        "    yield n + 1;",
        "  }",
        "  let it = gen(acc);",
        "  acc = it.next().value + it.next().value;",
        f"  let frac = acc + 0.{rng.randint(1, 9)};",
        f"  acc = acc + frac.toFixed({rng.randint(1, 3)}).length;",
        f"  acc = acc + frac.toPrecision({rng.randint(2, 5)}).length;",
        f"  acc = acc + (acc >>> 0).toString({rng.choice([2, 8, 16])}).length;",
        "  let packed = JSON.stringify({n: acc, z: -0, inf: 1 / 0, nan: 0 / 0, u: undefined, a: [1, , 3]});",
        "  acc = acc + packed.length;",
        "  let circ = {n: acc};",
        "  circ.self = circ;",
        "  try {",
        "    JSON.stringify(circ);",
        "    acc = acc + 1;",
        "  } catch (e) {",
        "    acc = acc + 2;",
        "  }",
        '  let surr = "\\uD83D\\uDE00";',
        "  acc = acc + surr.length + surr.charCodeAt(0) + surr.codePointAt(0);",
        f"  let ranked = [{{k: acc % 2, i: 0}}, {{k: 0, i: 1}}, {{k: 1, i: 2}}, {{k: {rng.randrange(0, 3)}, i: 3}}];",
        "  ranked.sort(function (a, b) { return a.k - b.k; });",
        "  acc = acc + ranked[0].i + ranked[1].i + ranked[2].i + ranked[3].i;",
        f"  let stamp = new Date({rng.choice([0, 86400000, 1577836800000])});",
        "  acc = acc + stamp.toISOString().length;",
        "  let epoch = new Date(0);",
        '  acc = acc + (epoch.toISOString() === "1970-01-01T00:00:00.000Z" ? 1 : 0);',
    ]
    if _edge(rng):
        lines.extend(
            [
                "  try {",
                "    acc = acc + (1).toFixed(101).length;",
                "  } catch (e) {",
                '    acc = acc + (e.name === "RangeError" ? 3 : 4);',
                "  }",
                "  try {",
                "    acc = acc + (1).toPrecision(0).length;",
                "  } catch (e) {",
                '    acc = acc + (e.name === "RangeError" ? 5 : 6);',
                "  }",
                "  acc = acc + (1e21).toFixed(2).length;",
                '  acc = acc + ((-0).toString() === "0" ? 1 : 0);',
                "  acc = acc + (Object.is(-0, 0) ? 0 : 1);",
                "  acc = acc + (5e-324).toString().length;",
                "  acc = acc + (NaN).toFixed(2).length;",
                "  acc = acc + String(9007199254740991).length + String(9007199254740992).length + String(9007199254740993).length;",
                "  acc = acc + (1.005).toFixed(2).length;",
                "  acc = acc + (2.5).toFixed(0).length + (-2.5).toFixed(0).length;",
                "  acc = acc + (1 / 0).toString().length + (-1 / 0).toString().length;",
                "  acc = acc + frac.toFixed(0).length + frac.toFixed(100).length;",
                "  acc = acc + frac.toPrecision(1).length + frac.toPrecision(100).length;",
                f"  acc = acc + frac.toString({rng.randint(2, 36)}).length + (1.5).toString(36).length;",
            ]
        )
    if _edge(rng):
        lines.extend(
            [
                '  let lone = "\\uD83D";',
                "  acc = acc + lone.length + lone.charCodeAt(0);",
                "  acc = acc + JSON.stringify(lone).length;",
            ]
        )
    if _edge(rng):
        lines.extend(
            [
                "  acc = acc + JSON.stringify(surr).length;",
            ]
        )
    if _edge(rng):
        lines.extend(
            [
                "  let mixed = [3, 1, 2, 0];",
                "  mixed.sort(function () { return 1; });",
                "  acc = acc + mixed.length;",
                "  let bag = mixed.slice().sort(function (a, b) { return a - b; });",
                "  acc = acc + bag[0] + bag[1] + bag[2] + bag[3];",
            ]
        )
    if _edge(rng):
        lines.extend(
            [
                "  acc = acc + new Date(8.64e15).toISOString().length;",
                "  acc = acc + new Date(-8.64e15).toISOString().length;",
                "  try {",
                "    acc = acc + new Date(8.64e15 + 1).toISOString().length;",
                "  } catch (e) {",
                '    acc = acc + (e.name === "RangeError" ? 7 : 8);',
                "  }",
                "  try {",
                "    acc = acc + new Date(-8.64e15 - 1).toISOString().length;",
                "  } catch (e) {",
                '    acc = acc + (e.name === "RangeError" ? 9 : 10);',
                "  }",
            ]
        )
    return lines


def _one(rng: random.Random) -> str:
    """One expression. Loops are a literal 0..3. No clocks and no randomness in the program."""
    loop_n = rng.randrange(0, 4)
    left = rng.randint(-2, 4)
    right = rng.randint(0, 4)
    extra = rng.randint(1, 3)
    op = rng.choice(["+", "-", "*"])
    cmpop = rng.choice([">", "<", ">="])
    word = rng.choice(["ab", "cd", "xy"])
    cut = rng.randrange(0, 2)
    lines = [
        "(() => {",
        "  function f(x) {",
        f"    let y = x {op} {left};",
        "    const z = y;",
        f"    if (z {cmpop} {right}) {{",
        f"      y = z + {extra};",
        "    }",
        "    return y;",
        "  }",
        "  function make(n) {",
        "    return function (x) { return x + n; };",
        "  }",
        f"  let g = make({right});",
        f"  let arr = [{left}, {right}, {extra}];",
        f'  let obj = {{k: arr[0], s: "{word}"}};',
        f"  let extra = obj.s.slice(0, {cut}).length;",
        "  let acc = g(0);",
        f"  for (let i = 0; i < {loop_n}; i++) {{",
        "    acc = acc + arr[i % 3];",
        "  }",
        "  try {",
        "    acc = f(acc) + obj.k + extra;",
        "  } catch (e) {",
        "    acc = extra;",
        "  }",
    ]
    lines.extend(_fn_block("more", rng.randint(-2, 4), rng.randint(0, 4), rng.randrange(0, 4)))
    lines.extend(_for_block("moreArr", rng.randint(-2, 4), rng.randint(0, 4), rng.randrange(0, 4)))
    for k in range(rng.randrange(10, 18)):
        lines.extend(_extra(rng, k))
    lines.extend(_kinds(rng))
    lines.append("  return acc;")
    lines.append("})()")
    return "\n".join(lines)


def generate(seed: int, count: int) -> list[str]:
    """`count` programs. The same seed returns the same list."""
    rng = random.Random(seed)
    return [_one(rng) for _ in range(count)]


def _drop_reason(first, elapsed, second, again, timeout: float) -> str | None:
    """Why a program is not kept. None means both runs finished and matched."""
    if first is None or elapsed >= timeout:
        return "slow" if elapsed >= timeout else "error"
    if second is None or again >= timeout:
        return "slow" if again >= timeout else "error"
    if first != second:
        return "unstable"
    return None


def evaluate(programs: list[str], run, timeout: float = 1.0) -> tuple[list[str], dict[str, int]]:
    """Kept programs, and how many were dropped for each reason."""
    kept = []
    dropped = {"slow": 0, "error": 0, "unstable": 0}
    for src in programs:
        first, elapsed = run(src, timeout)
        second, again = (None, 0.0)
        if first is not None and elapsed < timeout:
            second, again = run(src, timeout)
        reason = _drop_reason(first, elapsed, second, again, timeout)
        if reason is None:
            kept.append(src)
        else:
            dropped[reason] += 1
    return kept, dropped


def select(programs: list[str], run, timeout: float = 1.0) -> list[str]:
    """Keep programs whose two runs both finish inside `timeout` and match."""
    kept, _dropped = evaluate(programs, run, timeout)
    return kept


def _median(values: list[int]) -> int | float | None:
    if not values:
        return None
    ordered = sorted(values)
    mid = len(ordered) // 2
    if len(ordered) % 2:
        return ordered[mid]
    return (ordered[mid - 1] + ordered[mid]) / 2


def stats(programs: list[str], run, timeout: float = 1.0) -> dict:
    """Kept count, drops by reason, and the size distribution of kept programs."""
    kept, dropped = evaluate(programs, run, timeout)
    sizes = [len(src) for src in kept]
    size = {"min": None, "median": None, "max": None}
    if sizes:
        size = {"min": min(sizes), "median": _median(sizes), "max": max(sizes)}
    return {"kept": len(kept), "dropped": dropped, "size": size}


def write_corpus(path: Path, programs: list[str]) -> None:
    """`*_cases.json` with a string `js` on each case, which sg-diff replays."""
    cases = [{"name": f"fuzz-{i:03d}", "js": src} for i, src in enumerate(programs)]
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"cases": cases}, indent=2) + "\n", encoding="utf-8")


def _stop(proc: subprocess.Popen) -> None:
    if proc.poll() is None:
        proc.kill()
    if proc.stdout is not None:
        try:
            proc.stdout.close()
        except OSError:
            pass
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass


def run_shell(src: str, timeout: float, node: list[str]) -> tuple[str | None, float]:
    """Run one program. `(None, elapsed)` when it does not finish in time or exits non-zero."""
    fd, path = tempfile.mkstemp(suffix=".js")
    proc = None
    started = time.monotonic()
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(shell_program(src))
        try:
            proc = subprocess.Popen(
                [*node, path],
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
            )
        except OSError:
            return None, time.monotonic() - started
        box: list[bytes] = []

        def reader() -> None:
            try:
                box.append(proc.stdout.read())
            except Exception:
                box.append(b"")

        thread = threading.Thread(target=reader, daemon=True)
        thread.start()
        thread.join(timeout)
        elapsed = time.monotonic() - started
        if thread.is_alive():
            _stop(proc)
            thread.join(timeout=5)
            return None, elapsed
        try:
            rc = proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            _stop(proc)
            return None, time.monotonic() - started
        if proc.stdout is not None:
            try:
                proc.stdout.close()
            except OSError:
                pass
        if rc != 0:
            return None, elapsed
        data = box[0] if box else b""
        return data.decode("utf-8", "replace"), elapsed
    finally:
        if proc is not None and proc.poll() is None:
            _stop(proc)
        try:
            os.unlink(path)
        except OSError:
            pass


def _join(parts: list[str], trailing: bool) -> str:
    text = "\n".join(parts)
    if trailing and parts:
        text += "\n"
    return text


def minimize(src: str, differs) -> str:
    """1-minimal subsequence of lines on which `differs` is still true.

    `differs(text)` means the two engines disagree on `text`. A program that
    does not differ is returned unchanged. Dropping any remaining line makes
    `differs` false.
    """
    if not differs(src):
        return src
    trailing = src.endswith("\n")
    lines = src.splitlines()
    if len(lines) <= 1:
        return _join(lines, trailing)

    def interesting(parts: list[str]) -> bool:
        return bool(differs(_join(parts, trailing and bool(parts))))

    data = lines[:]
    n = 2
    while len(data) >= 2:
        subset_len = max(1, len(data) // n)
        reduced = False
        start = 0
        while start < len(data):
            chunk = data[start : start + subset_len]
            if interesting(chunk):
                data = chunk
                n = 2
                reduced = True
                break
            start += subset_len
        if reduced:
            continue
        start = 0
        while start < len(data):
            complement = data[:start] + data[start + subset_len :]
            if interesting(complement):
                data = complement
                n = max(n - 1, 2)
                reduced = True
                break
            start += subset_len
        if reduced:
            continue
        if n >= len(data):
            break
        n = min(n * 2, len(data))
    return _join(data, trailing and bool(data))


def repro_text(src: str, differs) -> str | None:
    """Minimized text, or None when that text is still over 10 KB."""
    shrunk = minimize(src, differs)
    if len(shrunk.encode("utf-8")) > REPRO_MAX:
        return None
    return shrunk


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate a shell corpus from a seed")
    parser.add_argument("--seed", type=int, required=True)
    parser.add_argument("--count", type=int, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--timeout", type=float, default=1.0)
    parser.add_argument("--node", nargs="+", default=["node", str(NODE_SHELL)])
    parser.add_argument("--stats", action="store_true")
    args = parser.parse_args(argv)
    if args.count < 0:
        print("count must be >= 0", file=sys.stderr)
        return 2
    programs = generate(args.seed, args.count)

    def run(src: str, timeout: float) -> tuple[str | None, float]:
        return run_shell(src, timeout, args.node)

    kept, dropped = evaluate(programs, run, args.timeout)
    payload_bytes = len(json.dumps({"cases": [{"name": f"fuzz-{i:03d}", "js": js} for i, js in enumerate(kept)]}, indent=2).encode("utf-8"))
    refusal = check_corpus_cap(args.out, payload_bytes)
    if refusal is not None:
        print(refusal, file=sys.stderr)
        return 2
    write_corpus(args.out, kept)
    summary = {"seed": args.seed, "count": args.count, "kept": len(kept)}
    if args.stats:
        sizes = [len(src) for src in kept]
        size = {"min": None, "median": None, "max": None}
        if sizes:
            size = {"min": min(sizes), "median": _median(sizes), "max": max(sizes)}
        summary["dropped"] = dropped
        summary["size"] = size
    print(json.dumps(summary))
    return 0


if __name__ == "__main__":
    sys.exit(main())
