"""TOPLEVEL-CLOCK-REAL in the real app, base build vs candidate build (items 2 and 3 of the app-side proof).

    python3 rw_compare.py --base <hiwave> --cand <hiwave> --out <dir> [--repeats 3]

Holds the real-window lock (tools/stress/run.py's WindowLock: the lock and HID idle >= 180 s) for the whole
run and checks idle again before every launch. Each launch is run.py's start_hiwave (throwaway profile,
loopback sandbox, HIWAVE_NESTED_CONTEXTS=1), stopped by its own PID through the driver.

Item 2, the timer probe: load.html (a deadline loop, 60 frames and a setTimeout(500) from `load`) and
page.html (the page clock against Date.now). Its stamps go to <out>/<arm>/stamps.jsonl, read with
analyze_load.py and analyze.py.

Item 3, time to PageLoaded: load.html, reveal.html and chunked.html, `--repeats` launches each. From the
app's own log: the page's `doc navigation-start` line to the load's timer step (`Page lifecycle step done
source="timers"`), after which the engine sends PageLoaded, and the load's thread hold (`Content thread hold
entry=load ms=`). Written to <out>/pageloaded.json and printed as a table.
"""
import argparse, json, pathlib, random, re, shutil, subprocess, sys, time
from datetime import datetime

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path[:0] = [str(REPO / 'tools' / 'stress'), str(REPO / 'tools' / 'real_window')]
import run as stress  # noqa: E402

ANSI = re.compile(r'\x1b\[[0-9;]*m')


def stamp(line):
    return datetime.strptime(line[:26], '%Y-%m-%dT%H:%M:%S.%f').timestamp() * 1000.0


def pageloaded(log, url):
    nav = timers = hold = None
    for raw in log.read_text(errors='replace').splitlines():
        line = ANSI.sub('', raw)
        if nav is None:
            if 'doc navigation-start' in line and ('url=' + url) in line:
                nav = stamp(line)
            continue
        if timers is None and 'Page lifecycle step done source="timers"' in line:
            timers = stamp(line) - nav
        m = re.search(r'Content thread hold entry=load ms=(\d+)', line)
        if hold is None and m:
            hold = int(m.group(1))
        if timers is not None and hold is not None:
            break
    return {'to_timer_step_ms': None if timers is None else round(timers, 1), 'load_hold_ms': hold}


def launch(lock, binary, url, work, done, limit_s):
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    lock.clear_to_launch()
    h = stress.start_hiwave(binary, url, work, {'HIWAVE_NESTED_CONTEXTS': '1'})
    end = time.time() + limit_s
    while time.time() < end and h.alive() and not done():
        time.sleep(0.5)
    time.sleep(1)
    h.stop()
    return work / 'app.log'


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--base', required=True, type=pathlib.Path)
    ap.add_argument('--cand', required=True, type=pathlib.Path)
    ap.add_argument('--out', required=True, type=pathlib.Path)
    ap.add_argument('--repeats', type=int, default=3)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    port = 20000 + random.randrange(20000)
    rows = []
    lock = stress.WindowLock(60, 600)
    lock.__enter__()
    try:
        for arm, binary in (('base', a.base), ('cand', a.cand)):
            stamps = a.out / arm / 'stamps.jsonl'
            stamps.parent.mkdir(parents=True, exist_ok=True)
            srv = subprocess.Popen([sys.executable, str(HERE / 'server.py'), str(port), str(stamps)], cwd=str(HERE))
            time.sleep(0.5)
            try:
                def lines():
                    return stamps.read_text().splitlines() if stamps.exists() else []
                # Item 2: the probe pages, once each; each ends when its last stamp arrives.
                for page, mark in (('load.html', '"deadline"'), ('page.html', '"last": true')):
                    n0 = len(lines())
                    launch(lock, binary, 'http://127.0.0.1:%d/%s' % (port, page), a.out / arm / ('probe-' + page),
                           lambda: any(mark in l for l in lines()[n0:]), 40)
            finally:
                srv.terminate()
                srv.wait()
            # Item 3's launches post their stamps to a file of their own, apart from item 2's.
            srv = subprocess.Popen([sys.executable, str(HERE / 'server.py'), str(port),
                                    str(a.out / arm / 'stamps-pageloaded.jsonl')], cwd=str(HERE))
            time.sleep(0.5)
            try:
                # Item 3: time to PageLoaded, `repeats` launches of each page, 8 s each.
                for page in ('load.html', 'reveal.html', 'chunked.html'):
                    for k in range(a.repeats):
                        url = 'http://127.0.0.1:%d/%s' % (port, page)
                        log = launch(lock, binary, url, a.out / arm / ('pl-%s-%d' % (page, k)), lambda: False, 8)
                        r = dict(arm=arm, page=page, run=k, **pageloaded(log, url))
                        rows.append(r)
                        print(json.dumps(r), flush=True)
            finally:
                srv.terminate()
                srv.wait()
    finally:
        lock.__exit__()
    (a.out / 'pageloaded.json').write_text(json.dumps(rows, indent=1) + '\n')
    print('\nitem 3: navigation-start to the load timer step (PageLoaded follows), ms; load hold ms')
    for page in ('load.html', 'reveal.html', 'chunked.html'):
        for arm in ('base', 'cand'):
            rs = [r for r in rows if r['arm'] == arm and r['page'] == page]
            print('  %-13s %-4s step %s  hold %s' % (page, arm, [r['to_timer_step_ms'] for r in rs], [r['load_hold_ms'] for r in rs]), flush=True)
    for arm in ('base', 'cand'):
        print('\nitem 2, %s:' % arm, flush=True)
        subprocess.run([sys.executable, str(HERE / 'analyze_load.py'), str(a.out / arm / 'stamps.jsonl')])
        subprocess.run([sys.executable, str(HERE / 'analyze.py'), str(a.out / arm / 'stamps.jsonl')])


if __name__ == '__main__':
    main()
