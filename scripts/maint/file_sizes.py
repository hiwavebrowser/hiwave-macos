#!/usr/bin/env python3
"""Keep big source files and big functions from growing by much (docs/GATES.md, File sizes).

    python3 scripts/maint/file_sizes.py list                the files and functions over a limit
    python3 scripts/maint/file_sizes.py check BASE [HEAD]    what HEAD does to them, against BASE

A file fails `check` when HEAD brings it over the limit. One that was over it in BASE already may grow by a
small allowance, so a fix can be wired in. The baseline is BASE itself: there is no list to update.
Rust functions outside tests follow the same rule; they are matched by name over all files HEAD changes, then
by their lines, so moving or renaming one is not growth. Blank lines and comments are not counted. Tests are counted apart,
with their own limit.

One line in the PR body allows one file and the functions in it: `File-size exception: <path>: <reason>` (read from $PR_BODY).
The reason stands on the same line and has at least three words.
"""

import os
import re
import subprocess
import sys
from collections import Counter

CODE_LIMIT = 1000
TEST_LIMIT = 2000
FUNCTION_LIMIT = 150
# How much one PR may add to what is over its limit already.
CODE_ALLOWANCE = 50
TEST_ALLOWANCE = 200
FUNCTION_ALLOWANCE = 10
SUFFIXES = (".rs", ".js", ".mjs", ".py")
SKIP = re.compile(r"^third_party/|(^|/)(node_modules|vendor|fixtures)/")
TEST_PATH = re.compile(r"(^|/)(tests|benches)/|(^|/)(tests\.rs|test_[^/]*|[^/]*_tests?\.\w+)$")
MIN_REASON_WORDS = 3

RUST_TOKEN = re.compile(
    r"""//[^\n]*|/\*|\b(?:br|cr|r)(\#*)"|"(?:[^"\\]|\\.)*"|'(?:[^'\\\n]|\\(?:x[0-9a-fA-F]{2}|u\{[^}]*\}|.))'""", re.S
)
RUST_TEST = re.compile(
    # #[test], #[x::test], #[cfg(test)], and #[cfg(all(...))] with `test` anywhere in it but inside a `not(...)`.
    r"#\[\s*(?:(?:\w+::)?test\b|cfg\s*\(\s*(?:all\s*\((?:[^()]|\([^()]*\))*?)?(?<![\w.])test\s*[,)])"
)
RUST_ITEM = re.compile(
    r"(?:\s*#\[(?:[^\[\]]|\[[^\[\]]*\])*\])*\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:default|const|async|unsafe|extern)\s+)*"
    r"(?:fn|impl|struct|enum|trait|mod|use|type|union|static|const)\b"
)
RUST_FN = re.compile(r"\bfn\s+(\w+)")
JS_COMMENT = re.compile(r"\s*(//|/\*|\*/|\*\s|\*$)")
EXCEPTION = re.compile(r"^[^\w\n]*File-size exception:[ \t]*`?([^\s`:]+)`?[ \t]*:(.*)$", re.I | re.M)


def _spaces(text):
    return re.sub(r"[^\n]", " ", text)


def _rust_views(source):
    """(source without comments, source without comments and string contents), both the same length."""
    kept, bare, pos = [], [], 0
    while match := RUST_TOKEN.search(source, pos):
        start, end, token = match.start(), match.end(), match.group(0)
        comment = token.startswith("/")
        if token == "/*":
            depth = 1
            while depth:
                edge = re.compile(r"/\*|\*/").search(source, end)
                if not edge:
                    end = len(source)
                    break
                depth += 1 if edge.group(0) == "/*" else -1
                end = edge.end()
        elif match.group(1) is not None:
            close = source.find('"' + match.group(1), end)
            end = len(source) if close < 0 else close + 1 + len(match.group(1))
        for view, blank in ((kept, comment), (bare, True)):
            view.append(source[pos:start])
            view.append(_spaces(source[start:end]) if blank else source[start:end])
        pos = end
    return "".join(kept) + source[pos:], "".join(bare) + source[pos:]


def _item_end(bare, pos):
    """End of the item (or field, or enum variant) whose attributes start at `pos`."""
    depth, comma_ends = 0, not RUST_ITEM.match(bare, pos)
    for match in re.compile(r"[;,{}()\[\]]").finditer(bare, pos):
        char = match.group(0)
        if char in "([{":
            depth += 1
        elif char in ")]}":
            depth -= 1
            if depth < 0:
                return match.start()
            if depth == 0 and char == "}":
                return match.end()
        elif depth == 0 and (char == ";" or comma_ends):
            return match.end()
    return len(bare)


def _filled(text):
    return sum(1 for line in text.split("\n") if line.strip())


def _test_spans(bare):
    spans, pos = [], 0
    while match := RUST_TEST.search(bare, pos):
        pos = _item_end(bare, match.start())
        spans.append((match.start(), pos))
    return spans


def count(path, source):
    """(code lines, test lines) of one file, without blank lines and comments."""
    if path.endswith(".rs"):
        kept, bare = _rust_views(source)
        tests = sum(_filled(kept[start:end]) for start, end in _test_spans(bare))
        total = _filled(kept)
    else:
        comment = re.compile(r"\s*#") if path.endswith(".py") else JS_COMMENT
        total = sum(1 for line in source.split("\n") if line.strip() and not comment.match(line))
        tests = 0
    return (0, total) if TEST_PATH.search(path) else (total - tests, tests)


def functions(path, source):
    """[(name, its code lines without the name)] of a Rust file's functions outside tests."""
    if not path.endswith(".rs") or TEST_PATH.search(path):
        return []
    kept, bare = _rust_views(source)
    spans, found = _test_spans(bare), []
    for match in RUST_FN.finditer(bare):
        if not any(start <= match.start() < end for start, end in spans):
            body = kept[match.end():_item_end(bare, match.start())]
            found.append((match.group(1), [line.strip() for line in body.split("\n") if line.strip()]))
    return found


def exceptions(body):
    """{path: reason} from the PR body. A reason of fewer than MIN_REASON_WORDS words is no reason."""
    return {path: why.strip() for path, why in EXCEPTION.findall(body) if len(re.findall(r"\w+", why)) >= MIN_REASON_WORDS}


def too_big(was, now, limit, allowance):
    return now > limit and now > was + (allowance if was > limit else 0)


def _by_name(sources):
    """{function name: [(code lines, path)], the largest first}"""
    out = {}
    for path, source in sources.items():
        for name, lines in functions(path, source):
            out.setdefault(name, []).append((lines, path))
    for found in out.values():
        found.sort(key=lambda f: -len(f[0]))
    return out


def _renamed_from(lines, gone):
    """Takes the function out of `gone` that `lines` is a renamed copy of (at least half its lines), or None."""
    def shared(old):
        return sum((Counter(old) & Counter(lines)).values()) / max(len(old), len(lines))
    best = max(gone, key=shared, default=None)
    if best is None or shared(best) < 0.5:
        return None
    gone.remove(best)
    return best


def grown_functions(before, after):
    """[(path, line)] for the big functions that are new or grew too much. Both map a path to its source."""
    old, new = _by_name(before), _by_name(after)
    gone = [lines for name, found in old.items() for lines, _ in found[len(new.get(name, [])):]]
    grown = []
    for name, found in new.items():
        for i, (lines, path) in enumerate(found):
            if len(lines) <= FUNCTION_LIMIT:
                continue
            was = old[name][i][0] if i < len(old.get(name, [])) else _renamed_from(lines, gone)
            size, before_size = len(lines), len(was or [])
            if too_big(before_size, size, FUNCTION_LIMIT, FUNCTION_ALLOWANCE):
                grown.append((path, f"{path}: fn {name} {before_size} -> {size} code lines (limit {FUNCTION_LIMIT})"))
    return grown


def grown_files(before, after):
    """[(path, line)] for the big files that are new or grew too much. Both map a path to its source."""
    grown = []
    for path, source in after.items():
        old = count(path, before[path]) if path in before else (0, 0)
        code, tests = count(path, source)
        for kind, limit, allowance, was, now in (
            ("code", CODE_LIMIT, CODE_ALLOWANCE, old[0], code),
            ("test", TEST_LIMIT, TEST_ALLOWANCE, old[1], tests),
        ):
            if too_big(was, now, limit, allowance):
                grown.append((path, f"{path}: {was} -> {now} {kind} lines (limit {limit})"))
    return grown


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True).stdout.decode("utf-8", "replace")


def is_source(path):
    return path.endswith(SUFFIXES) and not SKIP.search(path)


def changed(base, head):
    """({path: source in base}, {path: source in head}); a renamed file is under its new path in both."""
    before, after = {}, {}
    fields = git("diff", "--name-status", "-z", "-M", "--diff-filter=AMRD", base, head).split("\0")
    while len(fields) > 1:
        status, old = fields.pop(0), fields.pop(0)
        new = fields.pop(0) if status.startswith("R") else old
        if not is_source(new):
            continue
        if status != "A":
            before[new] = git("show", f"{base}:{old}")
        if status != "D":
            after[new] = git("show", f"{head}:{new}")
    return before, after


def list_big():
    files, big = [], []
    for path in filter(is_source, git("ls-files", "-z").split("\0")):
        with open(path, encoding="utf-8", errors="replace") as f:
            source = f.read()
        files.append((*count(path, source), path))
        big += [(len(lines), path, name) for name, lines in functions(path, source) if len(lines) > FUNCTION_LIMIT]
    for code, tests, path in sorted(files, reverse=True):
        if code > CODE_LIMIT or tests > TEST_LIMIT:
            print(f"{code:6} {tests:6} {path}")
    for size, path, name in sorted(big, reverse=True):
        print(f"{size:6} fn {name} {path}")


def main(argv):
    if argv[:1] == ["list"] and len(argv) == 1:
        list_big()
        return 0
    if argv[:1] != ["check"] or len(argv) not in (2, 3):
        print(__doc__, file=sys.stderr)
        return 2
    allowed = exceptions(os.environ.get("PR_BODY", ""))
    before, after = changed(argv[1], argv[2] if len(argv) == 3 else "HEAD")
    failed = False
    for path, line in sorted(grown_files(before, after) + grown_functions(before, after)):
        if path in allowed:
            print(f"allowed {line}: {allowed[path]}")
        else:
            failed = True
            print(f"TOO BIG {line}")
    if failed:
        print(
            "Put the new code or tests in their own file. If that is wrong here, add this line to the PR body\n"
            "and re-run the job: File-size exception: <path>: <reason>"
        )
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
