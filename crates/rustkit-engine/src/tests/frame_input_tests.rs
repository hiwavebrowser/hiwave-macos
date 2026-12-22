//! The user's input over and in a same-origin iframe: who hears what, in order, with which coordinates, and where
//! the focus and the scroll end up. The logs are Chrome for Testing 148.0.7778.216's
//! (tools/parity_oracle/frame_input_cases.json, by frame_input_log.mjs).

use super::*;
use crate::script_net_tests::{serve_routes, Server};

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    at: (f32, f32),
    _server: Server,
}

impl Page {
    fn open(routes: Vec<(&'static str, &'static str, String)>) -> Self {
        let server = serve_routes(routes);
        let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        let mut page = Page { engine, view, rt, at: (0.0, 0.0), _server: server };
        page.turns(6);
        page
    }

    fn turns(&mut self, count: usize) {
        for _ in 0..count {
            self.rt.block_on(self.engine.pump_live(self.view, 20));
        }
    }

    fn js(&mut self, script: &str) -> String {
        let got = self.engine.execute_script(self.view, script).unwrap_or_else(|e| format!("threw {e}"));
        got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).to_string()
    }

    fn key(&mut self, key: &str) {
        let (shift, key) = key.strip_prefix("Shift+").map_or((false, key), |k| (true, k));
        let (code, text) = match key {
            "Tab" => (0x09, ""),
            "Enter" => (0x0D, ""),
            _ => (0, key),
        };
        if code != 0x0D || self.engine.submit_focused_form(self.view).is_none() {
            self.engine.handle_text_key(self.view, code, text, false, shift, false);
        }
        self.engine.handle_key_up(self.view, code, text, false, shift, false);
    }

    fn step(&mut self, step: &serde_json::Value) {
        let what = step[0].as_str().unwrap();
        let point = || (step[1].as_f64().unwrap() as f32, step[2].as_f64().unwrap() as f32);
        let (x, y) = if matches!(what, "move" | "down" | "wheel") { point() } else { self.at };
        self.at = (x, y);
        if what != "up" && matches!(what, "move" | "down" | "wheel") {
            self.engine.mouse_move_at_point(self.view, x, y);
        }
        if matches!(what, "down" | "wheel") {
            self.js("log.length = 0; 1");
        }
        match what {
            "down" => {
                self.engine.mouse_down_at_point(self.view, x, y);
            }
            "up" => {
                assert_eq!(self.engine.click_at_point(self.view, x, y).navigate, None);
            }
            "key" => self.key(step[1].as_str().unwrap()),
            "wheel" => {
                self.engine.wheel_at(self.view, x, y, 0.0, -(step[3].as_f64().unwrap() as f32), false).unwrap();
            }
            "js" => {
                self.js(step[1].as_str().unwrap());
            }
            _ => {}
        }
        self.turns(2);
    }
}

fn cases() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../tools/parity_oracle/frame_input_cases.json")).unwrap()
}

fn routes(cases: &serde_json::Value) -> Vec<(&'static str, &'static str, String)> {
    let routes = cases["routes"].as_object().unwrap().clone();
    routes.into_iter().map(|(path, body)| (&*Box::leak(path.into_boxed_str()), "text/html", body.as_str().unwrap().to_string())).collect()
}

/// Every step of every case. A step's `ours` names what differs, with the reason in the case's `note`.
#[test]
fn input_in_a_frame_is_heard_as_chrome_has_it() {
    let cases = cases();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let mut page = Page::open(routes(&cases));
        for step in case["steps"].as_array().unwrap() {
            page.js("log.length = 0; 1");
            page.step(&step["do"]);
            let got = page.js("log.join('|')");
            // A key event's own Shift is the harness's: this engine is told of chords, not of modifiers.
            let want: Vec<&str> = step["log"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).filter(|l| !l.ends_with("@Shift")).collect();
            let want = step["ours"].as_str().map_or(want.join("|"), str::to_string);
            let state = page.js("state()");
            let want_state = step["ours_state"].as_str().or(step["state"].as_str()).unwrap();
            if got != want || state != want_state {
                wrong.push(format!("{} {}\n  chrome {want} = {want_state}\n  ours   {got} = {state}", case["name"], step["do"]));
            }
        }
    }
    assert!(wrong.is_empty(), "{} steps differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// A link in a frame navigates the frame, not the page.
#[test]
fn a_link_in_a_frame_navigates_the_frame() {
    let mut page = Page::open(vec![
        ("/", "text/html", "<!doctype html><title>page</title><body style='margin:0'><iframe id=f src=/a.html style='border:0;width:300px;height:200px'></iframe></body>".into()),
        ("/a.html", "text/html", "<!doctype html><body style='margin:0'><a href=/b.html style='display:block;width:100px;height:50px'>go</a></body>".into()),
        ("/b.html", "text/html", "<!doctype html><title>second</title><p>b</p>".into()),
    ]);
    page.engine.mouse_move_at_point(page.view, 20.0, 20.0);
    page.engine.mouse_down_at_point(page.view, 20.0, 20.0);
    let outcome = page.engine.click_at_point(page.view, 20.0, 20.0);
    assert_eq!(outcome.navigate, None, "the page was asked to go where the frame's link goes");
    page.turns(6);
    assert_eq!(page.js("document.title + ' ' + document.getElementById('f').contentDocument.title"), "page second");
}

/// What is typed in a frame is painted in the page's frame, and the caret is where it shows.
#[test]
fn typing_in_a_frame_paints_the_page() {
    let cases = cases();
    let mut page = Page::open(routes(&cases));
    page.step(&serde_json::json!(["down", 80, 122]));
    page.step(&serde_json::json!(["up"]));
    page.engine.insert_text(page.view, "h");
    page.engine.insert_text(page.view, "i");
    assert_eq!(page.js("state()"), "f true ci true hi 0 0");
    let shown = page.engine.views[&page.view].display_list.as_ref().unwrap().commands.iter().any(|c| {
        matches!(c, rustkit_layout::DisplayCommand::TextInput { value, focused: true, .. } if value == "hi")
    });
    assert!(shown, "the page's display list has the frame's field as it was");
    let caret = page.engine.text_input_state(page.view).and_then(|s| s.caret).expect("a caret");
    // The field is at (62, 112) in the window: the iframe's content box at (52, 102) and 10 px in.
    assert!(caret.x > 64.0 && caret.x < 100.0 && caret.y > 112.0 && caret.y < 134.0, "{caret:?}");
}
