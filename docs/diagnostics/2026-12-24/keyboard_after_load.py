"""Who has the keyboard after a load, a history step or a new tab? keyboard_cases.py REAL_WINDOW_DIR --app <Chrome | hiwave> --out DIR

Real keys on local pages. A page reports each key, what was focused, and where it was scrolled to. The address bar is shown to
have kept the keyboard and its text by typing half an address before the page arrives and the rest after: `proof` is asked for.
REAL_WINDOW_DIR holds tools/real_window's driver.py and the agreement tool's agree.py, which is not in this repository yet.
"""
import argparse, http.server, json, subprocess, sys, threading, time, urllib.parse
sys.path.insert(0, sys.argv.pop(1))
import agree, driver  # noqa: E402

PAGE = """<!doctype html><title>-</title><style>html,body{margin:0;background:rgb(%d,%d,%d);font:30px Arial}</style><p>word</p>
<div style='height:3000px'></div><textarea id=f %s></textarea><div style='height:5000px'></div><script>
var me='%s',say=function(w,x){var a=document.activeElement;fetch('/saw?p='+me+'&w='+w+'&on='+(a?a.tagName:'none')+'&y='+Math.round(scrollY)+'&v='+encodeURIComponent(f.value)+'&x='+encodeURIComponent(x||''))};
addEventListener('keydown',function(e){say('key',(e.metaKey?'cmd+':'')+e.key)});f.addEventListener('focus',function(){say('focus')});
addEventListener('click',function(){if(me=='link'){location='/new';return}f.focus({preventScroll:true});scrollTo(0,2800);setTimeout(function(){say('ready')},200)});
addEventListener('pageshow',function(e){setTimeout(function(){say('show',e.persisted?'kept':'new')},200)})</script>"""


class Cases(agree.Agree):
    def __init__(self, args):
        super().__init__(args)
        self.saw, me = [], self

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a): pass
            def do_GET(self):
                u = urllib.parse.urlparse(self.path); q = dict(urllib.parse.parse_qsl(u.query, keep_blank_values=True)); n = u.path.strip('/'); body, code = b'', 200
                if n == 'saw': me.saw.append(q)
                elif n in ('old', 'new', 'store', 'auto', 'link', 'proof'):
                    me.saw.append({'p': n, 'w': 'asked'}); time.sleep(int(q.get('wait', 0)) / 1000)
                    body = (PAGE % (*agree.PAGES['alpha' if n in ('old', 'link') else 'bravo'], 'autofocus' if n == 'auto' else '', n)).encode()
                else: code = 204
                try:
                    self.send_response(code); self.send_header('Content-Type', 'text/html'); self.send_header('Content-Length', str(len(body)))
                    if n in ('store', 'saw'): self.send_header('Cache-Control', 'no-store')
                    self.end_headers(); self.wfile.write(body)
                except OSError: pass
        s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); s.daemon_threads = True
        threading.Thread(target=s.serve_forever, daemon=True).start()
        self.base = 'http://127.0.0.1:%d/' % s.server_address[1]

    # what the person does
    def key(self, code, *mod): self.hw('key', self.app.proc.pid, code, *mod); time.sleep(.6)
    def type(self, t): self.hw('type', self.app.proc.pid, t); time.sleep(.8)
    def button(self, w):
        at = {'Back': (24, 63), 'Forward': (58, 63), 'Reload': (92, 63)} if self.is_chrome else self.BUTTONS
        self.hw('click', self.app.proc.pid, *at[w]); time.sleep(1.5)
    def go(self, page, wait=0, then=1.5): self.type_address(self.base + page + ('?wait=%d' % wait if wait else '')); time.sleep(then)
    def field(self): self.click_page(); time.sleep(.8)          # the page focuses its field and scrolls to it
    def bar(self): self.key(37, 'cmd')
    def halves(self, arrive):
        """Half an address, `arrive`, the other half and Return."""
        a = self.base + 'proof'; self.type(a[:-3]); arrive(); self.type(a[-3:]); self.capture(self.name, 'typed'); self.key(36); time.sleep(1)
    def probe(self):
        """The question: who hears b and Down?"""
        self.capture(self.name, 'before'); self.saw.append({'w': 'PROBE'}); self.type('b'); self.key(125); time.sleep(.4); self.capture(self.name, 'after')

    def restart(self):
        """Two tabs, `old` and `new`, `new` on screen; the browser ends and starts again on them (wpg-thist-tools' tabs_more.py). No click."""
        agree.Agree.new_tab(self, self.base + 'new'); time.sleep(3); app = self.app
        if self.is_chrome:
            argv = app.proc.args[:-1] + ['--restore-last-session']; app.proc.terminate(); app.proc.wait(10)
            app.proc = subprocess.Popen(argv, stdout=app.log, stderr=subprocess.STDOUT)
        else:
            self.key(12, 'cmd')
            try: app.proc.wait(8)
            except subprocess.TimeoutExpired: self.saw.append({'w': 'ERROR', 'x': 'Cmd+Q did not end it'})
            app.stop(); app.log_path = app.log_path.with_name(self.name + '.again.log'); app.start()
        end = time.time() + 25
        while time.time() < end:
            code, self.window = self.hw('window', self.app.proc.pid)
            if code == 0 and self.window['w'] >= 600 and self.now_shows(self.name) == 'bravo': break
            time.sleep(.3)
        time.sleep(1.5); self.hw('activate', self.app.proc.pid); self.shows('restarted')
    def shows(self, when): self.saw.append({'w': 'SHOWS', 'x': '%s: %s' % (when, self.now_shows(self.name))})

    # the cases, each from `old` on screen
    def bar_while_loading(self): self.go('auto', 2500, .3); self.bar(); self.halves(lambda: time.sleep(3))
    def new_tab(self): self.key(17, 'cmd'); time.sleep(1); self.halves(lambda: None)
    def background_tab(self): self.go('auto', 3500, .3); self.key(17, 'cmd'); time.sleep(.6); self.halves(lambda: time.sleep(4))
    def typed_slow(self): self.go('new', 4000, .5); self.probe()
    def typed_no_content(self): self.go('nothing'); self.probe()
    def reload_field(self): self.field(); self.type('a'); self.button('Reload'); self.probe()
    def reload_field_key(self): self.field(); self.type('a'); self.key(15, 'cmd'); time.sleep(1); self.probe()
    def back_field(self): self.field(); self.type('a'); self.go('new'); self.button('Back'); self.probe()
    def back_field_key(self): self.field(); self.type('a'); self.go('new'); self.key(33, 'cmd'); time.sleep(1); self.probe()
    def back_not_kept(self): self.go('store'); self.field(); self.type('a'); self.go('new'); self.button('Back'); self.probe()
    def forward(self): self.go('new'); self.button('Back'); self.button('Forward'); self.probe()
    def forward_key(self): self.go('new'); self.key(33, 'cmd'); time.sleep(1); self.key(30, 'cmd'); time.sleep(1); self.probe()
    def half_typed_reload(self): self.bar(); self.type('zz'); self.button('Reload'); self.probe()
    def half_typed_reload_key(self): self.bar(); self.type('zz'); self.key(15, 'cmd'); time.sleep(1); self.probe()
    def half_typed_back(self): self.go('new'); self.bar(); self.type('zz'); self.button('Back'); self.probe()
    def half_typed_back_key(self): self.go('new'); self.bar(); self.type('zz'); self.key(33, 'cmd'); time.sleep(1); self.probe()
    def find_while_loading(self): self.go('auto', 2500, .3); self.key(3, 'cmd'); self.type('w'); time.sleep(3); self.probe()
    def find_reload(self): self.key(3, 'cmd'); self.type('w'); self.button('Reload'); self.probe()
    def find_reload_key(self): self.key(3, 'cmd'); self.type('w'); self.key(15, 'cmd'); time.sleep(1); self.probe()
    def find_back(self): self.go('new'); self.key(3, 'cmd'); self.type('w'); self.button('Back'); self.probe()
    def settings_while_loading(self): self.go('auto', 3500, .3); self.key(43, 'cmd'); time.sleep(4); self.probe()
    def new_tab_back(self): self.key(17, 'cmd'); time.sleep(1); self.go('new'); self.key(33, 'cmd'); time.sleep(1.5); self.halves(lambda: None)
    def new_tab_reload(self): self.key(17, 'cmd'); time.sleep(1); self.key(15, 'cmd'); time.sleep(1.5); self.halves(lambda: None)

    # the address bar had the keyboard, then something else than a step took it (#2334 R1)
    def link_back(self): self.go('link'); self.bar(); self.click_page(); time.sleep(1.5); self.button('Back'); self.probe()
    def link_back_key(self): self.go('link'); self.bar(); self.click_page(); time.sleep(1.5); self.key(33, 'cmd'); time.sleep(1); self.probe()
    def typed_click(self): self.go('new'); self.bar(); self.type('zz'); self.field(); self.capture(self.name, 'clicked')
    def typed_click_back(self): self.typed_click(); self.button('Back'); self.probe()
    def typed_click_back_key(self): self.typed_click(); self.key(33, 'cmd'); time.sleep(1); self.probe()
    def typed_click_reload(self): self.typed_click(); self.button('Reload'); self.probe()
    def new_tab_click_reload(self): self.key(17, 'cmd'); time.sleep(1); self.blank(); self.button('Reload'); self.capture(self.name, 'reloaded'); self.halves(lambda: None)
    def blank(self):
        """A click on the start page beside everything on it."""
        w = self.window; self.hw('click', self.app.proc.pid, int(w['w'] * .3), int(w['h'] * .93)); time.sleep(.8); self.capture(self.name, 'clicked')
    def inspector(self, close):
        self.go('new'); self.bar(); self.type('zz'); self.key(34, 'cmd', 'alt'); time.sleep(1.5); self.capture(self.name, 'open')
        close(); time.sleep(1); self.capture(self.name, 'closed'); self.button('Back'); self.probe()
    def inspector_key(self): self.inspector(lambda: self.key(34, 'cmd', 'alt'))
    def inspector_escape(self): self.inspector(lambda: self.key(53))
    def inspector_mouse(self): w = self.window; self.inspector(lambda: self.hw('click', self.app.proc.pid, w['w'] - 22, w['h'] - 282))

    def restart_next_tab(self): self.restart(); self.next_tab(); time.sleep(3); self.shows('Ctrl+Tab')
    def restart_key(self): self.restart(); self.probe()
    def restart_bar(self): self.restart(); self.bar(); self.halves(lambda: None)


NAMES = list(vars(Cases)); NAMES = [n for n in NAMES[NAMES.index('bar_while_loading'):] if not n.startswith('_') and n not in ('typed_click', 'blank', 'inspector')]

def main():
    ap = argparse.ArgumentParser(); ap.add_argument('--app', required=True); ap.add_argument('--out', required=True)
    ap.add_argument('--cases', default=','.join(NAMES)); ap.add_argument('--hwdrive'); a = ap.parse_args()
    k, table = Cases(a), {}; driver.install_stop_signals()
    try:
        for n in a.cases.split(','):
            k.saw.clear(); k.name = n
            try:
                if k.open_url(n, k.base + 'old'): time.sleep(1); getattr(k, n)()
            except driver.HidUnsafe: raise
            except Exception as e: k.saw.append({'w': 'ERROR', 'x': repr(e)})
            finally: k.close_page()
            table[n] = list(k.saw); g = lambda r: tuple(r.get(x) for x in ('p', 'x', 'on', 'y', 'v'))
            s = table[n]; i = next((i for i, r in enumerate(s) if r['w'] == 'PROBE'), None)
            heard = lambda rows: [g(r) for r in rows if r['w'] == 'key']
            print('%-24s %s; last shown: %s%s' % (n, 'proof asked for: %s; keys in pages: %s' % (any(r.get('p') == 'proof' for r in s), heard(s)) if i is None
                  else 'heard: %s' % heard(s[i:]), [g(r) for r in s if r['w'] == 'show'][-1:], ''.join('; %s %s' % (r['w'], r['x']) for r in s if r['w'] in ('ERROR', 'SHOWS'))), flush=True)
            (k.out / 'cases.json').write_text(json.dumps(table, indent=1))
        return 0
    except driver.HidUnsafe as e: print('STOP', e, flush=True); return 3
    finally: driver.ignore_stop_signals(); k.close_page()

if __name__ == '__main__': sys.exit(main())
