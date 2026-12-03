#!/usr/bin/env python3
"""test_profile_capture.py: the sampling-profiler path's own logic, without a profiler.

The build's settings, the commands it starts, the symbol readers (samply's sidecar and atos's
inline frames) and the self-time tables (by function, by crate, by engine area). A synthetic
profile in samply's format stands in for a real one. Standard library only (script-guards).

    python3 scripts/tests/test_profile_capture.py
"""

import gzip
import json
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))
import profile_capture as pc  # noqa: E402


def synthetic_profile(stacks):
    """A samply profile with one library ("parity-capture") and one thread. `stacks` is a list of
    (cpu_us, [rva, ...] outermost first); frames are one per rva."""
    rvas = sorted({a for _, s in stacks for a in s})
    frame_of = {a: i for i, a in enumerate(rvas)}
    stack_table = {"prefix": [], "frame": []}
    stack_of = {}
    samples = {"stack": [], "threadCPUDelta": [], "time": [], "weight": None, "weightType": "samples"}
    for t, (cpu, s) in enumerate(stacks):
        prefix = None
        for a in s:
            key = (prefix, frame_of[a])
            if key not in stack_of:
                stack_of[key] = len(stack_table["frame"])
                stack_table["prefix"].append(prefix)
                stack_table["frame"].append(frame_of[a])
            prefix = stack_of[key]
        samples["stack"].append(prefix)
        samples["threadCPUDelta"].append(cpu)
        samples["time"].append(float(t))
    stack_table["length"] = len(stack_table["frame"])
    samples["length"] = len(samples["stack"])
    thread = {
        "name": "capture-worker",
        "frameTable": {"length": len(rvas), "address": rvas, "func": list(range(len(rvas))),
                       "inlineDepth": [0] * len(rvas)},
        "funcTable": {"length": len(rvas), "resource": [0] * len(rvas), "name": [0] * len(rvas)},
        "resourceTable": {"length": 1, "lib": [0], "name": [0]},
        "stackTable": stack_table,
        "samples": samples,
        "stringArray": ["parity-capture"],
    }
    return {"meta": {"interval": 1.0}, "libs": [{"debugName": "parity-capture", "path": "/x/parity-capture",
                                                  "breakpadId": "AB0", "codeId": "AB"}],
            "threads": [thread]}


def sidecar(entries):
    """samply's .syms.json: entries are (rva, size, name)."""
    names = ["UNKNOWN"] + [n for _, _, n in entries]
    return {"string_table": names,
            "data": [{"debug_name": "parity-capture", "debug_id": "x", "code_id": "AB",
                      "symbol_table": [{"rva": r, "size": s, "symbol": i + 1} for i, (r, s, _) in enumerate(entries)],
                      "known_addresses": []}]}


SYMS = [
    (0x1000, 0x100, "hiwave_main"),
    (0x2000, 0x100, "boa_engine::vm::<impl boa_engine::context::Context>::run"),
    (0x3000, 0x100, "boa_engine::object::property_map::PropertyMap::get_storage"),
    (0x4000, 0x100, "hashbrown::map::HashMap<K,V,S,A>::get_inner_mut"),
    (0x5000, 0x100, "rustkit_layout::block::layout_block"),
    (0x6000, 0x100, "boa_gc::Collector::mark_heap"),
    (0x7000, 0x100, "regress::backends::backtrack::BacktrackExecutor::run"),
]


class BuildSettings(unittest.TestCase):
    def test_the_profiling_build_adds_line_tables_and_keeps_symbols_without_touching_the_shipped_profile(self):
        env = pc.build_env({"PATH": "/bin", "CARGO_PROFILE_RELEASE_DEBUG": "full"}, pathlib.Path("/t/profiling"))
        self.assertEqual(env["CARGO_PROFILE_RELEASE_DEBUG"], "line-tables-only")
        self.assertEqual(env["CARGO_PROFILE_RELEASE_STRIP"], "false")
        self.assertEqual(env["CARGO_TARGET_DIR"], "/t/profiling")
        self.assertEqual(env["PATH"], "/bin")
        # Its own target directory: a profiling build never replaces target/release's binaries.
        self.assertEqual(pc.build_argv(), ["cargo", "build", "--release", "-p", "parity-capture"])

    def test_the_built_binary_is_under_the_profiling_target(self):
        self.assertEqual(pc.profiling_binary(pathlib.Path("/r/target/profiling")),
                         pathlib.Path("/r/target/profiling/release/parity-capture"))


class Commands(unittest.TestCase):
    def test_a_page_capture_runs_parity_capture_under_samply_with_its_symbols_kept(self):
        argv = pc.page_argv("samply", pathlib.Path("/o/p.json.gz"), pathlib.Path("/b/parity-capture"),
                            "http://127.0.0.1:8000/x.html", live_ms=5000, rate=1000, extra=["--width", "800"])
        self.assertEqual(argv[:2], ["samply", "record"])
        for flag in ("--save-only", "--unstable-presymbolicate"):
            self.assertIn(flag, argv)
        self.assertEqual(argv[argv.index("-o") + 1], "/o/p.json.gz")
        self.assertEqual(argv[argv.index("--rate") + 1], "1000")
        engine = argv[argv.index("--") + 1:]
        self.assertEqual(engine[0], "/b/parity-capture")
        self.assertEqual(engine[engine.index("--url") + 1], "http://127.0.0.1:8000/x.html")
        self.assertEqual(engine[engine.index("--live-ms") + 1], "5000")
        self.assertIn("--post-load-live", engine)
        self.assertEqual(engine[-2:], ["--width", "800"])

    def test_a_local_file_is_given_as_html_file(self):
        argv = pc.page_argv("samply", pathlib.Path("/o/p.json.gz"), pathlib.Path("/b/parity-capture"),
                            "/pages/a.html", live_ms=1000, rate=500, extra=[])
        engine = argv[argv.index("--") + 1:]
        self.assertEqual(engine[engine.index("--html-file") + 1], "/pages/a.html")
        self.assertNotIn("--url", engine)

    def test_a_stress_profile_hands_the_sampler_to_run_py_and_passes_the_rest_through(self):
        argv = pc.stress_argv("python3", pathlib.Path("/b/parity-capture"), pathlib.Path("/o/s.json.gz"), "samply",
                              ["--suite", "jetstream", "--only", "richards"])
        self.assertTrue(argv[1].endswith("tools/stress/run.py"), argv)
        self.assertEqual(argv[argv.index("--engine") + 1], "hiwave-headless")
        self.assertEqual(argv[argv.index("--binary") + 1], "/b/parity-capture")
        self.assertEqual(argv[argv.index("--profile") + 1], "/o/s.json.gz")
        self.assertEqual(argv[argv.index("--sampler") + 1], "samply")
        self.assertEqual(argv[-4:], ["--suite", "jetstream", "--only", "richards"])

    def test_a_stress_profile_refuses_an_engine_other_than_headless(self):
        with self.assertRaises(SystemExit):
            pc.stress_argv("python3", pathlib.Path("/b/p"), pathlib.Path("/o/s"), "samply",
                           ["--suite", "speedometer", "--engine", "chrome"])


class Names(unittest.TestCase):
    def test_atos_legacy_names_are_demangled(self):
        self.assertEqual(
            pc.demangle("_$LT$boa_engine..object..JsObject$u20$as$u20$core..clone..Clone$GT$::clone::h0123456789abcdef"),
            "<boa_engine::object::JsObject as core::clone::Clone>::clone")
        self.assertEqual(pc.demangle("alloc::raw_vec::RawVec$LT$T$C$A$GT$::grow_one::h06e7a7190815ffa5"),
                         "alloc::raw_vec::RawVec<T,A>::grow_one")
        self.assertEqual(pc.demangle("_platform_memmove"), "_platform_memmove")

    def test_the_crate_is_the_first_path_segment_or_the_self_type_of_an_impl(self):
        self.assertEqual(pc.crate_of("boa_engine::vm::opcode::get::property::get_by_name"), "boa_engine")
        self.assertEqual(pc.crate_of("<boa_engine::property::PropertyKey as core::cmp::PartialEq>::eq"), "boa_engine")
        self.assertEqual(pc.crate_of("<&mut W as core::fmt::Write>::write_fmt"), "core")
        self.assertEqual(pc.crate_of("core::ptr::drop_in_place<boa_engine::property::DescriptorKind>"), "core")
        self.assertEqual(pc.crate_of("_platform_memmove"), None)
        self.assertEqual(pc.crate_of("boa_engine::vm::<impl boa_engine::context::Context>::run"), "boa_engine")


class Areas(unittest.TestCase):
    def area(self, *frames):
        return pc.area_of(list(frames))

    def test_library_and_system_frames_go_to_the_nearest_engine_caller(self):
        # innermost first: malloc under hashbrown under the property map, under the interpreter loop
        self.assertEqual(self.area("libsystem_malloc.dylib!?", "hashbrown::raw::RawTable<T>::find",
                                   "boa_engine::object::property_map::PropertyMap::get_storage",
                                   "boa_engine::vm::<impl boa_engine::context::Context>::run"), "js:property")

    def test_each_boa_area_is_named(self):
        cases = {
            "js:gc": "boa_gc::Collector::mark_heap",
            "js:regex": "regress::backends::backtrack::BacktrackExecutor::run",
            "js:property": "boa_engine::vm::opcode::get::property::get_by_name",
            "js:call": "boa_engine::vm::Vm::push_frame",
            "js:literal": "boa_engine::vm::opcode::push::object::handle_push_empty_object",
            "js:parse": "boa_parser::parser::statement::parse",
            "js:dispatch": "boa_engine::vm::<impl boa_engine::context::Context>::run",
            "js:binding": "boa_engine::vm::opcode::handle_get_name_global",
            "js:builtins": "boa_engine::builtins::array::Array::push",
            "dom-bindings": "rustkit_bindings::dom::element_get_attribute",
            "style": "rustkit_css::cascade::compute_style",
            "layout": "rustkit_layout::block::layout_block",
            "paint": "rustkit_compositor::composite",
        }
        for want, frame in cases.items():
            self.assertEqual(self.area(frame), want, frame)

    def test_regexp_builtins_count_as_regex_and_gc_wins_over_its_caller(self):
        self.assertEqual(self.area("boa_engine::builtins::regexp::RegExp::abstract_builtin_exec"), "js:regex")
        self.assertEqual(self.area("boa_gc::Collector::sweep", "boa_engine::object::jsobject::JsObject::from_proto_and_data",
                                   "boa_engine::vm::opcode::push::object::handle_push_empty_object"), "js:gc")

    def test_global_name_resolution_is_binding_work_whoever_calls_it(self):
        self.assertEqual(self.area("boa_engine::environments::runtime::<impl boa_engine::context::Context>::"
                                   "resolve_late_global_lexical", "boa_engine::vm::opcode::handle_get_name_global"),
                         "js:binding")

    def test_rustkit_engine_frames_are_split_by_name_into_style_and_layout(self):
        for frame, want in (("rustkit_engine::svg_computed::declared", "style"),
                            ("rustkit_engine::SelectorMatcher::split_top_level_commas", "style"),
                            ("rustkit_engine::Engine::keys_may_match_keyed", "style"),
                            ("rustkit_engine::<impl rustkit_engine::layout_ctx::LayoutCtx>::compute_style_for_element", "style"),
                            ("rustkit_engine::<impl rustkit_engine::layout_ctx::LayoutCtx>::"
                             "build_layout_from_parent_style_and_path", "layout"),
                            ("rustkit_engine::content_thread::run_turn", "engine-other")):
            self.assertEqual(self.area(frame), want, frame)

    def test_the_gc_drop_thread_local_read_is_refcount_traffic_wherever_it_is_inlined(self):
        self.assertEqual(self.area("libdyld.dylib!tlv_get_addr", "{closure#1} [mod.rs:73]",
                                   "call_once<boa_gc::GC_DROPPING::{constant#0}::{closure_env#1}, ()>",
                                   "with<core::cell::Cell<bool>, boa_gc::finalizer_safe::{closure_env#0}, bool>",
                                   "boa_engine::vm::opcode::handle_store_zero"), "js:refcount")

    def test_a_stack_with_no_engine_frame_is_other(self):
        self.assertEqual(self.area("libsystem_kernel.dylib!__psynch_cvwait", "std::thread::park"), "other")


class Atos(unittest.TestCase):
    def test_atos_inline_output_is_read_innermost_first_per_address(self):
        text = ("alloc::alloc::alloc::hf7afdc892fb5d0fa (in parity-capture) (alloc.rs:94)\n"
                "alloc::vec::Vec$LT$T$GT$::with_capacity::hc79d04eddf359e40 (in parity-capture) (mod.rs:520)\n"
                "\n"
                "boa_gc::Collector::mark_heap::h0123456789abcdef (in parity-capture) (lib.rs:10)\n"
                "\n"
                "0x100007000\n"
                "\n")
        got = pc.parse_atos(text, [0x10, 0x20, 0x30])
        self.assertEqual(got[0x10], ["alloc::alloc::alloc", "alloc::vec::Vec<T>::with_capacity"])
        self.assertEqual(got[0x20], ["boa_gc::Collector::mark_heap"])
        self.assertNotIn(0x30, got)  # atos gave no name: the sidecar's stands


class Tables(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp())
        # 4 samples: 60% property (40 under the hash map), 20% layout, 10% gc, 10% regex (by CPU time)
        stacks = [
            (4000, [0x1010, 0x2010, 0x3010, 0x4010]),
            (2000, [0x1010, 0x2010, 0x3020]),
            (2000, [0x1010, 0x5010]),
            (1000, [0x1010, 0x2010, 0x6010]),
            (1000, [0x1010, 0x2010, 0x7010]),
            (0, [0x1010, 0x5010]),  # an idle sample: no CPU, no weight
        ]
        self.profile = self.dir / "p.json.gz"
        with gzip.open(self.profile, "wt") as f:
            json.dump(synthetic_profile(stacks), f)
        (self.dir / "p.json.syms.json").write_text(json.dumps(sidecar(SYMS)))

    def test_self_time_is_weighted_by_cpu_and_split_by_function_crate_and_area(self):
        t = pc.analyze(self.profile, inline=False, top=10)
        self.assertAlmostEqual(t["total_ms"], 10.0)
        by_fn = {r["name"]: r["pct"] for r in t["by_function"]}
        self.assertAlmostEqual(by_fn["hashbrown::map::HashMap<K,V,S,A>::get_inner_mut"], 40.0)
        self.assertAlmostEqual(by_fn["boa_engine::object::property_map::PropertyMap::get_storage"], 20.0)
        by_crate = {r["name"]: r["pct"] for r in t["by_crate"]}
        # hashbrown's self time belongs to its caller's crate
        self.assertAlmostEqual(by_crate["boa_engine"], 60.0)
        self.assertAlmostEqual(by_crate["rustkit_layout"], 20.0)
        by_area = {r["name"]: r["pct"] for r in t["by_area"]}
        self.assertEqual(by_area, {"js:property": 60.0, "layout": 20.0, "js:gc": 10.0, "js:regex": 10.0})
        # the frame each area's time was attributed to, for the overlap list
        top = {r["name"]: r["pct"] for r in t["by_attributed_frame"]}
        self.assertAlmostEqual(top["boa_engine::object::property_map::PropertyMap::get_storage"], 60.0)

    def test_the_folded_stacks_are_outermost_first_with_cpu_microseconds(self):
        t = pc.analyze(self.profile, inline=False, top=10)
        lines = pc.folded(t)
        self.assertIn("capture-worker;hiwave_main;boa_engine::vm::<impl boa_engine::context::Context>::run;"
                      "boa_engine::object::property_map::PropertyMap::get_storage;"
                      "hashbrown::map::HashMap<K,V,S,A>::get_inner_mut 4000", lines)

    def test_a_hot_leaf_gets_a_table_of_the_engine_frames_it_is_charged_to(self):
        t = pc.analyze(self.profile, inline=False, top=10, callers=[r"get_inner_mut"])
        c = t["callers"][0]
        self.assertAlmostEqual(c["pct"], 40.0)
        self.assertEqual([(r["name"], r["pct"]) for r in c["charged_to"]],
                         [("boa_engine::object::property_map::PropertyMap::get_storage", 40.0)])

    def test_the_text_report_lists_each_table(self):
        t = pc.analyze(self.profile, inline=False, top=3)
        text = pc.render(t)
        for heading in ("by function", "by crate", "by area"):
            self.assertIn(heading, text)
        self.assertIn("60.0%", text)


if __name__ == "__main__":
    unittest.main()
