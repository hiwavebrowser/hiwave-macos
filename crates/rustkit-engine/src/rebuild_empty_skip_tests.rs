//! REBUILD-EMPTY-SKIP: a relayout that script writes alone asked for, whose dirty set is empty (a
//! `data-*` write no selector reads), builds nothing and keeps the last layout, with
//! `RUSTKIT_INCREMENTAL_LAYOUT` off (the default). Run by the engine unit suite
//! (`cargo test -p rustkit-engine --lib rebuild_empty_skip_tests`).
use super::*;
use crate::incremental_layout::{set_mode_for_test, Mode};

struct ModeGuard;
impl ModeGuard {
    fn set(mode: Mode) -> Self {
        set_mode_for_test(Some(mode));
        ModeGuard
    }
}
impl Drop for ModeGuard {
    fn drop(&mut self) {
        set_mode_for_test(None);
    }
}

const HTML: &str = "<html><head><style>p{margin:0 0 8px} .on{color:red}</style></head><body><div><p id=t>one</p><p>two</p></div></body></html>";

/// Load `HTML`, run `script`, and return (builds the script's relayout ran, relayouts skipped, whether the
/// published layout is the same allocation as before, frame generation moved).
fn run(mode: Mode, script: &str) -> (u32, u32, bool, bool) {
    run_page(mode, HTML, script)
}

fn run_page(mode: Mode, html: &str, script: &str) -> (u32, u32, bool, bool) {
    let _mode = ModeGuard::set(mode);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, html).expect("load_html");
    let (builds, tree, frame) = {
        let v = engine.views.get(&view).expect("view");
        (v.lay.layout_builds.get(), v.layout.clone().expect("laid out"), v.frame_generation)
    };
    engine.execute_script(view, script).expect("script");
    let v = engine.views.get(&view).expect("view");
    (
        v.lay.layout_builds.get() - builds,
        v.lay.empty_skips.get(),
        Rc::ptr_eq(&tree, v.layout.as_ref().expect("laid out")),
        v.frame_generation != frame,
    )
}

/// A `data-*` write nothing reads: no build, the same layout, no new frame.
#[test]
fn a_write_nothing_reads_builds_nothing_with_the_flag_off() {
    let (builds, skips, same, frame) =
        run(Mode::Off, "document.getElementById('t').setAttribute('data-tick', '1');");
    assert_eq!((builds, skips, same, frame), (0, 1, true, false));
}

/// A write that restyles (a class a rule reads) or changes text is built as before.
#[test]
fn a_write_that_restyles_or_changes_text_still_builds() {
    let (builds, skips, _, frame) = run(Mode::Off, "document.getElementById('t').className = 'on';");
    assert!(builds >= 1 && skips == 0 && frame, "class: builds={builds} skips={skips} frame={frame}");
    let (builds, skips, _, frame) = run(Mode::Off, "document.getElementById('t').firstChild.data = 'changed';");
    assert!(builds >= 1 && skips == 0 && frame, "text: builds={builds} skips={skips} frame={frame}");
}

/// A resize builds (its own cause), and the write after it keeps that layout, not the one before: the kept
/// layout is the resized one.
#[test]
fn a_write_nothing_reads_after_a_resize_keeps_the_resized_layout() {
    let _mode = ModeGuard::set(Mode::Off);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, HTML).expect("load_html");
    engine.resize_view(view, Bounds { x: 0, y: 0, width: 500, height: 300 }).expect("resize");
    let skips = engine.views.get(&view).expect("view").lay.empty_skips.get();
    engine
        .execute_script(view, "document.getElementById('t').setAttribute('data-tick', '1');")
        .expect("script");
    let v = engine.views.get(&view).expect("view");
    assert_eq!(v.lay.empty_skips.get(), skips + 1);
    assert_eq!(v.laid_with.as_ref().map(|w| w.size), Some((500, 300)));
}

/// A custom element defined after the layout changes `:defined`, which no record in the mutation log shows:
/// the define marks the page with no record, so the relayout is built, not skipped (the layout it paints has
/// the `x-a:not(:defined)` rule off).
#[test]
fn a_custom_element_define_is_built_not_skipped() {
    let _mode = ModeGuard::set(Mode::Off);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine
        .load_html(
            view,
            "<html><head><style>x-a{display:block;width:70px;height:10px} x-a:not(:defined){display:none}</style></head><body><x-a id=x></x-a><p>t</p></body></html>",
        )
        .expect("load_html");
    let (builds, skips) = {
        let lay = &engine.views.get(&view).expect("view").lay;
        (lay.layout_builds.get(), lay.empty_skips.get())
    };
    engine
        .execute_script(view, "customElements.define('x-a', class extends HTMLElement {});")
        .expect("script");
    let lay = &engine.views.get(&view).expect("view").lay;
    assert_eq!(lay.empty_skips.get(), skips, "the define was skipped");
    assert!(lay.layout_builds.get() > builds, "the define was not built");
}

/// A skipped relayout does not carry stale geometry into a later size change: the resize builds, and the
/// layout is the new size's.
#[test]
fn a_size_change_after_a_skipped_write_builds() {
    let _mode = ModeGuard::set(Mode::Off);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, HTML).expect("load_html");
    engine
        .execute_script(view, "document.getElementById('t').setAttribute('data-tick', '1');")
        .expect("script");
    let (builds, skips) = {
        let lay = &engine.views.get(&view).expect("view").lay;
        (lay.layout_builds.get(), lay.empty_skips.get())
    };
    assert_eq!(skips, 1, "the write was skipped");
    engine.resize_view(view, Bounds { x: 0, y: 0, width: 250, height: 300 }).expect("resize");
    let v = engine.views.get(&view).expect("view");
    assert!(v.lay.layout_builds.get() > builds, "the resize was not built");
    assert_eq!(v.lay.empty_skips.get(), skips, "the resize was skipped");
    assert_eq!(v.laid_with.as_ref().map(|w| w.size), Some((250, 300)));
    let root = v.layout.as_ref().expect("laid out");
    assert!(root.dimensions.content.width <= 250.5, "laid out at the old width: {}", root.dimensions.content.width);
}

const PAINT_HTML: &str = "<html><head><style>p{margin:0} #s{width:200px;height:100px;overflow:auto} #s div{height:600px}</style></head><body><div id=s><div>tall</div></div><canvas id=c width=50 height=50></canvas><p id=t>one</p></body></html>";

/// R1 on #1669, blocker 1: an element scroll in the same task as an unread write is still painted (develop
/// builds and so draws a new frame; the skip must not lose it).
#[test]
fn an_element_scroll_with_an_unread_write_still_paints_a_frame() {
    let (_, skips, _, frame) = run_page(
        Mode::Off,
        PAINT_HTML,
        "document.getElementById('s').scrollTop = 40; document.getElementById('t').setAttribute('data-tick', '1');",
    );
    assert!(skips == 0 && frame, "skips={skips} new frame={frame}");
}

/// R1 on #1669, blocker 1: canvas pixels drawn in the same task as an unread write are painted.
#[test]
fn a_canvas_draw_with_an_unread_write_still_paints_a_frame() {
    let (_, skips, _, frame) = run_page(
        Mode::Off,
        PAINT_HTML,
        "document.getElementById('c').getContext('2d').fillRect(0, 0, 20, 20);          document.getElementById('t').setAttribute('data-tick', '1');",
    );
    assert!(skips == 0 && frame, "skips={skips} new frame={frame}");
}
