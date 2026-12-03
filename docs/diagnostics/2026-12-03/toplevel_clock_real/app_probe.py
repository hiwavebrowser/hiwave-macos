"""Runs the probe pages in the real app (run.py's start_hiwave, throwaway profile, loopback sandbox).
app_probe.py <hiwave binary> <outdir> <page> [<page> ...]; each page gets its own app launch, stopped
(by its own PID, through the driver) once the page's last stamp arrives or after 40 s."""
import json, pathlib, subprocess, sys, time, random, shutil
REPO = pathlib.Path(__file__).resolve().parents[4]
sys.path[:0] = [str(REPO / 'tools' / 'stress'), str(REPO / 'tools' / 'real_window')]
import run as stress
HERE = pathlib.Path(__file__).resolve().parent
binary, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
stamps = out / 'stamps.jsonl'
port = 20000 + random.randrange(20000)
srv = subprocess.Popen([sys.executable, str(HERE / 'server.py'), str(port), str(stamps)])
time.sleep(0.5)
try:
    for page in sys.argv[3:]:
        work = out / ('work-' + page.replace('.html', ''))
        shutil.rmtree(work, ignore_errors=True); work.mkdir()
        before = stamps.read_text().count('\n') if stamps.exists() else 0
        h = stress.start_hiwave(binary, 'http://127.0.0.1:%d/%s' % (port, page), work, {'HIWAVE_NESTED_CONTEXTS': '1'})
        end = time.time() + 40
        while time.time() < end and h.alive():
            text = stamps.read_text() if stamps.exists() else ''
            new = text.split('\n')[before:]
            if any('"last": true' in l or '"deadline"' in l for l in new):
                break
            time.sleep(0.5)
        time.sleep(1)
        print(page, 'stopped', h.stop(), flush=True)
finally:
    srv.terminate(); srv.wait()
