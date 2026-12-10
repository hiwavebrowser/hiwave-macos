//! SCROLL-LAG phase 1: the frame log. `HIWAVE_FRAME_LOG=1` writes one JSON line per presented
//! frame to `~/Library/Logs/hiwave/frames-<local time>.jsonl` (`HIWAVE_FRAME_LOG_DIR` names another
//! directory). `tools/frames/summarize.py` reads it; `docs/diagnostics/FRAME_LOG.md` says how to
//! run it.
//!
//! A frame has two sides, which can run on two threads:
//!
//! - **The page side** ([`take_page_work`], when `Engine::render` builds a commit): the input the
//!   frame answers (a wheel or trackpad step: delta and phase), and what the page thread spent
//!   since its last commit, by phase: event dispatch (the time from the input to the commit that
//!   no other phase claims: routing, hit tests), script, style (RustKit computes style and builds
//!   boxes in one walk), layout and paint (the display list). With its work counters: elements
//!   restyled, boxes laid out, display items, layout passes, style builds and full box-tree
//!   rebuilds. The times are the W-gate stage timers' running totals ([`crate::frame_stages`]), so
//!   the log adds no clock of its own to the page.
//! - **The presenter's side** (`Presenter::present`): surface acquire ("composite"), the
//!   renderer's execute with its image uploads ("raster") and the present, on the thread that
//!   draws (the window thread with `HIWAVE_CONTENT_THREAD=1`, else the same one).
//!
//! The page side rides the commit to the presenter, which writes the line when it draws it. A
//! frame drawn again without a new commit (a resize, the one-second refresh) is a line with
//! `new: false` and no page side. Work the page thread did for another view since its last commit
//! (the app's own chrome view, with the content thread off) is counted in the next commit's.
//!
//! `frame_ms` is the frame's work, the phases summed; `interval_ms` the time since the view's last
//! presented frame. Frames over 16.7 ms and over 50 ms of work are marked.
//!
//! Off (the default), every hook is one cached flag test: no clock is read, nothing is formatted,
//! no file is made. On, lines go through a buffer flushed every second or 256 lines; a process
//! killed loses at most that. The file stops at [`MAX_FILE_BYTES`] with a last `truncated` line.
//! URLs lose their query and fragment, as everywhere devtools writes one.

use std::cell::Cell;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde_json::{json, Value};
use url::Url;

use crate::frame_stages::{frame_stage_totals, FrameStageTotals};
use crate::work_counters::{engine_counts, EngineCounts};

/// The file stops growing here.
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Lines held before a write reaches the file, at most.
const FLUSH_LINES: usize = 256;
/// Time a line waits in the buffer, at most (when another line comes).
const FLUSH_EVERY: std::time::Duration = std::time::Duration::from_secs(1);
/// The long-frame marks, in ms of work.
pub const LONG_FRAME_MS: f64 = 16.7;
pub const VERY_LONG_FRAME_MS: f64 = 50.0;

/// The input a frame answered: a wheel or trackpad step (`kind` `wheel`, `trackpad`), or a scroll
/// by keys or the scrollbar (`scroll`). Several steps before one frame are summed (`events`).
#[derive(Debug, Clone, PartialEq)]
pub struct InputNote {
    pub kind: &'static str,
    pub dx: f32,
    pub dy: f32,
    /// `began` (a gesture's first step), `changed` (a later step), `none` (a mouse wheel's notch
    /// or a key).
    pub phase: &'static str,
    pub events: u32,
}

/// The page side of a frame ([`take_page_work`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PageWork {
    pub thread: String,
    pub view: u64,
    /// `page`, or `chrome` for the app's own views.
    pub role: &'static str,
    pub url: String,
    pub input: Option<InputNote>,
    pub dispatch_ms: f64,
    pub script_ms: f64,
    pub style_ms: f64,
    pub layout_ms: f64,
    pub paint_ms: f64,
    pub elements_restyled: u64,
    pub boxes_laid_out: u64,
    pub display_items: u64,
    pub layout_passes: u64,
    pub style_builds: u64,
    pub full_rebuilds: u64,
}

impl PageWork {
    /// `older`, a frame the window skipped (a newer commit replaced it undrawn), is this frame's
    /// work too: its phases and counters add in, and its input leads.
    pub(crate) fn absorb(&mut self, older: &PageWork) {
        self.dispatch_ms += older.dispatch_ms;
        self.script_ms += older.script_ms;
        self.style_ms += older.style_ms;
        self.layout_ms += older.layout_ms;
        self.paint_ms += older.paint_ms;
        self.elements_restyled += older.elements_restyled;
        self.boxes_laid_out += older.boxes_laid_out;
        self.display_items += older.display_items;
        self.layout_passes += older.layout_passes;
        self.style_builds += older.style_builds;
        self.full_rebuilds += older.full_rebuilds;
        match (&mut self.input, &older.input) {
            (Some(mine), Some(theirs)) => {
                mine.dx += theirs.dx;
                mine.dy += theirs.dy;
                mine.events += theirs.events;
                if theirs.phase == "began" {
                    mine.phase = "began";
                }
            }
            (None, Some(theirs)) => self.input = Some(theirs.clone()),
            _ => {}
        }
    }
}

/// The presenter's side of a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PresentWork {
    pub thread: String,
    pub composite_ms: f64,
    pub raster_ms: f64,
    pub present_ms: f64,
    pub commands: u64,
    pub culled: u64,
    pub quads: u64,
}

/// `HIWAVE_FRAME_LOG=1` (or true/on/yes), read once per process.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let on = *ON.get_or_init(|| {
        matches!(
            std::env::var("HIWAVE_FRAME_LOG").ok().as_deref(),
            Some("1" | "true" | "on" | "yes")
        )
    });
    #[cfg(test)]
    let on = test_sink::forced().unwrap_or(on);
    on
}

/// Milliseconds since the log's first use in this process (monotonic).
fn now_ms() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

fn thread_name() -> String {
    std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_string()
}

/// What the page thread had done at its last commit, and the input taken since.
#[derive(Clone, Copy)]
struct PageMark {
    stages: FrameStageTotals,
    counts: EngineCounts,
}

struct Pending {
    note: InputNote,
    /// The page thread's totals when the first step arrived: dispatch is what the input's time
    /// to the commit leaves once the phases are taken out.
    at: Instant,
    stages: FrameStageTotals,
}

thread_local! {
    static LAST: Cell<Option<PageMark>> = const { Cell::new(None) };
    static PENDING: std::cell::RefCell<Option<Pending>> = const { std::cell::RefCell::new(None) };
}

fn note(kind: &'static str, dx: f32, dy: f32, phase: &'static str) {
    PENDING.with(|p| {
        let mut p = p.borrow_mut();
        match p.as_mut() {
            Some(pending) => {
                pending.note.dx += dx;
                pending.note.dy += dy;
                pending.note.events += 1;
                // A gesture's `began` stays the frame's phase.
                if pending.note.phase != "began" {
                    pending.note.phase = phase;
                }
            }
            None => {
                *p = Some(Pending {
                    note: InputNote {
                        kind,
                        dx,
                        dy,
                        phase,
                        events: 1,
                    },
                    at: Instant::now(),
                    stages: frame_stage_totals(),
                })
            }
        }
    });
}

/// A wheel step reached the engine (`Engine::wheel_phase_at`): `gesture` is a trackpad's (a step
/// of a phased gesture), `began` its first step.
pub(crate) fn note_wheel(dx: f32, dy: f32, gesture: bool, began: bool) {
    if !enabled() {
        return;
    }
    let phase = match (gesture, began) {
        (_, true) => "began",
        (true, false) => "changed",
        (false, false) => "none",
    };
    note(if gesture { "trackpad" } else { "wheel" }, dx, dy, phase);
}

/// A scroll by keys or the scrollbar (`Engine::scroll_view` with no wheel before it).
pub(crate) fn note_scroll(dx: f32, dy: f32) {
    if !enabled() || PENDING.with(|p| p.borrow().is_some()) {
        return;
    }
    note("scroll", dx, dy, "none");
}

fn brief(url: &Url) -> String {
    let mut url = url.clone();
    url.set_query(None);
    url.set_fragment(None);
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.to_string()
}

/// The page side of the commit being built for `view` on this thread: what the thread did since
/// its last commit, and the input it took. `None` with the log off.
pub(crate) fn take_page_work(
    view: u64,
    chrome: bool,
    url: Option<&Url>,
) -> Option<std::sync::Arc<PageWork>> {
    if !enabled() {
        return None;
    }
    let stages = frame_stage_totals();
    let counts = engine_counts();
    let last = LAST.with(|l| l.replace(Some(PageMark { stages, counts })));
    let (d, c) = match last {
        Some(last) => (stages.since(&last.stages), counts.since(&last.counts)),
        // The thread's first commit: everything so far (the load's work).
        None => (stages, counts),
    };
    let pending = PENDING.with(|p| p.borrow_mut().take());
    let dispatch_ms = pending.as_ref().map_or(0.0, |p| {
        let since = stages.since(&p.stages);
        let claimed = since.script_ms
            + since.build_ms
            + since.layout_ms
            + since.display_list_ms
            + since.svg_ms
            + since.snapshot_ms;
        (p.at.elapsed().as_secs_f64() * 1000.0 - claimed).max(0.0)
    });
    Some(std::sync::Arc::new(PageWork {
        thread: thread_name(),
        view,
        role: if chrome { "chrome" } else { "page" },
        url: url.map(brief).unwrap_or_default(),
        input: pending.map(|p| p.note),
        dispatch_ms,
        script_ms: d.script_ms.max(0.0),
        style_ms: (d.build_ms + d.svg_ms).max(0.0),
        layout_ms: (d.layout_ms + d.snapshot_ms).max(0.0),
        paint_ms: d.display_list_ms.max(0.0),
        elements_restyled: c.elements_restyled,
        boxes_laid_out: c.boxes_laid_out,
        display_items: c.display_items,
        layout_passes: c.layout_passes,
        style_builds: c.style_recalcs,
        full_rebuilds: c.full_builds,
    }))
}

/// The presenter's clock and stage totals before a draw; [`present_done`] takes the difference.
pub(crate) struct PresentStart {
    stages: FrameStageTotals,
}

pub(crate) fn present_start() -> Option<PresentStart> {
    enabled().then(|| PresentStart {
        stages: frame_stage_totals(),
    })
}

pub(crate) fn present_done(
    start: PresentStart,
    stats: rustkit_renderer::FrameStats,
) -> PresentWork {
    let d = frame_stage_totals().since(&start.stages);
    PresentWork {
        thread: thread_name(),
        composite_ms: d.acquire_ms.max(0.0),
        raster_ms: d.execute_ms.max(0.0),
        present_ms: d.present_ms.max(0.0),
        commands: stats.commands,
        culled: stats.culled,
        quads: stats.quads,
    }
}

fn round3(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

/// One frame's line (module docs). `page` is `None` for a redraw of a frame already shown.
#[allow(clippy::too_many_arguments)]
pub(crate) fn frame_line(
    t_ms: f64,
    interval_ms: f64,
    view: u64,
    nav: u64,
    generation: u64,
    new: bool,
    page: Option<&PageWork>,
    present: &PresentWork,
    input_to_present_ms: Option<f64>,
) -> String {
    let p = |f: fn(&PageWork) -> f64| page.map_or(0.0, f);
    let phases = [
        ("dispatch", p(|w| w.dispatch_ms)),
        ("script", p(|w| w.script_ms)),
        ("style", p(|w| w.style_ms)),
        ("layout", p(|w| w.layout_ms)),
        ("paint", p(|w| w.paint_ms)),
        ("composite", present.composite_ms),
        ("raster", present.raster_ms),
        ("present", present.present_ms),
    ];
    let frame_ms = round3(phases.iter().map(|(_, ms)| ms).sum());
    let mut phase_map = serde_json::Map::new();
    for (name, ms) in phases {
        phase_map.insert(name.to_string(), json!(round3(ms)));
    }
    let c = |f: fn(&PageWork) -> u64| page.map_or(0, f);
    let line = json!({
        "t_ms": round3(t_ms),
        "interval_ms": round3(interval_ms),
        "view": view,
        "role": page.map_or(Value::Null, |w| json!(w.role)),
        "url": page.map_or(Value::Null, |w| json!(w.url)),
        "nav": nav,
        "generation": generation,
        "new": new,
        "input": page.and_then(|w| w.input.as_ref()).map_or(Value::Null, |i| json!({
            "kind": i.kind, "dx": i.dx, "dy": i.dy, "phase": i.phase, "events": i.events,
        })),
        "input_to_present_ms": input_to_present_ms.map_or(Value::Null, |ms| json!(round3(ms))),
        "phases_ms": phase_map,
        "threads": {
            "page": page.map_or(Value::Null, |w| json!(w.thread)),
            "present": present.thread,
        },
        "counters": {
            "elements_restyled": c(|w| w.elements_restyled),
            "boxes_laid_out": c(|w| w.boxes_laid_out),
            "display_items": c(|w| w.display_items),
            "layout_passes": c(|w| w.layout_passes),
            "style_builds": c(|w| w.style_builds),
            "full_rebuilds": c(|w| w.full_rebuilds),
            "full_rebuild": c(|w| w.full_rebuilds) > 0,
        },
        "raster": { "commands": present.commands, "culled": present.culled, "quads": present.quads },
        "frame_ms": frame_ms,
        "over_16ms": frame_ms > LONG_FRAME_MS,
        "over_50ms": frame_ms > VERY_LONG_FRAME_MS,
    });
    line.to_string()
}

struct Sink {
    out: std::io::BufWriter<std::fs::File>,
    held: usize,
    flushed: Instant,
    written: u64,
    full: bool,
}

static SINK: Mutex<Option<Option<Sink>>> = Mutex::new(None);

/// `~/Library/Logs/hiwave` (or `HIWAVE_FRAME_LOG_DIR`) and the file's name for now.
fn file_path() -> Option<PathBuf> {
    let dir = match std::env::var_os("HIWAVE_FRAME_LOG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME")?).join("Library/Logs/hiwave"),
    };
    Some(dir.join(format!("frames-{}.jsonl", local_stamp())))
}

/// Local time as `YYYYMMDDTHHMMSS`, as the hand-test logs are named (seconds since the epoch
/// where there is no `localtime_r`).
#[cfg(not(unix))]
fn local_stamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .to_string()
}

#[cfg(unix)]
fn local_stamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as libc::time_t;
    // SAFETY: `localtime_r` writes only into `tm`, which outlives the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&now, &mut tm).is_null() };
    if !ok {
        return format!("{now}");
    }
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

fn open() -> Option<Sink> {
    let path = file_path()?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        Ok(file) => {
            tracing::info!(path = %path.display(), "Frame log: writing one line per presented frame");
            let mut sink = Sink {
                out: std::io::BufWriter::with_capacity(256 * 1024, file),
                held: 0,
                flushed: Instant::now(),
                written: 0,
                full: false,
            };
            let header = json!({
                "frame_log": 1,
                "pid": std::process::id(),
                "started_local": local_stamp(),
                "content_thread": crate::content_thread_enabled(),
                "long_frame_ms": LONG_FRAME_MS,
                "very_long_frame_ms": VERY_LONG_FRAME_MS,
            });
            let _ = writeln!(sink.out, "{header}");
            Some(sink)
        }
        Err(e) => {
            tracing::warn!(error = %e, "Frame log: could not open its file; no frames are logged");
            None
        }
    }
}

/// Write one line (buffered).
pub(crate) fn write_line(line: &str) {
    #[cfg(test)]
    if test_sink::take(line) {
        return;
    }
    let Ok(mut slot) = SINK.lock() else { return };
    let sink = slot.get_or_insert_with(open);
    let Some(sink) = sink.as_mut() else { return };
    if sink.full {
        return;
    }
    let bytes = line.len() as u64 + 1;
    if sink.written + bytes + 64 > MAX_FILE_BYTES {
        let _ = writeln!(sink.out, "{{\"truncated\":true}}");
        let _ = sink.out.flush();
        sink.full = true;
        return;
    }
    let _ = writeln!(sink.out, "{line}");
    sink.written += bytes;
    sink.held += 1;
    if sink.held >= FLUSH_LINES || sink.flushed.elapsed() >= FLUSH_EVERY {
        let _ = sink.out.flush();
        sink.held = 0;
        sink.flushed = Instant::now();
    }
}

/// Write the line for a frame the presenter drew.
#[allow(clippy::too_many_arguments)]
pub(crate) fn log_frame(
    interval_ms: f64,
    view: u64,
    nav: u64,
    generation: u64,
    new: bool,
    page: Option<&PageWork>,
    present: &PresentWork,
    input_to_present_ms: Option<f64>,
) {
    let line = frame_line(
        now_ms(),
        interval_ms,
        view,
        nav,
        generation,
        new,
        page,
        present,
        input_to_present_ms,
    );
    write_line(&line);
}

/// Tests: the log on or off for this thread, its lines kept in memory instead of a file.
#[cfg(test)]
pub(crate) fn capture_for_this_thread(on: bool) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    test_sink::install(on)
}

#[cfg(test)]
mod test_sink {
    use std::cell::RefCell;
    use std::rc::Rc;

    thread_local! {
        static SINK: RefCell<Option<(bool, Rc<RefCell<Vec<String>>>)>> = const { RefCell::new(None) };
    }

    pub(super) fn install(on: bool) -> Rc<RefCell<Vec<String>>> {
        let lines = Rc::new(RefCell::new(Vec::new()));
        SINK.with(|s| *s.borrow_mut() = Some((on, lines.clone())));
        lines
    }

    pub(super) fn forced() -> Option<bool> {
        SINK.with(|s| s.borrow().as_ref().map(|(on, _)| *on))
    }

    /// Whether a test sink on this thread took the line.
    pub(super) fn take(line: &str) -> bool {
        SINK.with(|s| match s.borrow().as_ref() {
            Some((_, lines)) => {
                lines.borrow_mut().push(line.to_string());
                true
            }
            None => false,
        })
    }
}
