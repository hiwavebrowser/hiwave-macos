"""No script starts Chrome on the macOS keychain: scripts/chrome.sh, the check of queued jobs, and this repository's own files."""
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/gate"))
import chrome_rule as rule  # noqa: E402

BIN = 'C="$HOME/x/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"\n'
BOTH = " --use-mock-keychain --password-store=basic"


class Fault(unittest.TestCase):
    def lacks(self, text):
        f = rule.fault(text)
        return f and f[1]

    def test_a_direct_start_without_a_switch_is_found(self):
        two = list(rule.SWITCHES)
        for text in (BIN + '"$C" --headless=new "$U"', BIN + 'timeout 40 "$C" file:///a.html', BIN + "nohup ${C} http://a &", BIN + '[ -x "$C" ] && "$C" http://a',
                     'argv = [chrome, "--headless=new", url]', "spawn(CHROME, ['--remote-debugging-port=0'])", 'run([CHROME, f"--user-data-dir={d}"])',
                     "chromium.launch({ ignoreDefaultArgs: true })", BIN + "# --use-mock-keychain --password-store=basic\n" + '"$C" http://a'):
            self.assertEqual(self.lacks(text), two, text)
        for c in ("C=${PARITY_CHROME_PATH:-/x/Google Chrome for Testing}\n", "C=$(ls -d /x/*/Google\\ Chrome*)\n"):   # a path the check cannot read
            for line in ('"$C" --headless=new --dump-dom "$U"', 'timeout 40 "$C" --headless=new "$U" 2>/dev/null'):
                for whole in (line, line + " | grep -o ok", line + " | grep -v x | grep -c ok", "grep -q x f && " + line, "ps ax; " + line, "N=$(grep -c x f) " + line, "if pgrep x; then " + line + "; fi"):
                    self.assertEqual(self.lacks(c + whole), two, whole)
        self.assertEqual(self.lacks(BIN + '"$C" --use-mock-keychain http://a'), ["--password-store=basic"])
        self.assertEqual(self.lacks(BIN + '"$C"' + BOTH + " http://a"), [])

    def test_what_is_no_direct_start_is_left_alone(self):
        for text in (BIN + '"$C" --version', BIN + '[ -x "$C" ] || exit 4\npython3 x.py "$C"', BIN + "export PARITY_CHROME_PATH=\"$C\"\nnode a.mjs",
                     "// Chrome\nconst b = await chromium.launch({ args: ['--headless=new'], ignoreDefaultArgs: ['--mute-audio'] });",
                     '# Chrome beside it\nhiwave --headless', "Chrome's --dump-dom prints it", "scripts/chrome.sh --headless=new http://a   # Chrome",
                     'pgrep -f -- "--user-data-dir=/tmp/x"  # chrome', 'grep -c "--headless=new" "$OUT/chrome.log"', 'assert "--headless=new" in chrome_cmd',
                     'ps ax | grep chrome | grep -- "--remote-debugging-port=9222"', 'if ! pgrep -f "$P/chrome --user-data-dir"; then echo gone; fi',
                     '# Chrome too\nLADYBIRD = ["--headless=manual"]', "cargo test"):
            self.assertIsNone(rule.fault(text), text)

    def test_a_long_line_costs_nothing(self):
        t = time.time()
        self.assertIsNone(rule.fault("chrome\n" + "$x " * 200_000))
        self.assertLess(time.time() - t, 5)

    def test_every_script_here_passes_both(self):
        files = subprocess.run(["git", "-C", str(ROOT), "ls-files", "*.py", "*.mjs", "*.js", "*.sh"], capture_output=True, text=True, check=True).stdout.split("\n")
        bad = []
        for f in files:
            p = ROOT / f
            if not f or "node_modules/" in f or p == Path(__file__).resolve() or not p.is_file():
                continue
            if (x := rule.fault(p.read_text(errors="replace"))) and x[1]:
                bad.append("%s: %s" % (f, x[0]))
        self.assertEqual(bad, [], "use scripts/chrome.sh, or add " + " and ".join(rule.SWITCHES))


class Jobs(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="chrome_rule_")
        self.addCleanup(t.cleanup)
        self.q = Path(t.name).resolve() / "queue"
        (self.q / "done").mkdir(parents=True)
        env = mock.patch.dict(os.environ, {"GATE_STATE_DIR": str(self.q.parent), "GATE_QUEUE_DIR": str(self.q)})
        env.start()
        self.addCleanup(env.stop)

    def put(self, name, text):
        p = self.q / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        return p

    def test_a_job_is_judged_with_the_scripts_it_uses(self):
        self.put("tools/real_window/agree.py", 'import subprocess\nargv = ["chrome", "--user-data-dir=x"]\n')
        self.put("tools/run.py", "import json, sys\nimport agree\n")
        self.put("tools/a.mjs", "import { x } from './b.mjs';\n")
        self.put("tools/b.mjs", "spawn(chrome, ['--headless=new'])\n")
        for use, named in (("python $T/run.py", "agree.py"), ("node $T/a.mjs", "b.mjs"), (BIN + '"$C" http://a', "j.cmd"), ("node $T/none.mjs", None)):
            why = rule.refused(self.put("j.cmd", "T=%s/tools\n%s\n" % (self.q, use)))
            self.assertEqual(why and why.split(" starts")[0], named, use)
        (self.q / "tools/.git").mkdir()   # a checkout: read by the test above
        self.assertIsNone(rule.refused(self.q / "j.cmd"))

    def test_a_script_with_both_switches_is_only_named(self):
        self.put("tools/c.py", 'argv = ["chrome", "--headless=new", "--use-mock-keychain", "--password-store=basic"]\n')
        j = self.put("j.cmd", "python %s/tools/c.py\n" % self.q)
        self.assertIsNone(rule.refused(j))
        self.assertEqual([n.split(";")[0] for n in rule.notes(j)], ["NOTE: c.py starts Chrome itself"])

    def test_the_serial_queue_sets_it_aside_but_not_the_job_that_runs(self):
        bad = BIN + '"$C" http://a\n'
        for n, t in (("bad", bad), ("good", "echo\n"), ("now", bad), ("other", bad)):
            self.put(n + ".cmd", t)
        self.put("runner.log", "[2026-12-24 09:00:00] run old\n[2026-12-24 09:01:00] done old rc=0\n[2026-12-24 09:02:00] run now\n")
        self.put("yield", "other 123\n")
        self.assertEqual(rule.look(), ["bad"])
        self.assertEqual(sorted(p.name for p in self.q.glob("*.cmd*")), ["bad.cmd.held", "good.cmd", "now.cmd", "other.cmd"])
        self.assertIn("HELD, not run: bad.cmd starts Chrome itself", (self.q / "done/bad.log").read_text())
        for last, on in (("run a", "a"), ("done a rc=0", ""), ("routine r resumes", "r"), ("routine r paused", ""), ("runner start pid 5 (tty none)", "")):
            self.put("runner.log", "[t] run r\n[t] done b rc=0\n[t] %s\n" % last)
            self.assertEqual(rule.running(self.q), on, last)

    def test_a_lane_job_that_is_refused_never_starts(self):
        for text, rc, ran in ((BIN + 'touch "$0.ran"\n"$C" http://a\n', 3, False), ('touch "$0.ran"\nexit 5\n', 5, True)):
            j = self.put("lanes/running/j.cmd", text)
            r = subprocess.run(["bash", str(ROOT / "scripts/gate/lane_job.sh"), str(j)], capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, j.with_suffix(".rc").read_text().strip(), Path(str(j) + ".ran").exists()), (rc, str(rc), ran), r.stdout + r.stderr)
            self.assertEqual("REFUSED, not run" in r.stdout, not ran)


    def test_the_serial_runner_asks_right_before_it_starts_a_job(self):
        bad = self.put("a.cmd", BIN + 'touch "%s/a.ran"\n"$C" http://a\n' % self.q)
        os.utime(bad, (1, 1))
        self.put("b.cmd", 'touch "%s/b.ran"\n' % self.q)
        p = subprocess.Popen(["bash", str(ROOT / "scripts/gate/aftermath_runner.sh")], env={**os.environ, "HOME": str(self.q.parent)},
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
        try:
            end = time.time() + 40
            while time.time() < end and not (self.q / "done/b.cmd").exists():
                time.sleep(0.1)
        finally:
            p.terminate()
            p.wait(20)
        self.assertEqual([(self.q / f).exists() for f in ("done/a.cmd", "a.ran", "done/b.cmd", "b.ran")], [True, False, True, True])
        self.assertRegex((self.q / "done/a.log").read_text(), r"(?s)REFUSED, not run: .*EXIT 3 ")


class Script(unittest.TestCase):
    """scripts/chrome.sh with a stand-in for Chrome."""
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="chrome_sh_")
        self.addCleanup(t.cleanup)
        self.d = Path(t.name).resolve()
        self.chrome = self.d / "chrome"
        self.chrome.write_text('#!/bin/bash\nprintf "%s\\n" "$@"\nfor a; do case $a in --user-data-dir=*) [ -d "${a#*=}" ] && touch "${a#*=}/x" && echo made;; esac; done\n'
                               '[ -z "${STAY:-}" ] || exec sleep 60\nexit 7\n')
        self.chrome.chmod(0o755)

    def start(self, *args, **env):
        return subprocess.Popen(["bash", str(ROOT / "scripts/chrome.sh"), *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                env={**os.environ, "PARITY_CHROME_PATH": str(self.chrome), "TMPDIR": str(self.d), **env})

    def left(self):
        return list(self.d.glob("chrome-profile.*"))

    def test_it_passes_both_switches_and_a_profile_it_deletes(self):
        p = self.start("--headless=new", "a b")
        out = p.communicate(timeout=30)[0].split("\n")
        for s in (*rule.SWITCHES, "--headless=new", "a b", "made"):
            self.assertIn(s, out)
        self.assertEqual((p.returncode, self.left()), (7, []))   # Chrome's own exit code

    def test_what_it_sets_itself_is_refused(self):
        for a in ("--user-data-dir=/x", "--password-store=keychain", "--use-mock-keychain=false"):
            p = self.start(a)
            self.assertEqual((p.communicate(timeout=30)[0], p.returncode), ("", 64), a)
        p = self.start(*rule.SWITCHES)
        p.communicate(timeout=30)
        self.assertEqual(p.returncode, 7)
        for c in ("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", str(self.d / "none")):
            p = self.start(PARITY_CHROME_PATH=c)
            p.communicate(timeout=30)
            self.assertEqual(p.returncode, 66, c)

    def test_a_stop_reaches_chrome_and_the_profile_goes(self):
        for sig in (signal.SIGTERM, signal.SIGALRM):
            p = self.start("x", STAY="1")
            while p.stdout.readline().strip() != "made":
                pass
            t = time.time()
            p.send_signal(sig)
            p.communicate(timeout=30)   # ends only when Chrome let go of the pipe
            self.assertLess(time.time() - t, 20)
            self.assertEqual((p.returncode, self.left()), (128 + signal.SIGTERM, []))


if __name__ == "__main__":
    unittest.main()
