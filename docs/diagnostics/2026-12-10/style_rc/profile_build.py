import subprocess, sys, time, os
S=sys.argv[1]; b=sys.argv[2]; out=sys.argv[3]
srv=subprocess.Popen([sys.executable,'-m','http.server','47915','--bind','127.0.0.1'],cwd=S+'/pages',stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
time.sleep(1)
try:
    p=subprocess.Popen([b,'--url','http://127.0.0.1:47915/elements-load-4x.html?run=0&it=0&solo=1','--width','1280','--height','800','--live-ms','3000','--timeout-ms','120000','--timer-horizon-ms','0'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    time.sleep(0.15)
    subprocess.run(['sample',str(p.pid),'8','1','-mayDie','-file',out],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    p.wait(timeout=200)
finally:
    srv.kill()
