#!/usr/bin/env python3
"""GATE-FD-LIMIT (scripts/gate/openfiles.py): the gate's test programs get 10240 open files whatever shell started the
gate, and each cargo command says how many files its test programs held. Run: python3 scripts/tests/test_gate_open_files.py"""
import os
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"

# A gate run in a process of its own: a limit once raised cannot be put back for the other tests of this process.
RUN = textwrap.dedent('''
    import sys, types
    from pathlib import Path
    sys.path.insert(0, %r)
    import openfiles, runner
    openfiles.Watch.__init__.__defaults__ = (0.1,)
    d = Path(sys.argv[1])
    batch = types.SimpleNamespace(worktree=d / "wt", load_max=1e9, digest="x", number=1)
    store = types.SimpleNamespace(wallclock=d / "none", path_suffix=[], cargo=str(d / "cargo"), cargo_jobs=1,
                                  lock=d / "nolock", load_max=1e9, root=d)
    ctx = runner.Ctx(batch, store, d / "run")
    print(ctx.cargo("headless", "test -p x"))
''') % str(GATE)


class OpenFiles(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)
        (self.d / "wt/target/debug/deps").mkdir(parents=True)

    def gate(self, body: str, soft: int = 256) -> tuple[str, str, str]:
        """Run ctx.cargo on a stand-in cargo; returns (stdout, the suite's log, times.txt)."""
        cargo = self.d / "cargo"
        cargo.write_text("#!/bin/bash\n" + body)
        cargo.chmod(0o755)
        p = subprocess.run(["bash", "-c", "ulimit -Sn %d; exec \"$@\"" % soft, "_", sys.executable, "-c", RUN,
                            str(self.d)], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
        self.assertEqual(p.returncode, 0, p.stderr)
        return p.stdout, (self.d / "run/logs/headless.log").read_text(), (self.d / "run/times.txt").read_text()

    def test_a_suite_started_from_a_shell_with_256_open_files_gets_10240(self):
        _, log, _ = self.gate('echo "nofile $(ulimit -n)"\n')
        self.assertIn("nofile 10240", log)

    def test_a_higher_limit_is_left_alone(self):
        _, log, _ = self.gate('echo "nofile $(ulimit -n)"\n', soft=12000)
        self.assertIn("nofile 12000", log)

    def test_the_most_files_a_test_program_held_are_in_times_txt(self):
        """300 listening sockets, as the engine's local test servers leave them open: more than 256, and counted."""
        prog = self.d / "wt/target/debug/deps/engine-0123"
        script = self.d / "hold.py"
        script.write_text("import socket, time\n"
                          "h = [socket.create_server(('127.0.0.1', 0)) for _ in range(300)]\n"
                          "print('held', len(h), flush=True)\ntime.sleep(1.5)\n")
        # The program this Python runs as: macOS's framework Python starts a second one, which would lose the name.
        python = subprocess.run(["ps", "-o", "comm=", "-p", str(os.getpid())], capture_output=True, text=True).stdout.strip()
        python = python if os.path.isabs(python) else sys.executable
        out, log, times = self.gate('exec -a "%s" "%s" "%s"\n' % (prog, python, script))
        self.assertIn("held 300", log)
        self.assertEqual(out.strip(), "0")
        line = next(x for x in times.splitlines() if "most open files at once" in x)
        n = int(line.split("at once: ")[1].split(",")[0])
        self.assertGreaterEqual(n, 303, line)
        self.assertLess(n, 330, line)
        self.assertIn("300 of them sockets (engine-0123; limit 10240)", line)

    def test_a_command_without_a_test_program_leaves_no_line(self):
        _, _, times = self.gate("sleep 0.4\n")
        self.assertNotIn("open files", times)


if __name__ == "__main__":
    unittest.main()
