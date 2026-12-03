"""cdp.py: Chrome DevTools Protocol over a pipe, for run.py's Chrome arm. Standard library only.

Chrome started with `--remote-debugging-pipe` reads commands on its fd 3 and writes replies and events
on its fd 4, each one JSON message ended by a NUL byte. No port is opened and nothing but the process
that started Chrome can talk to it.

`TracedChrome` is what run.py's `--chrome-trace` starts: Chrome on about:blank, a trace started for the
whole browser (every process), then the page navigated to; at the end the trace is read back through
the protocol's stream (IO.read) into a file. `chrome_phases.py` reads that file.
"""
import base64
import json
import os
import subprocess
import sys
import threading
import time

# What the per-phase table needs, and little more (a full census2x run is long; the default
# DevTools set with stacks and samples would be several times the size):
#   devtools.timeline, disabled-by-default-devtools.timeline: ParseHTML, UpdateLayoutTree, Layout,
#       PrePaint, Paint, Layerize, Commit, script entry points, GC, raster tasks
#   blink.user_timing: the page's performance.mark / performance.measure (its phases)
#   toplevel: every thread's tasks (the main thread's time outside any named event, and the
#       compositor, raster and GPU threads' busy time)
TRACE_CATEGORIES = ["devtools.timeline", "disabled-by-default-devtools.timeline", "blink.user_timing", "toplevel"]

# Chrome's two pipe ends in the child are moved here by a small trampoline (see Pipe), above any
# descriptor the shell or Python may use, so neither can overwrite the other on the way to 3 and 4.
TRAMPOLINE = ("import os, sys\n"
              "r, w = int(sys.argv[1]), int(sys.argv[2])\n"
              "os.dup2(r, 3); os.dup2(w, 4)\n"
              "os.close(r); os.close(w)\n"
              "os.execv(sys.argv[3], sys.argv[3:])\n")


class CDPError(Exception):
    pass


class Pipe:
    """A process started with the two protocol pipes on its fds 3 and 4. Like run.py's Proc: `proc`,
    `alive()`, and `stop()`, which ends this pid and nothing else."""

    def __init__(self, argv, log_path, env=None, cwd=None):
        cmd_r, cmd_w = os.pipe()   # we write commands to cmd_w; the child reads cmd_r as its fd 3
        out_r, out_w = os.pipe()   # the child writes out_w as its fd 4; we read out_r
        hi_r = os_dup_above(cmd_r, 10)
        hi_w = os_dup_above(out_w, 10)
        os.close(cmd_r)
        os.close(out_w)
        self.log_path = log_path
        self.log = open(log_path, "wb")
        try:
            # The trampoline execs the browser, so `proc.pid` is the browser's pid.
            self.proc = subprocess.Popen([sys.executable, "-I", "-S", "-c", TRAMPOLINE, str(hi_r), str(hi_w)] + list(argv),
                                         env=env, cwd=cwd, stdout=self.log, stderr=subprocess.STDOUT,
                                         pass_fds=(hi_r, hi_w))
        finally:
            os.close(hi_r)
            os.close(hi_w)
        self.w = os.fdopen(cmd_w, "wb", buffering=0)
        self.r = os.fdopen(out_r, "rb", buffering=0)
        self.cond = threading.Condition()
        self.next_id = 0
        self.replies = {}
        self.events = []
        self.eof = False
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()

    def _read(self):
        buf = b""
        while True:
            try:
                chunk = self.r.read(1 << 16)
            except OSError:
                chunk = b""
            if not chunk:
                with self.cond:
                    self.eof = True
                    self.cond.notify_all()
                return
            buf += chunk
            while b"\0" in buf:
                raw, buf = buf.split(b"\0", 1)
                try:
                    msg = json.loads(raw.decode("utf-8", "replace"))
                except ValueError:
                    continue
                with self.cond:
                    if "id" in msg:
                        self.replies[msg["id"]] = msg
                    else:
                        self.events.append(msg)
                    self.cond.notify_all()

    def send(self, method, params=None, session=None, timeout=30.0):
        """Send one command and wait for its reply; the reply's result, or CDPError."""
        with self.cond:
            self.next_id += 1
            mid = self.next_id
        msg = {"id": mid, "method": method, "params": params or {}}
        if session:
            msg["sessionId"] = session
        try:
            self.w.write(json.dumps(msg).encode("utf-8") + b"\0")
        except OSError as e:
            raise CDPError("%s: the pipe is closed (%s)" % (method, e))
        end = time.time() + timeout
        with self.cond:
            while mid not in self.replies:
                left = end - time.time()
                if self.eof or left <= 0:
                    raise CDPError("%s: %s" % (method, "the browser closed the pipe" if self.eof else
                                                         "no reply in %.0f s" % timeout))
                self.cond.wait(min(left, 1.0))
            reply = self.replies.pop(mid)
        if "error" in reply:
            raise CDPError("%s: %s" % (method, reply["error"].get("message", reply["error"])))
        return reply.get("result", {})

    def wait_event(self, method, timeout=30.0):
        """The first event named `method` not yet taken (it is taken), or CDPError after `timeout`."""
        end = time.time() + timeout
        with self.cond:
            while True:
                for i, ev in enumerate(self.events):
                    if ev.get("method") == method:
                        return self.events.pop(i)
                left = end - time.time()
                if self.eof or left <= 0:
                    raise CDPError("no %s event (%s)" % (method, "the browser closed the pipe" if self.eof else
                                                         "waited %.0f s" % timeout))
                self.cond.wait(min(left, 1.0))

    def alive(self):
        return self.proc.poll() is None

    def stop(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        for f in (self.w, self.r):
            try:
                f.close()
            except OSError:
                pass
        self.log.close()
        return self.proc.returncode


def os_dup_above(fd, lowest):
    import fcntl
    return fcntl.fcntl(fd, fcntl.F_DUPFD, lowest)


class TracedChrome(Pipe):
    """Chrome with a whole-browser trace running from before the page is opened. `argv` is Chrome's
    command line without a URL and without the pipe switch (both are added here)."""

    def __init__(self, argv, url, log_path, categories=None, env=None, cwd=None, timeout=30.0):
        super().__init__(list(argv) + ["--remote-debugging-pipe", "about:blank"], log_path, env=env, cwd=cwd)
        self.categories = list(categories or TRACE_CATEGORIES)
        self.session = None
        try:
            page = self._first_page(timeout)
            self.session = self.send("Target.attachToTarget", {"targetId": page, "flatten": True})["sessionId"]
            self.send("Tracing.start", {
                "transferMode": "ReturnAsStream", "streamFormat": "json",
                "traceConfig": {"recordMode": "recordUntilFull", "includedCategories": self.categories,
                                "excludedCategories": ["*"]}})
            self.send("Page.navigate", {"url": url}, session=self.session)
        except CDPError:
            self.stop()
            raise

    def _first_page(self, timeout):
        end = time.time() + timeout
        while True:
            for t in self.send("Target.getTargets").get("targetInfos", []):
                if t.get("type") == "page":
                    return t["targetId"]
            if time.time() > end:
                raise CDPError("no page target in %.0f s" % timeout)
            time.sleep(0.2)

    def end_trace(self, path, timeout=300.0):
        """Stop the trace and write it to `path` (JSON). Returns {"bytes", "data_loss"}: data_loss is
        Chrome's own flag that its trace buffer filled and events were dropped."""
        self.send("Tracing.end")
        done = self.wait_event("Tracing.tracingComplete", timeout)["params"]
        stream = done.get("stream")
        if not stream:
            raise CDPError("Tracing.tracingComplete came without a stream")
        size = 0
        end = time.time() + timeout
        with open(path, "wb") as f:
            while True:
                r = self.send("IO.read", {"handle": stream, "size": 1 << 20}, timeout=max(5.0, end - time.time()))
                data = r.get("data", "")
                blob = base64.b64decode(data) if r.get("base64Encoded") else data.encode("utf-8")
                f.write(blob)
                size += len(blob)
                if r.get("eof"):
                    break
                if time.time() > end:
                    raise CDPError("the trace stream did not end in %.0f s" % timeout)
        try:
            self.send("IO.close", {"handle": stream})
        except CDPError:
            pass
        return {"bytes": size, "data_loss": bool(done.get("dataLossOccurred"))}
