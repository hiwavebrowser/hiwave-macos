//! What a page hears of a module script that fails: the window's `error` event for an exception, a rejected
//! top-level `await`, a module that does not parse or link, here and in a dependency; nothing at the window for a
//! file that is not there; and what the promise of an `import()` settles with, and when.
//!
//! Expected values: Chrome for Testing 148.0.7778.216, `docs/diagnostics/2026-12-30/js_error_positions/` (the same
//! sources are the `module_*` and `dynamic_import*` cases of `cases.mjs`; `record.mjs` wrote `cft148.json`). Runs in
//! `cargo test -p rustkit-engine --lib --features headless`.

use super::*;
use crate::script_net_tests::serve_routes;
use std::collections::BTreeMap;

const CHROME: &str = include_str!("../../../../docs/diagnostics/2026-12-30/js_error_positions/cft148.json");

const DEEP: &str = "function outer() {\n  middle();\n}\nfunction middle() {\n  inner();\n}\nfunction inner() {\n  null.deep;\n}\nouter();\n";

/// The module scripts, each the only script of its page beside the listener's.
const MODULES: [(&str, &str); 12] = [
    ("module_throws", "var a = 1;\nvar b = 2;\n  null.modext;\n"),
    ("module_throws_error", "  throw new Error('top');\n"),
    ("module_throws_object", "  throw { a: 1 };\n"),
    ("module_await_rejected", "  await Promise.reject(new Error('rejected'));\n"),
    ("module_await_rejected_object", "  await Promise.reject({ a: 1 });\n"),
    ("module_throws_after_microtask", "await 0;\n  throw new Error('late');\n"),
    ("module_throws_after_timer", "await new Promise(function (r) { setTimeout(r, 5); });\n  throw new Error('later');\n"),
    ("module_dependency_throws", "import './deep.js';\n"),
    ("module_does_not_parse", "var a = 1;\n  var = 2;\n"),
    ("module_missing_export", "import { nope } from './module_ok.js';\n"),
    ("module_missing_file", "import './not_there.js';\n"),
    ("module_bare_specifier", "import 'bare';\n"),
];

/// Loads `/` with `script` as its module script and gives back `expression` once it is `count` long, or when the page
/// has had time for it and more.
fn run(name: &str, source: &str, expression: &str, count: usize) -> Vec<String> {
    let page = format!(
        "<!doctype html><script>window.__log = [];\
         addEventListener('error', function (e) {{ var file = String(e.filename).replace(/^http:\\/\\/[^/]*/, '');\
         __log.push([e.message, file, e.lineno, e.colno].join(' | ')); }});</script>\
         <script type=module src='/{name}.js'></script>"
    );
    let mut routes = vec![
        ("/", "text/html", page),
        ("/deep.js", "text/javascript", DEEP.to_string()),
        ("/module_ok.js", "text/javascript", "export const value = 1;\n".to_string()),
        (
            "/module_slow.js",
            "text/javascript",
            "await new Promise(function (r) { setTimeout(r, 30); });\nwindow.slowDone = true;\nexport const value = 7;\n".to_string(),
        ),
    ];
    // Leaked: the routes are `'static`, and there are a dozen of them.
    let path = |name: &str| -> &'static str { Box::leak(format!("/{name}.js").into_boxed_str()) };
    routes.extend(MODULES.iter().filter(|(other, _)| *other != name).map(|(other, source)| (path(other), "text/javascript", source.to_string())));
    routes.push((path(name), "text/javascript", source.to_string()));
    let server = serve_routes(routes);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let mut got = Vec::new();
    // Turns after the last line expected, for one too many.
    let mut spare = 15;
    for _ in 0..200 {
        rt.block_on(engine.pump_live(view, 16));
        let text = engine.execute_script(view, &format!("JSON.stringify({expression})")).unwrap();
        let text: String = serde_json::from_str(text.trim_start_matches("String(").trim_end_matches(')')).unwrap();
        got = serde_json::from_str(&text).unwrap();
        if got.len() >= count {
            spare -= 1;
            if spare == 0 {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    got
}

/// What `module_does_not_parse.js` is refused with: Chrome's words, and those of this engine's parser.
const CHROME_SYNTAX: &str = "Unexpected token '='";
const OWN_SYNTAX: &str = "expected token 'identifier', got '=' in identifier parsing at line 2, col 7";

/// Chrome's `error` events at the window for a case, as [`run`]'s page writes them.
fn chrome_events(name: &str) -> Vec<String> {
    let chrome: serde_json::Value = serde_json::from_str(CHROME).expect("cft148.json");
    assert_eq!(chrome["chrome"].as_str().map(|v| v.contains("148.0.7778.216")), Some(true));
    let events = chrome["cases"][name]["events"].as_array().unwrap_or_else(|| panic!("no case {name}"));
    let row = |event: &serde_json::Value| {
        let file = event["file"].as_str().unwrap_or("?");
        let file = if file == format!("/{name}") { "/" } else { file };
        format!("{} | {file} | {} | {}", event["message"].as_str().unwrap_or("?"), event["line"], event["column"])
    };
    events.iter().filter(|event| event["type"] == "error").map(row).collect()
}

/// Every failing module script against Chrome's record. The known differences are edited into Chrome's rows one by one,
/// each asserted to be Chrome's first.
#[test]
fn a_failing_module_script_fires_error_at_the_window_as_in_chrome() {
    let mut want: BTreeMap<&str, Vec<String>> = MODULES.iter().map(|(name, _)| (*name, chrome_events(name))).collect();
    let mut differ = |name: &str, chrome: &str, here: &str| {
        let row = &mut want.get_mut(name).expect("a case")[0];
        assert!(row.contains(chrome), "{name}: Chrome has {row}");
        *row = row.replace(chrome, here);
    };
    // An object that is no error is `[object Object]` in every message of this engine's.
    differ("module_throws_object", "#<Object>", "[object Object]");
    differ("module_await_rejected_object", "#<Object>", "[object Object]");
    // An error in a module's text has the file, and no place in it.
    differ("module_does_not_parse", "| 2 | 7", "| 0 | 0");
    differ("module_does_not_parse", CHROME_SYNTAX, OWN_SYNTAX);
    differ("module_missing_export", "| 1 | 10", "| 0 | 0");
    // The import map's own words for a name it cannot place.
    differ(
        "module_bare_specifier",
        "\"bare\". Relative references must start with either \"/\", \"./\", or \"../\".",
        "'bare': relative references must start with \"/\", \"./\" or \"../\", or the specifier must be in an import map",
    );
    let got: BTreeMap<&str, Vec<String>> =
        MODULES.iter().map(|(name, source)| (*name, run(name, source, "__log", want[name].len()))).collect();
    let wrong: Vec<_> = want.iter().filter(|(name, rows)| got[*name] != **rows).map(|(name, rows)| (name, rows, &got[name])).collect();
    assert!(wrong.is_empty(), "(case, Chrome, here): {wrong:#?}");
}

/// The promise of an `import()` is rejected with the exception itself, of its own kind.
#[test]
fn a_failed_import_rejects_with_what_went_wrong() {
    let source = "for (const u of ['./not_there.js', 'bare', './module_throws_error.js', './module_does_not_parse.js', './module_missing_export.js'])\n  import(u).catch(function (e) { __log.push('import ' + u + ': ' + e); });\n";
    let mut got = run("dynamic_import", source, "__log", 5);
    got.sort();
    let chrome: serde_json::Value = serde_json::from_str(CHROME).expect("cft148.json");
    let mut want: Vec<String> = serde_json::from_value(chrome["cases"]["dynamic_import"]["log"].clone()).unwrap();
    want.sort();
    for row in &mut want {
        *row = row.replace(CHROME_SYNTAX, OWN_SYNTAX);
    }
    // The recording has no origin in its URLs.
    let at = "imported module: ";
    for row in &mut got {
        if let Some((head, url)) = row.split_once(at) {
            *row = format!("{head}{at}{}", Url::parse(url).unwrap_or_else(|e| panic!("{e}: {url}")).path());
        }
    }
    // The wording for a name the import map cannot place is the engine's own.
    let kind = |rows: &[String]| -> Vec<String> {
        let own = ["import bare: "];
        rows.iter()
            .map(|row| match own.iter().find(|own| row.starts_with(**own)) {
                Some(own) => format!("{own}{}", row[own.len()..].split(':').next().unwrap_or("")),
                None => row.clone(),
            })
            .collect()
    };
    assert_eq!(kind(&got), kind(&want), "{got:#?}");
}

/// The promise of an `import()` waits for the module's top-level `await`.
#[test]
fn an_import_waits_for_a_module_that_awaits() {
    let source = "import('./module_slow.js').then(function (ns) { __log.push('resolved with ' + ns.value + ', done ' + window.slowDone); });\n";
    let chrome: serde_json::Value = serde_json::from_str(CHROME).expect("cft148.json");
    let want: Vec<String> = serde_json::from_value(chrome["cases"]["dynamic_import_waits"]["log"].clone()).unwrap();
    assert_eq!(run("dynamic_import_waits", source, "__log", 1), want);
}
