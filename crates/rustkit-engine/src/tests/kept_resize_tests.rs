//! A read after nothing but size writes of one box lays out that box alone, with the rest of the kept tree as it was.

use super::*;
use crate::restyle_plan::{set_retained_styles_for_test, RetainedStyles};

struct Page {
    engine: Engine,
    view: EngineViewId,
}

impl Page {
    fn new(mode: RetainedStyles, css: &str) -> Page {
        set_retained_styles_for_test(Some(mode));
        let html = format!(
            "<!doctype html><style>body{{margin:0;font:10px/10px monospace}}#t{{height:25px}}{css}</style><body>\
             <div id=w><div id=t><b>t</b></div></div><p id=n>next</p><main>{}</main></body>",
            "<span>rest </span>".repeat(1100)
        );
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        engine.load_html(view, &html).expect("load");
        let mut page = Page { engine, view };
        page.run("window.T = document.getElementById('t'); window.ask = function () { return ['w', 't', 'n'].map(function (i) { \
                  var r = document.getElementById(i).getBoundingClientRect(); return [r.x, r.y, r.width, r.height].join(); }).join(' ') + ' ' \
                  + getComputedStyle(T).width + ' ' + document.documentElement.scrollHeight; };");
        page
    }

    fn run(&mut self, script: &str) -> String {
        self.engine.execute_script(self.view, script).expect("script")
    }

    fn resizes(&self) -> u64 {
        self.engine.views[&self.view].lay.block_resizes.get()
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        set_retained_styles_for_test(None);
    }
}

/// Frame after frame, as a loop that fits an element does: a few elements built and a few boxes laid out each time.
#[test]
fn a_loop_of_widths_lays_out_one_box_each_time() {
    let mut page = Page::new(RetainedStyles::Boxes, "");
    page.run("T.style.width = '90px'; T.offsetWidth");
    for px in 100..130 {
        let (resizes, built) = (page.resizes(), built_elements_for_test());
        let visits = rustkit_layout::incremental::layout_visits();
        let got = page.run(&format!("T.style.width = '{px}px'; String(T.offsetWidth)"));
        assert_eq!(got, format!("String(\"{px}\")"));
        assert_eq!(page.resizes(), resizes + 1, "{px}");
        let (built, visits) = (built_elements_for_test() - built, rustkit_layout::incremental::layout_visits() - visits);
        assert!(built < 10 && visits < 10, "{px}: built {built} elements, laid out {visits} boxes");
    }
}

/// What script reads is the same with and without kept trees, whatever the size writes stand beside.
#[test]
fn sizes_read_the_same_with_kept_trees() {
    let turns = [
        "T.style.width = '90px'",
        "T.style.width = '100px'",
        "T.style.width = '110px'; T.offsetWidth; T.style.width = '120px'",
        "T.style.height = '40px'",
        "T.style.height = '40px'; T.style.width = '130px'",
        "T.style.width = '140px'; T.style.paddingLeft = '5px'",
        "T.style.width = '150px'; T.firstChild.textContent = 'some more text'",
        "T.style.width = '20px'",
        "T.style.width = '50%'",
        "T.parentNode.style.width = '300px'",
        "T.style.width = '40%'; T.parentNode.style.width = '200px'",
        "T.style.width = ''",
        "T.style.width = '160px'; T.className = 'big'",
        "T.style.width = '170px'",
        "T.style.display = 'none'",
        "T.style.width = '180px'",
        "T.style.display = ''; T.style.width = '190px'",
        "T.style.width = '200px'",
    ];
    for css in [
        "",
        "#t{min-width:95px;max-width:145px}",
        "[style*='100']{margin-top:9px}",
        "#w:has([style*='110']){padding-top:7px}",
        "#w{container-type:inline-size}@container (max-width:250px){#t{height:12px}}",
        "#w{display:flex}",
        ".big{width:60px!important}",
    ] {
        for between in ["", "ask(); "] {
            let mut read = |mode| {
                let mut page = Page::new(mode, css);
                turns.iter().map(|write| page.run(&format!("{between}{write}; ask()"))).collect::<Vec<_>>()
            };
            let (off, kept) = (read(RetainedStyles::Off), read(RetainedStyles::Boxes));
            for (at, write) in turns.iter().enumerate() {
                assert_eq!(kept[at], off[at], "{css} {between}{write}");
            }
        }
    }
}
