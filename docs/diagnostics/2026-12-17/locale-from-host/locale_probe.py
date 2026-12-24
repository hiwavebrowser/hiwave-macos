"""Chrome 148's locale mapping: for each OS language list given as JSON (`[["en-GB"],["fr-CA","en-US"]]`), start a fresh-profile
headful Chrome with that list in LANGUAGE on a private Xvfb :97 and print what a page and a server see (navigator.language(s),
Intl's default locale, Accept-Language). CHROME=/path/to/chrome XVFB=/path/to/Xvfb python3 locale_probe.py '<json>'"""
import http.server, threading, subprocess, json, os, shutil, sys, urllib.parse, tempfile, time
seen = []
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        if self.path.startswith('/n?'):
            seen.append(('nav', urllib.parse.unquote(self.path[3:]), dict((k,v) for k,v in self.headers.items() if k.lower().startswith('accept'))))
            self.send_response(204); self.end_headers(); return
        seen.append(('doc', dict((k,v) for k,v in self.headers.items() if k.lower().startswith('accept'))))
        self.send_response(200); self.send_header('Content-Type', 'text/html'); self.end_headers()
        self.wfile.write(b"<!doctype html><script>var d={l:navigator.language,ls:navigator.languages,i:new Intl.DateTimeFormat().resolvedOptions().locale,n:new Intl.NumberFormat().resolvedOptions().locale};fetch('/n?'+encodeURIComponent(JSON.stringify(d)))</script>ok")
srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); port = srv.server_address[1]
threading.Thread(target=srv.serve_forever, daemon=True).start()
CHROME = os.environ['CHROME']  # Chrome for Testing 148.0.7778.216
cases = json.loads(sys.argv[1])
for langs in cases:
    seen.clear()
    prof = tempfile.mkdtemp(prefix='lp-')
    env = dict(os.environ, LANGUAGE=':'.join(l.replace('-', '_') for l in langs), LANG=langs[0].replace('-', '_') + '.UTF-8', LC_ALL='')
    cmd = [CHROME, '--use-mock-keychain', '--password-store=basic', '--no-sandbox', '--disable-gpu', '--no-first-run', '--no-default-browser-check', f'--user-data-dir={prof}', *([f'--accept-lang={os.environ["ACCEPT_LANG"]}'] if os.environ.get('ACCEPT_LANG') else []), f'http://127.0.0.1:{port}/']
    xv = subprocess.Popen([os.environ.get('XVFB', 'Xvfb'), ':97', '-screen', '0', '800x600x24', '-nolisten', 'tcp'], stderr=subprocess.DEVNULL); time.sleep(1); env['DISPLAY'] = ':97'
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(40):
        time.sleep(0.5)
        if any(x[0]=='nav' for x in seen): break
    p.terminate()
    try: p.wait(10)
    except Exception: p.kill()
    xv.terminate(); xv.wait(5)
    shutil.rmtree(prof, ignore_errors=True)
    print(json.dumps({'os_list': langs, 'seen': seen}, ensure_ascii=False))
