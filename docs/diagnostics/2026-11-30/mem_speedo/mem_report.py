"""MEM-SPEEDO: per-workload memory table from a run dir (progress.jsonl,
rss.jsonl) and the engine log (memdiag lines). Usage: mem_report.py RUN APPLOG"""
import json, re, sys, bisect

run, applog = sys.argv[1], sys.argv[2]
prog = [json.loads(l) for l in open(run + "/progress.jsonl", encoding="utf-8")]
rss = [json.loads(l) for l in open(run + "/rss.jsonl", encoding="utf-8")]
eng, heap = [], []
for line in open(applog, encoding="utf-8", errors="replace"):
    m = re.search(r"memdiag (engine|heap) (.*)", line)
    if not m:
        continue
    d = {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", m.group(2))}
    (eng if m.group(1) == "engine" else heap).append(d)

def at(series, t):
    """The last sample at or before t."""
    ts = [s["unix_ms"] for s in series]
    i = bisect.bisect_right(ts, t) - 1
    return series[i] if i >= 0 else None

# Workload windows: from its first step to the next workload's first step.
starts = []
for e in prog:
    if e.get("event") == "test" and (not starts or starts[-1][0] != e["suite"]):
        starts.append((e["suite"], e["unix_ms"]))
end_ms = max(s["unix_ms"] for s in rss)
starts.append(("(end)", end_ms))
print("%-46s %6s %7s %7s %7s %6s %5s %5s %5s %5s" % (
    "workload (value at its end)", "rss", "private", "heap", "gcbox", "colls", "made", "drop", "reach", "views"))
prev = None
for (name, t0), (_, t1) in zip(starts, starts[1:]):
    r, h, e = at(rss, t1), at(heap, t1), at(eng, t1)
    if not (r and h and e):
        continue
    d = "" if prev is None else " (+%d)" % (r["private_mb"] - prev)
    prev = r["private_mb"]
    print("%-46s %6d %7d %7d %7d %6d %5d %5d %5d %5d%s" % (
        name[:46], r["rss_mb"], r["private_mb"], h["heap_mb"], e["gc_box_mb"], e["collections"],
        e["realms_made"], e["realms_dropped"], e["realms_reachable"], e["views"], d))
peak = max(rss, key=lambda s: s["private_mb"])
print("peak private %d MB, rss %d MB; samples rss=%d heap=%d engine=%d; last progress: %s" % (
    peak["private_mb"], peak["rss_mb"], len(rss), len(heap), len(eng), prog[-1].get("suite")))
