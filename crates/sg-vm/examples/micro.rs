//! The workloads of docs/design/sg3-spikes/dispatch.rs as JavaScript through the real compiler and loop: instructions,
//! and milliseconds for a report. `cargo run --release -p sg-vm --example micro`.
use sg_bytecode::compile;
use sg_vm::model::Model;
use sg_vm::{Program, Vm};
use std::time::Instant;

const WORKLOADS: [(&str, &str); 5] = [
    ("empty loop", "(function () { for (var i = 0; i < 20000000; i++) {} return i; })();"),
    ("arith", "(function () { var a = 1, b = 2, c = 0; for (var i = 0; i < 20000000; i++) c = (a + b) * c - i; return c; })();"),
    ("fib", "function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); } fib(32);"),
    (
        "mandel",
        "(function () { var x = 0, y = 0, a = -0.1, b = 0.1, i, t; for (i = 0; i < 10000000; i++) { var p = x * x, q = y * y; if (p + q > 4) break; t = p - q + a; y = 2 * x * y + b; x = t; } return i; })();",
    ),
    ("collatz", "(function () { var s = 0; for (var n = 1; n < 300000; n++) { var x = n; while (x > 1) { if (x & 1) x = 3 * x + 1; else x = x >> 1; s++; } } return s; })();"),
];

fn main() {
    for (name, source) in WORKLOADS {
        let main = compile(source, 1 << 20).expect("compiles");
        let run = |count: bool| {
            let mut vm = Vm::new(Model::new(1 << 16, 0)).expect("room");
            let program = Program::load(&vm.store, &main).expect("verifies");
            let at = Instant::now();
            if count { vm.run_counting(&program) } else { vm.run(&program) }.expect("runs");
            (at.elapsed().as_secs_f64() * 1e3, vm.counts)
        };
        let ops: u64 = run(true).1.ops.iter().sum();
        let mut ms: Vec<f64> = (0..11).map(|_| run(false).0).collect();
        ms.sort_by(f64::total_cmp);
        println!("{name:<12} {ops:>12} instructions {:>8.1} ms  {:.2} ns each  (min {:.1}, max {:.1})", ms[5], ms[5] * 1e6 / ops as f64, ms[0], ms[10]);
    }
}
