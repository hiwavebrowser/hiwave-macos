"""THREAD-CENSUS: processes, threads and per-thread CPU of an engine running one Census2x page.

    python3 thread_census.py --engine chrome|headless|app --binary <path> --pages <generated dir>
        --file <stem> --out <dir> [--repo <checkout>]

Opens <stem>.html?run=0&it=0&solo=1 top-level (one run, as the counter pass does) from a loopback server
that also takes the page's progress posts (`c2x-edge` before and after every timed span) and stamps
them on this machine's clock. Every 25 ms (threads) and 100 ms (ps) it reads, for the engine's process tree:
  - per thread: id, name and CPU time from libproc (proc_pidinfo PROC_PIDTHREADID64INFO, the kernel's
    accounting that `ps -M` prints, plus the name);
  - raw `ps -M -p <pids>` and `ps -o pid,ppid,%cpu,time,command -p <pids>`, kept as they print.
No sampler or debugger is attached. After the page's result it samples 2 s more (steady state), then
stops only the processes it started, by PID.
Holds ~/.claude/timed-run.lock (and for --engine app the real-window lock with HID idle, run.py's).
"""
import argparse, http.server, json, os, pathlib, signal, subprocess, sys, tempfile, threading, time, urllib.parse
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from libproc_threads import threads  # noqa: E402

TIMED_LOCK = pathlib.Path.home() / '.claude' / 'timed-run.lock'


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def take_timed_lock(label, wait_s=3600):
    end = time.time() + wait_s
    while True:
        try:
            fd = os.open(str(TIMED_LOCK), os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            os.write(fd, ('%d %s\n' % (os.getpid(), label)).encode())
            os.close(fd)
            return
        except FileExistsError:
            try:
                holder = int(TIMED_LOCK.read_text().split()[0])
            except (ValueError, IndexError, OSError):
                holder = None
            if holder is not None and not alive(holder):
                # A dead holder's lock: free, as cargo-serial reads it.
                try:
                    TIMED_LOCK.unlink()
                except OSError:
                    pass
                continue
            if time.time() > end:
                sys.exit('timed-run lock held by %s' % holder)
            time.sleep(5)


def drop_timed_lock():
    try:
        if int(TIMED_LOCK.read_text().split()[0]) == os.getpid():
            TIMED_LOCK.unlink()
    except (OSError, ValueError, IndexError):
        pass


class State:
    def __init__(self):
        self.events, self.result, self.lock = [], None, threading.Lock()


def server(pages, state):
    class H(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=str(pages), **k)

        def log_message(self, *a):
            pass

        def take(self, body):
            t = time.time()
            path = urllib.parse.urlparse(self.path).path
            try:
                data = json.loads(body or 'null')
            except ValueError:
                data = None
            if not isinstance(data, dict):
                data = {'value': data}
            data['t_abs'] = t
            with state.lock:
                if path == '/__stress/progress':
                    state.events.append(data)
                elif path == '/__stress/result':
                    state.result = data
            self.send_response(200)
            self.send_header('Content-Length', '2')
            self.send_header('Access-Control-Allow-Origin', '*')
            self.end_headers()
            self.wfile.write(b'ok')

        def do_POST(self):
            n = int(self.headers.get('Content-Length') or 0)
            self.take(self.rfile.read(n).decode('utf-8', 'replace'))

        def do_GET(self):
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            if self.path.startswith('/__stress/'):
                self.take((q.get('json') or [''])[0])
            else:
                super().do_GET()
    srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def tree(root):
    out = subprocess.run(['ps', '-axww', '-o', 'pid=,ppid=,command='], capture_output=True, text=True).stdout
    kids, cmd = {}, {}
    for line in out.splitlines():
        parts = line.split(None, 2)
        if len(parts) < 2:
            continue
        pid, ppid = int(parts[0]), int(parts[1])
        kids.setdefault(ppid, []).append(pid)
        cmd[pid] = parts[2] if len(parts) > 2 else ''
    seen, todo = [], [root]
    while todo:
        p = todo.pop()
        if p in cmd and p not in seen:
            seen.append(p)
            todo.extend(kids.get(p, []))
    return {p: cmd[p] for p in seen}


def short_cmd(cmd):
    """The executable's name and the flags that say what the process is (Chrome's --type and
    --utility-sub-type), without paths or the rest."""
    import re
    exe = re.split(r' --', cmd, 1)[0].rsplit('/', 1)[-1]
    keep = re.findall(r'--(?:type|utility-sub-type|renderer-client-id)=\S+', cmd)
    return ' '.join([exe] + keep)[:300]


def launch(a, url, work):
    if a.engine == 'chrome':
        argv = [a.binary, '--user-data-dir=' + str(work / 'profile'),
                '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
                '--disable-component-update', '--disable-sync', '--disable-default-apps', '--disable-extensions',
                '--metrics-recording-only', '--password-store=basic', '--use-mock-keychain',
                '--disable-features=Translate,OptimizationHints,MediaRouter,AutofillServerCommunication',
                '--disable-client-side-phishing-detection', '--disable-domain-reliability', '--no-pings',
                '--disable-breakpad', '--no-service-autorun', '--window-size=1280,800',
                '--proxy-server=http://127.0.0.1:9', '--headless=new', url]
        p = subprocess.Popen(argv, stdout=open(work / 'engine.log', 'w'), stderr=subprocess.STDOUT)
        return p.pid, lambda: stop_pid(p)
    sys.path[:0] = [str(a.repo / 'tools' / 'stress'), str(a.repo / 'tools' / 'real_window')]
    import run as stress
    if a.engine == 'headless':
        h = stress.start_headless(pathlib.Path(a.binary), url, work, int(a.limit), {})
        return h.proc.pid, h.stop
    h = stress.start_hiwave(pathlib.Path(a.binary), url, work, {})
    return h.proc.pid, h.stop


def stop_pid(p):
    if p.poll() is None:
        p.send_signal(signal.SIGTERM)
        try:
            p.wait(10)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--engine', required=True, choices=['chrome', 'headless', 'app'])
    ap.add_argument('--binary', required=True)
    ap.add_argument('--pages', required=True, type=pathlib.Path)
    ap.add_argument('--file', required=True)
    ap.add_argument('--out', required=True, type=pathlib.Path)
    ap.add_argument('--repo', type=pathlib.Path, default=pathlib.Path.cwd())
    ap.add_argument('--limit', type=float, default=120)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    work = pathlib.Path(tempfile.mkdtemp(prefix='tc-', dir=str(a.out)))
    state = State()
    srv = server(a.pages, state)
    url = 'http://127.0.0.1:%d/%s.html?run=0&it=0&solo=1' % (srv.server_address[1], a.file)
    window = None
    if a.engine == 'app':
        sys.path[:0] = [str(a.repo / 'tools' / 'stress'), str(a.repo / 'tools' / 'real_window')]
        import run as stress
        window = stress.WindowLock(60, 900)
        window.__enter__()
    take_timed_lock('thread-census %s %s' % (a.engine, a.file))
    samples = (a.out / 'samples.jsonl').open('w')
    raw = (a.out / 'ps_raw.txt').open('w')
    started = time.time()
    try:
        if window is not None:
            window.clear_to_launch()
        root, stop = launch(a, url, work)
        done_at = None
        procs, last_ps = {}, 0.0
        while True:
            t = time.time()
            if t - last_ps >= 0.1:
                # Every 100 ms: the process tree, and ps's own thread list and CPU columns as printed.
                procs = tree(root)
                if not procs:
                    break
                pids = ','.join(str(p) for p in procs)
                m = subprocess.run(['ps', '-M', '-p', pids], capture_output=True, text=True).stdout
                o = subprocess.run(['ps', '-o', 'pid,ppid,%cpu,time', '-p', pids], capture_output=True, text=True).stdout
                raw.write('@ %.3f\n%s%s' % (t, o, m))
                last_ps = t
            # Every 25 ms: each thread's CPU time from the kernel (the figure ps -M prints), for short phases.
            row = {'t': time.time(), 'procs': []}
            for pid, cmd in procs.items():
                th = threads(pid)
                if th is None:
                    continue
                row['procs'].append({'pid': pid, 'cmd': short_cmd(cmd), 'threads': th})
            if row['procs']:
                samples.write(json.dumps(row) + '\n')
            elif root not in tree(root):
                break
            with state.lock:
                if done_at is None and state.result is not None:
                    done_at = t
            if done_at is not None and t - done_at >= 2.0:
                break
            if t - started > a.limit:
                break
            time.sleep(max(0.0, 0.025 - (time.time() - t)))
        stop()
    finally:
        samples.close()
        raw.close()
        drop_timed_lock()
        if window is not None:
            window.__exit__()
        srv.shutdown()
    with state.lock:
        meta = {'engine': a.engine, 'binary': str(a.binary), 'file': a.file, 'url_path': url.split('/', 3)[3],
                'started': started, 'result': state.result, 'events': state.events}
    (a.out / 'meta.json').write_text(json.dumps(meta, indent=1) + '\n')
    print('%s %s: result %s, %d events' % (a.engine, a.file, 'yes' if meta['result'] else 'NO', len(meta['events'])))


if __name__ == '__main__':
    main()
