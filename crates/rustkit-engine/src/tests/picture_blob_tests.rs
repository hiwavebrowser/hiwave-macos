//! A `<picture>` whose chosen `<source>` names a `blob:` picture and has a `width` and `height`: the image takes the source's
//! size and shows the blob, also after a script names another. Pages and answers are Chrome 148's
//! (`tools/parity_oracle/picture_blob_log.mjs`).

use super::*;
use rustkit_layout::DisplayCommand as Cmd;
use std::io::{Read, Write};

fn serve(page: String) -> Url {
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

/// What differs for other reasons, by page and part of the answer: `srcset` is not yet a property of a `<source>`, a picture that
/// failed can be drawn on a canvas, and its `currentSrc` is the `<img>`'s own. One that starts to match fails the test.
const GAPS: &[(&str, &[&str])] =
    &[("srcset is another blob, set as a property", &["natural", "pixel", "names", "last"]), ("srcset is a revoked blob", &["pixel", "names"])];

#[test]
fn a_blob_in_a_picture_source_gets_the_sources_size_as_in_chrome() {
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/picture_blob_cases.json")).expect("cases");
    let address = serve(chrome["page"].as_str().unwrap().to_string());
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut wrong = Vec::new();
    // Live requests are how the app loads a page.
    for live in [true, false] {
        for case in chrome["cases"].as_array().expect("cases") {
            let text = |key: &str| case[key].as_str().unwrap();
            let mut engine = Engine::new(EngineConfig { post_load_requests_live: live, ..EngineConfig::default() }).expect("engine");
            let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
            rt.block_on(engine.load_url(view, address.clone())).expect("loads");
            let mut after = |script: &str, read: &str| {
                engine.execute_script(view, script).expect("script");
                for _ in 0..12 {
                    rt.block_on(engine.pump_live(view, 25));
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let got = engine.execute_script(view, read).expect("read");
                let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).to_string();
                let list = engine.views[&view].display_list.as_ref().expect("a display list");
                let painted: Vec<String> = list
                    .commands
                    .walk()
                    .filter_map(|cmd| match cmd {
                        Cmd::Image { url, dest_rect, .. } => Some(format!("{url} {}x{}", dest_rect.width, dest_rect.height)),
                        _ => None,
                    })
                    .collect();
                (got, painted)
            };
            let name = format!("live {live}, {}, {}", text("kind"), text("name"));
            let first = after(&format!("start('{}')", text("kind")), "read()").0;
            if first != text("first") {
                wrong.push(format!("{name}, before: {first}\n    Chrome {}", text("first")));
            }
            let (got, painted) = after(&format!("{}; 1", text("script")), "read()");
            let gaps = GAPS.iter().find(|(name, _)| *name == text("name")).map_or(&[][..], |(_, parts)| *parts);
            let differ: Vec<&str> =
                got.split(" | ").zip(text("got").split(" | ")).filter(|(a, b)| a != b).map(|(_, b)| b.split(' ').next().unwrap()).collect();
            if differ != gaps {
                wrong.push(format!("{name}: {got}\n    Chrome {}", text("got")));
            }
            // An SVG's paint is spliced in, with no URL.
            if text("kind") == "png" && !gaps.contains(&"natural") {
                let shown = after("1", "String({ green: green, blue: blue, red: red }[read().split('names ')[1].split(' ')[0]])").0;
                let size = text("got").split(' ').next().unwrap();
                let want = if text("got").contains("last error") { vec![] } else { vec![format!("{shown} {size}")] };
                if painted != want {
                    wrong.push(format!("{name}: paints {painted:?}, not {want:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}
