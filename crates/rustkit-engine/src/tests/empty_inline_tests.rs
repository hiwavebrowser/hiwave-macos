//! An inline element with nothing in it has a place (CSS 2.1 §9.4.2): beside the content of its line, or on a line that
//! counts as empty and has no height. Scripts measure such elements, and a fragment may name one.
//!
//! `tools/parity_oracle/empty_inline_page.html` has the shapes and writes one line for each; `empty_inline_chrome.txt`
//! has the lines of Chrome for Testing 148.0.7778.216 (`empty_inline_log.mjs --write`).

#[cfg(target_os = "macos")]
use super::*;

#[cfg(target_os = "macos")]
const PAGE: &str = include_str!("../../../../tools/parity_oracle/empty_inline_page.html");
#[cfg(target_os = "macos")]
const CHROME: &str = include_str!("../../../../tools/parity_oracle/empty_inline_chrome.txt");

/// Shapes that differ from Chrome for another reason than their empty inline. One that starts to match fails the test.
#[cfg(target_os = "macos")]
const GAPS: &[&str] = &[
    // A space at the end of a line that wraps still has its width here: 4.5 px further right.
    "wraps",
    // The empty inline stands before the run that holds the parted word (`keep_words_whole`).
    "wrapword", "nowrap", "nbsp",
    // It stands after the line break that the text before it ends in, and after the kerning of the letters beside it.
    "nlinside", "seam",
    // No empty inlines: one that is not positioned, around an absolute box, is as it was.
    "withabs", "absaftertext", "abscenter", "abscentertext",
    // Nor are these: boxes of a size that do not stand on the baseline yet, and elements that have no box here.
    "object", "embed", "iframe", "wbr", "area",
];

/// On macOS, where the recorded font is: the page has the places of texts.
#[test]
#[cfg(target_os = "macos")]
fn an_empty_inline_is_where_chrome_has_it_and_moves_nothing() {
    let server = crate::script_net_tests::serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let start = std::time::Instant::now();
    while engine.execute_script(view, "String(window.done)").expect("script") != "String(\"1\")" {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the page did not end");
        rt.block_on(engine.pump_live(view, start.elapsed().as_millis() as u64));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let (mut wrong, mut closed) = (Vec::new(), Vec::new());
    for (i, want) in CHROME.lines().filter(|l| !l.starts_with('#')).enumerate() {
        let line = format!("document.getElementById('o').textContent.split('\\n')[{i}]");
        let got = engine.execute_script(view, &line).expect("script");
        let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got);
        let name = want.split(':').next().unwrap_or_default();
        match (got == want, GAPS.contains(&name)) {
            (false, false) => wrong.push(format!("chrome {want}\n  ours {got}")),
            (true, true) => closed.push(name),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{} shapes differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(closed.is_empty(), "these are as in Chrome now, take them off the list: {closed:?}");
}
