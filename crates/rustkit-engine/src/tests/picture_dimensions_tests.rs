//! An `<img>` in a `<picture>` is sized by the chosen `<source>`'s `width` and `height`, not its own. Wikipedia's footer badges
//! (84x29 on the source, 25x25 on the `<img>`) were small squares. The pages and sizes are Chrome 148's
//! (`tools/parity_oracle/picture_dimensions_log.mjs`): each at 800 px, at 400 px, where the media query picks another source, and back.

use super::*;

#[test]
fn the_chosen_source_gives_the_image_its_size_as_in_chrome() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/picture_dimensions_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().expect("cases") {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let at = |width| Bounds { x: 0, y: 0, width, height: 600 };
        let view = engine.create_headless_view(at(800)).expect("view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        if let Some(script) = case["script"].as_str() {
            engine.execute_script(view, script).expect("script");
        }
        for (width, chrome) in [(800, "at800"), (400, "at400"), (800, "at800")] {
            engine.resize_view(view, at(width)).expect("resize");
            let read = "(function () { var r = document.querySelector('img').getBoundingClientRect(); \
                        return 'at ' + r.width.toFixed(1) + ' ' + r.height.toFixed(1) + ' end'; })()";
            let got = engine.execute_script(view, read).expect("read");
            let size: Vec<f64> = case[chrome]["size"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            let want = format!("at {:.1} {:.1} end", size[0], size[1]);
            if !got.contains(&want) {
                wrong.push(format!("{} at {width}: {got}, Chrome {want}", case["name"]));
            }
        }
    }
    assert!(wrong.is_empty(), "{} sizes differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}
