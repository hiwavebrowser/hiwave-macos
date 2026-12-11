import subprocess, sys, os, re, time
# rss.py S page live_ms name=bin ... : peak and per-second RSS (MB) of each arm on one page.
S=sys.argv[1]; page=sys.argv[2]; live=sys.argv[3]; arms=[a.split('=',1) for a in sys.argv[4:]]
srv=subprocess.Popen([sys.executable,'-m','http.server','47917','--bind','127.0.0.1'],cwd=S+'/pages',stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
time.sleep(1)
ansi=re.compile(r'\x1b\[[0-9;]*m')
try:
  for name,b in arms:
    env=dict(os.environ,RUST_LOG='rustkit_engine=info')
    err=open(f'{S}/rss-{name}.log','w')
    p=subprocess.Popen([b,'--url',f'http://127.0.0.1:47917/{page}','--width','1280','--height','800','--live-ms',live,'--timeout-ms','150000','--post-load-live','--animations','--interrupt-scripts','--timer-horizon-ms','0'],env=env,stdout=subprocess.DEVNULL,stderr=err)
    t0=time.time(); samples=[]
    while p.poll() is None:
        r=subprocess.run(['ps','-o','rss=','-p',str(p.pid)],capture_output=True,text=True).stdout.strip()
        if r: samples.append((time.time()-t0,int(r)/1024))
        time.sleep(0.1)
    err.close()
    peak=max(s[1] for s in samples)
    per=[round(max([m for t,m in samples if int(t)==sec] or [0])) for sec in range(int(samples[-1][0])+1)]
    log=ansi.sub('',open(f'{S}/rss-{name}.log').read())
    comp=re.findall(r'Declared paint compare.*?boxes=(\d+) approx_mb=([0-9.]+) compare_ms=([0-9.]+)',log)
    print(name,'peak_mb=%.0f'%peak,'per_s',per,'compare',comp,flush=True)
finally:
  srv.kill()
