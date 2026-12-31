//! The cap on the web fonts kept in memory (`FONT_CACHE_MAX_BYTES`) and the pages that show
//! them: a font an open view's document declares is not given up.

use super::*;
use crate::script_net_tests::{serve_byte_routes, Server};

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

/// Ahem and zeros after it: a font of 17 MiB, three of which are past the cap.
fn big_font() -> Vec<u8> {
    let mut font = AHEM.to_vec();
    font.resize(17 << 20, 0);
    font
}

/// Ahem's glyphs are a solid em square: "XXXXX" at 20px is 100px wide in it, in no other font here.
const SMALL: &str = "<!doctype html><style>@font-face { font-family: Small; src: url(/small.ttf); }\
    span { font: 20px/20px Small, monospace; }</style><p id=t>0</p><span id=s>XXXXX</span>";

const BIG: &str = "<!doctype html><style>@font-face { font-family: A; src: url(/a.ttf); }\
    @font-face { font-family: B; src: url(/b.ttf); } @font-face { font-family: C; src: url(/c.ttf); }\
    span { font: 20px/20px monospace; } #a { font-family: A; } #b { font-family: B; } #c { font-family: C; }</style>\
    <p id=t>0</p><span id=a>XXXXX</span> <span id=b>XXXXX</span> <span id=c>XXXXX</span>";

/// Its font is in a linked sheet, for a script to take out and put back.
const LINKED: &str = "<!doctype html><link id=l rel=stylesheet href=/font.css>\
    <style>span { font: 20px/20px Linked, monospace; }</style><p id=t>0</p><span id=s>XXXXX</span>";

struct Pages {
    engine: Engine,
    rt: tokio::runtime::Runtime,
    server: Server,
}

impl Pages {
    fn new() -> Self {
        let html = |page: &str| page.as_bytes().to_vec();
        let server = serve_byte_routes(vec![
            ("/small", "text/html", html(SMALL)),
            ("/big", "text/html", html(BIG)),
            ("/linked", "text/html", html(LINKED)),
            ("/font.css", "text/css", html("@font-face { font-family: Linked; src: url(/d.ttf); }")),
            ("/d.ttf", "font/ttf", big_font()),
            ("/small.ttf", "font/ttf", AHEM.to_vec()),
            ("/a.ttf", "font/ttf", big_font()),
            ("/b.ttf", "font/ttf", big_font()),
            ("/c.ttf", "font/ttf", big_font()),
        ]);
        let engine = Engine::new(EngineConfig::default()).expect("engine");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        Pages { engine, rt, server }
    }

    fn view(&mut self) -> EngineViewId {
        self.engine.create_headless_view(Bounds { x: 0, y: 0, width: 600, height: 200 }).expect("view")
    }

    /// Two hosts are two sites, whose fonts are kept apart.
    fn load(&mut self, view: EngineViewId, host: &str, path: &str) {
        let url = Url::parse(&format!("http://{host}:{}{path}", self.server.port)).unwrap();
        self.rt.block_on(self.engine.load_url(view, url)).expect("load");
        self.rt.block_on(self.engine.pump_live(view, 16));
    }

    fn run(&mut self, view: EngineViewId, script: &str) {
        self.engine.execute_script(view, script).expect("script");
        for _ in 0..40 {
            self.rt.block_on(self.engine.pump_live(view, 16));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// `ids`' widths after a layout.
    fn widths(&mut self, view: EngineViewId, ids: &str) -> String {
        self.engine.execute_script(view, "document.getElementById('t').textContent += '1'").expect("write");
        self.engine.relayout(view).expect("relayout");
        let read = format!("'{ids}'.split('').map(function (i) {{ return document.getElementById(i).offsetWidth; }}).join()");
        let value = self.engine.execute_script(view, &read).expect("read");
        value.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
    }
}

/// Another view's fonts do not push out the one an open view shows.
#[test]
fn an_open_view_keeps_its_web_font_when_another_loads_past_the_cap() {
    let mut pages = Pages::new();
    let (small, big) = (pages.view(), pages.view());
    pages.load(small, "127.0.0.1", "/small");
    assert_eq!(pages.widths(small, "s"), "100", "the web font is there");
    pages.load(big, "localhost", "/big");
    assert_eq!(pages.widths(small, "s"), "100", "after the other view's fonts");
}

/// Nor do a page's own fonts push out one another, past the cap or not.
#[test]
fn a_page_past_the_cap_keeps_every_web_font_it_shows() {
    let mut pages = Pages::new();
    let big = pages.view();
    pages.load(big, "127.0.0.1", "/big");
    assert_eq!(pages.widths(big, "abc"), "100,100,100");
}

/// A font no open document declares is given up past the cap, and fetched again for a sheet that
/// declares it again.
#[test]
fn a_font_given_up_is_fetched_again_when_a_sheet_declares_it() {
    let mut pages = Pages::new();
    let (linked, big) = (pages.view(), pages.view());
    pages.load(linked, "127.0.0.1", "/linked");
    pages.run(linked, "");
    assert_eq!(pages.widths(linked, "s"), "100", "the web font is there");
    pages.run(linked, "window.l = document.getElementById('l'); l.remove();");
    pages.load(big, "localhost", "/big");
    let held = pages.engine.lctx.font_loader.loaded_bytes();
    assert_eq!(held, 3 * big_font().len(), "the open view's three, not the one no document declares");
    pages.run(linked, "document.head.appendChild(l);");
    assert_eq!(pages.widths(linked, "s"), "100", "fetched again");
}
