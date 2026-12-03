#!/usr/bin/env python3
"""Sampling profiles of the engine: a page in parity-capture, or a stress-suite run (P7).

    # 1. once per checkout: a release build with line tables and symbols, in its own target
    #    directory (target/profiling); the shipped [profile.release] is not changed
    python3 scripts/profile_capture.py build

    # 2a. a page (a local file or a loopback URL) in parity-capture's live loop, 10 s
    python3 scripts/profile_capture.py page fixtures/some/page.html --live-ms 10000 --out /tmp/prof/page

    # 2b. a stress run (tools/stress/run.py, engine hiwave-headless) under the sampler; everything
    #     after `--` goes to run.py
    python3 scripts/profile_capture.py stress --out /tmp/prof/richards -- --suite jetstream --only richards
    python3 scripts/profile_capture.py stress --out /tmp/prof/jquery -- \\
        --suite speedometer --only TodoMVC-jQuery --iterations 3

    # 3. (also done by 2a/2b) the tables from a saved profile
    python3 scripts/profile_capture.py analyze /tmp/prof/richards/profile.json.gz --top 40

The sampler is samply (`cargo install samply`; dev tooling, not shipped). It starts the engine
itself (`samply record -- parity-capture ...`): attaching to a running process needs `samply setup`
and on this macOS did not stop when the process ended. Each capture writes, in --out:

    profile.json.gz       the Firefox-profiler profile (`samply load profile.json.gz` opens the
                          flame graph and call tree in a browser, symbols from profile.json.syms.json)
    profile.json.syms.json samply's symbol sidecar (functions, no inlining)
    folded.txt            collapsed stacks (`thread;outer;...;leaf <cpu µs>`) for flamegraph.pl/inferno
    report.txt, report.json  self time by function, by inlined frame, by crate, by engine area,
                          by thread; and the frame each sample's time was charged to

Self time is CPU time (samply's per-sample thread CPU delta), so threads that sleep add nothing.
A sample in a library or system frame (core, alloc, hashbrown, libsystem_malloc ...) is charged to
the nearest engine frame under it for the crate and area tables; the function table keeps the leaf.

Areas (`area_of`): the Boa interpreter and runtime split as js:property (property get/set, inline
caches, shapes), js:binding (variable and global name resolution, environments), js:call (call
path, frames, argument and `this` moves), js:literal (object/array literals),
js:regex, js:gc (collection, tracing), js:refcount (Gc/JsValue clone and drop), js:parse (parser,
bytecompiler), js:builtins, js:dispatch (the interpreter loop and other opcodes), js:other; then
dom-bindings, style, layout, paint, html, net, engine-other, other. DOM APIs implemented as JS
shims (rustkit-bindings web_*.js) run in Boa and count as js:*, not dom-bindings.

Symbols: samply's sidecar names the function of every address. With the binary on disk, `atos -i`
adds the inlined frames inside it (on by default; --no-inline to skip), which is what splits the
interpreter loop into its opcode handlers. The build keeps its debug info in target/profiling's
object files: do not delete that directory before analysing.
"""

import argparse
import bisect
import collections
import gzip
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys

REPO = pathlib.Path(__file__).resolve().parent.parent
RUN_PY = REPO / "tools" / "stress" / "run.py"
DEFAULT_TARGET = REPO / "target" / "profiling"
# The Mach-O __TEXT base atos is given, so rva + base is the file's own address.
TEXT_BASE = 0x100000000


# --- build ----------------------------------------------------------------------------------------

def build_env(base_env, target_dir):
    """The release profile with line tables (inlined frames, file:line) and its symbols kept, through
    cargo's environment overrides, in a target directory of its own."""
    env = dict(base_env)
    env["CARGO_PROFILE_RELEASE_DEBUG"] = "line-tables-only"
    env["CARGO_PROFILE_RELEASE_STRIP"] = "false"
    env["CARGO_TARGET_DIR"] = str(target_dir)
    return env


def build_argv():
    return ["cargo", "build", "--release", "-p", "parity-capture"]


def profiling_binary(target_dir):
    return pathlib.Path(target_dir) / "release" / "parity-capture"


# --- commands -------------------------------------------------------------------------------------

def samply_record(samply, out, rate):
    return [str(samply), "record", "--save-only", "--unstable-presymbolicate", "--rate", str(rate),
            "-o", str(out), "--"]


def page_argv(samply, out, binary, page, live_ms, rate, extra):
    """parity-capture on one page (a URL, or a local file as --html-file) for `live_ms` of its live
    loop, under samply."""
    target = ["--url", page] if re.match(r"^[a-z]+://", page) else ["--html-file", str(page)]
    engine = [str(binary), *target, "--live-ms", str(live_ms), "--post-load-live", "--interrupt-scripts",
              "--timeout-ms", str(live_ms + 120000)]
    return samply_record(samply, out, rate) + engine + list(extra)


def stress_argv(python, binary, out, sampler, rest):
    """tools/stress/run.py with the engine under the sampler (run.py --profile)."""
    rest = list(rest)
    if "--engine" in rest:
        engine = rest[rest.index("--engine") + 1]
        if engine != "hiwave-headless":
            sys.exit("stress profiles are of --engine hiwave-headless (parity-capture), not %s" % engine)
        i = rest.index("--engine")
        del rest[i:i + 2]
    if "--binary" in rest:
        sys.exit("stress: the binary is the profiling build (--binary to profile_capture.py, before --)")
    return [str(python), str(RUN_PY), "--engine", "hiwave-headless", "--binary", str(binary),
            "--profile", str(out), "--sampler", str(sampler), *rest]


def find_samply():
    found = shutil.which("samply")
    cargo = pathlib.Path.home() / ".cargo" / "bin" / "samply"
    return found or (str(cargo) if cargo.is_file() else None)


# --- names ----------------------------------------------------------------------------------------

LEGACY = [("$LT$", "<"), ("$GT$", ">"), ("$u20$", " "), ("$RF$", "&"), ("$C$", ","), ("$BP$", "*"),
          ("$u27$", "'"), ("$u5b$", "["), ("$u5d$", "]"), ("$u7b$", "{"), ("$u7d$", "}"), ("$u3b$", ";"),
          ("$u2b$", "+"), ("$u22$", '"')]


def demangle(name):
    """atos prints Rust's legacy names half-decoded (`_$LT$a..b$GT$::f::h<hash>`): finish the job."""
    if "$" not in name and ".." not in name and not re.search(r"::h[0-9a-f]{16}$", name):
        return name
    n = re.sub(r"::h[0-9a-f]{16}$", "", name)
    if n.startswith("_$"):
        n = n[1:]
    for a, b in LEGACY:
        n = n.replace(a, b)
    return n.replace("..", "::").replace("::_<", "::<")


def crate_of(name):
    """The crate a demangled Rust name belongs to: the first path segment, or for `<T as Trait>::f`
    the crate of T. None for a name with no path (C, system libraries)."""
    n = name
    while n.startswith("<"):
        n = n[1:]
        n = re.sub(r"^(&mut |&|\*const |\*mut |dyn )+", "", n)
    m = re.match(r"([A-Za-z_][A-Za-z0-9_]*)::", n)
    if m:
        return m.group(1)
    # `<W as core::fmt::Write>::f`: a generic self type, so the trait's crate.
    m = re.match(r"[A-Za-z0-9_]+ as ([A-Za-z_][A-Za-z0-9_]*)::", n)
    return m.group(1) if m else None


# Crates whose frames are charged to their caller (containers, the standard library, allocators).
GENERIC_CRATES = {"core", "alloc", "std", "hashbrown", "compiler_builtins", "indexmap", "smallvec", "arrayvec",
                  "parking_lot", "parking_lot_core", "lock_api", "crossbeam_channel", "crossbeam_utils",
                  "once_cell", "memchr", "rustc_hash", "ahash", "foldhash", "thin_vec", "bytemuck", "tracing",
                  "tracing_core", "log"}

# --- areas ----------------------------------------------------------------------------------------

def _rx(*parts):
    return re.compile("|".join(parts))


# Found anywhere in the contiguous Boa part of a stack, innermost first.
JS_SPECIAL = [
    ("js:gc", _rx(r"^boa_gc::(Collector|internals|force_collect|GcBox|.*::(mark|sweep|collect|finalize))",
                  r"as boa_gc::trace::(Trace|Finalize)>::")),
    ("js:refcount", _rx(r"^<boa_gc::pointers::[^>]* as core::(clone::Clone|ops::drop::Drop)>",
                        r"^boa_gc::pointers::.*::(clone|drop|inc_ref|dec_ref)",
                        r"^core::ptr::drop_in_place<boa_(gc|engine::value::JsValue|engine::object::jsobject)",
                        r"^<boa_engine::value::JsValue as core::clone::Clone>")),
    ("js:regex", _rx(r"^regress::", r"boa_engine::builtins::regexp", r"regexp", r"RegExp")),
    ("js:parse", _rx(r"^boa_parser::", r"^boa_ast::", r"^boa_interner::", r"boa_engine::bytecompiler",
                     r"boa_engine::optimizer", r"boa_engine::script::Script::(parse|compile)")),
]
# The JS operation an opcode handler stands for.
OPCODE_AREAS = [
    ("js:binding", _rx(r"handle_(get|set|delete)_name", r"handle_(get|set)_locator", r"binding",
                       r"opcode::environment::", r"handle_(push|pop)_(declarative|object|function)_environment",
                       r"handle_(def|put)_(var|let|lexical)")),
    ("js:literal", _rx(r"push_empty_object", r"push_new_array", r"push_value_to_array", r"push_elision",
                       r"push_iterator_to_array", r"define_own_property", r"opcode::push::(object|array)",
                       r"opcode::define::", r"set_prototype", r"push_class")),
    ("js:call", _rx(r"opcode::(call|new)::", r"handle_call", r"handle_new", r"handle_super_call",
                    r"push_from_register", r"pop_into_register", r"handle_return", r"handle_this",
                    r"opcode::function", r"handle_get_argument", r"opcode::arguments", r"opcode::rest_parameter")),
    ("js:property", _rx(r"opcode::(get|set|delete)::", r"handle_get_", r"handle_set_", r"handle_delete_",
                        r"handle_has_", r"handle_in")),
]
REFCOUNT_TLS = re.compile(r"boa_gc::(finalizer_safe|GC_DROPPING)")
OPCODE_HANDLER = re.compile(r"^boa_engine::vm::opcode::")
# Boa frames outside an opcode handler.
JS_FRAME = [
    ("js:binding", _rx(r"^boa_engine::environments::", r"resolve_.*(global|binding|lexical)", r"find_runtime_binding")),
    ("js:property", _rx(r"^boa_engine::object::(property_map|shape|internal_methods|operations)",
                        r"^boa_engine::vm::inline_cache", r"^<?boa_engine::property::",
                        r"JsObject::(get|set|has_property|define_property|__get__|__set__)")),
    ("js:call", _rx(r"^boa_engine::vm::(Vm::(push_frame|pop_frame)|call_frame)", r"CallFrame",
                    r"^boa_engine::native_function", r"function_call", r"__call__", r"__construct__",
                    r"JsObject::(call|construct)", r"^boa_engine::builtins::function")),
    ("js:literal", _rx(r"JsObject::from_proto_and_data", r"ObjectInitializer", r"Array::array_create",
                       r"Array::create_array_from_list")),
    ("js:dispatch", _rx(r"^boa_engine::vm::")),
    ("js:builtins", _rx(r"^<?boa_engine::builtins::", r"^<?boa_string::", r"^<?boa_engine::string")),
]
JS_CRATES = re.compile(r"^(boa_[a-z_]+|regress)$")
# Engine crates and, for rustkit_engine (which holds the cascade and orchestration), its modules.
ENGINE_AREAS = [
    ("dom-bindings", _rx(r"^rustkit_(bindings|js|dom)::", r"^<rustkit_(bindings|js|dom)::")),
    # rustkit_engine holds the cascade, selector matching and the layout-tree build: by name, layout's
    # own words first (build_layout_from_parent_style is layout), case-insensitive.
    ("layout", re.compile(r"^<?rustkit_engine::.*(build_layout|layout_memo|relayout|reflow|incremental_layout)",
                          re.I)),
    ("style", re.compile(r"^<?rustkit_(css|cssparser)::|^<?(selectors|cssparser)::|"
                         r"^<?rustkit_engine::.*(cascade|selector|style|restyle|computed|matches|match_|invalidat|"
                         r"specificity|css_var|declared|keys_may_match|registered_props|container_query)", re.I)),
    ("layout", _rx(r"^<?rustkit_(layout|text)::", r"^<?(taffy|swash|skrifa|harfrust|rustybuzz|ttf_parser|"
                   r"read_fonts|font_kit|core_text)::", r"^<?rustkit_engine::.*(layout|text_)")),
    ("paint", re.compile(r"^<?rustkit_(compositor|renderer|canvas|image|svg|codecs|webgl)::|"
                         r"^<?(wgpu|wgpu_core|wgpu_hal|naga|metal|tiny_skia|lyon|image|png|zune)|"
                         r"^<?rustkit_engine::.*(paint|display_list|render|present|composit|raster)", re.I)),
    ("html", _rx(r"^<?(rustkit_html|html5ever|markup5ever)::")),
    ("net", _rx(r"^<?rustkit_(net|http)::", r"^<?(hyper|reqwest|h2|rustls|tokio)::")),
    ("engine-other", _rx(r"^<?rustkit_", r"^<?hiwave", r"^<?parity_capture")),
]


def _owner(name):
    """'js', 'engine', or None for a frame charged to its caller."""
    c = crate_of(name)
    if c is None or c in GENERIC_CRATES:
        return None
    if JS_CRATES.match(c):
        return "js"
    return "engine"


def area_of(frames):
    """The area a sample's time goes to. `frames` are names, innermost first (inlined frames
    included). The nearest engine frame decides; library and system frames pass to their caller.
    Inside Boa: a GC, refcount, regex or parse frame anywhere in the Boa part of the stack wins
    (innermost first), else the nearest opcode handler names the operation, else the nearest Boa frame."""
    for i, f in enumerate(frames):
        own = _owner(f)
        if own is None:
            # An inlined generic frame can still name what it is for: boa_gc's "is it safe to finalize"
            # thread-local, read on every Gc drop (macOS: a tlv_get_addr call), is refcount traffic.
            if REFCOUNT_TLS.search(f):
                return "js:refcount"
            continue
        if own == "engine":
            for area, rx in ENGINE_AREAS:
                if rx.search(f):
                    return area
            return "engine-other"
        seg = []
        for g in frames[i:]:
            o = _owner(g)
            if o == "engine":
                break
            if o == "js":
                seg.append(g)
        for g in seg:
            for area, rx in JS_SPECIAL:
                if rx.search(g):
                    return area
        for g in seg:
            if OPCODE_HANDLER.search(g):
                for area, rx in OPCODE_AREAS:
                    if rx.search(g):
                        return area
                return "js:dispatch"
        for g in seg:
            for area, rx in JS_FRAME:
                if rx.search(g):
                    return area
        return "js:other"
    return "other"


def charged_frame(frames):
    """The frame a sample's self time is charged to: the innermost frame of an engine crate."""
    for f in frames:
        if _owner(f) is not None:
            return f
    return frames[0] if frames else "?"


# --- symbols --------------------------------------------------------------------------------------

def load_sidecar(path):
    """{debug_name: (sorted rvas, [(rva, size, name)])} from samply's .syms.json."""
    try:
        data = json.loads(pathlib.Path(path).read_text())
    except (OSError, ValueError):
        return {}
    strings = data.get("string_table", [])
    tables = {}
    for lib in data.get("data", []):
        rows = sorted((e["rva"], e["size"], strings[e["symbol"]]) for e in lib.get("symbol_table", []))
        tables[lib.get("debug_name")] = ([r[0] for r in rows], rows)
    return tables


def lookup(tables, lib, rva):
    t = tables.get(lib)
    if not t:
        return None
    rvas, rows = t
    i = bisect.bisect_right(rvas, rva) - 1
    if i >= 0 and rva < rows[i][0] + max(rows[i][1], 1):
        return rows[i][2]
    return None


def parse_atos(text, addrs):
    """`atos -i` output (one block per address, innermost frame first, a blank line after each) as
    {addr: [demangled names]}; an address atos could not name is left out."""
    out, block, k = {}, [], 0
    for line in text.splitlines():
        if line.strip() == "":
            if k < len(addrs) and block:
                out[addrs[k]] = block
            block, k = [], k + 1
            continue
        if " (in " not in line:
            continue  # a bare address: unnamed
        name = demangle(line.split(" (in ", 1)[0].strip())
        loc = re.search(r"\(([^()]+:\d+)\)\s*$", line)
        if "::" not in name and loc:
            # An inlined frame's DWARF name has no path: keep where it is.
            name = "%s [%s]" % (name, loc.group(1))
        block.append(name)
    return out


def _dlinfo_type(_cache=[]):
    if not _cache:
        import ctypes

        class DlInfo(ctypes.Structure):
            _fields_ = [("dli_fname", ctypes.c_char_p), ("dli_fbase", ctypes.c_void_p),
                        ("dli_sname", ctypes.c_char_p), ("dli_saddr", ctypes.c_void_p)]
        _cache.append(DlInfo)
    return _cache[0]


def system_symbol(path, rva, _bases={}):
    """The exported symbol at `rva` in a system library (dyld shared cache: not on disk, so samply's
    sidecar and atos have no symbols for it), from this process's own copy through dladdr. An rva is
    relative to the library, so this holds for a profile taken on the same macOS build."""
    if sys.platform != "darwin" or not path.startswith(("/usr/lib/", "/System/")):
        return None
    import ctypes
    DlInfo = _dlinfo_type()
    if path not in _bases:
        base = None
        try:
            lib = ctypes.CDLL(path)
            libc = ctypes.CDLL(None)
            libc.dladdr.argtypes = [ctypes.c_void_p, ctypes.POINTER(DlInfo)]
            # Any exported function of the library gives its base: dlsym its handle for a few.
            for probe in ("dlopen", "malloc", "pthread_mutex_lock", "_platform_memmove", "memmove", "objc_msgSend",
                          "mach_msg", "CFRelease", "free"):
                fn = getattr(lib, probe, None)
                if fn is None:
                    continue
                info = DlInfo()
                if libc.dladdr(ctypes.cast(fn, ctypes.c_void_p), ctypes.byref(info)) and \
                        info.dli_fname and info.dli_fname.decode() == path:
                    base = (info.dli_fbase, libc)
                    break
        except (OSError, AttributeError):
            base = None
        _bases[path] = base
    if not _bases[path]:
        return None
    fbase, libc = _bases[path]
    info = DlInfo()
    if not libc.dladdr(ctypes.c_void_p(fbase + rva), ctypes.byref(info)) or not info.dli_sname:
        return None
    name = info.dli_sname.decode(errors="replace")
    return name[1:] if name.startswith("_") else name


def atos_inline(binary, rvas):
    """Inlined frames for each rva of `binary` (atos -i), or {} when atos or the binary is missing."""
    if not rvas or not shutil.which("atos") or not pathlib.Path(binary).is_file():
        return {}
    rvas = sorted(rvas)
    feed = "\n".join(hex(TEXT_BASE + r) for r in rvas) + "\n"
    try:
        p = subprocess.run(["atos", "-i", "-o", str(binary), "-l", hex(TEXT_BASE)], input=feed,
                           capture_output=True, text=True, timeout=1800)
    except (OSError, subprocess.SubprocessError):
        return {}
    return parse_atos(p.stdout, rvas)


# --- tables ---------------------------------------------------------------------------------------

def sidecar_path(profile):
    p = str(profile)
    return pathlib.Path((p[:-3] if p.endswith(".gz") else p) + ".syms.json")


def read_profile(path):
    path = pathlib.Path(path)
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt") as f:
        return json.load(f)


# Leaf functions whose callers are worth a table of their own: thread-local access, the allocator.
DEFAULT_CALLERS = (r"tlv_get_addr", r"libsystem_malloc\.dylib!", r"_platform_mem(cmp|move|set)")


def analyze(profile_path, inline=True, top=30, callers=DEFAULT_CALLERS):
    """Self-time tables from a samply profile (CPU-weighted). `callers`: regexes on the leaf
    function; for each, the engine frames its time is charged to."""
    caller_rx = [(c, re.compile(c)) for c in callers]
    by_caller = {c: collections.Counter() for c, _ in caller_rx}
    caller_total = collections.Counter()
    prof = read_profile(profile_path)
    tables = load_sidecar(sidecar_path(profile_path))
    libs = prof.get("libs", [])
    lib_name = [l.get("debugName") or l.get("name") for l in libs]

    # Which addresses of which (own, on-disk) binaries to expand with atos.
    inline_map = {}
    if inline:
        want = collections.defaultdict(set)
        for th in prof["threads"]:
            ft, fn, rt = th["frameTable"], th["funcTable"], th["resourceTable"]
            for i in range(ft["length"]):
                res = fn["resource"][ft["func"][i]]
                if res is None or res < 0:
                    continue
                li = rt["lib"][res]
                path = libs[li].get("path", "")
                if path and not path.startswith(("/usr/", "/System/")):
                    want[li].add(ft["address"][i])
        for li, rvas in want.items():
            got = atos_inline(libs[li]["path"], rvas)
            for rva, names in got.items():
                inline_map[(li, rva)] = names

    by_fn, by_inl, by_crate, by_area, by_charged, by_thread = (collections.Counter() for _ in range(6))
    folded = collections.Counter()
    total = 0.0
    for th in prof["threads"]:
        ft, fn, rt, st = th["frameTable"], th["funcTable"], th["resourceTable"], th["stackTable"]
        smp = th["samples"]
        cpu = smp.get("threadCPUDelta") or [None] * smp["length"]
        cache = {}

        def frame_names(fi):
            if fi in cache:
                return cache[fi]
            res = fn["resource"][ft["func"][fi]]
            li = rt["lib"][res] if res is not None and res >= 0 else None
            rva = ft["address"][fi]
            lname = lib_name[li] if li is not None else "?"
            sym = lookup(tables, lname, rva) if li is not None else None
            system = li is not None and libs[li].get("path", "").startswith(("/usr/", "/System/"))
            if sym is None and system and rva is not None and rva >= 0:
                sym = system_symbol(libs[li].get("path", ""), rva)
            if sym is not None and system:
                sym = "%s!%s" % (lname, sym)
            outer = demangle(sym) if sym else "%s!0x%x" % (lname, rva if rva is not None and rva >= 0 else 0)
            inl = inline_map.get((li, rva)) or [outer]
            cache[fi] = (outer, inl)
            return cache[fi]

        stack_cache = {}

        def stack_frames(si):
            """[(outer, inlined innermost-first)], innermost frame first."""
            if si in stack_cache:
                return stack_cache[si]
            out = []
            s = si
            while s is not None:
                out.append(frame_names(st["frame"][s]))
                s = st["prefix"][s]
            stack_cache[si] = out
            return out

        tname = th.get("name") or "thread"
        for k in range(smp["length"]):
            si = smp["stack"][k]
            if si is None:
                continue
            w = cpu[k]
            w = float(w) if w is not None else float(prof.get("meta", {}).get("interval", 1.0)) * 1000.0
            if w <= 0:
                continue
            frames = stack_frames(si)
            flat = [n for _, inl in frames for n in inl]  # innermost first, inlined frames expanded
            total += w
            by_fn[frames[0][0]] += w
            by_inl[flat[0]] += w
            charged = charged_frame(flat)
            by_charged[charged] += w
            for c, rx in caller_rx:
                if rx.search(frames[0][0]):
                    by_caller[c][charged] += w
                    caller_total[c] += w
            by_crate[crate_of(charged) or charged.split("!")[0]] += w
            by_area[area_of(flat)] += w
            by_thread[tname] += w
            folded[";".join([tname] + [o for o, _ in reversed(frames)])] += w

    def rows(counter, n):
        return [{"name": k, "ms": round(v / 1000.0, 3), "pct": round(100.0 * v / total, 2) if total else 0.0}
                for k, v in counter.most_common(n)]

    return {
        "profile": str(profile_path),
        "total_ms": round(total / 1000.0, 3),
        "inline": bool(inline_map),
        "by_function": rows(by_fn, top),
        "by_inlined_frame": rows(by_inl, top),
        "by_attributed_frame": rows(by_charged, top),
        "by_crate": rows(by_crate, top),
        "by_area": rows(by_area, None),
        "by_thread": rows(by_thread, top),
        "callers": [{"leaf": c, "ms": round(caller_total[c] / 1000.0, 3),
                     "pct": round(100.0 * caller_total[c] / total, 2) if total else 0.0,
                     "charged_to": rows(by_caller[c], 15)} for c, _ in caller_rx],
        "_folded": folded,
    }


def folded(t):
    return ["%s %d" % (k, round(v)) for k, v in sorted(t["_folded"].items())]


def render(t):
    out = ["profile: %s" % t["profile"], "CPU time sampled: %.1f ms (inlined frames: %s)"
           % (t["total_ms"], "yes" if t["inline"] else "no"), ""]
    for key, title in (("by_area", "self time by area"), ("by_crate", "self time by crate (charged to the nearest engine frame)"),
                       ("by_function", "self time by function (leaf, as compiled)"),
                       ("by_inlined_frame", "self time by inlined frame (leaf, inlining expanded)"),
                       ("by_attributed_frame", "self time by charged frame (nearest engine frame)"),
                       ("by_thread", "CPU time by thread")):
        out.append("== %s" % title)
        for r in t[key]:
            out.append("%6.1f%% %10.1f ms  %s" % (r["pct"], r["ms"], r["name"][:200]))
        out.append("")
    for c in t.get("callers", []):
        out.append("== leaf %s: %.1f%% of CPU, charged to (%% of all CPU)" % (c["leaf"], c["pct"]))
        for r in c["charged_to"]:
            out.append("%6.1f%% %10.1f ms  %s" % (r["pct"], r["ms"], r["name"][:200]))
        out.append("")
    return "\n".join(out)


def write_reports(profile, outdir, inline, top):
    t = analyze(profile, inline=inline, top=top)
    outdir = pathlib.Path(outdir)
    (outdir / "folded.txt").write_text("\n".join(folded(t)) + "\n")
    t.pop("_folded")
    (outdir / "report.json").write_text(json.dumps(t, indent=1) + "\n")
    text = render(t)
    (outdir / "report.txt").write_text(text + "\n")
    return text


# --- main -----------------------------------------------------------------------------------------

def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0],
                                 formatter_class=argparse.RawDescriptionHelpFormatter, epilog=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build", help="release build with line tables, in target/profiling")
    b.add_argument("--target-dir", default=str(DEFAULT_TARGET))
    for name in ("page", "stress"):
        p = sub.add_parser(name)
        p.add_argument("--out", required=True, help="directory for the profile and its reports")
        p.add_argument("--binary", help="parity-capture (default: the profiling build's)")
        p.add_argument("--rate", type=int, default=1000, help="samples per second")
        p.add_argument("--top", type=int, default=40)
        p.add_argument("--no-inline", action="store_true")
        if name == "page":
            p.add_argument("page", help="a local HTML file or a URL (loopback; live sites only through the board tools)")
            p.add_argument("--live-ms", type=int, default=10000)
            p.add_argument("extra", nargs="*", help="more parity-capture arguments (after --)")
        else:
            p.add_argument("rest", nargs=argparse.REMAINDER, help="-- then tools/stress/run.py arguments")
    a = sub.add_parser("analyze")
    a.add_argument("profile")
    a.add_argument("--out", help="directory for the reports (default: beside the profile)")
    a.add_argument("--top", type=int, default=40)
    a.add_argument("--no-inline", action="store_true")
    args = ap.parse_args(argv)

    if args.cmd == "build":
        env = build_env(os.environ, pathlib.Path(args.target_dir))
        print("+ %s (CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_STRIP=false "
              "CARGO_TARGET_DIR=%s)" % (" ".join(build_argv()), args.target_dir), file=sys.stderr)
        code = subprocess.call(build_argv(), env=env, cwd=str(REPO))
        if code == 0:
            print(profiling_binary(args.target_dir))
        return code

    if args.cmd == "analyze":
        outdir = pathlib.Path(args.out) if args.out else pathlib.Path(args.profile).resolve().parent
        outdir.mkdir(parents=True, exist_ok=True)
        print(write_reports(args.profile, outdir, not args.no_inline, args.top))
        return 0

    samply = find_samply()
    if samply is None:
        sys.exit("samply not found: cargo install samply")
    binary = pathlib.Path(args.binary or profiling_binary(DEFAULT_TARGET)).resolve()
    if not binary.is_file():
        sys.exit("no parity-capture at %s (python3 scripts/profile_capture.py build)" % binary)
    outdir = pathlib.Path(args.out).resolve()
    outdir.mkdir(parents=True, exist_ok=True)
    profile = outdir / "profile.json.gz"
    if args.cmd == "page":
        argv = page_argv(samply, profile, binary, args.page, args.live_ms, args.rate, args.extra)
        with open(outdir / "engine.log", "wb") as log:
            code = subprocess.call(argv, stdout=log, stderr=subprocess.STDOUT)
    else:
        rest = args.rest[1:] if args.rest[:1] == ["--"] else args.rest
        argv = stress_argv(sys.executable, binary, profile, samply, rest + ["--profile-rate", str(args.rate)])
        code = subprocess.call(argv)
    (outdir / "command.json").write_text(json.dumps({"argv": argv, "exit_code": code}, indent=1) + "\n")
    if not profile.is_file():
        print("no profile was written (exit code %d)" % code, file=sys.stderr)
        return code or 1
    print(write_reports(profile, outdir, not args.no_inline, args.top))
    return code


if __name__ == "__main__":
    sys.exit(main())
