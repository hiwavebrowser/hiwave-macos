"""A recorded page in Chrome's real window stays on this machine, or the run ends (tools/real_window/agree.py)."""
import json
import os
import pathlib
import shutil
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/real_window"))
import agree  # noqa: E402

NAMES = ["TCP_CONNECT_ATTEMPT", "UDP_BYTES_SENT", "UDP_SEND_ERROR", "HOST_RESOLVER_SYSTEM_TASK", "DNS_TRANSACTION"]
LOG = "import os,signal,sys,time\n" \
      "out=[a.split('=',1)[1] for a in sys.argv if a.startswith('--log-net-log=')]\n" \
      "def bye(*_):\n    time.sleep(%s)\n    [open(o,'w').write(%r) for o in out]\n    os._exit(0)\n" \
      "signal.signal(signal.SIGTERM,bye)\nprint('up',os.getpid(),flush=True)\nwhile True: time.sleep(0.1)\n"


def net_log(*events):
    return json.dumps({"constants": {"logEventTypes": {n: i for i, n in enumerate(NAMES)}, "logEventPhase": {"PHASE_BEGIN": 1}},
                       "events": [{"type": NAMES.index(n), "phase": 1, "params": {"address": a}} for n, a in events]})


@unittest.skipUnless(shutil.which("node"), "node is not installed")
class Offline(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)

    def close(self, text, quits_after=0, proxy="http://127.0.0.1:1", **env):
        """Start and stop a stand-in browser that writes `text` as its network log while it quits."""
        fake = self.dir / "browser"
        fake.write_text("#!%s\n" % sys.executable + LOG % (quits_after, text))
        fake.chmod(0o755)
        app = agree.Chrome(fake, self.dir, self.dir / "app.log", dict({"URL": "about:blank"}, **({"PROXY": proxy} if proxy else {}), **env))
        app.start()
        up = app.wait_log(r"up (\d+)", 20)
        self.assertEqual(app.proc.pid, int(up.group(1)))       # the browser's own, not the script's
        self.pid = app.proc.pid
        try:
            app.stop()
        finally:
            self.assertFalse(pathlib.Path(app.dir).exists())
            app.stop()      # the run's own cleanup comes by again

    def test_a_replay_that_stayed_here_passes(self):
        self.close(net_log(("TCP_CONNECT_ATTEMPT", "127.0.0.1:8080")))

    def test_a_replay_that_left_ends_the_run(self):
        with self.assertRaisesRegex(SystemExit, r"reached for the network: connection to 192\.0\.2\.1:443"):
            self.close(net_log(("TCP_CONNECT_ATTEMPT", "192.0.2.1:443")))

    def test_a_recording_served_as_a_local_site_is_checked_too(self):
        self.close(net_log(("TCP_CONNECT_ATTEMPT", "127.0.0.1:8080")), proxy=None, OFFLINE="1")
        with self.assertRaisesRegex(SystemExit, "reached for the network"):
            self.close(net_log(("TCP_CONNECT_ATTEMPT", "192.0.2.1:443")), proxy=None, OFFLINE="1")

    def test_a_log_cut_short_ends_the_run(self):
        with self.assertRaisesRegex(SystemExit, "^STOP Error: stay_offline: the network log was cut short"):
            self.close(net_log()[:-3])

    def test_a_browser_slow_to_quit_is_not_killed(self):
        self.close(net_log(), quits_after=6)

    def test_a_browser_that_never_quits_ends_the_run(self):
        agree.Chrome.QUIT_S, was = 1, agree.Chrome.QUIT_S
        self.addCleanup(setattr, agree.Chrome, "QUIT_S", was)
        with self.assertRaisesRegex(SystemExit, "wrote no network log"):
            self.close(net_log(), quits_after=30)
        with self.assertRaises(ProcessLookupError):     # and nothing is left running
            os.kill(self.pid, 0)

    def test_no_chrome_says_so(self):
        app = agree.Chrome(self.dir / "none", self.dir, self.dir / "app.log", {"URL": "about:blank"})
        with self.assertRaisesRegex(SystemExit, "started no Chrome"):
            app.start()

    def test_our_own_pages_are_quiet_but_not_logged(self):
        self.close("not read", proxy=None)
        args = agree.chrome_args(["--disable-features=Translate"], None)
        self.assertFalse([a for a in args if a.startswith("--log-net-log")])
        self.assertIn("--webrtc-ip-handling-policy=disable_non_proxied_udp", args)

    def test_a_replay_gets_one_log_and_one_list_of_features(self):
        args = agree.chrome_args(["--disable-features=Translate,BackForwardCache"], self.dir / "net.json")
        self.assertEqual([a for a in args if a.startswith("--log-net-log=")], ["--log-net-log=%s" % (self.dir / "net.json")])
        features = [a for a in args if a.startswith("--disable-features=")]
        self.assertEqual(len(features), 1)
        for name in ("Translate", "BackForwardCache", "WebRtcHideLocalIpsWithMdns", "MediaRouter"):
            self.assertIn(name, features[0])


if __name__ == "__main__":
    unittest.main()
