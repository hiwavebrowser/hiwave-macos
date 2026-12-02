"""MEM-SPEEDO (local diagnostic): every 2 s, the working set and private
bytes of every running parity-capture process, as JSON lines with unix_ms.
Stops when the out file's sibling `<out>.stop` exists or after --max-s."""
import json, sys, time, pathlib
import psutil

out = pathlib.Path(sys.argv[1])
max_s = float(sys.argv[2]) if len(sys.argv) > 2 else 3600
stop = out.with_suffix(out.suffix + ".stop")
t0 = time.time()
with open(out, "a", encoding="utf-8") as f:
    while time.time() - t0 < max_s and not stop.exists():
        for p in psutil.process_iter(["name", "pid"]):
            if (p.info["name"] or "").lower().startswith("parity-capture"):
                try:
                    m = p.memory_info()
                except psutil.Error:
                    continue
                f.write(json.dumps({"unix_ms": int(time.time() * 1000), "pid": p.info["pid"],
                                    "rss_mb": m.rss >> 20, "private_mb": getattr(m, "private", m.vms) >> 20}) + "\n")
        f.flush()
        time.sleep(2)
