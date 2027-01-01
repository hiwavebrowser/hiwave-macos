//! A splice builds what animates again with what was written, and leaves the rest of the page as it is. Each test runs
//! once with full builds, once with kept boxes, and once with every splice compared with a full build.
//! From hiwave-linux 87c621e5b.

use super::*;
use crate::script_net_tests::serve_routes;

const FIXTURE_HTML: &str =
    include_str!("../../../../docs/diagnostics/2026-12-30/dropdown-transition-splice/fixture.html");

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn load_page(html: &str) -> (Engine, EngineViewId, crate::script_net_tests::Server) {
    let server = serve_routes(vec![("/", "text/html", html.to_string())]);
    let config = EngineConfig {
        grid_frame_stamps: true,
        ..EngineConfig::default()
    };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine
        .create_headless_view(Bounds {
            x: 0,
            y: 0,
            width: 1024,
            height: 768,
        })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt().block_on(engine.load_url(view, url)).expect("load_url");
    (engine, view, server)
}

fn eval_str(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let raw = engine.execute_script(view, script).expect("execute_script");
    raw.strip_prefix("String(\"")
        .and_then(|s| s.strip_suffix("\")"))
        .unwrap_or(&raw)
        .to_string()
}

fn pump(engine: &mut Engine, view: EngineViewId, ms: u64) {
    rt().block_on(engine.pump_live(view, ms));
}

fn display_list_sig(engine: &Engine, view: EngineViewId) -> String {
    format!("{:?}", engine.views.get(&view).and_then(|v| v.display_list.as_ref()))
}

#[test]
fn dropdown_transition_fixture_splices_every_open_and_close_and_matches_reference() {
    fn run(mode: RetainedStyles) -> (String, String, usize, usize, usize) {
        set_retained_styles_for_test(Some(mode));
        let (mut engine, view, _server) = load_page(FIXTURE_HTML);
        // Settle initial load frame so `script_unlaid` is populated cleanly.
        pump(&mut engine, view, 17);

        let built_before = built_elements_for_test();
        let splices_before = splices_for_test().0;
        let mismatches_before = splice_mismatches_for_test();

        let reads = eval_str(
            &mut engine,
            view,
            "JSON.stringify(window.runDropdownWorkload(10).reads)",
        );
        // Also flush end-of-turn frame and verify final display list.
        pump(&mut engine, view, 17);

        let built_delta = built_elements_for_test() - built_before;
        let splices_delta = splices_for_test().0 - splices_before;
        let mismatches_delta = splice_mismatches_for_test() - mismatches_before;
        let dl = display_list_sig(&engine, view);
        set_retained_styles_for_test(None);
        (reads, dl, built_delta, splices_delta, mismatches_delta)
    }

    let (ref_reads, ref_dl, ref_built, _, _) = run(RetainedStyles::Off);
    let (opt_reads, opt_dl, opt_built, opt_splices, _) = run(RetainedStyles::Boxes);
    let (ver_reads, _ver_dl, _, ver_splices, ver_mismatches) = run(RetainedStyles::BoxesVerify);

    assert_eq!(
        opt_reads, ref_reads,
        "intermediate synchronous geometry reads must match reference full build"
    );
    assert_eq!(ver_reads, ref_reads);
    assert_eq!(
        opt_dl, ref_dl,
        "final rendered display list must match reference full build"
    );
    assert_eq!(
        ver_mismatches, 0,
        "boxes-verify must report 0 box-tree differences"
    );
    assert!(
        opt_splices >= 20,
        "all 20 dropdown open/close forced reads must splice (got {opt_splices}, last miss: {:?})",
        splices_for_test().1
    );
    assert!(
        ver_splices >= 20,
        "boxes-verify must exercise all 20 splices (got {ver_splices})"
    );
    // The grid is built in the full builds only.
    assert!(
        opt_built * 5 < ref_built,
        "elements built: {opt_built} with splices, {ref_built} without"
    );
}

#[test]
fn negative_control_animated_parent_rewraps_descendants_and_matches_reference() {
    fn run(mode: RetainedStyles) -> (String, String, usize) {
        set_retained_styles_for_test(Some(mode));
        let (mut engine, view, _server) = load_page(FIXTURE_HTML);
        pump(&mut engine, view, 17);
        let mismatches_before = splice_mismatches_for_test();

        let snap = r#"(function() {
            const p = document.getElementById('parent-control');
            const t = document.getElementById('control-text');
            const a = document.getElementById('after-control');
            return [
                Math.round(p.getBoundingClientRect().width),
                Math.round(t.getBoundingClientRect().height),
                Math.round(a.getBoundingClientRect().top)
            ];
        })()"#;

        let s0 = eval_str(&mut engine, view, &format!("JSON.stringify({snap})"));
        // Trigger width transition (320px -> 90px over 200ms linear) + immediate read at t=0.
        let s1 = eval_str(
            &mut engine,
            view,
            &format!(
                "document.getElementById('parent-control').classList.add('narrow'); JSON.stringify({snap})"
            ),
        );
        // Advance ~100ms (mid-transition): mutate an unrelated dropdown checkbox to force a splice
        // while `#parent-control` is mid-transition, and read `#parent-control` & `#after-control`!
        for _ in 0..6 {
            pump(&mut engine, view, 17);
        }
        let s2 = eval_str(
            &mut engine,
            view,
            &format!(
                "document.getElementById('navbar-dropdown-toggle').click(); JSON.stringify({snap})"
            ),
        );
        // Advance past 200ms so the transition finishes, then mutate unrelated node again and read!
        for _ in 0..10 {
            pump(&mut engine, view, 17);
        }
        let s3 = eval_str(
            &mut engine,
            view,
            &format!(
                "document.getElementById('navbar-dropdown-toggle').click(); JSON.stringify({snap})"
            ),
        );
        pump(&mut engine, view, 17);

        let mismatches = splice_mismatches_for_test() - mismatches_before;
        let dl = display_list_sig(&engine, view);
        set_retained_styles_for_test(None);
        (format!("{s0}|{s1}|{s2}|{s3}"), dl, mismatches)
    }

    let (ref_seq, ref_dl, _) = run(RetainedStyles::Off);
    let (opt_seq, opt_dl, _) = run(RetainedStyles::Boxes);
    let (ver_seq, _ver_dl, ver_mismatches) = run(RetainedStyles::BoxesVerify);

    // Sanity check that the negative control actually moved width, rewrapped text, and shifted #after-control.
    let parts: Vec<&str> = opt_seq.split('|').collect();
    assert_eq!(parts.len(), 4);
    assert_ne!(
        parts[0], parts[2],
        "negative control must change geometry mid-transition: {opt_seq}"
    );
    assert_ne!(
        parts[2], parts[3],
        "negative control must settle to narrow geometry after transition: {opt_seq}"
    );

    assert_eq!(
        opt_seq, ref_seq,
        "intermediate geometry reads for animated parent negative control must match reference"
    );
    assert_eq!(ver_seq, ref_seq);
    assert_eq!(
        opt_dl, ref_dl,
        "final display list for negative control must match reference"
    );
    assert_eq!(ver_mismatches, 0, "boxes-verify reported splice mismatch");
}

#[test]
fn running_transition_on_unrelated_node_advances_during_splice() {
    let html = r#"<!doctype html>
    <style>
      body { margin: 0; }
      #a { width: 40px; height: 40px; transform: translateX(0px); transition: transform 200ms linear; }
      #a.go { transform: translateX(100px); }
      #w { width: 10px; height: 10px; }
    </style>
    <div id="a"></div><div id="w"></div>"#;

    fn run(html: &str, mode: RetainedStyles) -> (String, usize, usize) {
        set_retained_styles_for_test(Some(mode));
        let (mut engine, view, _server) = load_page(html);
        pump(&mut engine, view, 17);
        let splices_before = splices_for_test().0;
        let mismatches_before = splice_mismatches_for_test();

        let t0 = eval_str(
            &mut engine,
            view,
            "document.getElementById('a').className = 'go'; getComputedStyle(document.getElementById('a')).transform",
        );
        for _ in 0..6 {
            pump(&mut engine, view, 17);
        }
        // Mutate unrelated `#w` and force layout: `#a` must still advance inside the splice.
        let t1 = eval_str(
            &mut engine,
            view,
            "var w = document.getElementById('w'); w.style.width = '50px'; w.offsetWidth + ':' + getComputedStyle(document.getElementById('a')).transform",
        );
        for _ in 0..10 {
            pump(&mut engine, view, 17);
        }
        let t2 = eval_str(
            &mut engine,
            view,
            "var w = document.getElementById('w'); w.style.width = '60px'; w.offsetWidth + ':' + getComputedStyle(document.getElementById('a')).transform",
        );

        let splices = splices_for_test().0 - splices_before;
        let mismatches = splice_mismatches_for_test() - mismatches_before;
        set_retained_styles_for_test(None);
        (format!("{t0}|{t1}|{t2}"), splices, mismatches)
    }

    let (ref_out, _, _) = run(html, RetainedStyles::Off);
    let (opt_out, opt_splices, _) = run(html, RetainedStyles::Boxes);
    let (ver_out, _, ver_mismatches) = run(html, RetainedStyles::BoxesVerify);

    assert_eq!(opt_out, ref_out);
    assert_eq!(ver_out, ref_out);
    assert_eq!(ver_mismatches, 0);
    assert!(opt_splices >= 2, "expected splices while unrelated node transitioned (got {opt_splices})");
}

#[test]
fn ancestor_display_none_hiding_transitioning_descendant_cancels_identically() {
    let html = r#"<!doctype html>
    <style>
      body { margin: 0; }
      #a { width: 40px; height: 40px; opacity: 1; transition: opacity 200ms linear; }
      #a.fade { opacity: 0; }
      #wrap.hide { display: none; }
    </style>
    <div id="wrap"><div id="a"></div></div>
    <div id="after">after</div>"#;

    fn run(html: &str, mode: RetainedStyles) -> (String, String, usize) {
        set_retained_styles_for_test(Some(mode));
        let (mut engine, view, _server) = load_page(html);
        pump(&mut engine, view, 17);
        let mismatches_before = splice_mismatches_for_test();

        let _ = eval_str(
            &mut engine,
            view,
            "window.__cancels = 0; document.getElementById('a').addEventListener('transitioncancel', () => window.__cancels++); \
             document.getElementById('a').className = 'fade'; document.getElementById('a').offsetHeight;",
        );
        pump(&mut engine, view, 17);
        pump(&mut engine, view, 17);
        // Hide ancestor `#wrap`: no build reaches `#a` any more, and its transition is cancelled.
        let hidden_top = eval_str(
            &mut engine,
            view,
            "document.getElementById('wrap').className = 'hide'; String(Math.round(document.getElementById('after').getBoundingClientRect().top))",
        );
        pump(&mut engine, view, 17);
        // Show `#wrap` again: `#a` should NOT resume its old cancelled transition!
        let shown_op = eval_str(
            &mut engine,
            view,
            "document.getElementById('wrap').className = ''; document.getElementById('a').offsetHeight; \
             getComputedStyle(document.getElementById('a')).opacity + ':' + window.__cancels",
        );
        pump(&mut engine, view, 17);

        let mismatches = splice_mismatches_for_test() - mismatches_before;
        let dl = display_list_sig(&engine, view);
        set_retained_styles_for_test(None);
        (format!("{hidden_top}|{shown_op}"), dl, mismatches)
    }

    let (ref_out, ref_dl, _) = run(html, RetainedStyles::Off);
    let (opt_out, opt_dl, _) = run(html, RetainedStyles::Boxes);
    let (ver_out, _, ver_mismatches) = run(html, RetainedStyles::BoxesVerify);

    assert_eq!(opt_out, ref_out);
    assert_eq!(ver_out, ref_out);
    assert_eq!(opt_dl, ref_dl);
    assert_eq!(ver_mismatches, 0);
}

#[test]
fn pseudo_element_transition_splices_and_handles_removal() {
    let html = r#"<!doctype html>
    <style>
      body { margin: 0; }
      #p::before { content: "hi"; display: block; width: 20px; height: 20px; opacity: 1; transition: opacity 200ms linear; }
      #p.fade::before { opacity: 0; }
      #p.gone::before { content: none; }
      #w { width: 10px; height: 10px; }
    </style>
    <div id="p"></div><div id="w"></div>"#;

    fn run(html: &str, mode: RetainedStyles) -> (String, String, usize) {
        set_retained_styles_for_test(Some(mode));
        let (mut engine, view, _server) = load_page(html);
        pump(&mut engine, view, 17);
        let mismatches_before = splice_mismatches_for_test();

        let _ = eval_str(
            &mut engine,
            view,
            "document.getElementById('p').className = 'fade'; document.getElementById('p').offsetHeight;",
        );
        for _ in 0..4 {
            pump(&mut engine, view, 17);
        }
        let mid = eval_str(
            &mut engine,
            view,
            "document.getElementById('w').style.width = '30px'; document.getElementById('w').offsetWidth + ':' + getComputedStyle(document.getElementById('p'), '::before').opacity",
        );
        // Remove the pseudo-element mid-transition (`content: none`).
        let gone = eval_str(
            &mut engine,
            view,
            "document.getElementById('p').className = 'gone'; String(Math.round(document.getElementById('w').getBoundingClientRect().top))",
        );
        pump(&mut engine, view, 17);

        let mismatches = splice_mismatches_for_test() - mismatches_before;
        let dl = display_list_sig(&engine, view);
        set_retained_styles_for_test(None);
        (format!("{mid}|{gone}"), dl, mismatches)
    }

    let (ref_out, ref_dl, _) = run(html, RetainedStyles::Off);
    let (opt_out, opt_dl, _) = run(html, RetainedStyles::Boxes);
    let (ver_out, _, ver_mismatches) = run(html, RetainedStyles::BoxesVerify);

    assert_eq!(opt_out, ref_out);
    assert_eq!(ver_out, ref_out);
    assert_eq!(opt_dl, ref_dl);
    assert_eq!(ver_mismatches, 0);
}

#[test]
fn keyframes_animation_and_script_cancel_match_reference() {
    let html = r#"<!doctype html>
    <style>
      body { margin: 0; }
      @keyframes grow { from { width: 20px; } to { width: 120px; } }
      #a { width: 20px; height: 20px; }
      #a.go { animation: grow 200ms linear forwards; }
      #w { width: 10px; height: 10px; }
    </style>
    <div id="a"></div><div id="w"></div>"#;

    fn run(html: &str, mode: RetainedStyles) -> (String, String, usize) {
        set_retained_styles_for_test(Some(mode));
        let (mut engine, view, _server) = load_page(html);
        pump(&mut engine, view, 17);
        let mismatches_before = splice_mismatches_for_test();

        let s0 = eval_str(
            &mut engine,
            view,
            "document.getElementById('a').className = 'go'; String(Math.round(document.getElementById('a').getBoundingClientRect().width))",
        );
        for _ in 0..5 {
            pump(&mut engine, view, 17);
        }
        let s1 = eval_str(
            &mut engine,
            view,
            "document.getElementById('w').style.width = '40px'; document.getElementById('w').offsetWidth + ':' + Math.round(document.getElementById('a').getBoundingClientRect().width)",
        );
        // Cancel the CSS animation by script.
        let s2 = eval_str(
            &mut engine,
            view,
            "document.getElementById('a').getAnimations().forEach(a => a.cancel()); \
             document.getElementById('w').style.width = '50px'; \
             document.getElementById('w').offsetWidth + ':' + Math.round(document.getElementById('a').getBoundingClientRect().width)",
        );
        pump(&mut engine, view, 17);

        let mismatches = splice_mismatches_for_test() - mismatches_before;
        let dl = display_list_sig(&engine, view);
        set_retained_styles_for_test(None);
        (format!("{s0}|{s1}|{s2}"), dl, mismatches)
    }

    let (ref_out, ref_dl, _) = run(html, RetainedStyles::Off);
    let (opt_out, opt_dl, _) = run(html, RetainedStyles::Boxes);
    let (ver_out, _, ver_mismatches) = run(html, RetainedStyles::BoxesVerify);

    assert_eq!(opt_out, ref_out);
    assert_eq!(ver_out, ref_out);
    assert_eq!(opt_dl, ref_dl);
    assert_eq!(ver_mismatches, 0);
}
