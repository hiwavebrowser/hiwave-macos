//! What stays in memory as one view goes from page to page.
//!
//! One content thread and one offscreen surface, as the app shows a tab, are driven through
//! `--navs` navigations over the pages of a recording (`tools/replay/server.py`), leaving each page
//! idle, while it loads, or while a script of it runs. After 1, 10, 30, ... navigations, 30 s idle,
//! a full collection and a last blank page it prints the process's footprint and the live counts,
//! one JSON object a line.
//!
//! `cargo run --profile parity -p rustkit-engine --example nav_memory --features live-counts --
//!  --proxy http://127.0.0.1:8765 --mode idle|midload|script --navs 60 [--stacks FILE] URL...`

use rustkit_engine::{
    ContentThread, EngineBuilder, LoadState, PageCmd, PageEvent, WindowSurface, LIVE_SCRIPT_STOP_MS, LIVE_TIMER_HORIZON_MS,
};
use rustkit_viewhost::Bounds;
use std::time::{Duration, Instant};
use url::Url;

const BOUNDS: Bounds = Bounds { x: 0, y: 0, width: 1280, height: 800 };

#[repr(C)]
#[derive(Default)]
struct MallocStats {
    blocks_in_use: u32,
    size_in_use: usize,
    max_size_in_use: usize,
    size_allocated: usize,
}

extern "C" {
    fn malloc_zone_statistics(zone: *mut libc::c_void, stats: *mut MallocStats);
    fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: usize) -> usize;
}

/// The process's physical footprint, as Activity Monitor shows it.
fn footprint() -> u64 {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a rusage_info_v4, the flavour asked for.
    let rc = unsafe {
        libc::proc_pid_rusage(std::process::id() as i32, libc::RUSAGE_INFO_V4, &mut info as *mut _ as *mut libc::rusage_info_t)
    };
    if rc == 0 { info.ri_phys_footprint } else { 0 }
}

struct Run {
    page: ContentThread,
    surface: WindowSurface,
    started: Instant,
    frames: usize,
}

impl Run {
    /// One turn of the window: draw what the page published. Whether navigation `nav` finished.
    fn turn(&mut self, nav: u64) -> bool {
        let mut done = false;
        for event in self.page.poll() {
            match event {
                PageEvent::Commit(commit) => {
                    if let Some(images) = self.page.images() {
                        self.frames += 1;
                        if let Err(e) = self.surface.present_commit(&commit, &images) {
                            eprintln!("present: {e}");
                        }
                    }
                }
                PageEvent::LoadState { state: LoadState::Complete | LoadState::Failed { .. }, nav_id } => done |= nav_id >= nav,
                _ => {}
            }
        }
        done
    }

    fn turns_for(&mut self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.turn(0);
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    fn report(&mut self, stage: &str, navs: usize, collect: bool) {
        let (reply, mut rx) = tokio::sync::oneshot::channel();
        self.page.enqueue(PageCmd::MemoryCensus { collect, reply });
        let end = Instant::now() + Duration::from_secs(60);
        let census = loop {
            self.turn(0);
            match rx.try_recv() {
                Ok(census) => break Some(census),
                Err(_) if Instant::now() > end => break None,
                Err(_) => std::thread::sleep(Duration::from_millis(2)),
            }
        };
        let mut heap = MallocStats::default();
        // SAFETY: a null zone asks for all zones; `heap` is the struct the call fills.
        unsafe { malloc_zone_statistics(std::ptr::null_mut(), &mut heap) };
        let mb = |bytes: usize| (bytes as f64 / 1048576.0 * 10.0).round() / 10.0;
        let (textures, texture_bytes) = self.surface.uploaded_images();
        let mut out = serde_json::json!({
            "stage": stage, "navs": navs, "t": self.started.elapsed().as_secs(), "frames": self.frames,
            "footprint_mb": mb(footprint() as usize),
            "malloc_live_mb": mb(heap.size_in_use), "malloc_held_mb": mb(heap.size_allocated),
            "textures": textures, "texture_mb": mb(texture_bytes),
        });
        match census {
            Some(c) => {
                for (name, count) in c.live {
                    out[name] = count.into();
                }
                out["gc_heap_mb"] = mb(c.gc_heap_bytes).into();
                out["gc_threshold_mb"] = mb(c.gc_threshold_bytes).into();
                out["images"] = c.images.into();
                out["image_mb"] = mb(c.image_bytes).into();
                out["svgs"] = c.svgs.into();
            }
            None => out["census"] = "no answer in 60 s".into(),
        }
        println!("{out}");
    }
}

fn main() {
    let (mut proxy, mut mode, mut navs, mut urls) = (None, "idle".to_string(), 60usize, Vec::new());
    let (mut leave_ms, mut idle_s, mut stacks) = (400u64, 30u64, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--proxy" => proxy = Some(Url::parse(&value()).expect("proxy URL")),
            "--mode" => mode = value(),
            "--navs" => navs = value().parse().expect("number"),
            "--stacks" => stacks = Some(value()),
            "--leave-ms" => leave_ms = value().parse().expect("number"),
            "--idle-s" => idle_s = value().parse().expect("number"),
            url => urls.push(Url::parse(url).expect("page URL")),
        }
    }
    assert!(matches!(mode.as_str(), "idle" | "midload" | "script"), "--mode idle|midload|script");
    assert!(!urls.is_empty(), "no pages");
    // As the app's content views are built (`content_engine_builder`), without media players.
    let builder = EngineBuilder::new()
        .replay_proxy(proxy)
        .user_agent(rustkit_engine::identity::user_agent())
        .script_budget_ms(5_000)
        .timer_horizon_ms(LIVE_TIMER_HORIZON_MS)
        .interrupt_scripts_at_budget(true)
        .live_script_stop_ms(LIVE_SCRIPT_STOP_MS)
        .follows_script_navigation(true)
        .post_load_requests_live(true);
    let page = ContentThread::spawn(builder, BOUNDS).expect("content thread");
    let surface = WindowSurface::offscreen(BOUNDS).expect("surface");
    let mut run = Run { page, surface, started: Instant::now(), frames: 0 };
    while run.page.images().is_none() {
        std::thread::sleep(Duration::from_millis(5));
    }
    run.report("start", 0, false);
    for n in 1..=navs {
        let nav = run.page.navigate(urls[(n - 1) % urls.len()].clone());
        let stage = matches!(n, 1 | 10 | 30 | 60 | 100) || n == navs;
        // The page a stage is read on is let finish in every mode, so the stages compare.
        if mode == "midload" && !stage {
            run.turns_for(Duration::from_millis(leave_ms));
            continue;
        }
        let end = Instant::now() + Duration::from_secs(40);
        while !run.turn(nav) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(8));
        }
        run.turns_for(Duration::from_millis(1500));
        if stage {
            run.report("navs", n, false);
        }
        if mode == "script" {
            // Leave while this runs: the next navigation interrupts it.
            let _ = run.page.eval("var big = []; for (;;) { big.push({}); if (big.length > 1e5) big = []; }");
            run.turns_for(Duration::from_millis(200));
        }
    }
    run.turns_for(Duration::from_secs(idle_s));
    run.report("idle", navs, false);
    run.report("collected", navs, true);
    let _ = run.page.load_html("<!DOCTYPE html><title>blank</title>");
    run.turns_for(Duration::from_secs(2));
    run.report("blank", navs, false);
    run.report("blank_collected", navs, true);
    // Every live block by the stack that made it. Needs `MallocStackLogging=1` in the environment
    // and a binary signed with `com.apple.security.get-task-allow`.
    if let Some(path) = stacks {
        let out = std::fs::File::create(path).expect("stacks file");
        let pid = std::process::id().to_string();
        let done = std::process::Command::new("malloc_history").args([pid.as_str(), "-allBySize"]).stdout(out).status();
        eprintln!("malloc_history: {done:?}");
    }
    // SAFETY: a null zone asks for all zones, 0 for as much as they can give back.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    run.report("blank_relieved", navs, false);
}
