//! What one more JS runtime with a page's bindings costs, next to one more realm of a runtime, and whether two
//! runtimes of one thread are stopped and collected apart.
use rustkit_bindings::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{JsRuntime, ViewControl, Watchdog};
use std::io::Write;
use std::rc::Rc;
use std::time::Instant;
use url::Url;

/// Straight to the file descriptor: the harness keeps what `println!` writes.
fn say(line: String) {
    let _ = writeln!(std::io::stderr(), "COST {line}");
}

#[cfg(target_os = "macos")]
fn footprint() -> f64 {
    extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut info = [0u64; 64];
    // SAFETY: flavor 0 writes 96 bytes, the buffer has 512.
    let rc = unsafe { proc_pid_rusage(std::process::id() as i32, 0, info.as_mut_ptr()) };
    assert_eq!(rc, 0);
    // uuid (2 words), user, system, 2 wakeup counts, pageins, wired, resident, footprint.
    info[9] as f64 / 1048576.0
}
#[cfg(not(target_os = "macos"))]
fn footprint() -> f64 {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap();
    s.split(' ').nth(1).unwrap().parse::<f64>().unwrap() * 4096.0 / 1048576.0
}

fn document(b: &DomBindings, url: &str) {
    b.set_document(Rc::new(Document::parse_html("<html><head></head><body><p>x</p></body></html>").unwrap())).unwrap();
    b.set_location(&Url::parse(url).unwrap()).unwrap();
    b.enable_net_bridge().unwrap();
    b.enable_frames().unwrap();
}

fn step<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let (m, t) = (footprint(), Instant::now());
    let out = f();
    say(format!("{what}: {:.2} ms, {:+.2} MB", t.elapsed().as_secs_f64() * 1e3, footprint() - m));
    out
}

/// One test at a time: they read the process's memory and the clock.
fn on_page_thread(f: impl FnOnce() + Send + 'static) {
    static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    rustkit_js::spawn_script_thread("page", f).unwrap().join().unwrap();
}

#[test]
fn a_what_a_runtime_and_a_realm_cost() {
    on_page_thread(|| {
        let bare: Vec<_> = (0..4).map(|i| step(&format!("bare runtime {i}"), || JsRuntime::new().unwrap())).collect();
        drop(bare);
        let page = step("page 0 (first on the thread)", || {
            let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
            document(&b, "http://a.test/");
            b
        });
        let others: Vec<_> = (1..7)
            .map(|i| {
                let rt = step(&format!("runtime {i}"), || JsRuntime::new().unwrap());
                step(&format!("  its bindings {i}"), || {
                    let b = DomBindings::new(rt).unwrap();
                    document(&b, "http://b.test/");
                    b
                })
            })
            .collect();
        let children: Vec<_> = (0..6)
            .map(|i| {
                step(&format!("child realm {i}"), || {
                    let c = page.new_child().unwrap();
                    document(&c, "http://a.test/f");
                    c
                })
            })
            .collect();
        step("collect every heap of the thread", rustkit_js::collect);
        step("drop 6 child realms", || children.into_iter().for_each(|c| drop(page.drop_child(c))));
        step("drop 6 runtimes", || drop(others));
        drop(page);
    });
}

#[test]
fn b_what_a_read_through_the_window_costs() {
    on_page_thread(|| {
        let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
        document(&b, "http://a.test/");
        b.evaluate("var v = 1, f = function () { return 1; }, p = new Proxy(window, {}), o = { v: 1, f: f };").unwrap();
        for (what, body) in [
            ("empty", ""),
            ("v", "s += v;"),
            ("window.v", "s += window.v;"),
            ("o.v (a plain object)", "s += o.v;"),
            ("Proxy(window).v", "s += p.v;"),
            ("f()", "s += f();"),
            ("window.f()", "s += window.f();"),
            ("innerWidth", "s += innerWidth;"),
            ("window.innerWidth", "s += window.innerWidth;"),
            ("addEventListener", "s += addEventListener.length;"),
            ("window.addEventListener", "s += window.addEventListener.length;"),
            ("window.v = i", "window.v = i;"),
        ] {
            const N: u32 = 300_000;
            let run = format!("(function () {{ var s = 0; for (var i = 0; i < {N}; i++) {{ {body} }} return s; }})()");
            b.evaluate(&run).unwrap();
            let best = (0..5)
                .map(|_| {
                    let t = Instant::now();
                    b.evaluate(&run).unwrap();
                    t.elapsed().as_nanos() as f64 / f64::from(N)
                })
                .fold(f64::MAX, f64::min);
            say(format!("{what}: {best:.1} ns a round"));
        }
    });
}

#[test]
fn c_two_runtimes_of_a_thread_are_stopped_apart() {
    on_page_thread(|| {
        let dog = Watchdog::shared();
        let (one, two): (std::sync::Arc<ViewControl>, std::sync::Arc<ViewControl>) = (dog.view_control(), dog.view_control());
        let (a, b) = (DomBindings::new(JsRuntime::new().unwrap()).unwrap(), DomBindings::new(JsRuntime::new().unwrap()).unwrap());
        document(&a, "http://a.test/");
        document(&b, "http://b.test/");
        let stamp = dog.thread_stamp();
        let spin = "var n = 0; for (var i = 0; i < 1e5; i++) n += i; String(n)";
        let runs = |x: &DomBindings| {
            x.begin_turn(&stamp, std::time::Duration::from_secs(20));
            let r = x.evaluate(spin);
            x.end_turn(&stamp);
            r.is_ok()
        };
        a.set_view_control(Some(one.clone()));
        b.set_view_control(Some(two));
        assert!(runs(&a) && runs(&b));
        one.stop_all();
        assert!(!runs(&a), "the stopped runtime runs on");
        assert!(runs(&b), "the other runtime was stopped too");
        // A page's frames share its view's word: one stop, every runtime.
        b.set_view_control(Some(one.clone()));
        assert!(!runs(&b), "a runtime with the page's word runs on");
        one.clear_all();
        assert!(runs(&a) && runs(&b));
    });
}

#[test]
fn d_a_runtime_s_garbage_is_collected_in_its_own_heap() {
    on_page_thread(|| {
        let (a, b) = (DomBindings::new(JsRuntime::new().unwrap()).unwrap(), DomBindings::new(JsRuntime::new().unwrap()).unwrap());
        document(&a, "http://a.test/");
        document(&b, "http://b.test/");
        let watch = "globalThis.w = new WeakRef({}); 1";
        b.evaluate(watch).unwrap();
        b.evaluate("1").unwrap();
        a.evaluate("globalThis.w = new WeakRef({}); 1").unwrap();
        a.evaluate("var k; for (var i = 0; i < 3e5; i++) k = { i: i, a: [i] }; 1").unwrap();
        say(format!(
            "after garbage in one runtime, a weak target is gone there: {:?}, in the other: {:?}",
            a.evaluate("w.deref() === undefined").unwrap(),
            b.evaluate("w.deref() === undefined").unwrap()
        ));
    });
}
