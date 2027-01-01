//! What a page's text measuring costs: a script sets the text and two dozen styles of an element, reads its width, and
//! does so again for the next piece of text, many times in one task. Counts of work, not times.

use super::*;
use crate::restyle_plan::{built_elements_for_test, cascades_for_test, set_retained_styles_for_test, splices_for_test, RetainedStyles, HOLD_SCRIPT_FLUSH};
use crate::work_counters::{force_on_for_this_thread, work_counters};

const STYLES: &str = "var P = {color: 'rgb(1,2,3)', fill: 'rgb(1,2,3)', fontSize: '12px', fontFamily: 'monospace', fontWeight: '400', fontStyle: 'normal',
    fontVariant: 'normal', lineHeight: 'normal', letterSpacing: 'normal', whiteSpace: 'pre', textAlign: 'left', textDecoration: 'none', textShadow: 'none',
    textTransform: 'none', background: 'rgba(8,8,8,0.75)', opacity: '1', padding: '0px', margin: '0px', borderRadius: '0px', outline: 'none', display: 'inline-block',
    wordSpacing: '0px', textIndent: '0px', cursor: 'auto'};
    function dress(e, i) { for (var k in P) e.style[k] = P[k]; e.style.letterSpacing = (i % 3) + 'px'; }
    function text(i) { return 'word ' + 'abcdefghij'.slice(0, 1 + i % 10); }
    function stays(e, n) { var w = 0; for (var i = 0; i < n; i++) { e.textContent = text(i); dress(e, i); w += e.offsetWidth; } return w; }
    function comes(n, css) { var w = 0; for (var i = 0; i < n; i++) { var e = document.createElement('div'); e.textContent = text(i); document.body.appendChild(e);
        dress(e, i); e.style.cssText += css; w += e.offsetWidth; e.remove(); } return w; }";

fn page(rows: usize, rule: bool, animated: bool) -> String {
    let mut list = String::new();
    for i in 0..rows {
        list.push_str(&format!("<div class=row><span>row {i}</span><b>b</b></div>"));
        if i % 10 == 0 {
            list.push_str("<svg width=8 height=8><path d='M0 0h8v8z'/></svg>");
        }
    }
    let rule = if rule { ":has(>[role=dialog]:not([aria-hidden=true]) .host) [dialog]:not(:has(.host)){max-width:300px}" } else { "" };
    let moving = if animated { "<i id=moving></i>" } else { "" };
    format!(
        "<!doctype html><html><head><style>body{{margin:0;font:12px monospace}}.row{{height:10px}}path{{fill:red}}
         #player{{position:relative;height:200px}}#window{{position:absolute;left:10px;top:10px}}#fixed{{position:absolute;left:10px;top:60px;width:300px;height:40px;overflow:hidden}}
         #out{{position:absolute;left:0;top:120px}}@keyframes fade{{to{{opacity:0.5}}}}#moving{{position:absolute;right:0;top:0;width:9px;height:9px;background:red;animation:fade 1s linear infinite alternate}}{rule}</style></head><body><div id=player><div id=window><span><span id=flow>x</span></span></div>
         <div id=fixed><span id=boxed>x</span></div><span id=out>x</span>{moving}</div><div id=list>{list}</div><script>{STYLES}</script></body></html>"
    )
}

const FORMS: [(&str, &str); 9] = [
    ("stays, in the flow of a window", "stays(document.getElementById('flow'), N)"),
    ("stays, in a box of fixed size", "stays(document.getElementById('boxed'), N)"),
    ("stays, out of the flow", "stays(document.getElementById('out'), N)"),
    ("stays, in the flow, and a style after the last read", "(function () { var w = stays(document.getElementById('flow'), N); document.getElementById('flow').style.color = 'rgb(' + N + ',9,9)'; return w; })()"),
    ("stays, in the flow, and a text after the last read", "(function () { var w = stays(document.getElementById('flow'), N); document.getElementById('flow').textContent = 'last ' + N; return w; })()"),
    ("stays, in the flow, and a child after the last read", "(function () { var w = stays(document.getElementById('flow'), N), e = document.createElement('span'); e.textContent = 'last ' + N; document.getElementById('flow').appendChild(e); return w; })()"),
    ("comes and goes under body, in the flow", "comes(N, '')"),
    ("comes and goes under body, absolute", "comes(N, ';position:absolute;visibility:hidden')"),
    ("comes and goes under body, fixed", "comes(N, ';position:fixed;left:0;top:0;visibility:hidden')"),
];

fn counts() -> [u64; 6] {
    let w = work_counters().expect("on");
    [
        w.style_recalcs,
        splices_for_test().0 as u64,
        built_elements_for_test() as u64,
        cascades_for_test() as u64,
        w.boxes_laid_out,
        SVG_PAINT_COMPUTES.with(std::cell::Cell::get) as u64,
    ]
}

fn table(mode: RetainedStyles) -> String {
    set_retained_styles_for_test(Some(mode));
    force_on_for_this_thread(true);
    let mut out = format!("TABLE {mode:?}: builds, spliced, elements built, cascades, boxes laid out, svg paints\n");
    for (rule, animated) in [(true, false), (true, true)] {
        for rows in [100, 400] {
            let mut engine = Engine::new(EngineConfig::default()).expect("engine");
            let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
            engine.load_html(view, &page(rows, rule, animated)).expect("load");
            for (name, form) in FORMS {
                for n in [1, 1, 9, 55] {
                    HOLD_SCRIPT_FLUSH.with(|h| h.set(true));
                    let before = counts();
                    let answer = engine.execute_script(view, &form.replace('N', &n.to_string())).expect("script");
                    let read = counts();
                    HOLD_SCRIPT_FLUSH.with(|h| h.set(false));
                    engine.flush_script_dom_writes(view, None).expect("flush");
                    let after = counts();
                    let diff = |a: [u64; 6], b: [u64; 6]| (0..6).map(|i| (b[i] - a[i]).to_string()).collect::<Vec<_>>().join(" ");
                    out.push_str(&format!(
                        "TABLE rule={rule} animated={animated} rows={rows} n={n} {name}: reads [{}] frame [{}] answer {answer} miss {}\n",
                        diff(before, read), diff(read, after), splices_for_test().1
                    ));
                }
            }
        }
    }
    force_on_for_this_thread(false);
    set_retained_styles_for_test(None);
    out
}

#[test]
fn whole_builds_are_counted() {
    panic!("{}", table(RetainedStyles::Off));
}

#[test]
fn kept_boxes_are_counted() {
    panic!("{}", table(RetainedStyles::Boxes));
}
