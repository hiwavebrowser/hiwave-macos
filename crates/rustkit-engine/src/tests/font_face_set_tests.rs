//! `document.fonts` against Chrome 148: what the set answers for the `@font-face` rules of a page, case by
//! case, and which fonts are fetched for it (`docs/diagnostics/2027-01-02/document_fonts/`: `page.html` and
//! `probe.js` are what Chrome ran, `cft148.json` what it answered, `chrome.mjs` how it was asked).

use super::*;
use crate::script_net_tests::{serve_byte_routes, Server};

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");
const PAGE: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/page.html");
const PROBE: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/probe.js");
const CHROME: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/cft148.json");
const STATIC_PAGE: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/page_static.html");
const STATIC_CHROME: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/cft148_static.json");
const MATCHING_PAGE: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/page_matching.html");
const MATCHING_PROBE: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/matching_probe.js");
const MATCHING_CHROME: &str = include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/cft148_matching.json");
const MATCHING_KNOWN: &str =
    include_str!("../../../../docs/diagnostics/2027-01-02/document_fonts/matching_known_differences.json");

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    server: Server,
}

impl Page {
    /// The page as Chrome was given it: `/ahem.ttf` is the font whatever its query, any other font is not there.
    fn open(html: &str) -> Self {
        Self::open_with(html, &["second", "ranged", "twin400", "twin700"])
    }

    /// [`Self::open`], with `/ahem.ttf?<query>` the font for each of `queries`.
    fn open_with(html: &str, queries: &[&str]) -> Self {
        let mut routes = vec![("/", "text/html", html.as_bytes().to_vec()), ("/ahem.ttf", "font/ttf", AHEM.to_vec())];
        for query in queries {
            let path: &'static str = Box::leak(format!("/ahem.ttf?{query}").into_boxed_str());
            routes.push((path, "font/ttf", AHEM.to_vec()));
        }
        let server = serve_byte_routes(routes);
        // As the app runs: no load waits for a font.
        let config = EngineConfig { post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 600, height: 200 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load");
        let mut page = Page { engine, view, rt, server };
        page.turns(40);
        page
    }

    fn turns(&mut self, count: usize) {
        for _ in 0..count {
            self.rt.block_on(self.engine.pump_live(self.view, 16));
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }

    fn read(&mut self, expression: &str) -> String {
        let value = self.engine.execute_script(self.view, &format!("String({expression})")).expect("read");
        value.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
    }

    /// The font requests so far, in the order they came.
    fn font_requests(&self) -> Vec<String> {
        let log = self.server.requests.lock().unwrap();
        log.iter().map(|r| r.path.clone()).filter(|p| p.contains(".ttf")).collect()
    }
}

fn recorded(key: &str) -> Vec<String> {
    recorded_in(CHROME, key)
}

fn recorded_in(recording: &str, key: &str) -> Vec<String> {
    let chrome: serde_json::Value = serde_json::from_str(recording).unwrap();
    chrome[key].as_array().unwrap().iter().map(|line| line.as_str().unwrap().to_string()).collect()
}

/// The log in cases: a line that is not indented opens one, the events after it are its own.
fn cases(log: &[String]) -> Vec<Vec<String>> {
    let mut cases: Vec<Vec<String>> = Vec::new();
    for line in log {
        let label = line.split(':').next().unwrap_or_default();
        match cases.last_mut() {
            Some(case) if line.starts_with(' ') || case[0].split(':').next() == Some(label) => case.push(line.clone()),
            _ => cases.push(vec![line.clone()]),
        }
    }
    cases
}

/// The one case the engine answers otherwise: a rule is fetched from its first source that can be fetched, and
/// the ones after it are not tried when that fails (`FontFaceRule::src`), so the face fails where Chrome's
/// loads from the second. What the engine says of it, so that the repair shows here.
const FIRST_SOURCE_ONLY: (&str, [&str; 5]) = (
    "load first source missing",
    [
        "load first source missing: called, set=loading",
        "  event loading [] set=loading",
        "load first source missing: rejected NetworkError set=loading",
        "  event loadingdone [] set=loaded",
        "  event loadingerror [Second/normal/normal/U+0-10FFFF/error] set=loaded",
    ],
);

/// The whole of the probe: the set before and after script adds a sheet with six rules, its faces and their
/// states, `check`, `load` with its promise and the `loading`, `loadingdone` and `loadingerror` events in
/// Chrome's order, the set after the sheet is removed, and the fonts fetched for it, none of them before script
/// asked.
#[test]
fn document_fonts_answers_for_the_pages_font_face_rules_as_chrome_does() {
    let mut page = Page::open(PAGE);
    assert_eq!(page.font_requests(), recorded("requests_before_the_probe"), "nothing on the page uses a web font");
    page.engine.execute_script(page.view, PROBE).expect("probe");
    for _ in 0..200 {
        page.turns(10);
        if page.read("window.fontDone === true") == "true" {
            break;
        }
    }
    let log = page.read("(window.fontLog || []).join('\\n')");
    let log: Vec<String> = log.split("\\n").map(str::to_string).collect();
    let (engine, chrome) = (cases(&log), cases(&recorded("log")));
    let mut differs = Vec::new();
    for i in 0..engine.len().max(chrome.len()) {
        let (ours, theirs) = (engine.get(i), chrome.get(i));
        let known = theirs.is_some_and(|case| case[0].starts_with(FIRST_SOURCE_ONLY.0));
        let same = if known { ours.is_some_and(|case| case[..] == FIRST_SOURCE_ONLY.1) } else { ours == theirs };
        if !same {
            differs.push(format!("case {i}{}\n  chrome: {theirs:?}\n  engine: {ours:?}", if known { " (the known difference changed)" } else { "" }));
        }
    }
    assert!(differs.is_empty(), "{} of {} cases differ from Chrome 148:\n{}", differs.len(), chrome.len(), differs.join("\n"));
    // The fonts fetched, in order; the second source of `Second` is the known difference again.
    let asked: Vec<String> = recorded("requests").into_iter().filter(|path| path != "/ahem.ttf?second").collect();
    assert_eq!(page.font_requests(), asked);
}

/// A page that starts with its sheet and asks as its load runs (`page_static.html`): `load()` answers with the
/// face once it is there and the text is drawn in it, a face that can not be fetched rejects, and `ready`
/// waits for both. The fonts are the two Chrome fetches too; here they are fetched for the load itself.
#[test]
fn ready_and_load_asked_during_the_load_wait_for_the_pages_fonts_as_in_chrome() {
    let mut page = Page::open(STATIC_PAGE);
    for _ in 0..200 {
        page.turns(10);
        if page.read("window.fontDone === true") == "true" {
            break;
        }
    }
    let log = page.read("(window.fontLog || []).join('\\n')");
    // The width says the text is drawn in the face by then. Off macOS a headless run draws no web font (the
    // late_font_tests rows of scripts/ci/ubuntu_not_judged.txt), so there the answers are compared without it.
    let line = |line: &str| match line.split_once(" width=") {
        Some((answer, _)) if !cfg!(target_os = "macos") => answer.to_string(),
        _ => line.to_string(),
    };
    let mut log: Vec<String> = log.split("\\n").map(line).collect();
    let mut chrome: Vec<String> = recorded_in(STATIC_CHROME, "log").iter().map(|recorded| line(recorded)).collect();
    // Which of the two `load()` answers comes first is the order their fetches end in.
    log.sort();
    chrome.sort();
    assert_eq!(log, chrome);
    let (mut asked, mut expected) = (page.font_requests(), recorded_in(STATIC_CHROME, "requests"));
    asked.sort();
    expected.sort();
    assert_eq!(asked, expected);
}

/// One section of what `matching_probe.js` answered, as `key` and answer.
fn section(answers: &serde_json::Value, name: &str) -> Vec<(String, String)> {
    let section = answers[name].as_object().unwrap_or_else(|| panic!("no section {name}"));
    section.iter().map(|(key, answer)| (key.clone(), answer.as_str().expect("an answer").to_string())).collect()
}

/// Which faces `load()` answers with, for the probe Chrome ran (`matching_probe.js` on `page_matching.html`):
/// 15 families of several faces asked for 12 weights, in both styles and three widths; a family whose faces
/// split the characters between them; faces made by script, added and not; and the shorthands `check()` takes.
///
/// The cases of `matching_known_differences.json` are the ones where the face the engine draws text from is
/// not Chrome's (a weight the family lacks: the engine takes the nearest, Chrome the order of CSS Fonts 4
/// section 5.2). `load()` answers with the face the engine draws from, so that what a page waits for is what
/// its text then uses; each such case is pinned with the engine's answer, and a case that comes to agree must
/// leave the file.
#[test]
fn load_and_check_pick_the_faces_chrome_picks() {
    let queries: Vec<&str> = MATCHING_PAGE
        .split("url(/ahem.ttf?")
        .skip(1)
        .map(|rest| rest.split(')').next().unwrap())
        .chain(["made", "made-bold", "made-w4"])
        .collect();
    assert!(queries.len() > 35, "the page lost its rules: {}", queries.len());
    let mut page = Page::open_with(MATCHING_PAGE, &queries);
    page.engine.execute_script(page.view, MATCHING_PROBE).expect("probe");
    for _ in 0..400 {
        page.turns(10);
        if page.read("window.fontDone === true") == "true" {
            break;
        }
    }
    assert_eq!(page.read("window.fontDone === true"), "true", "the probe did not end");
    // `section|key|answer` lines: none of them holds a quote or a backslash.
    let lines = page.read(
        "Object.keys(fontMatching).map(function (s) { return Object.keys(fontMatching[s]).map(function (k) { \
         return s + '|' + k + '|' + fontMatching[s][k]; }).join('\\n'); }).join('\\n')",
    );
    let ours: std::collections::HashMap<(String, String), String> = lines
        .split("\\n")
        .filter_map(|line| {
            let mut parts = line.splitn(3, '|');
            Some(((parts.next()?.to_string(), parts.next()?.to_string()), parts.next()?.to_string()))
        })
        .collect();
    let chrome: serde_json::Value = serde_json::from_str(MATCHING_CHROME).unwrap();
    assert_eq!(chrome["chrome"].as_str(), Some("148.0.7778.216"));
    let known: serde_json::Value = serde_json::from_str(MATCHING_KNOWN).unwrap();
    let known = known["cases"].as_object().expect("cases");

    let (mut compared, mut differs, mut pinned) = (0, Vec::new(), 0);
    for name in ["matching", "texts", "script", "shorthand"] {
        for (key, theirs) in section(&chrome, name) {
            compared += 1;
            let mine = ours.get(&(name.to_string(), key.clone())).map(String::as_str).unwrap_or("(no answer)");
            match known.get(&key).and_then(|answer| answer.as_str()).filter(|_| name == "matching") {
                Some(_) if mine == theirs => differs.push(format!("{name}: {key}: pinned as a difference, and now Chrome's [{theirs}]")),
                Some(answer) if mine != answer => differs.push(format!("{name}: {key}: chrome [{theirs}] pinned [{answer}] engine [{mine}]")),
                Some(_) => pinned += 1,
                None if mine != theirs => differs.push(format!("{name}: {key}: chrome [{theirs}] engine [{mine}]")),
                None => {}
            }
        }
    }
    assert!(compared >= 1080 + 6 + 9 + 18, "the recording lost cases: {compared}");
    assert!(differs.is_empty(), "{} of {compared} cases differ from Chrome 148:\n{}", differs.len(), differs.join("\n"));
    assert_eq!(pinned, known.len(), "every pinned case is one of the recording's");
}

/// A page where nothing happens to its fonts is not put together for script again: not on a turn, and not on a
/// script task. What does change (a rule added by script) is.
#[test]
fn the_faces_are_put_together_for_script_only_when_something_of_theirs_changed() {
    let mut page = Page::open(STATIC_PAGE);
    for _ in 0..200 {
        page.turns(10);
        if page.read("window.fontDone === true") == "true" {
            break;
        }
    }
    page.turns(20);
    let builds = |page: &Page| page.engine.views[&page.view].font_face_set.builds;
    let settled = builds(&page);
    assert!(settled > 0, "the page's faces were published");
    page.turns(50);
    assert_eq!(builds(&page), settled, "50 turns of an idle page");
    let size: usize = page.read("document.fonts.size").parse().expect("a size");
    assert_eq!(page.read("1 + 1"), "2");
    assert_eq!(builds(&page), settled, "script tasks that touch no font");
    // A rule more: published once it is part of the page, and script sees it.
    page.engine
        .execute_script(
            page.view,
            "var more = document.createElement('style'); more.textContent = '@font-face { font-family: More; src: url(/ahem.ttf?second); }'; document.head.appendChild(more);",
        )
        .expect("a sheet");
    page.turns(20);
    assert!(builds(&page) > settled, "a new rule is published");
    assert_eq!(page.read("document.fonts.size"), (size + 1).to_string());
    let again = builds(&page);
    page.turns(50);
    assert_eq!(builds(&page), again, "and then no more");
}
