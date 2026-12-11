import subprocess, sys, os, re, time
S=sys.argv[1]; arms=[a.split('=',1) for a in sys.argv[2:]]
srv=subprocess.Popen([sys.executable,'-m','http.server','47916','--bind','127.0.0.1'],cwd=S+'/pages',stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
time.sleep(1)
ansi=re.compile(r'\x1b\[[0-9;]*m')
def f(l,k):
    m=re.search(k+r'=([^ ]+)',l); return m.group(1) if m else '-'
try:
  for name,b in arms:
    env=dict(os.environ,RUST_LOG='rustkit_engine=info')
    p=subprocess.run([b,'--url','http://127.0.0.1:47916/toggle5.html','--width','1280','--height','800','--live-ms','12000','--timeout-ms','150000','--post-load-live','--animations','--interrupt-scripts','--timer-horizon-ms','0'],env=env,capture_output=True,text=True,timeout=300)
    lines=ansi.sub('',p.stderr).splitlines()
    forced=[f(l,'ms') for l in lines if 'Forced layouts in the script task' in l]
    rel=[(f(l,'took_ms'),f(l,'build_ms'),f(l,'layout_ms'),f(l,'layout_skipped'),f(l,'script_restyle')) for l in lines if 'relayout cause=timer' in l]
    print(name,'forced',forced,'frames',rel,flush=True)
finally:
  srv.kill()
