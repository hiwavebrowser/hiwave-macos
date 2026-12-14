//! Time engine scroll dispatch on the static Census2x elements page.
//! Supply elements-load-2x.html with scripts removed. See GROUP_C_HTML.md.
//! Each case starts with a fresh view. Report the cold first step as well
//! as all the later steps, and check the observable result after the last.
use rustkit_engine::{Engine, EngineConfig};
use rustkit_viewhost::Bounds;
use std::time::Instant;

fn main() {
    std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

fn run() {
    let input =
        std::fs::read_to_string(std::env::args().nth(1).expect("path to static HTML")).unwrap();
    assert!(
        input.contains("<body>") && !input.contains("<script"),
        "use the static page without its harness"
    );
    for (name, handler, expected) in [
        (
            "paint",
            "t.style.backgroundColor = n%2 ? 'red' : 'blue';",
            "8/////blue/0",
        ),
        (
            "read",
            "t.style.width=(100+n)+'px'; window.check=t.offsetWidth;",
            "8////108//0",
        ),
        (
            "metadata",
            "t.setAttribute('aria-label',String(n));t.dataset.step=String(n);",
            "8//8/8///0",
        ),
        ("observer", "", "9/9/////0"),
    ] {
        let mut e = Engine::new(EngineConfig::default()).unwrap();
        let v = e
            .create_headless_view(Bounds {
                x: 0,
                y: 0,
                width: 1280,
                height: 800,
            })
            .unwrap();
        let page = input.replace("<body>", "<body><div id='probe' style='height:25px'></div>");
        e.load_html(v, &page).unwrap();
        let script = if name == "observer" {
            "var n=0,t=document.getElementById('probe'); new IntersectionObserver(function(entries) {t.dataset.seen=String(++n)}).observe(t);".to_string()
        } else {
            format!("var n=0,t=document.getElementById('probe'); window.addEventListener('scroll', function(){{ n++; {handler} }});")
        };
        e.execute_script(v, &script).unwrap();
        let before = e.relayout_stats(v).unwrap().clone();
        let mut samples = Vec::new();
        for i in 0..8 {
            let now = Instant::now();
            assert!(e
                .scroll_view(v, 0., if i % 2 == 0 { -80. } else { 80. })
                .unwrap());
            samples.push(now.elapsed().as_millis());
        }
        let s = e.relayout_stats(v).unwrap();
        println!(
            "{name} relayouts={} layout_skips={} forced_reads={} ms={samples:?}",
            s.relayouts - before.relayouts,
            s.layouts_skipped - before.layouts_skipped,
            s.forced_layouts - before.forced_layouts
        );
        let state = e.execute_script(v,
            "[n, t.dataset.seen, t.dataset.step, t.getAttribute('aria-label'), window.check, t.style.backgroundColor, window.scrollY].join('/')",
        ).unwrap();
        assert_eq!(state, format!("String(\"{expected}\")"));
    }
}
