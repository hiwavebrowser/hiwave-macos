"""scripts/maint/file_sizes.py: big files and functions may grow only a little, and new ones stay under the limits.

Run by CI's script-guards job (python3 and pytest) and the gate's scripts stage.
Run: python3 scripts/tests/test_file_sizes.py
"""

import importlib.util
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TOOL = ROOT / "scripts" / "maint" / "file_sizes.py"
spec = importlib.util.spec_from_file_location("file_sizes", TOOL)
fs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fs)

A = "crates/a/src/lib.rs"
B = "crates/a/src/b.rs"


def rust_fn(name, lines):
    """A function of exactly `lines` code lines."""
    return f"fn {name}() {{\n" + "    step();\n" * (lines - 2) + "}\n"


def rust_file(lines):
    return "const X: u8 = 1;\n" * lines


def test_blank_lines_and_comments_do_not_count():
    source = '// one\n\n/* two /* nested */\n still */\nfn a() {\n    let s = "// not a comment";\n}\n'
    assert fs.count(A, source) == (3, 0)


def test_braces_and_quotes_in_literals_do_not_confuse_the_count():
    source = "#[cfg(test)]\nmod tests {\n    const A: char = '}';\n    const B: &str = r#\"}\"}\"#;\n}\nfn f<'a>(x: &'a str) {}\n"
    assert fs.count(A, source) == (1, 5)


def test_inline_tests_and_test_files_are_counted_apart():
    source = "fn a() {}\n#[cfg(test)]\nfn helper<T, U>(t: T, u: U)\nwhere\n    T: X,\n    U: Y,\n{\n}\nfn b() {}\n"
    assert fs.count(A, source) == (2, 7)
    for path in ("crates/a/src/x_tests.rs", "crates/a/tests/x.rs", "scripts/tests/test_x.py"):
        assert fs.count(path, "x = 1\n") == (0, 1), path


def test_a_test_only_field_ends_at_its_comma():
    source = "struct S {\n    #[cfg(test)]\n    probe: u8,\n    real: u8,\n}\n"
    assert fs.count(A, source) == (3, 2)


def test_a_file_over_the_limit_may_grow_by_the_allowance_only():
    big = fs.CODE_LIMIT + 1
    most = big + fs.CODE_ALLOWANCE
    assert not fs.grown_files({A: rust_file(big)}, {A: rust_file(most)})
    assert fs.grown_files({A: rust_file(big)}, {A: rust_file(most + 1)})
    assert not fs.grown_files({A: rust_file(big)}, {A: rust_file(big)})
    assert not fs.grown_files({A: rust_file(big)}, {A: rust_file(big - 1)})


def test_tests_have_their_own_limit_and_allowance():
    path, big = "crates/a/src/x_tests.rs", fs.TEST_LIMIT + 1
    most = big + fs.TEST_ALLOWANCE
    assert not fs.grown_files({path: rust_file(big)}, {path: rust_file(most)})
    assert fs.grown_files({path: rust_file(big)}, {path: rust_file(most + 1)})


def test_the_allowance_does_not_carry_a_file_or_function_over_the_limit():
    assert fs.grown_files({A: rust_file(fs.CODE_LIMIT)}, {A: rust_file(fs.CODE_LIMIT + 1)})
    n = fs.FUNCTION_LIMIT
    assert fs.grown_functions({A: rust_fn("f", n)}, {A: rust_fn("f", n + 1)})


def test_a_new_file_stops_at_the_limit():
    assert not fs.grown_files({}, {A: rust_file(fs.CODE_LIMIT)})
    assert fs.grown_files({}, {A: rust_file(fs.CODE_LIMIT + 1)})


def test_a_function_over_the_limit_grows_by_the_allowance_only_and_a_new_one_may_not_exist():
    n = fs.FUNCTION_LIMIT
    assert not fs.grown_functions({}, {A: rust_fn("f", n)})
    assert fs.grown_functions({}, {A: rust_fn("f", n + 1)})
    most = n + 5 + fs.FUNCTION_ALLOWANCE
    assert not fs.grown_functions({A: rust_fn("f", n + 5)}, {A: rust_fn("f", most)})
    assert fs.grown_functions({A: rust_fn("f", n + 5)}, {A: rust_fn("f", most + 1)})


def test_moving_a_big_function_is_not_growth_but_copying_it_is():
    big = rust_fn("f", fs.FUNCTION_LIMIT + 5)
    assert not fs.grown_functions({A: big, B: ""}, {A: "", B: big})
    assert fs.grown_functions({A: big, B: ""}, {A: big, B: big})


def distinct_fn(name, lines, first=0):
    """A function whose lines differ from each other."""
    return f"fn {name}() {{\n" + "".join(f"    step({i});\n" for i in range(first, first + lines - 2)) + "}\n"


def test_renaming_a_big_function_is_not_growth_but_a_different_one_is():
    n = fs.FUNCTION_LIMIT + 5
    old = {A: distinct_fn("f", n)}
    assert not fs.grown_functions(old, {A: distinct_fn("g", n)})
    assert not fs.grown_functions(old, {A: distinct_fn("g", n + fs.FUNCTION_ALLOWANCE)})
    assert fs.grown_functions(old, {A: distinct_fn("g", n + fs.FUNCTION_ALLOWANCE + 1)})
    assert fs.grown_functions(old, {A: distinct_fn("g", n, first=1000)})
    # One old function excuses one new one, and only when the old one is gone.
    assert len(fs.grown_functions(old, {A: distinct_fn("g", n) + distinct_fn("h", n)})) == 1
    assert fs.grown_functions(old, {A: distinct_fn("f", n) + distinct_fn("g", n)})


def test_cfg_all_with_test_in_any_position_is_test_code():
    for attr in (
        "#[cfg(all(test, unix))]",
        "#[cfg(all(unix, test))]",
        '#[cfg(all(target_os = "macos", not(feature = "x"), test))]',
        "#[cfg(all(\n    unix,\n    test,\n))]",
    ):
        lines = attr.count("\n") + 1
        assert fs.count(A, f"{attr}\nfn a<T, U>() {{\n}}\nfn b() {{}}\n") == (1, lines + 2), attr
    for attr in ("#[cfg(not(test))]", "#[cfg(all(unix, not(test)))]", '#[cfg(feature = "test")]', "#[cfg(all(unix, test_hooks))]"):
        assert fs.count(A, f"{attr}\nfn a() {{}}\n") == (2, 0), attr


def test_functions_in_tests_have_no_limit():
    big = rust_fn("f", fs.FUNCTION_LIMIT + 5)
    assert not fs.grown_functions({}, {A: "#[cfg(test)]\nmod t {\n" + big + "}\n", "crates/a/src/t_tests.rs": big})


def test_an_exception_needs_a_path_and_a_reason():
    body = f"Text\n- File-size exception: `{A}`: the match on every command lives here\nFile-size exception: {B}: no\n"
    assert fs.exceptions(body) == {A: "the match on every command lives here"}
    assert fs.exceptions(body.replace("\n", "\r\n")) == {A: "the match on every command lives here"}


def test_the_reason_stands_on_the_same_line():
    for gap in ("", " ", ":", ": ", ":\n", ":\r\n", ": \n\n"):
        assert fs.exceptions(f"File-size exception: {A}{gap}\n## State of the work\n") == {}, repr(gap)
        assert fs.exceptions(f"File-size exception:\n{A}{gap}\nthe state of the work\n") == {}, repr(gap)


def test_the_check_on_a_real_repository():
    with tempfile.TemporaryDirectory() as tmp:
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_") and k != "PR_BODY"}
        env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        for who in ("AUTHOR", "COMMITTER"):
            env.update({f"GIT_{who}_NAME": "t", f"GIT_{who}_EMAIL": "t@example.invalid"})

        def run(*cmd, **extra):
            return subprocess.run(cmd, cwd=tmp, env={**env, **extra}, capture_output=True, text=True)

        def commit(files):
            for name, text in files.items():
                (Path(tmp) / name).write_text(text)
                assert run("git", "add", name).returncode == 0
            assert run("git", "commit", "-qm", "c").returncode == 0

        assert run("git", "init", "-q").returncode == 0
        commit({"big.rs": rust_file(fs.CODE_LIMIT + 10), "small.rs": "fn a() {}\n"})
        commit({"small.rs": "fn a() {}\nfn b() {}\n"})
        assert run(sys.executable, str(TOOL), "check", "HEAD^").returncode == 0
        commit({"big.rs": rust_file(fs.CODE_LIMIT + 11 + fs.CODE_ALLOWANCE)})
        red = run(sys.executable, str(TOOL), "check", "HEAD^")
        assert red.returncode == 1 and "TOO BIG big.rs" in red.stdout, red.stdout + red.stderr
        body = "File-size exception: big.rs: one table that has to stay together"
        assert run(sys.executable, str(TOOL), "check", "HEAD^", PR_BODY=body).returncode == 0


if __name__ == "__main__":
    failed = 0
    for name, fn in list(globals().items()):
        if name.startswith("test_") and callable(fn):
            try:
                fn()
                print(f"ok   {name}")
            except Exception as e:  # noqa: BLE001 - report every guard, then fail
                failed += 1
                print(f"FAIL {name}: {type(e).__name__}: {e}")
    sys.exit(1 if failed else 0)
