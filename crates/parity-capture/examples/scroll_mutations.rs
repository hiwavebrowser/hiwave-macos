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
    // Longer runs cross the eight-frame idle limit. Keep the default
    // compatible with the original control executable.
    let steps = std::env::args()
        .nth(2)
        .map_or(8, |n| n.parse::<usize>().unwrap());
    assert!(steps > 0 && steps % 2 == 0);
    for (name, handler, expected) in [
        (
            "paint",
            "t.style.backgroundColor = n%2 ? 'red' : 'blue';",
            format!("{steps}/////blue/0"),
        ),
        (
            "read",
            "t.style.width=(100+n)+'px'; window.check=t.offsetWidth;",
            format!("{steps}////{}//0", 100 + steps),
        ),
        (
            "metadata",
            "t.setAttribute('aria-label',String(n));t.dataset.step=String(n);",
            format!("{steps}//{steps}/{steps}///0"),
        ),
        ("observer", "", format!("{0}/{0}/////0", steps + 1)),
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
        for i in 0..steps {
            let now = Instant::now();
            assert!(e
                .scroll_view(v, 0., if i % 2 == 0 { -80. } else { 80. })
                .unwrap());
            samples.push(now.elapsed().as_millis());
        }
        let s = e.relayout_stats(v).unwrap();
        println!(
            "{name} relayouts={} layout_skips={} forced_reads={} block_resizes={} background_patches={} lists_reused={} ms={samples:?}",
            s.relayouts - before.relayouts,
            s.layouts_skipped - before.layouts_skipped,
            s.forced_layouts - before.forced_layouts,
            s.block_resizes - before.block_resizes,
            s.background_patches - before.background_patches,
            s.lists_reused - before.lists_reused
        );
        let state = e.execute_script(v,
            "[n, t.dataset.seen, t.dataset.step, t.getAttribute('aria-label'), window.check, t.style.backgroundColor, window.scrollY].join('/')",
        ).unwrap();
        assert_eq!(state, format!("String(\"{expected}\")"));
    }
}
