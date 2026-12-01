"""MEM-SPEEDO: the program points behind a site at t-gmax: bytes, blocks, mean size, and their
backtraces (first workspace-relevant frames). Usage: dhat_sites.py dhat-heap.json PATTERN [n]"""
import json, re, sys, collections

d = json.load(open(sys.argv[1], encoding="utf-8"))
pat = re.compile(sys.argv[2])
n = int(sys.argv[3]) if len(sys.argv) > 3 else 6
ftbl = d["ftbl"]
SKIP = re.compile(r"\b(alloc|core|std|hashbrown|dhat)::|\[root\]")
rows = []
for pp in d["pps"]:
    g = pp.get("gb", 0)
    if not g:
        continue
    frames = [ftbl[i] for i in pp["fs"]]
    if any(pat.search(f) for f in frames):
        rows.append((g, pp.get("gbk", 0), frames))
rows.sort(key=lambda r: -r[0])
tot = sum(r[0] for r in rows)
blocks = sum(r[1] for r in rows)
print("%s: %.1f MB in %d blocks over %d program points" % (sys.argv[2], tot / 1048576, blocks, len(rows)))
# Group by the chain of the first 6 non-library frames.
groups = collections.defaultdict(lambda: [0, 0])
for g, k, frames in rows:
    key = tuple(re.sub(r"\s*\(.*$", "", f)[:110] for f in frames if not SKIP.search(f))[:7]
    groups[key][0] += g
    groups[key][1] += k
for key, (g, k) in sorted(groups.items(), key=lambda kv: -kv[1][0])[:n]:
    print("\n%.1f MB, %d blocks, mean %d B" % (g / 1048576, k, g // max(k, 1)))
    for f in key:
        print("    " + f)
