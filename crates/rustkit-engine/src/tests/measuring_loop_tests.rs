//! What a page's text measuring costs: a script sets the text and two dozen styles of an element, reads its width, and
//! does so again for the next piece of text, many times in one task. The page has a rule about all of it, with an open
//! `:has()`. Counts of elements built, not times: they must not grow with the page.

use super::*;
use crate::restyle_plan::{built_elements_for_test, set_retained_styles_for_test, splices_for_test, RetainedStyles, HOLD_SCRIPT_FLUSH};

const STYLES: &str = "var P = {color: 'rgb(1,2,3)', fill: 'rgb(1,2,3)', fontSize: '12px', fontFamily: 'monospace', fontWeight: '400', fontStyle: 'normal',
    fontVariant: 'normal', lineHeight: 'normal', letterSpacing: 'normal', whiteSpace: 'pre', textAlign: 'left', textDecoration: 'none', textShadow: 'none',
    textTransform: 'none', background: 'rgba(8,8,8,0.75)', opacity: '1', padding: '0px', margin: '0px', borderRadius: '0px', outline: 'none', display: 'inline-block',
    wordSpacing: '0px', textIndent: '0px', cursor: 'auto'};
    function dress(e, i) { for (var k in P) e.style[k] = P[k]; e.style.letterSpacing = (i % 3) + 'px'; }
    function text(i) { return 'word ' + 'abcdefghij'.slice(0, 1 + i % 10); }
    function stays(e, n) { var w = 0; for (var i = 0; i < n; i++) { e.textContent = text(i); dress(e, i); w += e.offsetWidth; } return w; }";

/// `rows` rows beside what the script measures.
fn page(rows: usize) -> String {
    let row = |i| format!("<div class=row><span>row {i}</span><b>b</b></div><svg width=8 height=8><path d='M0 0h8v8z'/></svg>");
    let list: String = (0..rows).map(row).collect();
    format!(
        "<!doctype html><style>body{{margin:0;font:12px monospace}}.row{{height:10px}}path{{fill:red}}#player{{position:relative;height:200px}}
         #window{{position:absolute;left:10px;top:10px}}#fixed{{position:absolute;left:10px;top:60px;width:300px;height:40px;overflow:hidden}}
         #out{{position:absolute;left:0;top:120px}}:has(>[role=dialog]:not([aria-hidden=true]) .host) [dialog]:not(:has(.host)){{max-width:300px}}</style>
         <div id=player><div id=window><span><span id=flow>x</span></span></div><div id=fixed><span id=boxed>x</span></div><span id=out>x</span></div>
         <div>{list}</div><script>{STYLES}</script>"
    )
}

/// The element, and a write to it after the last read, which the frame has to build.
const FORMS: [(&str, &str); 5] = [
    ("flow", ""),
    ("boxed", ""),
    ("out", ""),
    ("flow", "e.style.color = 'rgb(' + n + ', 9, 9)'"),
    ("flow", "e.textContent = 'last ' + n"),
];

const READS: usize = 9;

/// For each of [`FORMS`], with `rows` rows: the sum the script read, the elements built for its reads and for the frame.
fn measured(mode: RetainedStyles, rows: usize) -> Vec<(String, usize, usize)> {
    set_retained_styles_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, &page(rows)).expect("load");
    let mut out = Vec::new();
    for (id, last) in FORMS {
        // The first read of a page has no kept tree yet.
        for reads in [1, READS] {
            HOLD_SCRIPT_FLUSH.with(|h| h.set(true));
            let (built, spliced) = (built_elements_for_test(), splices_for_test().0);
            let script = format!("(function (n) {{ var e = document.getElementById('{id}'), w = stays(e, n); {last}; return w; }})({reads})");
            let sum = engine.execute_script(view, &script).expect("script");
            let (read, parts) = (built_elements_for_test(), splices_for_test().0);
            HOLD_SCRIPT_FLUSH.with(|h| h.set(false));
            engine.flush_script_dom_writes(view, None).expect("flush");
            if reads == READS {
                let whole = mode == RetainedStyles::Off;
                assert_eq!(parts - spliced, if whole { 0 } else { READS }, "{id}, {rows} rows: {}", splices_for_test().1);
                out.push((sum, read - built, built_elements_for_test() - read));
            }
        }
    }
    set_retained_styles_for_test(None);
    out
}

#[test]
fn a_measured_element_is_built_alone_however_large_the_page_is() {
    let (small, large) = (measured(RetainedStyles::Boxes, 20), measured(RetainedStyles::Boxes, 200));
    assert_eq!(small, large, "the work grows with the page");
    for ((_, reads, frame), (id, last)) in large.iter().zip(FORMS) {
        assert!(*reads <= 7 * READS && *frame <= 7, "#{id} {last}: {reads} elements for {READS} reads, {frame} for the frame");
    }
    let whole = measured(RetainedStyles::Off, 20);
    for ((sum, ..), (kept, ..)) in whole.iter().zip(&small) {
        assert_eq!(sum, kept, "the widths read");
    }
    assert!(whole.iter().all(|(_, reads, _)| *reads >= 60 * READS), "without kept boxes each read builds the page: {whole:?}");
}

/// A hidden page lets its second box tree go after each task, and keeps one again once it is shown.
#[test]
fn a_hidden_page_keeps_no_second_tree() {
    set_retained_styles_for_test(Some(RetainedStyles::Boxes));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, &page(20)).expect("load");
    let kept = |engine: &Engine| {
        let lay = &engine.views[&view].lay;
        lay.script_unlaid.borrow().is_some() || lay.laid.borrow().is_some()
    };
    let read = |engine: &mut Engine, text: &str| {
        let script = format!("document.getElementById('out').textContent = '{text}'; document.getElementById('out').offsetWidth");
        engine.execute_script(view, &script).expect("script")
    };
    let wide = read(&mut engine, "four");
    assert!(kept(&engine));
    engine.set_page_hidden(view, true);
    assert!(!kept(&engine), "let go when the page is hidden");
    let narrow = read(&mut engine, "xy");
    assert_ne!(wide, narrow);
    assert_eq!(read(&mut engine, "four"), wide);
    assert!(!kept(&engine), "and after what it does while it is hidden");
    engine.set_page_hidden(view, false);
    read(&mut engine, "xy");
    assert!(kept(&engine));
    let before = splices_for_test().0;
    assert_eq!(read(&mut engine, "four"), wide);
    assert!(splices_for_test().0 > before, "{}", splices_for_test().1);
    set_retained_styles_for_test(None);
}
