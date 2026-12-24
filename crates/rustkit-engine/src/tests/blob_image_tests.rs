//! Which document's store a `blob:` picture is looked up in, and when: each `<img>` asks the store of its own document as its
//! load starts, and keeps what it got. Expected answers: Chrome 148's (`tools/parity_oracle/blob_image_log.mjs`).

use super::*;
use std::io::{Read, Write};

const PAGE: &str = r#"<!doctype html><style>body{margin:0}img,div{display:block;width:40px;height:20px}</style><body><script>
function make(kind) {
  if (kind === 'svg') return URL.createObjectURL(new Blob(['<svg xmlns="http://www.w3.org/2000/svg" width="7" height="5"><rect width="7" height="5" fill="green"/></svg>'], { type: 'image/svg+xml' }));
  var c = document.createElement('canvas'); c.width = 7; c.height = 5;
  var g = c.getContext('2d'); g.fillStyle = '#008000'; g.fillRect(0, 0, 7, 5);
  var bytes = Uint8Array.from(atob(c.toDataURL('image/png').split(',')[1]), function (x) { return x.charCodeAt(0); });
  return URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
}
function hear(img) {
  window.got = 'nothing'; window.last = img;
  img.onload = function () { got = 'load ' + img.naturalWidth; }; img.onerror = function () { got = 'error ' + img.naturalWidth; };
}
function show(src) { var img = new Image(); hear(img); img.src = src; document.body.appendChild(img); }
function pixel() {
  var c = document.createElement('canvas'); c.width = 7; c.height = 5; var g = c.getContext('2d'); g.drawImage(last, 0, 0);
  return Array.from(g.getImageData(1, 1, 1, 1).data).join();
}
</script></body>"#;

struct Pages {
    engine: Engine,
    rt: tokio::runtime::Runtime,
    a: EngineViewId,
    c: EngineViewId,
}

fn origin() -> Url {
    serve(PAGE)
}

fn serve(page: &'static str) -> Url {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        }
    });
    Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap()
}

impl Pages {
    /// Two documents of different origins in one engine.
    fn open(live: bool) -> Self {
        let mut engine = Engine::new(EngineConfig { post_load_requests_live: live, ..EngineConfig::default() }).expect("engine");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let mut view = || {
            let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
            rt.block_on(engine.load_url(view, origin())).expect("loads");
            view
        };
        let (a, c) = (view(), view());
        Pages { engine, rt, a, c }
    }

    fn run(&mut self, view: EngineViewId, script: &str) -> String {
        let got = self.engine.execute_script(view, script).expect("script");
        got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).to_string()
    }

    fn settle(&mut self, view: EngineViewId) {
        for _ in 0..12 {
            self.rt.block_on(self.engine.pump_live(view, 25));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Runs `script` in `view` and gives what its last image heard.
    fn hears(&mut self, view: EngineViewId, script: &str) -> String {
        self.run(view, script);
        self.settle(view);
        self.run(view, "String(got)")
    }

    /// The size of a video in `view` whose poster is `url`, after `script`.
    fn poster(&mut self, view: EngineViewId, script: &str, url: &str) -> String {
        self.run(view, &format!("{script} document.body.innerHTML = '<video id=v poster=\"{url}\" style=\"display:block\"></video>'; 1"));
        self.settle(view);
        self.run(view, "(function () { var r = document.getElementById('v').getBoundingClientRect(); return r.width + 'x' + r.height; })()")
    }

    /// How many commands of `view`'s display list paint `url`.
    fn painted(&self, view: EngineViewId, url: &str) -> usize {
        use rustkit_layout::DisplayCommand as Cmd;
        let list = self.engine.views[&view].display_list.as_ref().expect("a display list");
        list.commands
            .walk()
            .filter(|cmd| matches!(cmd, Cmd::Image { url: u, .. } | Cmd::BackgroundImage { url: u, .. } | Cmd::MaskedColor { url: u, .. } if u == url))
            .count()
    }
}

/// What differs from Chrome for another reason: a video's box takes no size from an SVG poster, whatever its URL. One that
/// starts to match fails the test.
const GAPS: &[(&str, &str)] = &[("svg", "a poster in the same document")];

#[test]
fn an_image_looks_a_blob_url_up_in_its_own_documents_store_as_in_chrome() {
    looks_a_blob_url_up_in_its_own_documents_store(false);
}

/// As the app loads a page.
#[test]
fn an_image_looks_a_blob_url_up_in_its_own_documents_store_with_live_requests() {
    looks_a_blob_url_up_in_its_own_documents_store(true);
}

fn looks_a_blob_url_up_in_its_own_documents_store(live: bool) {
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/blob_image_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for case in chrome["cases"].as_array().expect("cases") {
        let (kind, name) = (case["kind"].as_str().unwrap(), case["name"].as_str().unwrap());
        let mut p = Pages::open(live);
        let (a, c) = (p.a, p.c);
        let url = p.run(a, &format!("String(make('{kind}'))"));
        assert!(url.starts_with("blob:http://127.0.0.1:"), "{url}");
        let first = p.hears(a, &format!("show('{url}')"));
        assert_eq!(first, "load 7", "{kind}, the first image");
        let revoke = format!("URL.revokeObjectURL('{url}');");
        let background = format!("document.body.innerHTML = '<div id=bg></div>'; document.getElementById('bg').style.background = 'url(\"{url}\")'; 1");
        let paints = |p: &mut Pages, view| {
            p.settle(view);
            if p.painted(view, &url) > 0 { "painted" } else { "not painted (255,255,255)" }.to_string()
        };
        let got = match name {
            "the same document" => p.hears(a, &format!("show('{url}')")),
            "a document of another origin" => {
                let heard = p.hears(c, &format!("show('{url}')"));
                if p.painted(c, &url) > 0 {
                    wrong.push(format!("{kind}, {name}: painted"));
                }
                heard
            }
            "revoked, a new image in the same document" => p.hears(a, &format!("{revoke} show('{url}')")),
            "revoked, the shown image keeps its picture" => {
                p.run(a, &format!("{revoke} last.style.width = '50px'; 1"));
                p.settle(a);
                // An SVG's paint is spliced in, with no URL.
                if kind == "png" && p.painted(a, &url) != 1 {
                    wrong.push(format!("{kind}, {name}: not painted"));
                }
                p.run(a, "['shown', last.naturalWidth, last.complete, pixel()].join(' ')")
            }
            "revoked, the shown image gets its src again" => p.hears(a, &format!("{revoke} hear(last); last.src = '{url}'")),
            "revoked, a clone of the shown image" => {
                p.hears(a, &format!("{revoke} var c = last.cloneNode(); hear(c); document.body.appendChild(c)"))
            }
            "revoked, the shown image is moved" => {
                p.run(a, &format!("{revoke} var d = document.createElement('div'); document.body.appendChild(d); d.appendChild(last); 1"));
                p.settle(a);
                p.run(a, "'shown ' + last.naturalWidth")
            }
            "a background in the same document" => {
                p.run(a, &background);
                paints(&mut p, a)
            }
            "a background in a document of another origin" => {
                p.run(c, &background);
                paints(&mut p, c)
            }
            "revoked, a background in the same document" => {
                p.run(a, &format!("{revoke} {background}"));
                paints(&mut p, a)
            }
            "a poster in the same document" => p.poster(a, "", &url),
            "a poster in a document of another origin" => p.poster(c, "", &url),
            "revoked, a poster in the same document" => p.poster(a, &revoke, &url),
            // These take two pages of one origin or a frame. Here each page has a store of its own.
            "another document of the origin"
            | "a document with an opaque origin"
            | "revoked, a new image in another document of the origin"
            | "the document of the URL has gone" => continue,
            other => panic!("a case this test does not know: {other}"),
        };
        if (Some(got.as_str()) == case["got"].as_str()) == GAPS.contains(&(kind, name)) {
            wrong.push(format!("{kind}, {name}: {got:?}, Chrome {}", case["got"]));
        }
    }
    assert!(wrong.is_empty(), "{} differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}

/// Images added by the page's scripts, by `DOMContentLoaded` and by `load`. The app has `post_load_requests_live` on: then what
/// was added before `load` is heard before it, as in Chrome.
#[test]
fn a_blob_url_added_while_the_page_loads_is_looked_up_as_in_chrome() {
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/blob_image_cases.json")).expect("cases");
    let list = |key: &str| -> Vec<String> {
        chrome["loading"][key].as_array().expect(key).iter().map(|line| line.as_str().unwrap().to_string()).collect()
    };
    let (before, after) = (list("before_load"), list("after_load"));
    let mut wrong = Vec::new();
    for live in [true, false] {
        let mut engine = Engine::new(EngineConfig { post_load_requests_live: live, ..EngineConfig::default() }).expect("engine");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
        let page = serve(include_str!("../../../../tools/parity_oracle/blob_image_loading.html"));
        rt.block_on(engine.load_url(view, page.clone())).expect("loads");
        let c = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
        let mut p = Pages { engine, rt, a: view, c };
        p.settle(view);
        p.settle(view);
        let log = p.run(view, "log.join('|')");
        let mut log: Vec<String> = log.split('|').map(str::to_string).collect();
        let shared = p.run(view, "String(shared)");
        if p.painted(view, &shared) != 3 {
            wrong.push(format!("live {live}: the shared picture is painted {} times, not as an image, a background and a mask", p.painted(view, &shared)));
        }
        let mut late = page.clone();
        late.set_query(Some("late"));
        p.rt.block_on(p.engine.load_url(view, late)).expect("loads");
        p.settle(view);
        let shared = p.run(view, "String(shared)");
        if p.painted(view, &shared) != 3 {
            wrong.push(format!("live {live}: a background and a mask from the `load` listener: painted {} times, not 3", p.painted(view, &shared)));
        }
        let at = log.iter().position(|line| line == "window load").expect("the window's load");
        let mut late = log.split_off(at);
        late.remove(0);
        if !live {
            // Off, an image added before `load` can be heard after it, and one added by the `load` listener is told twice, whatever
            // its URL: only what each heard is compared.
            late.append(&mut log);
            late.sort();
            late.dedup();
            let mut all = [before.clone(), after.clone()].concat();
            all.sort();
            if late != all {
                wrong.push(format!("live {live}: {late:?}, Chrome {all:?}"));
            }
            continue;
        }
        log.sort();
        late.sort();
        if log != before {
            wrong.push(format!("before load: {log:?}, Chrome {before:?}"));
        }
        if late != after {
            wrong.push(format!("after load: {late:?}, Chrome {after:?}"));
        }
    }
    assert!(wrong.is_empty(), "differs from Chrome 148:\n{}", wrong.join("\n"));
}
