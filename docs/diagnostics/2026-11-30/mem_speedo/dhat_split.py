"""MEM-SPEEDO: split a dhat heap profile's bytes at the global peak (t-gmax) by the first
workspace frame in each allocation's backtrace. Usage: dhat_split.py dhat-heap.json [top_n]"""
import collections, json, re, sys

d = json.load(open(sys.argv[1], encoding="utf-8"))
top_n = int(sys.argv[2]) if len(sys.argv) > 2 else 40
ftbl = d["ftbl"]
OURS = re.compile(r"\b(rustkit_[a-z_]+|boa_[a-z_]+|parity_capture|hiwave_[a-z_]+|regress)::")
SKIP = re.compile(r"\b(alloc|core|std|hashbrown|dhat|smallvec|indexmap|rustc_hash|boa_gc)::")


def owner(frames):
    """The first of our frames (crate::module::fn), else the first non-library frame."""
    first_other = None
    for fi in frames:
        f = ftbl[fi]
        m = OURS.search(f)
        if m:
            name = f[m.start():]
            name = re.sub(r"\s*\(.*$", "", name)
            name = re.sub(r"<[^<>]*>", "", name)
            return name
        if first_other is None and not SKIP.search(f) and "[root]" not in f:
            first_other = f
    return first_other or "(unknown)"


by_crate = collections.Counter()
by_site = collections.Counter()
total_g = total_e = 0
for pp in d["pps"]:
    g = pp.get("gb", 0)
    e = pp.get("eb", 0)
    total_g += g
    total_e += e
    if not g:
        continue
    site = owner(pp["fs"])
    crate = site.split("::")[0]
    by_crate[crate] += g
    parts = site.split("::")
    by_site["::".join(parts[:4])] += g

mb = lambda b: b / 1048576
print("bytes at the global peak (t-gmax): %.0f MB; at the end: %.0f MB; %d program points" % (mb(total_g), mb(total_e), len(d["pps"])))
print("\nby crate (first workspace frame):")
for c, b in by_crate.most_common():
    if b > 1048576:
        print("  %-28s %8.1f MB  %5.1f%%" % (c, mb(b), 100 * b / total_g))
print("\ntop sites:")
for s, b in by_site.most_common(top_n):
    print("  %8.1f MB  %s" % (mb(b), s[:150]))
