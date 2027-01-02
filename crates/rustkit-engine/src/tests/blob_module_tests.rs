//! Module scripts behind `blob:` URLs: `import()`, a module's own imports and `<script type=module src>`.
//!
//! `tools/parity_oracle/blob_modules_page.html` asks the questions and writes one line for each;
//! `blob_modules_chrome.txt` has the lines of Chrome for Testing 148.0.7778.216 (`blob_modules_log.mjs`).

use super::*;

const PAGE: &str = include_str!("../../../../tools/parity_oracle/blob_modules_page.html");
const CHROME: &str = include_str!("../../../../tools/parity_oracle/blob_modules_chrome.txt");

#[test]
fn a_module_behind_a_blob_url_runs_as_in_chrome() {
    let server = crate::script_net_tests::serve_routes(vec![
        ("/", "text/html", PAGE.to_string()),
        ("/dep.js", "text/javascript", "export const v = \"dep\";".to_string()),
    ]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let start = std::time::Instant::now();
    while engine.execute_script(view, "String(window.done)").expect("script") != "String(\"1\")" {
        let so_far = engine.execute_script(view, "document.getElementById('o').textContent.split('\\n').pop()");
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "stopped after {so_far:?}");
        rt.block_on(engine.pump_live(view, start.elapsed().as_millis() as u64));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    // One line each, so that no line break is read through the result's debug form.
    for (i, want) in CHROME.lines().filter(|l| !l.starts_with('#')).enumerate() {
        let got = engine.execute_script(view, &format!("document.getElementById('o').textContent.split('\\n')[{i}]")).expect("script");
        let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got);
        // `{:?}` writes a letter beyond ASCII as it is.
        assert_eq!(got, want);
    }
}
