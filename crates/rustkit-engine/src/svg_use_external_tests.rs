//! SVG-USE-EXTERNAL: `<use href="file.svg#id">` fetches the sprite once per
//! document and resolves the id in it; a cross-origin or `data:` sprite, a
//! missing id and an href with no fragment paint nothing. Chrome 148 values:
//! docs/diagnostics/2026-12-07/svg-use-external/chrome-148.txt (cases a-i).
//! Before this only same-document `#id` references resolved, so every
//! sprite-sheet icon (chatgpt's sidebar: 22 uses of one sprite) was blank.

use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

const SPRITE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><defs>
<symbol id="sq" viewBox="0 0 10 10"><rect width="10" height="10" fill="rgb(255,0,0)"/></symbol>
<symbol id="cc" viewBox="0 0 10 10"><path d="M0 0h10v10H0z" fill="currentColor"/></symbol>
<symbol id="outer" viewBox="0 0 10 10"><use href="#inner"/></symbol>
<symbol id="inner" viewBox="0 0 10 10"><rect width="10" height="10" fill="rgb(0,128,0)"/></symbol>
<g id="half"><rect width="5" height="5" fill="rgb(255,0,255)"/></g>
</defs></svg>"##;

/// Chrome's page (cases a-i), the cross-origin host being `localhost` on
/// the same port: another origin than the page's `127.0.0.1`.
const PAGE: &str = r##"<!doctype html><html><head><style>body{margin:0} svg{display:block}</style></head><body>
<svg id="a" width="20" height="20"><use href="sprite.svg#sq"/></svg>
<svg id="b" width="20" height="20" style="color:rgb(0,0,255)"><use href="/sprite.svg#cc"/></svg>
<svg id="c" width="20" height="20"><use href="sprite.svg#outer"/></svg>
<svg id="d" width="20" height="20"><use href="sprite.svg#nope"/></svg>
<svg id="e" width="20" height="20"><use href="http://localhost:PORT/cross.svg#sq"/></svg>
<svg id="f" width="20" height="20"><use href="http://localhost:PORT/acao.svg#sq"/></svg>
<svg id="g" width="20" height="20"><use href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'%3E%3Csymbol id='s' viewBox='0 0 10 10'%3E%3Crect width='10' height='10' fill='red'/%3E%3C/symbol%3E%3C/svg%3E#s"/></svg>
<svg id="h" width="20" height="20"><use xlink:href="sprite.svg#half" x="2" y="3"/></svg>
<svg id="i" width="20" height="20"><use href="sprite.svg"/></svg>
</body></html>"##;

type Seen = Arc<Mutex<Vec<String>>>;

/// Serve `/page` as [`PAGE`] and every `.svg` as [`SPRITE`] (the `acao`
/// one with `Access-Control-Allow-Origin: *`), recording each svg path.
fn sprite_server() -> (u16, Seen) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let html = PAGE.replace("PORT", &port.to_string());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            let (ctype, body, extra) = if path.starts_with("/page") {
                ("text/html", html.as_bytes(), "")
            } else if path.ends_with(".svg") {
                log.lock().unwrap().push(path.clone());
                let extra = if path.contains("acao") { "Access-Control-Allow-Origin: *\r\n" } else { "" };
                ("image/svg+xml", SPRITE.as_bytes(), extra)
            } else {
                ("text/plain", &b""[..], "")
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(body);
        }
    });
    (port, seen)
}

/// Load the page and its subresources; the engine, its view and the svg
/// paths requested.
fn load_sprite_page() -> (Engine, EngineViewId, Vec<String>) {
    let (port, seen) = sprite_server();
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 100, height: 200 })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{port}/page")).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        engine.load_url(view, url).await.expect("load_url");
        engine.load_subresources(view).await.expect("subresources");
    });
    let mut paths = seen.lock().unwrap().clone();
    paths.sort();
    (engine, view, paths)
}

/// The bounds of everything the display list fills in `(r, g, b)`.
fn filled(engine: &Engine, view: EngineViewId, rgb: (u8, u8, u8)) -> Option<(f32, f32, f32, f32)> {
    let dl = engine.views[&view].display_list.as_ref().expect("display list");
    let mut bounds: Option<(f32, f32, f32, f32)> = None;
    let mut add = |x0: f32, y0: f32, x1: f32, y1: f32| {
        bounds = Some(match bounds {
            Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
            None => (x0, y0, x1, y1),
        });
    };
    for c in &dl.commands {
        match c {
            rustkit_layout::DisplayCommand::FillRect { rect, color } if (color.r, color.g, color.b) == rgb => {
                add(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height)
            }
            rustkit_layout::DisplayCommand::FillPolygon { points, color } if (color.r, color.g, color.b) == rgb => {
                for &(x, y) in points {
                    add(x, y, x, y);
                }
            }
            _ => {}
        }
    }
    bounds
}

#[test]
fn an_external_sprite_is_fetched_once_and_same_origin_only() {
    let (_engine, _view, paths) = load_sprite_page();
    assert_eq!(
        paths,
        vec!["/sprite.svg".to_string()],
        "Chrome: one request for `sprite.svg#..` and `/sprite.svg#..` together; none for the \
         cross-origin sprites (with or without ACAO), the data: one or the fragment-less href"
    );
}

#[test]
fn external_sprite_icons_paint_as_chrome_paints_them() {
    let (engine, view, _) = load_sprite_page();
    assert_eq!(filled(&engine, view, (255, 0, 0)), Some((0.0, 0.0, 20.0, 20.0)), "a: the symbol, viewBox mapped to 20x20");
    assert_eq!(filled(&engine, view, (0, 0, 255)), Some((0.0, 20.0, 20.0, 40.0)), "b: currentColor from the svg's color");
    assert_eq!(filled(&engine, view, (0, 128, 0)), Some((0.0, 40.0, 20.0, 60.0)), "c: #inner resolves in the sprite");
    assert_eq!(filled(&engine, view, (255, 0, 255)), Some((2.0, 143.0, 7.0, 148.0)), "h: xlink:href, x/y applied");
}

#[test]
fn unresolvable_external_uses_paint_nothing() {
    let (engine, view, _) = load_sprite_page();
    // d (missing id), e/f (cross-origin), g (data:) and i (no fragment)
    // sit at y 60..100 and 120..140 and 160..180: nothing is filled there
    // in any colour.
    let dl = engine.views[&view].display_list.as_ref().expect("display list");
    let inside = |y: f32| (60.0..100.0).contains(&y) || (120.0..140.0).contains(&y) || (160.0..180.0).contains(&y);
    let stray: Vec<&rustkit_layout::DisplayCommand> = dl
        .commands
        .iter()
        .filter(|c| match c {
            rustkit_layout::DisplayCommand::FillRect { rect, color } => {
                inside(rect.y + rect.height / 2.0) && rect.width <= 20.0 && (color.r, color.g, color.b) != (255, 255, 255)
            }
            rustkit_layout::DisplayCommand::FillPolygon { points, .. } => points.iter().any(|&(_, y)| inside(y)),
            _ => false,
        })
        .collect();
    assert!(stray.is_empty(), "Chrome paints nothing for d, e, f, g, i; got {stray:?}");
}
