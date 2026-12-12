"""ELEMENTS-GAP: one Census2x page top-level in hiwave-headless, with the engine's own stage split.

    python3 profile_run.py --binary <parity-capture> --pages <dir> --file elements-load-2x --out <dir>
        --repo <checkout with tools/stress> [--hooks] [--limit 120]

Starts parity-capture as run.py's hiwave-headless does (start_headless), plus --frame-stages, and
reads its stderr line by line, stamping each line on arrival. The page's c2x-edge posts are stamped
on arrival by this server. --hooks sets HIWAVE_BENCH_HOOKS=1: a counter run (the page's record
carries per-phase work counters), never a timed one. Holds ~/.claude/timed-run.lock.
Writes meta.json (edges, result, record) and stderr.jsonl ([t, line]).
"""
import argparse, json, os, pathlib, subprocess, sys, tempfile, threading, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import thread_census as tc  # noqa: E402  (server, lock)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--binary', required=True)
    ap.add_argument('--pages', required=True, type=pathlib.Path)
    ap.add_argument('--file', required=True)
    ap.add_argument('--out', required=True, type=pathlib.Path)
    ap.add_argument('--repo', required=True, type=pathlib.Path)
    ap.add_argument('--hooks', action='store_true')
    ap.add_argument('--limit', type=int, default=120)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    work = pathlib.Path(tempfile.mkdtemp(prefix='pr-', dir=str(a.out)))
    sys.path[:0] = [str(a.repo / 'tools' / 'stress'), str(a.repo / 'tools' / 'real_window')]
    import run as stress
    state = tc.State()
    srv = tc.server(a.pages, state)
    url = 'http://127.0.0.1:%d/%s.html?run=0&it=0&solo=1' % (srv.server_address[1], a.file)
    env = dict(os.environ)
    env.pop('HIWAVE_BENCH_HOOKS', None)
    env.pop('RUSTKIT_WORK_COUNTERS', None)
    if a.hooks:
        env['HIWAVE_BENCH_HOOKS'] = '1'
    env.setdefault('RUST_LOG', 'warn')
    argv = stress.headless_argv(pathlib.Path(a.binary), url, work, a.limit, None, frame_stages=True)
    tc.take_timed_lock('elements-gap %s%s' % (a.file, ' hooks' if a.hooks else ''))
    lines = []
    started = time.time()
    try:
        p = subprocess.Popen([str(x) for x in argv], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, cwd=str(work), env=env)

        def reader():
            for raw in p.stderr:
                lines.append((time.time(), raw.decode('utf-8', 'replace').rstrip('\n')))
        th = threading.Thread(target=reader, daemon=True)
        th.start()
        done_at = None
        while p.poll() is None:
            with state.lock:
                if done_at is None and state.result is not None:
                    done_at = time.time()
            if done_at is not None and time.time() - done_at > 1.5:
                break
            if time.time() - started > a.limit + 30:
                break
            time.sleep(0.05)
        tc.stop_pid(p)
        th.join(5)
    finally:
        tc.drop_timed_lock()
        srv.shutdown()
    with open(a.out / 'stderr.jsonl', 'w') as f:
        for t, line in lines:
            f.write(json.dumps([t, line]) + '\n')
    with state.lock:
        meta = {'file': a.file, 'hooks': a.hooks, 'started': started, 'argv_tail': [str(x) for x in argv[2:]],
                'result': state.result, 'events': state.events}
    (a.out / 'meta.json').write_text(json.dumps(meta, indent=1) + '\n')
    print('%s%s: result %s, %d events, %d stderr lines' % (a.file, ' hooks' if a.hooks else '', 'yes' if meta['result'] else 'NO',
                                                           len(meta['events']), len(lines)))


if __name__ == '__main__':
    main()
