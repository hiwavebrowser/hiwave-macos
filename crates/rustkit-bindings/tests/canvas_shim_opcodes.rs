//! CANVAS-SHIM: what one canvas 2D call costs in the bindings' own JavaScript (web_canvas.js), counted
//! in Striped Gorilla's opcodes and heap allocations (`RUSTKIT_VM_STATS=1`), not timed. MotionMark's
//! canvas subtests make 3,500 to 12,000 canvas calls a frame at 1000 elements; on the SCRIPT-SPLIT
//! build the shim was ~1.9 us per call against ~0.25 us of the page's own JS (docs/diagnostics/2026-11-17/motionmark_stage_split.md).
//! The count is what a loop of calls on the real context takes less the same loop on a plain
//! object with empty methods, per call. The flag is read once per process, so this is the only test
//! in its binary and sets it first.

use rustkit_bindings::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{gc_work, vm_stats_opcode_count, vm_stats_report, JsRuntime, JsValue};
use std::rc::Rc;

/// The interpreter's opcode total so far (this thread).
fn opcodes() -> u64 {
    let report = vm_stats_report();
    let line = report.lines().find(|l| l.starts_with("vm stats: ")).unwrap_or_else(|| panic!("no total:\n{report}"));
    line["vm stats: ".len()..].split(' ').next().unwrap().parse().unwrap()
}

/// How many times opcode `name` ran so far on this thread; fails when the counter has no such
/// opcode (a misspelt name, or the counters off), never reading 0.
fn opcode(name: &str) -> u64 {
    vm_stats_opcode_count(name).unwrap_or_else(|| panic!("no opcode count for {name}"))
}

/// The opcode that ties one passed argument of a mapped (sloppy-mode) `arguments` object to its parameter: SG makes
/// the object itself as the call starts, without an opcode, and then runs this once for each parameter.
const MAPS_AN_ARGUMENT: &str = "MapArgument";

const N: u64 = 1000;

#[derive(Debug, Clone, Copy)]
struct Work {
    ops: u64,
    mapped: u64,
    allocations: u64,
}

#[test]
fn a_canvas_call_runs_few_opcodes_of_shim_and_makes_no_mapped_arguments_object() {
    assert_eq!(std::env::var_os("RUSTKIT_VM_STATS"), None, "run this test without the flag in the environment");
    // SAFETY: the only test in this binary; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("RUSTKIT_VM_STATS", "1") };
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(
        Document::parse_html("<!DOCTYPE html><html><body><canvas id=c width=200 height=100></canvas></body></html>").unwrap(),
    ))
    .unwrap();
    b.evaluate(
        "var ctx = document.getElementById('c').getContext('2d');
         var stub = { strokeStyle: '', fillStyle: '', lineWidth: 1, beginPath: function () {}, closePath: function () {},
           moveTo: function () {}, lineTo: function () {}, arc: function () {}, quadraticCurveTo: function () {},
           bezierCurveTo: function () {}, rect: function () {}, stroke: function () {}, fill: function () {},
           fillRect: function () {}, clearRect: function () {} };
         function frame(c, n) {
           for (var i = 0; i < n; i++) {
             c.strokeStyle = '#e01040'; c.lineWidth = 3; c.beginPath(); c.moveTo(1, 2); c.lineTo(3, 4);
             c.arc(50, 50, 20, 0, 3, false); c.quadraticCurveTo(1, 2, 3, 4); c.stroke();
             c.fillStyle = '#101010'; c.fill(); c.clearRect(0, 0, 1, 1);
           }
         }
         function noted(c, n) { for (var i = 0; i < n; i++) { c.lineWidth = 3; c.beginPath(); } }
         function sloppy(a, b) { return arguments.length; }
         function arguing(c, n) { for (var i = 0; i < n; i++) { sloppy(1, 2); } }
         frame(ctx, 10); frame(stub, 10); noted(ctx, 10); arguing(ctx, 10);",
    )
    .unwrap();
    // Calls per iteration: strokeStyle, lineWidth, beginPath, moveTo, lineTo, arc, quadraticCurveTo,
    // stroke, fillStyle, fill, clearRect.
    const CALLS: u64 = 11;
    let run = |frame: &str, target: &str| -> Work {
        let gc = gc_work().expect("the collector's counters are on");
        let (ops, mapped) = (opcodes(), opcode(MAPS_AN_ARGUMENT));
        match b.evaluate(&format!("{frame}({target}, {N}); 'ok'")).unwrap() {
            JsValue::String(s) if s == "ok" => {}
            other => panic!("{other:?}"),
        }
        Work {
            ops: opcodes() - ops,
            mapped: opcode(MAPS_AN_ARGUMENT) - mapped,
            allocations: gc_work().unwrap().since(&gc).allocations,
        }
    };
    assert_eq!(vm_stats_opcode_count("NotAnOpcode"), None, "a name that is no opcode must not read as a count");
    // The two counts below see an arguments object when there is one: two parameters, one object, in each call.
    let arguing = run("arguing", "ctx");
    assert_eq!(arguing.mapped, 2 * N, "{arguing:?}");
    assert!(arguing.allocations >= N, "{arguing:?}");

    let (stub, real) = (run("frame", "stub"), run("frame", "ctx"));
    let calls = (N * CALLS) as f64;
    let ops_per_call = (real.ops - stub.ops) as f64 / calls;
    let allocations_per_call = real.allocations.saturating_sub(stub.allocations) as f64 / calls;
    println!("shim opcodes per call {ops_per_call:.2}, allocations {allocations_per_call:.2}; {real:?}, stub {stub:?}");
    // A sloppy-mode `arguments` object (mapped to the parameters) is the dearest kind to make; the
    // shim needs the argument count only.
    assert_eq!(real.mapped, 0, "the shim mapped {} arguments in {} calls", real.mapped, N * CALLS);
    assert!(ops_per_call <= SHIM_OPCODES_PER_CALL, "{ops_per_call:.2} shim opcodes per canvas call (bound {SHIM_OPCODES_PER_CALL})");
    assert!(
        allocations_per_call <= SHIM_ALLOCATIONS_PER_CALL,
        "{allocations_per_call:.2} shim allocations per canvas call (bound {SHIM_ALLOCATIONS_PER_CALL})"
    );
    let plain = run("noted", "ctx");
    assert!(plain.allocations < N / 100, "a member that reads no argument count allocates nothing: {plain:?}");
}

/// The bound on shim opcodes per call: 23.55 measured on SG (259,000 in the 11,000 calls, 2026-12-30).
const SHIM_OPCODES_PER_CALL: f64 = 27.0;

/// The bound on heap allocations per call: 1.91 measured on SG (21,000 in the 11,000 calls). 15,000 of them are the
/// unmapped `arguments` objects (3 allocations each) of the five strict members that check `arguments.length`; one
/// more object in any one of the eleven members goes past the bound.
const SHIM_ALLOCATIONS_PER_CALL: f64 = 1.95;
