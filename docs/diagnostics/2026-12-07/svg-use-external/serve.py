import http.server, sys, os
root = sys.argv[1]; port = int(sys.argv[2]); log = sys.argv[3]
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(s, *a, **k): super().__init__(*a, directory=root, **k)
    def end_headers(s):
        if 'acao' in s.path: s.send_header('Access-Control-Allow-Origin', '*')
        s.send_header('Cache-Control', 'no-store')
        super().end_headers()
    def do_GET(s):
        with open(log, 'a') as f: f.write(f"{port} {s.path} {s.headers.get('Sec-Fetch-Mode')} {s.headers.get('Sec-Fetch-Dest')}\n")
        s.path = s.path.split('?')[0]
        if s.path.endswith('acao.svg'): s.path = '/sprite.svg'
        super().do_GET()
    def log_message(s, *a): pass
http.server.ThreadingHTTPServer(('127.0.0.1', port), H).serve_forever()
