"""fyi262: score the engine's test262 runner the way test262.fyi scores an engine (one result per file).
usage: python3 fyi262.py <hiwave-macos checkout> <runner binary> <test262 checkout> <out.json> [jobs]
File set: every .js under test/ except *_FIXTURE (fyi runner/read.js). A file passes only if every mode it
runs in passes (fyi: sloppy AND the "use strict" rerun, unless module/onlyStrict/noStrict/raw). 10 s per run."""
import collections, concurrent.futures, json, pathlib, re, sys
repo, binary, suite, out = (pathlib.Path(a) for a in sys.argv[1:5])
jobs = int(sys.argv[5]) if len(sys.argv) > 5 else 6
sys.path.insert(0, str(repo / "scripts"))
import test262 as t
files = t.list_tests("test", suite)
chunks = [files[i:i + t.CHUNK] for i in range(0, len(files), t.CHUNK)]
runs = {}
with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
    for part in pool.map(lambda c: t.run_chunk(binary, c, 10000, t.DEFAULT_MEM_MB, suite), chunks):
        runs.update(part)
byfile = collections.defaultdict(dict)
for (path, mode), (status, why) in runs.items():
    byfile[path][mode] = status
def feats(path):
    src = (suite / path).read_text(encoding="utf-8", errors="replace")
    m = re.search(r"^features: \[(.*)\]$", src, re.M)
    if m: return [x.strip() for x in m.group(1).split(",") if x.strip()]
    m = re.search(r"^features:\n((?:  - .*\n)+)", src, re.M)
    return [l.strip()[2:].strip() for l in m.group(1).splitlines()] if m else []
res = {"files": len(files), "pass": 0, "dirs": {}, "missing": 0, "fail_features": collections.Counter(), "fail_nofeature_dirs": collections.Counter(), "statuses": collections.Counter()}
fails = []
for path in files:
    want = t.modes_of(path, suite)
    got = byfile.get(path, {})
    ok = all(got.get(m) == "PASS" for m in want)
    if not got: res["missing"] += 1
    top = path.split("/")[1]
    d = res["dirs"].setdefault(top, [0, 0]); d[1] += 1
    if ok:
        res["pass"] += 1; d[0] += 1
    else:
        fails.append(path)
        for m in want: res["statuses"][got.get(m, "MISSING")] += 1
        f = feats(path)
        for x in f: res["fail_features"][x] += 1
        if not f: res["fail_nofeature_dirs"]["/".join(path.split("/")[1:3])] += 1
res["fail_features"] = res["fail_features"].most_common(25)
res["fail_nofeature_dirs"] = res["fail_nofeature_dirs"].most_common(15)
res["statuses"] = dict(res["statuses"])
out.write_text(json.dumps(res, indent=1))
(out.with_suffix(".fails.txt")).write_text("\n".join(fails) + "\n")
print("FILES %d PASS %d (%.2f%%) missing %d" % (res["files"], res["pass"], 100.0 * res["pass"] / res["files"], res["missing"]))
for k, (p, n) in sorted(res["dirs"].items()): print("  %-10s %6d / %6d" % (k, p, n))
print("top failing features:", res["fail_features"][:10])
