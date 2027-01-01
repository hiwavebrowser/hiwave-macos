//! Frames of other sites, and sandboxed ones. The expected answers are Chrome for Testing 148.0.7778.216's
//! (tools/parity_oracle/frame_remote_log.mjs). Each document says things itself, as a request for `/said?<text>`:
//! nothing else tells a page, or a test, what happens in such a frame.

use super::*;
use crate::inspector_engine_tests::records;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CASES: &str = include_str!("../../../../tools/parity_oracle/frame_remote_cases.json");
const SAY: &str = "function say(t) { new Image().src = '/said?' + encodeURIComponent(t); }";

/// What such frames do not do as Chrome yet.
const ELSEWHERE: [(&str, &str); 3] = [
    ("the events of its load", "no document hears `pageshow` yet"),
    ("sandbox allow-scripts allow-same-origin", "a sandboxed frame of the page's own origin has a runtime of its own too, so neither reaches the other"),
    ("a page that is an error", "the frame is blank, as one of the page's own origin is"),
];

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    said: Arc<Mutex<Vec<String>>>,
}

impl Page {
    /// An engine whose every request goes to a server of `routes`, by URL.
    fn new(routes: serde_json::Map<String, serde_json::Value>, config: EngineConfig) -> Self {
        let said = Arc::new(Mutex::new(Vec::new()));
        let proxy = Url::parse(&format!("http://127.0.0.1:{}", serve(routes, said.clone()))).unwrap();
        let mut config = EngineConfig { replay_proxy: Some(proxy), ..config };
        config.inspector.buffer = true;
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        Self { engine, view, rt, said }
    }

    fn load(&mut self, url: &str) {
        self.rt.block_on(self.engine.load_url(self.view, Url::parse(url).unwrap())).expect("load_url");
        self.turns(40);
    }

    fn turns(&mut self, turns: usize) {
        for _ in 0..turns {
            self.rt.block_on(self.engine.pump_live(self.view, 16));
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn run(&mut self, script: &str) -> String {
        let got = self.engine.execute_script(self.view, script).unwrap_or_else(|e| format!("threw {e}"));
        got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).replace("\\\"", "\"")
    }

    fn said(&self) -> Vec<String> {
        let mut said = self.said.lock().unwrap().clone();
        said.sort();
        said
    }

    fn pixels(&mut self) -> impl Fn(usize, usize) -> String {
        self.engine.render_view(self.view).expect("render");
        let path = std::env::temp_dir().join(format!("frame-remote-{}-{}.ppm", std::process::id(), self.view.raw()));
        self.engine.capture_frame(self.view, path.to_str().unwrap()).expect("capture");
        let ppm = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let start = ppm.len() - 800 * 600 * 3;
        move |x, y| {
            let at = start + (y * 800 + x) * 3;
            format!("#{:02x}{:02x}{:02x}", ppm[at], ppm[at + 1], ppm[at + 2])
        }
    }
}

fn switched_on() -> EngineConfig {
    EngineConfig { nested_contexts: true, post_load_requests_live: true, cross_origin_frames: true, ..EngineConfig::default() }
}

fn decoded(text: &str) -> String {
    let (mut out, mut bytes) = (Vec::new(), text.bytes());
    while let Some(byte) = bytes.next() {
        let digit = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16)).unwrap_or(0) as u8;
        out.push(if byte == b'%' { digit(bytes.next()) * 16 + digit(bytes.next()) } else { byte });
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn serve(routes: serde_json::Map<String, serde_json::Value>, said: Arc<Mutex<Vec<String>>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let routes = Arc::new(routes);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (routes, said) = (routes.clone(), said.clone());
            std::thread::spawn(move || {
                let (mut head, mut buf) = (Vec::new(), [0u8; 4096]);
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let header = |name: &str| head.lines().filter_map(|l| l.split_once(": ")).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string());
                let asked = header("x-original-url").unwrap_or_default();
                let asked = asked.split('#').next().unwrap_or_default().to_string();
                let Some((host, path)) = asked.strip_prefix("http://").and_then(|rest| rest.split_at_checked(rest.find('/')?)) else { return };
                let heard = |text: String| said.lock().unwrap().push(format!("{host} {text}"));
                if let Some(text) = path.strip_prefix("/said?") {
                    heard(decoded(text));
                }
                let Some(route) = routes.get(&asked) else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                };
                if route["referer"] == true {
                    heard(format!("{path} from {}", header("referer").unwrap_or("nobody".into())));
                }
                let body = route.as_str().or_else(|| route["body"].as_str()).unwrap_or_default().replace("SAY", SAY);
                let kind = if path.ends_with(".js") { "text/javascript" } else if path.ends_with(".css") { "text/css" } else { "text/html" };
                let mut reply = format!(
                    "HTTP/1.1 {} X\r\nContent-Type: {}\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n",
                    route["status"].as_u64().unwrap_or(200),
                    route["type"].as_str().unwrap_or(kind),
                    body.len(),
                );
                for (name, value) in route["headers"].as_object().into_iter().flatten() {
                    reply.push_str(&format!("{name}: {}\r\n", value.as_str().unwrap()));
                }
                let _ = stream.write_all(format!("{reply}\r\n{body}").as_bytes());
            });
        }
    });
    port
}

fn strings(value: &serde_json::Value) -> Vec<&str> {
    value.as_array().map_or_else(|| value.as_str().into_iter().collect(), |list| list.iter().filter_map(|v| v.as_str()).collect())
}

fn routes(list: &[(&str, &str)]) -> serde_json::Map<String, serde_json::Value> {
    list.iter().map(|(url, markup)| (url.to_string(), serde_json::Value::from(*markup))).collect()
}

#[test]
fn a_frame_of_another_site_does_what_it_does_in_chrome() {
    let file: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let (mut wrong, mut ran) = (Vec::new(), 0);
    for case in file["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        if ELSEWHERE.iter().any(|(elsewhere, _)| *elsewhere == name) {
            continue;
        }
        // Chrome had a new profile for each.
        web_storage::forget_local_of(".test");
        let mut page = Page::new(case["routes"].as_object().cloned().unwrap(), switched_on());
        page.load(case["start"].as_str().unwrap_or("http://a.test/"));
        for run in strings(&case["run"]) {
            page.run(run);
            page.turns(30);
        }
        if let Some(then) = case["then"].as_str() {
            page.load(then);
        }
        let got = page.run(&format!("String({})", case["read"].as_str().unwrap()));
        let (want, want_said, said) = (case["expect"].as_str().unwrap(), strings(&case["said"]), page.said());
        // The iframes' `load`s are counted in the order they came, which is the network's.
        let sorted = |text: &str| -> Vec<String> {
            let mut parts: Vec<String> = text.split(['{', '}', ',']).map(str::to_string).collect();
            parts.sort();
            parts
        };
        if sorted(&got) != sorted(want) || said != want_said {
            wrong.push(format!("{name}\n  chrome {want} {want_said:#?}\n  ours   {got} {said:#?}"));
        }
        if let Some(pixels) = case["pixels"].as_array() {
            let at = page.pixels();
            for pixel in pixels {
                let (x, y, want) = (pixel[0].as_u64().unwrap(), pixel[1].as_u64().unwrap(), pixel[2].as_str().unwrap());
                let got = at(x as usize, y as usize);
                if got != want {
                    wrong.push(format!("{name}: at {x},{y} chrome {want}, ours {got}"));
                }
            }
        }
        ran += 1;
    }
    assert!(ran >= 37, "the file has its cases ({ran})");
    assert!(wrong.is_empty(), "{} things of {ran} cases differ:\n{}", wrong.len(), wrong.join("\n"));
}

const FRAME: &str = "<script>SAY; say('runs');</script>";

/// Without the switch nothing is asked of another site, and a sandboxed frame is blank.
#[test]
fn without_the_switch_such_frames_are_blank() {
    let markup = "<script>var loads = 0;</script><iframe src=http://b.test/f onload=loads++></iframe><iframe sandbox=allow-scripts src=/f onload=loads++></iframe><iframe sandbox=allow-scripts srcdoc='<script>x</script>' onload=loads++></iframe>";
    let list = routes(&[("http://a.test/", markup), ("http://b.test/f", FRAME), ("http://a.test/f", FRAME)]);
    let mut page = Page::new(list, EngineConfig { cross_origin_frames: false, ..switched_on() });
    page.load("http://a.test/");
    assert_eq!(page.run("String(loads)"), "3");
    assert!(page.said().is_empty(), "{:?}", page.said());
}

fn in_console(page: &Page, text: &str) -> usize {
    records(&page.engine, page.view).iter().filter(|record| format!("{record:?}").contains(text)).count()
}

/// Past the limit a frame is blank, hears its `load`, and the console says why. One that goes makes room.
#[test]
fn a_page_has_a_limit_of_such_frames() {
    let limit = frame_remote::MAX_REMOTE_FRAMES;
    let frames: String = (0..limit + 2).map(|n| format!("<iframe src=http://b.test/f{n} onload=loads++></iframe>")).collect();
    let mut list = routes(&[("http://a.test/", &format!("<script>var loads = 0;</script>{frames}"))]);
    for n in 0..limit + 2 {
        list.insert(format!("http://b.test/f{n}"), format!("<script>SAY; say('{n}');</script>").into());
    }
    let mut page = Page::new(list, switched_on());
    page.load("http://a.test/");
    page.turns(200);
    assert_eq!(page.run("String(loads)"), (limit + 2).to_string());
    assert_eq!(page.said().len(), limit);
    assert_eq!(in_console(&page, "the limit of frames of other sites"), 2);
    page.run("var all = document.querySelectorAll('iframe'); all[0].remove(); all[1].remove(); var f = document.createElement('iframe'); f.src = 'http://b.test/f0'; document.body.append(f)");
    page.turns(40);
    assert_eq!(page.said().len(), limit + 1);
}

/// A frame whose scripts never end is stopped each time, and the third time for good. The page, and a frame of the
/// same site beside it, go on.
#[test]
fn a_frame_that_never_ends_is_ended() {
    let list = routes(&[
        ("http://a.test/", "<script>var ticks = 0, loads = 0; setInterval(function () { ticks++; }, 10);</script><iframe src=http://b.test/bad onload=loads++></iframe><iframe src=http://b.test/good onload=loads++></iframe>"),
        ("http://b.test/bad", "<body style=background:red><script>SAY; var n = 0; setInterval(function () { say('bad ' + n++); for (;;); }, 1);</script>"),
        ("http://b.test/good", "<script>SAY; setTimeout(function () { say('good'); }, 50);</script>"),
    ]);
    let mut page = Page::new(list, EngineConfig { script_budget_ms: 100, live_turn_budget_ms: 100, interrupt_scripts_at_budget: true, ..switched_on() });
    page.load("http://a.test/");
    page.turns(60);
    let said = page.said();
    assert!(said.contains(&"b.test good".to_string()), "{said:?}");
    // What the last one asked for may have gone with it.
    assert!((1..=3).contains(&said.iter().filter(|said| said.contains("bad")).count()), "{said:?}");
    assert_eq!(page.run("String(loads)"), "2");
    assert_eq!(in_console(&page, "was ended"), 1);
    let ticks: u32 = page.run("String(ticks)").parse().unwrap();
    page.turns(10);
    assert!(page.run("String(ticks)").parse::<u32>().unwrap() > ticks, "the page's timers go on");
}

/// What a frame's document is given: no clipboard, no dialog, no right to close, no bridge to the app.
#[test]
fn a_frame_of_another_site_is_given_nothing_of_the_apps() {
    let asks = "<script>SAY; say([typeof ipc, typeof webkit, typeof __rustkit_ipc, window.close(), closed, opener].join(' ')); navigator.clipboard && navigator.clipboard.readText().then(function () { say('read'); }, function (e) { say('clipboard ' + e.name); });</script>";
    let list = routes(&[("http://a.test/", "<script>var loads = 0;</script><iframe src=http://b.test/f onload=loads++></iframe>"), ("http://b.test/f", asks)]);
    let mut page = Page::new(list, switched_on());
    page.load("http://a.test/");
    let said = page.said();
    assert!(said[said.len() - 1].starts_with("b.test undefined undefined undefined"), "{said:?}");
    assert!(!said.iter().any(|said| said == "b.test read"), "{said:?}");
}

/// No object, and no runtime, is shared between a page and such a frame, and an opaque one shares none with its twin.
#[test]
fn each_such_frame_has_a_runtime_of_its_own() {
    let list = routes(&[
        ("http://a.test/", "<iframe src=http://b.test/f></iframe><iframe src=http://b.test/f></iframe><iframe sandbox=allow-scripts src=/f></iframe><iframe src=/f></iframe>"),
        ("http://a.test/f", "<iframe></iframe>"),
        ("http://b.test/f", "<iframe></iframe>"),
    ]);
    let mut page = Page::new(list, switched_on());
    page.load("http://a.test/");
    let bindings = |id: EngineViewId| page.engine.views[&id].doc.live_bindings().unwrap();
    let mut frames: Vec<(usize, EngineViewId)> = page.engine.views[&page.view].frames.iter().map(|(node, frame)| (*node, frame.view)).collect();
    frames.sort_by_key(|(node, _)| *node);
    let frames: Vec<EngineViewId> = frames.into_iter().map(|(_, view)| view).collect();
    assert_eq!(frames.len(), 4);
    let mut apart = vec![page.view];
    apart.extend(&frames[..3]);
    for (at, one) in apart.iter().enumerate() {
        for other in &apart[at + 1..] {
            assert!(!bindings(*one).shares_runtime_with(bindings(*other)), "{one:?} and {other:?}");
        }
        // The blank frame inside is of the document it is in.
        for inner in page.engine.views[one].frames.values().filter(|inner| !frames.contains(&inner.view)) {
            assert!(bindings(*one).shares_runtime_with(bindings(inner.view)), "inside {one:?}");
        }
    }
    assert!(bindings(page.view).shares_runtime_with(bindings(frames[3])), "the page's own origin");
}

/// What bindings can be given that a frame of another site is not: the system's clipboard, dialogs, the right to close
/// the tab, and a window of the page's runtime.
const CLOSED: [&str; 5] = ["attach_frame", "set_clipboard", "set_clipboard_read_allowed", "set_close_rights", "set_dialog_handler"];
/// What tells a document only of itself. Something new in the bindings goes into one of the two lists.
const OF_ITS_OWN: &str = "
    enable_frames enable_net_bridge enable_net_bridge_with enable_webassembly install_reentry_probe
    register_script set_armed_max_job_iterations set_attr_rules_probe set_canvas_image_loader
    set_canvas_text_measurer set_computed_lines set_computed_styles set_console_handler
    set_console_held_counter set_console_live set_console_redaction set_console_shape_handler
    set_container_rules_probe set_cookie_access set_current_script set_custom_property_uses_probe set_data
    set_defined_rules_probe set_deterministic_clock set_dimensions set_document set_document_referrer
    set_error_details set_execution_deadline set_focus set_focus_trap set_forced_layout set_foreign_place
    set_geometry set_geometry_source set_geometry_source_with_size set_grid_frame_stamps set_has_rules_probe
    set_hidden_styles set_hit_tester set_location set_loop_iteration_limit set_loop_iteration_limits
    set_max_job_iterations set_media_can_play set_media_playback set_media_sound set_module_base
    set_module_runs set_one_round set_opaque_origin set_page_audible set_page_hidden set_page_text
    set_paint_classes_probe set_ready_state set_script_filter set_scroll_state set_selection
    set_selector_matcher set_standard_selector_matcher set_style_attr_rules_probe set_sync_net_handler
    set_text_rects set_tree_turn set_unloading set_user_agent set_view_control set_view_focused
    set_web_storage share_animated_styles share_edit_states share_element_scrolls
";

#[test]
fn what_bindings_can_be_given_is_decided_for_such_frames() {
    let source = |path: &str| std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let mut undecided = Vec::new();
    for entry in std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustkit-bindings/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "rs") {
            continue;
        }
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let Some((name, _)) = line.strip_prefix("    pub fn ").and_then(|rest| rest.split_once(['(', '<'])) else { continue };
            let gives = ["set_", "enable_", "share_", "register_", "attach_", "install_"].iter().any(|kind| name.starts_with(kind));
            if gives && !CLOSED.contains(&name) && !OF_ITS_OWN.split_whitespace().any(|known| known == name) {
                undecided.push(name.to_string());
            }
        }
    }
    assert!(undecided.is_empty(), "may a frame of another site have them? {undecided:?}");
    let maker = source("src/frame_remote.rs");
    for closed in CLOSED {
        assert!(!maker.contains(&format!(".{closed}(")), "{closed}");
    }
}

/// Every way from a page into such a frame, and from the frame out of it, ends at nothing or a refusal. In Chrome the
/// page has a window here whose members refuse; until there is one, it has none.
#[test]
fn neither_side_reaches_the_other() {
    let outward = "<body><script>SAY;
        var seen = new Set([window]), list = [], hit = '';
        function look(name) { var v; try { v = window[name]; } catch (e) { return; }
            if (v !== null && (typeof v === 'object' || typeof v === 'function') && !seen.has(v)) { seen.add(v); list.push(v); } }
        ['parent', 'top', 'opener', 'frameElement', 'event'].forEach(look);
        function refuses(what, kind, f) { try { f(); hit += ' ' + what; } catch (e) { if (!(e instanceof kind)) hit += ' ' + what + ' threw another'; } }
        list.forEach(function (v) {
            if (Object.getPrototypeOf(v) !== null) hit += ' prototype';
            ['secret', 'document', 'window', 'self', 'constructor', '__proto__', 'parent', 'Function', 'valueOf', 'toString'].forEach(function (n) { refuses(n, DOMException, function () { return v[n]; }); });
            refuses('keys', DOMException, function () { Reflect.ownKeys(v); });
            refuses('call', TypeError, function () { v(); });
            refuses('clone', DOMException, function () { structuredClone(v); });
        });
        say(list.length + hit);</script>";
    let list = routes(&[
        ("http://a.test/", "<script>var secret = 1, events = '';</script><iframe id=f src=http://b.test/f onload='events += event.target === f'></iframe>"),
        ("http://b.test/f", outward),
    ]);
    let mut page = Page::new(list, switched_on());
    page.load("http://a.test/");
    assert_eq!(page.run("String([f.contentWindow, f.contentDocument, window[0]].every(function (w) { return w == null; }) + ' ' + events)"), "true true");
    assert_eq!(page.said(), ["b.test 1"]);
}
