//! Where a drawing sits when its viewBox has another shape than its box (`preserveAspectRatio`), against
//! Chrome for Testing 148.0.7778.216 (`tools/parity_oracle/svg_aspect_log.mjs`, output `svg_aspect_cases.json`).

use super::*;

const COLORS: [(&str, [u8; 3]); 4] =
    [("red", [255, 0, 0]), ("lime", [0, 255, 0]), ("blue", [0, 0, 255]), ("black", [0, 0, 0])];

/// The frame of a page with this body, three bytes a pixel.
fn frame(body: &str, width: u32, height: u32) -> Vec<u8> {
    let html = format!(
        "<!DOCTYPE html><html><head><style>html,body{{margin:0;background:#fff}}svg,img{{display:block}}</style></head>\
         <body>{body}</body></html>"
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width, height }).expect("view");
    engine.load_html(view, &html).expect("load_html");
    let viewhost_id = engine.views[&view].viewhost_id;
    let list = engine.views[&view].display_list.clone().expect("display list");
    let path =
        std::env::temp_dir().join(format!("rustkit-svg-aspect-{}-{:?}.ppm", std::process::id(), std::thread::current().id()));
    let presenter = engine.presenter.as_mut().expect("presenter");
    presenter.draw_scrolled(viewhost_id, &list, (0.0, 0.0), Some(path.to_str().unwrap())).expect("capture");
    let ppm = std::fs::read(&path).expect("frame");
    let _ = std::fs::remove_file(&path);
    ppm[ppm.len() - (width * height * 3) as usize..].to_vec()
}

#[test]
fn a_drawing_is_fitted_into_its_box_as_in_chrome() {
    let oracle: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/svg_aspect_cases.json")).expect("the cases");
    assert_eq!(oracle["chrome"], "148.0.7778.216");
    let (width, height) = (oracle["width"].as_u64().unwrap() as u32, oracle["height"].as_u64().unwrap() as u32);
    let cases = oracle["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 67);
    let mut wrong = Vec::new();
    for case in cases {
        let pixels = frame(case["body"].as_str().unwrap(), width, height);
        for (name, color) in COLORS {
            // [left, top, right, bottom] of the pixels of this colour.
            let mut ours: Option<[u32; 4]> = None;
            for (i, _) in pixels.chunks_exact(3).enumerate().filter(|(_, p)| *p == color) {
                let (x, y) = (i as u32 % width, i as u32 / width);
                let b = ours.get_or_insert([x, y, x + 1, y + 1]);
                *b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
            }
            let ours = serde_json::json!(ours);
            if ours != case[name] {
                wrong.push(format!("{} {name}: Chrome {}, ours {ours}", case["name"], case[name]));
            }
        }
    }
    assert!(wrong.is_empty(), "{} boxes differ:\n{}", wrong.len(), wrong.join("\n"));
}
