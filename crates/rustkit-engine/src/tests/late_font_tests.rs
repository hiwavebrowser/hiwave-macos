//! LATE-FONTS: which web fonts a page fetches after its load, against Chrome 148
//! (`tools/parity_oracle/late_fonts_log.mjs`), and what looking for them costs.

use super::*;
use crate::script_net_tests::{serve_byte_routes, Server};

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");
const CASES: &str = include_str!("../../../../tools/parity_oracle/late_fonts_cases.json");

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    server: Server,
}

impl Page {
    fn open(html: &str) -> Self {
        let font = |path| (path, "font/ttf", AHEM.to_vec());
        let server = serve_byte_routes(vec![
            ("/", "text/html", html.as_bytes().to_vec()),
            font("/a.ttf"),
            ("/nofont.ttf", "text/html", b"<!doctype html><p>No such page".to_vec()),
            font("/latin.ttf"),
            font("/accents.ttf"),
            font("/greek.ttf"),
            font("/regular.ttf"),
            font("/bold.ttf"),
            ("/var.ttf", "font/ttf", include_bytes!("../../../rustkit-text/tests/fixtures/VarProbe.ttf").to_vec()),
        ]);
        // As the app runs: no load waits for a font.
        let config = EngineConfig { post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 600, height: 200 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load");
        let mut page = Page { engine, view, rt, server };
        page.turns();
        page
    }

    fn turns(&mut self) {
        for _ in 0..40 {
            self.rt.block_on(self.engine.pump_live(self.view, 16));
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }

    /// A step: script, or keys typed.
    fn run(&mut self, step: &str) {
        match step.strip_prefix("TYPE ") {
            Some(keys) => assert!(self.engine.insert_text(self.view, keys)),
            None => drop(self.engine.execute_script(self.view, step).expect("script")),
        }
        self.turns();
    }

    fn read(&mut self, expression: &str) -> String {
        let value = self.engine.execute_script(self.view, &format!("String({expression})")).expect("read");
        value.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
    }

    /// The ids drawn in Ahem, and the font requests so far.
    fn state(&mut self) -> (String, Vec<String>) {
        let ahem = self.read(
            "Array.from(document.querySelectorAll('span[id]')).filter(function (n) { \
             return n.offsetWidth === 20 * n.textContent.length; }).map(function (n) { return n.id; }).join()",
        );
        let log = self.server.requests.lock().unwrap();
        let mut asked: Vec<String> = log.iter().map(|r| r.path.clone()).filter(|p| p.ends_with(".ttf")).collect();
        asked.sort();
        (ahem, asked)
    }

    fn looks(&self) -> u32 {
        self.engine.views[&self.view].late_fonts.looks
    }
}

/// Where the engine still fetches a font Chrome does not; what is drawn is the same.
const FETCHES_MORE: [&str; 4] = [
    // The load goes by the characters the document holds, in a box or not, and takes every family
    // declared: a canvas may name it.
    "a family a script names",
    "hidden text asks for nothing until it shows",
    "text hidden from the start asks for nothing",
    // Whether an installed font has the text is not asked.
    "a family after one that has the text",
];

/// Where Chrome fetches a font the engine does not: such text has no box of its own.
const FETCHES_LESS: [&str; 1] = ["text in an inline svg"];

#[test]
fn fonts_needed_after_the_load_are_fetched_as_chrome_does() {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(AHEM);
    let recorded: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let mut wrong = Vec::new();
    for case in recorded["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let fill = |text: &serde_json::Value| text.as_str().unwrap().replace("AHEM", &data);
        let mut page = Page::open(&fill(&case["html"]));
        let steps = case["steps"].as_array().unwrap();
        for (i, chrome) in case["chrome"].as_array().unwrap().iter().enumerate() {
            if i > 0 {
                page.run(&fill(&steps[i - 1]));
            }
            let (ahem, asked) = page.state();
            // Chrome asks twice for one file of two rules here; once is enough.
            let mut expected: Vec<&str> = chrome["requests"].as_str().unwrap().split_whitespace().collect();
            expected.dedup();
            let same_fonts = asked == expected || FETCHES_MORE.contains(&name) || FETCHES_LESS.contains(&name);
            if ahem != chrome["ahem"].as_str().unwrap() || !same_fonts {
                wrong.push(format!("{name}, step {i}: in Ahem [{ahem}], asked for {asked:?}; Chrome {chrome}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A second view of the page's site.
fn second_view(page: &mut Page) -> EngineViewId {
    let second = page.engine.create_headless_view(Bounds { x: 0, y: 0, width: 600, height: 200 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", page.server.port)).unwrap();
    page.rt.block_on(page.engine.load_url(second, url)).expect("load");
    second
}

/// Two views of one site share its fonts, and each looks for itself what its text needs: a font
/// that failed for the first the second asks for once too, and then goes to the next family.
fn a_font_that_failed_in_another_view() -> [(String, Vec<String>); 2] {
    let rules = |next: &str| {
        format!(
            "var e = document.createElement('style'); e.textContent = '@font-face {{ font-family: L; src: url(/missing.ttf); }} \
             @font-face {{ font-family: M; src: url(/a.ttf); }} span {{ font: 20px/20px L, {next} monospace; }}'; \
             document.head.appendChild(e);"
        )
    };
    let mut page = Page::open("<!doctype html><span id=a></span>");
    let views = [page.view, second_view(&mut page)];
    // Both know the rules before either has text for them. Only the second names M.
    for (view, next) in views.into_iter().zip(["", "M,"]) {
        page.view = view;
        page.run(&rules(next));
    }
    views.map(|view| {
        page.view = view;
        page.run("document.getElementById('a').textContent = 'XXXXX';");
        page.state()
    })
}

#[test]
fn a_view_learns_of_a_font_that_another_view_asked_for() {
    let [first, second] = a_font_that_failed_in_another_view();
    assert_eq!(first.1, ["/missing.ttf"]);
    // Each document asks, as Chrome 148 does (`failed_font_cases.json`, "two tabs").
    assert_eq!(second.1, ["/a.ttf", "/missing.ttf", "/missing.ttf"]);
}

#[test]
fn a_view_draws_the_family_after_a_font_that_failed_in_another() {
    assert_eq!(a_font_that_failed_in_another_view().map(|(ahem, _)| ahem), ["", "a"]);
}

/// The font lands for one view after the other laid its text out. What each draws in it, the
/// requests, and the relayouts the second then has.
fn a_font_loaded_in_another_view() -> ([String; 2], Vec<String>, u32) {
    let rules = "var e = document.createElement('style'); e.textContent = '@font-face { font-family: L; src: url(/a.ttf); } \
        span { font: 20px/20px L, monospace; }'; document.head.appendChild(e);";
    let show = "document.getElementById('a').textContent = 'XXXXX'; document.body.offsetWidth;";
    let mut page = Page::open("<!doctype html><span id=a></span>");
    let (first, second) = (page.view, second_view(&mut page));
    for view in [second, first] {
        page.view = view;
        page.run(rules);
    }
    page.engine.execute_script(second, show).expect("script");
    let relayouts = |page: &Page| page.engine.views[&second].relayout_stats.relayouts;
    let before = relayouts(&page);
    page.run(show);
    let shown = page.state().0;
    assert_eq!(relayouts(&page), before, "the second had no turn");
    page.view = second;
    page.turns();
    let after = relayouts(&page);
    let (ahem, asked) = page.state();
    ([shown, ahem], asked, after - before)
}

#[test]
fn a_font_that_another_view_loaded_gives_one_relayout() {
    let (_, asked, relayouts) = a_font_loaded_in_another_view();
    assert_eq!((asked.as_slice(), relayouts), (["/a.ttf".to_string()].as_slice(), 1));
}

#[test]
fn a_font_that_another_view_loaded_is_drawn() {
    assert_eq!(a_font_loaded_in_another_view().0, ["a", "a"]);
}

/// What is kept from look to look has one limit, whatever the page declares and lists.
#[test]
fn what_a_look_keeps_is_bounded() {
    let sheet: String = (0..500).map(|n| format!("@font-face {{ font-family: L; src: url(/f{n}.ttf); unicode-range: U+{:X}; }}\n", 0x4E00 + 2 * n)).collect();
    let list = |n: usize| format!("{}, S{n}", vec!["L"; 200].join(", "));
    let spans: String = (0..600).map(|n| format!("<i style='font-family: {}'>\u{8FFF}</i>", list(n))).collect();
    let mut page = Page::open(&format!("<!doctype html><div id=t></div><template>{spans}</template>"));
    page.run(&format!(
        "var e = document.createElement('style'); e.textContent = {}; document.head.appendChild(e); \
         document.getElementById('t').appendChild(document.querySelector('template').content);",
        serde_json::to_string(&sheet).unwrap()
    ));
    let late = &page.engine.views[&page.view].late_fonts;
    assert!(late.looks > 0 && page.state().1.is_empty());
    let (styles, faces, bytes) = page.engine.views[&page.view].late_fonts.kept();
    assert!(styles > 0 && bytes <= late_fonts::KEPT, "{styles} styles, {bytes} bytes");
    // A family listed 200 times is there once.
    assert_eq!(faces, 500 * styles);
}

#[test]
fn the_first_utf8_byte_never_falls() {
    let leads = (0..=0x11_0000).map(late_fonts::utf8_lead);
    assert!(leads.clone().is_sorted());
    let encoded = |c: char| c.encode_utf8(&mut [0; 4]).as_bytes()[0];
    assert!(('\0'..=char::MAX).all(|c| late_fonts::utf8_lead(c as u32) == encoded(c)));
}

/// A variable font is one file with a rule per weight: each rule gets the file, from one fetch.
#[test]
fn each_weight_of_one_variable_font_file_is_drawn_at_its_weight() {
    // Compiled everywhere; only the macOS faces have axes to set.
    if !cfg!(target_os = "macos") {
        return;
    }
    let recorded: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let chrome = &recorded["weights"];
    let mut page = Page::open(chrome["html"].as_str().unwrap());
    let widths = page.read("['a', 'b'].map(function (id) { return Math.round(document.getElementById(id).getBoundingClientRect().width); }).join()");
    let expected: Vec<String> = chrome["widths"].as_array().unwrap().iter().map(|w| w.to_string()).collect();
    assert_eq!((widths, page.state().1.join(" ")), (expected.join(","), chrome["requests"].as_str().unwrap().to_string()));
}

const EDITS: &str = "document.getElementById('a').textContent += 'X';";

/// The boxes are looked at only while a declared remote face is not asked for.
#[test]
fn a_page_with_nothing_to_fetch_is_never_looked_through() {
    let pages = [
        ("no @font-face", "<!doctype html><span id=a>X</span>"),
        ("every face loaded", "<!doctype html><style>@font-face { font-family: L; src: url(/a.ttf); } span { font-family: L; }</style><span id=a>X</span>"),
        ("every face failed", "<!doctype html><style>@font-face { font-family: L; src: url(/missing.ttf); } span { font-family: L; }</style><span id=a>X</span>"),
    ];
    for (name, html) in pages {
        let mut page = Page::open(html);
        for _ in 0..3 {
            page.run(EDITS);
        }
        assert_eq!(page.looks(), 0, "{name}");
    }
}

/// With a face left over, once per relayout at most, and not in turns without one.
#[test]
fn a_page_with_a_face_left_is_looked_through_once_per_relayout() {
    let mut page = Page::open(
        "<!doctype html><style>@font-face { font-family: L; src: url(/greek.ttf); unicode-range: U+370-3FF; } \
         span { font-family: L; }</style><span id=a>X</span>",
    );
    let relayouts = |page: &Page| page.engine.views[&page.view].relayout_stats.relayouts;
    let start = (page.looks(), relayouts(&page));
    page.turns();
    assert_eq!((page.looks(), relayouts(&page)), start, "nothing changed");
    for _ in 0..3 {
        page.run(EDITS);
    }
    let (looks, layouts) = (page.looks() - start.0, relayouts(&page) - start.1);
    assert!((3..=layouts).contains(&looks), "{looks} looks in {layouts} relayouts");
    assert!(page.state().1.is_empty(), "no text needs the face");
}
