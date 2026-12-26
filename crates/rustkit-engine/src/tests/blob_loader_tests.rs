//! `blob:` URLs as images and stylesheets: an upload's preview, an avatar a web app keeps as a Blob. The loaders refused
//! the scheme, so each `<img>` fired `error` and each sheet applied nothing.
//!
//! Chrome for Testing 148.0.7778.216 on the same elements: `load`, the image readable from a canvas, the sheet applied
//! (docs/diagnostics/2026-12-21/data_blob_crossorigin_cft148.json, in the data: script change); a URL with nothing behind it fires `error`.

use super::*;
use std::io::{Read, Write};

const PAGE: &str = r#"<!doctype html><body><div id="bg"></div><script>
var out = {};
var png = Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='), function (c) { return c.charCodeAt(0); });
function url(bytes, type) { return URL.createObjectURL(new Blob([bytes], { type: type })); }
function image(name, src) {
  var img = new Image();
  img.onload = function () {
    var c = document.createElement('canvas'); c.width = c.height = 1;
    var g = c.getContext('2d'); g.drawImage(img, 0, 0);
    var read; try { g.getImageData(0, 0, 1, 1); read = 'readable'; } catch (e) { read = e.name; }
    out[name] = ['load', img.naturalWidth, read].join(' ');
    URL.revokeObjectURL(src);
  };
  img.onerror = function () { out[name] = 'error'; };
  img.src = src;
  document.body.appendChild(img);
}
image('typed', url(png, 'image/png'));
image('untyped', url(png, ''));
image('svg', url('<svg xmlns="http://www.w3.org/2000/svg" width="7" height="5"></svg>', 'image/svg+xml'));
// One URL in two images and a background, of which none may take the bytes from another.
var shared = url(png, 'image/png'), twice = [0, 0];
[0, 1].forEach(function (i) { var img = new Image(); img.onload = function () { twice[i] = 1; out.twice = twice.join(); }; img.src = shared; document.body.appendChild(img); });
document.getElementById('bg').style.backgroundImage = 'url(' + shared + ')';
image('nothing', 'blob:' + location.origin + '/0b9f5a52-0000-4000-8000-000000000000');
var link = document.createElement('link');
link.rel = 'stylesheet';
link.onload = function () { out.sheet = 'load ' + getComputedStyle(document.body).paddingTop; };
link.onerror = function () { out.sheet = 'error'; };
link.href = url('body{padding-top:23px}', 'text/css');
document.head.appendChild(link);
['', 'text/plain'].forEach(function (type, i) {
  var l = document.createElement('link'), name = ['untypedSheet', 'plainSheet'][i];
  l.rel = 'stylesheet';
  l.onload = function () { out[name] = 'load ' + getComputedStyle(document.body).getPropertyValue('--' + name).trim(); };
  l.onerror = function () { out[name] = 'error'; };
  l.href = url('body{--' + name + ':yes}', type);
  document.head.appendChild(l);
});
</script></body>"#;

#[test]
fn a_blob_url_loads_as_an_image_and_as_a_stylesheet() {
    loads_as_an_image_and_as_a_stylesheet(EngineConfig::default());
}

/// As the app loads a page.
#[test]
fn a_blob_url_loads_as_an_image_and_as_a_stylesheet_with_live_requests() {
    loads_as_an_image_and_as_a_stylesheet(EngineConfig { post_load_requests_live: true, ..EngineConfig::default() });
}

fn loads_as_an_image_and_as_a_stylesheet(config: EngineConfig) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}", PAGE.len());
        }
    });
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap())).expect("loads");
    for _ in 0..40 {
        rt.block_on(engine.pump_live(view, 25));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let read = |engine: &mut Engine, name: &str| engine.execute_script(view, &format!("String(out.{name})")).unwrap();
    for (name, want) in [
        ("typed", "load 1 readable"),
        ("untyped", "load 1 readable"),
        ("svg", "load 7 readable"),
        ("nothing", "error"),
        ("twice", "1,1"),
        ("sheet", "load 23px"),
        ("untypedSheet", "load yes"),
        // Chrome fires `load` and applies nothing: in standards mode a sheet must be `text/css` or have no type. No sheet's
        // type is checked here, an HTTP one's neither.
        ("plainSheet", "load yes"),
    ] {
        let got = read(&mut engine, name);
        assert!(got.contains(want), "{name}: got {got}, Chrome {want}");
    }
}
