//! The module host (module.rs). The "network" here is a map of URL to
//! source; what is under test is the graph, the identity rules and the
//! failure modes, none of which need a socket.

use crate::{FetchedModule, JsRuntime, JsValue, ModuleHandle, ModuleState, WantedModule};
use std::collections::HashMap;

struct Site {
    files: HashMap<&'static str, &'static str>,
    /// URL -> the URL it is "served from" after a redirect.
    redirects: HashMap<&'static str, &'static str>,
    asked: Vec<String>,
}

impl Site {
    fn new(files: &[(&'static str, &'static str)]) -> Self {
        Self {
            files: files.iter().cloned().collect(),
            redirects: HashMap::new(),
            asked: Vec::new(),
        }
    }

    /// Fetch what the graph has asked for until it asks for nothing more.
    fn serve(&mut self, rt: &mut JsRuntime) {
        loop {
            let requests = rt.take_module_requests();
            if requests.is_empty() {
                return;
            }
            for wanted in requests {
                let url = wanted.url.clone();
                self.asked.push(url.clone());
                let served = self.redirects.get(url.as_str()).copied().unwrap_or(url.as_str());
                let outcome = match self.files.get(served) {
                    Some(source) => Ok(FetchedModule {
                        final_url: served.to_string(),
                        source: source.to_string(),
                    }),
                    None => Err(format!("404 for {url}")),
                };
                rt.supply_module(&wanted, outcome);
            }
        }
    }
}

fn runtime() -> JsRuntime {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_module_base("https://site.test/page/index.html");
    rt.evaluate_script("var log = [];").unwrap();
    rt
}

fn run(rt: &mut JsRuntime, site: &mut Site, url: &str) -> (ModuleHandle, ModuleState) {
    let source = site.files.get(url).copied().unwrap_or_else(|| panic!("no root {url}"));
    let handle = rt.begin_module(url, source).expect("parses");
    site.serve(rt);
    let state = rt.poll_module(&handle);
    (handle, state)
}

fn log(rt: &mut JsRuntime) -> String {
    match rt.evaluate_script("log.join(',')").unwrap() {
        JsValue::String(s) => s,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_module_with_no_imports_runs() {
    let mut rt = runtime();
    let mut site = Site::new(&[("https://site.test/a.js", "log.push('a'); export const x = 1;")]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(log(&mut rt), "a");
    assert!(site.asked.is_empty(), "no import, nothing asked");
}

/// Dependencies run first, in import order, and a module two others import
/// runs once.
#[test]
fn a_graph_evaluates_dependencies_first_and_each_module_once() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import './b.js'; import './c.js'; log.push('a');"),
        ("https://site.test/b.js", "import './d.js'; log.push('b');"),
        ("https://site.test/c.js", "import './d.js'; log.push('c');"),
        ("https://site.test/d.js", "log.push('d');"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(log(&mut rt), "d,b,c,a");
    assert_eq!(site.asked.len(), 3, "d was asked for once: {:?}", site.asked);
}

/// A specifier resolves against the importing module's URL, not the page's.
#[test]
fn specifiers_resolve_against_the_importing_module() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/app/main.js", "import '../lib/util.js'; import '/root.js'; import 'https://cdn.test/x.js'; log.push('main');"),
        ("https://site.test/lib/util.js", "import './deep/inner.js'; log.push('util');"),
        ("https://site.test/lib/deep/inner.js", "log.push('inner');"),
        ("https://site.test/root.js", "log.push('root');"),
        ("https://cdn.test/x.js", "log.push('x');"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/app/main.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(log(&mut rt), "inner,util,root,x,main");
    assert_eq!(
        site.asked,
        vec![
            "https://site.test/lib/util.js",
            "https://site.test/root.js",
            "https://cdn.test/x.js",
            "https://site.test/lib/deep/inner.js",
        ]
    );
}

#[test]
fn a_bare_specifier_fails_without_asking_for_anything() {
    let mut rt = runtime();
    let mut site = Site::new(&[("https://site.test/a.js", "import 'react'; log.push('a');")]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    match state {
        ModuleState::Failed(message) => assert!(message.contains("react"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert!(site.asked.is_empty());
    assert_eq!(log(&mut rt), "", "no module code ran");
}

/// A missing dependency, a malformed one and a link error each fail the
/// whole graph before any of its code runs.
#[test]
fn a_graph_that_cannot_be_loaded_runs_none_of_it() {
    // Missing.
    let mut rt = runtime();
    let mut site = Site::new(&[("https://site.test/a.js", "import './gone.js'; log.push('a');")]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert!(matches!(state, ModuleState::Failed(_)), "{state:?}");
    assert_eq!(log(&mut rt), "");

    // A syntax error in a dependency.
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import './bad.js'; log.push('a');"),
        ("https://site.test/bad.js", "export const = ;"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert!(matches!(state, ModuleState::Failed(_)), "{state:?}");
    assert_eq!(log(&mut rt), "");

    // An import the dependency does not export.
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import { nope } from './b.js'; log.push('a');"),
        ("https://site.test/b.js", "log.push('b'); export const yes = 1;"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert!(matches!(state, ModuleState::Failed(_)), "{state:?}");
    assert_eq!(log(&mut rt), "", "linking failed before b ran");
}

#[test]
fn a_syntax_error_in_the_root_is_reported_before_anything_is_asked() {
    let mut rt = runtime();
    let error = rt.begin_module("https://site.test/a.js", "import './b.js'; let = = 1;").unwrap_err();
    assert!(!error.is_empty());
    assert!(rt.take_module_requests().is_empty());
}

#[test]
fn an_exception_while_evaluating_is_threw_not_failed() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import './b.js'; log.push('a');"),
        ("https://site.test/b.js", "log.push('b'); throw new Error('boom');"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    match state {
        ModuleState::Threw(message) => assert!(message.contains("boom"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(log(&mut rt), "b", "b ran, a did not");
}

/// Two scripts naming one module share it. A redirect that lands on a URL
/// already loaded is another module, which runs too (Chrome 148).
#[test]
fn one_url_is_one_module_and_a_redirect_to_it_another() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import './lib.js'; log.push('a');"),
        ("https://site.test/b.js", "import './old-lib.js'; log.push('b');"),
        ("https://site.test/lib.js", "log.push('lib');"),
    ]);
    // old-lib.js is served from lib.js.
    site.redirects.insert("https://site.test/old-lib.js", "https://site.test/lib.js");

    let (_, a) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(a, ModuleState::Done);
    let (_, b) = run(&mut rt, &mut site, "https://site.test/b.js");
    assert_eq!(b, ModuleState::Done);
    assert_eq!(log(&mut rt), "lib,a,lib,b");

    // Starting the same URL again is the same module, not a second run.
    let again = rt.begin_module("https://site.test/a.js", "log.push('SECOND');").unwrap();
    assert_eq!(rt.poll_module(&again), ModuleState::Done);
    assert_eq!(log(&mut rt), "lib,a,lib,b");
}

#[test]
fn a_cycle_loads_and_runs() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import { b } from './b.js'; export const a = 'A'; log.push('a:' + b);"),
        ("https://site.test/b.js", "import './a.js'; export const b = 'B'; log.push('b');"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(log(&mut rt), "b,a:B");
}

/// A top-level `await` that needs a later job: the module is Evaluating,
/// then Done once the job has run.
#[test]
fn top_level_await_finishes_when_its_promise_does() {
    let mut rt = runtime();
    let mut site = Site::new(&[(
        "https://site.test/a.js",
        "log.push('before'); await Promise.resolve(); log.push('after');",
    )]);
    let (handle, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert!(matches!(state, ModuleState::Done | ModuleState::Evaluating), "{state:?}");
    assert_eq!(rt.poll_module(&handle), ModuleState::Done);
    assert_eq!(log(&mut rt), "before,after");
}

#[test]
fn import_meta_url_is_where_the_module_was_served_from() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/dir/a.js", "import './b.js'; log.push(import.meta.url);"),
        ("https://site.test/dir/b.js", "log.push(import.meta.url);"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/dir/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(log(&mut rt), "https://site.test/dir/b.js,https://site.test/dir/a.js");
}

/// Module code sees the page's globals and a module's own bindings stay out
/// of the global scope.
#[test]
fn module_scope_is_not_global_scope() {
    let mut rt = runtime();
    rt.evaluate_script("var fromPage = 'page';").unwrap();
    let mut site = Site::new(&[(
        "https://site.test/a.js",
        "var local = 1; log.push(typeof fromPage + ':' + typeof local + ':' + typeof this);",
    )]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(log(&mut rt), "string:number:undefined");
    match rt.evaluate_script("typeof local").unwrap() {
        JsValue::String(s) => assert_eq!(s, "undefined"),
        other => panic!("{other:?}"),
    }
}

/// The host is never asked for the same URL twice, however many modules
/// import it.
#[test]
fn a_url_is_asked_for_once() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import './x.js'; import './y.js'; import './x.js';"),
        ("https://site.test/x.js", "import './y.js';"),
        ("https://site.test/y.js", "log.push('y');"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(site.asked.len(), 2, "{:?}", site.asked);
}

// ---- import maps and dynamic import()

fn runtime_with_map(map: &str) -> JsRuntime {
    let mut rt = runtime();
    let warnings = rt.add_import_map(map).expect("a usable import map");
    assert!(warnings.is_empty(), "{warnings:?}");
    rt
}

#[test]
fn a_modules_integrity_is_its_elements_else_the_import_maps_and_the_first_one_counts() {
    let mut rt = runtime_with_map(r#"{ "integrity": { "/a.js": "sha256-map", "/b.js": "sha256-map" } }"#);
    rt.add_import_map(r#"{ "integrity": { "/a.js": "sha256-later", "/c.js": "sha256-later" } }"#).unwrap();
    let of = |rt: &JsRuntime, path: &str| rt.module_integrity(&format!("https://site.test{path}"));
    rt.name_module("https://site.test/b.js", Some("sha256-element"));
    rt.name_module("https://site.test/b.js", Some("sha256-second"));
    // An element with no attribute is the first too: the import map's counts.
    rt.name_module("https://site.test/c.js", None);
    rt.name_module("https://site.test/c.js", Some("sha256-second"));
    assert_eq!(of(&rt, "/a.js").as_deref(), Some("sha256-map"));
    assert_eq!(of(&rt, "/b.js").as_deref(), Some("sha256-element"));
    assert_eq!(of(&rt, "/c.js").as_deref(), Some("sha256-later"));
    assert_eq!(of(&rt, "/none.js"), None);
    // Already asked for: an element that names it later takes what the first request gets.
    rt.begin_module("https://site.test/page/root.js", "import '/d.js';").unwrap();
    rt.name_module("https://site.test/d.js", Some("sha256-late"));
    assert_eq!(of(&rt, "/d.js"), None);

    let warnings = rt.add_import_map(r#"{ "integrity": { "bare": "sha256-x", "/e.js": 1 } }"#).unwrap();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(rt.add_import_map(r#"{ "integrity": [] }"#).is_err());
}

/// The github case: a module imports a bare specifier the page's import map
/// names.
#[test]
fn a_bare_specifier_resolves_through_the_import_map() {
    let mut rt = runtime_with_map(r#"{ "imports": { "react": "https://cdn.test/react.js", "lib": "/vendor/lib.js" } }"#);
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import 'react'; import 'lib'; log.push('a');"),
        ("https://cdn.test/react.js", "log.push('react');"),
        ("https://site.test/vendor/lib.js", "log.push('lib');"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(log(&mut rt), "react,lib,a");
    assert_eq!(site.asked, vec!["https://cdn.test/react.js", "https://site.test/vendor/lib.js"]);
}

#[test]
fn the_longest_matching_prefix_wins_and_the_rest_is_appended() {
    let mut rt = runtime_with_map(
        r#"{ "imports": { "util/": "/u/", "util/deep/": "https://cdn.test/d/", "exact": "/exact.js", "exact/": "/exact-dir/" } }"#,
    );
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import 'util/x.js'; import 'util/deep/y.js'; import 'exact'; import 'exact/z.js';"),
        ("https://site.test/u/x.js", ""),
        ("https://cdn.test/d/y.js", ""),
        ("https://site.test/exact.js", ""),
        ("https://site.test/exact-dir/z.js", ""),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    let mut asked = site.asked.clone();
    asked.sort();
    assert_eq!(
        asked,
        vec![
            "https://cdn.test/d/y.js",
            "https://site.test/exact-dir/z.js",
            "https://site.test/exact.js",
            "https://site.test/u/x.js",
        ]
    );
}

/// A scope applies to the modules under its prefix, before the top-level map.
#[test]
fn scopes_apply_to_their_referrers_first() {
    let mut rt = runtime_with_map(
        r#"{ "imports": { "dep": "/top/dep.js" }, "scopes": { "/app/": { "dep": "/scoped/dep.js" }, "/app/inner/": { "dep": "/inner/dep.js" } } }"#,
    );
    let mut site = Site::new(&[
        ("https://site.test/root.js", "import 'dep'; import './app/mid.js'; import './app/inner/deep.js';"),
        ("https://site.test/app/mid.js", "import 'dep';"),
        ("https://site.test/app/inner/deep.js", "import 'dep';"),
        ("https://site.test/top/dep.js", ""),
        ("https://site.test/scoped/dep.js", ""),
        ("https://site.test/inner/dep.js", ""),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/root.js");
    assert_eq!(state, ModuleState::Done);
    for expected in ["https://site.test/top/dep.js", "https://site.test/scoped/dep.js", "https://site.test/inner/dep.js"] {
        assert!(site.asked.iter().any(|u| u == expected), "{expected} not asked: {:?}", site.asked);
    }
}

#[test]
fn a_null_address_blocks_the_specifier_and_asks_for_nothing() {
    let mut rt = runtime_with_map(r#"{ "imports": { "blocked": null, "blocked-dir/": null } }"#);
    let mut site = Site::new(&[("https://site.test/a.js", "import 'blocked'; log.push('a');")]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    match state {
        ModuleState::Failed(m) => assert!(m.contains("blocked"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert!(site.asked.is_empty());
    let mut site = Site::new(&[("https://site.test/b.js", "import 'blocked-dir/x.js';")]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/b.js");
    assert!(matches!(state, ModuleState::Failed(_)), "{state:?}");
}

/// A relative or absolute specifier can be remapped too: keys are normalised
/// to URLs.
#[test]
fn a_url_specifier_can_be_remapped() {
    let mut rt = runtime_with_map(
        r#"{ "imports": { "./old.js": "./new.js", "https://cdn.test/v1/x.js": "https://cdn.test/v2/x.js" } }"#,
    );
    let mut site = Site::new(&[
        ("https://site.test/page/a.js", "import './old.js'; import 'https://cdn.test/v1/x.js';"),
        ("https://site.test/page/new.js", ""),
        ("https://cdn.test/v2/x.js", ""),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/page/a.js");
    assert_eq!(state, ModuleState::Done);
    assert_eq!(site.asked, vec!["https://site.test/page/new.js", "https://cdn.test/v2/x.js"]);
}

#[test]
fn bad_entries_are_dropped_with_a_warning_and_a_bad_document_changes_nothing() {
    let mut rt = runtime();
    let warnings = rt
        .add_import_map(r#"{ "imports": { "good": "/g.js", "bare-address": "not-a-url", "dir/": "/no-slash", "num": 5, "": "/x.js" } }"#)
        .unwrap();
    assert_eq!(warnings.len(), 4, "{warnings:?}");
    assert!(rt.add_import_map("{ not json").is_err());
    assert!(rt.add_import_map("[]").is_err());
    assert!(rt.add_import_map(r#"{ "imports": [] }"#).is_err());
    assert!(rt.add_import_map(r#"{ "scopes": { "/a/": 3 } }"#).is_err());
    let mut site = Site::new(&[
        ("https://site.test/a.js", "import 'good';"),
        ("https://site.test/g.js", ""),
        ("https://site.test/b.js", "import 'bare-address';"),
        ("https://site.test/c.js", "import 'dir/x';"),
    ]);
    assert_eq!(run(&mut rt, &mut site, "https://site.test/a.js").1, ModuleState::Done);
    for url in ["https://site.test/b.js", "https://site.test/c.js"] {
        assert!(matches!(run(&mut rt, &mut site, url).1, ModuleState::Failed(_)), "{url}");
    }
}

#[test]
fn a_later_map_adds_keys_and_never_overrides_an_earlier_one() {
    let mut rt = runtime_with_map(r#"{ "imports": { "a": "/first/a.js" } }"#);
    rt.add_import_map(r#"{ "imports": { "a": "/second/a.js", "b": "/second/b.js" } }"#).unwrap();
    let mut site = Site::new(&[
        ("https://site.test/m.js", "import 'a'; import 'b';"),
        ("https://site.test/first/a.js", ""),
        ("https://site.test/second/b.js", ""),
    ]);
    assert_eq!(run(&mut rt, &mut site, "https://site.test/m.js").1, ModuleState::Done);
    assert_eq!(site.asked, vec!["https://site.test/first/a.js", "https://site.test/second/b.js"]);
}

/// import() from a classic script: the host is asked, then the promise
/// resolves with the namespace (or rejects when the host has no answer).
#[test]
fn dynamic_import_is_recorded_then_resolves_or_rejects() {
    let mut rt = runtime();
    rt.evaluate_script(
        "import('./dyn.js').then(function (m) { log.push('dyn:' + m.value + ':' + m.default); }, function (e) { log.push('rej:' + e.name); }); \
         import('./gone.js').then(function () { log.push('GONE-RESOLVED'); }, function (e) { log.push('gone:' + e.name); }); \
         import('bare').then(function () {}, function (e) { log.push('bare:' + e.name); });",
    )
    .unwrap();
    let mut site = Site::new(&[("https://site.test/page/dyn.js", "export const value = 7; export default 'd'; log.push('dyn ran');")]);
    site.serve(&mut rt);
    assert_eq!(site.asked, vec!["https://site.test/page/dyn.js", "https://site.test/page/gone.js"], "relative to the document");
    assert_eq!(log(&mut rt), "bare:TypeError,dyn ran,dyn:7:d,gone:TypeError");
}

/// A dynamic import from inside a module resolves against that module.
#[test]
fn a_dynamic_import_inside_a_module_resolves_against_it() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/app/main.js", "import('./lazy.js').then(function (m) { log.push('lazy:' + m.x); });"),
        ("https://site.test/app/lazy.js", "export const x = 'L';"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/app/main.js");
    assert_eq!(state, ModuleState::Done);
    site.serve(&mut rt);
    assert_eq!(site.asked, vec!["https://site.test/app/lazy.js"]);
    assert_eq!(log(&mut rt), "lazy:L");
}

/// A dynamic import that stays pending across multiple intermediate turns / run_jobs calls
/// resumes cleanly and resolves once the host supplies the module.
#[test]
fn dynamic_import_pending_across_multiple_run_jobs_resolves() {
    let mut rt = runtime();
    // 1. Initiate dynamic import - enters pending state waiting for network fetch
    rt.evaluate_script(
        "import('./delayed.js').then(function (m) { log.push('resolved:' + m.val); });",
    )
    .unwrap();
    assert_eq!(
        rt.take_module_requests(),
        vec!["https://site.test/page/delayed.js"]
    );
    assert_eq!(log(&mut rt), ""); // Not resolved yet

    // 2. Multiple intermediate script evaluations and run_jobs calls while fetch is in-flight
    rt.evaluate_script("log.push('intermediate turn 1');").unwrap();
    rt.evaluate_script("log.push('intermediate turn 2');").unwrap();
    assert_eq!(log(&mut rt), "intermediate turn 1,intermediate turn 2");

    // 3. Now supply the fetched module and let jobs run to resolve
    rt.supply_module(
        "https://site.test/page/delayed.js",
        Ok(FetchedModule {
            final_url: "https://site.test/page/delayed.js".into(),
            source: "export const val = 42;".into(),
        }),
    );
    assert_eq!(
        log(&mut rt),
        "intermediate turn 1,intermediate turn 2,resolved:42"
    );
}

/// Two runtimes running simultaneously must own distinct executor contexts without
/// global placeholder aliasing or cross-talk, even with concurrent pending imports.
#[test]
fn two_runtimes_execute_concurrently_without_aliasing() {
    let mut rt1 = runtime();
    let mut rt2 = runtime();

    // 1. Both runtimes evaluate code and initiate separate pending dynamic imports
    rt1.evaluate_script(
        "import('./mod1.js').then(function (m) { log.push('rt1:' + m.val); });",
    )
    .unwrap();
    rt2.evaluate_script(
        "import('./mod2.js').then(function (m) { log.push('rt2:' + m.val); });",
    )
    .unwrap();

    assert_eq!(rt1.take_module_requests(), vec!["https://site.test/page/mod1.js"]);
    assert_eq!(rt2.take_module_requests(), vec!["https://site.test/page/mod2.js"]);

    // 2. Interleaved evaluation across both runtimes
    rt1.evaluate_script("log.push('turn1');").unwrap();
    rt2.evaluate_script("log.push('turn2');").unwrap();

    // 3. Resolve rt2 first
    rt2.supply_module(
        "https://site.test/page/mod2.js",
        Ok(FetchedModule {
            final_url: "https://site.test/page/mod2.js".into(),
            source: "export const val = 'B';".into(),
        }),
    );
    assert_eq!(log(&mut rt2), "turn2,rt2:B");
    assert_eq!(log(&mut rt1), "turn1"); // rt1 still pending, unaffected

    // 4. Resolve rt1
    rt1.supply_module(
        "https://site.test/page/mod1.js",
        Ok(FetchedModule {
            final_url: "https://site.test/page/mod1.js".into(),
            source: "export const val = 'A';".into(),
        }),
    );
    assert_eq!(log(&mut rt1), "turn1,rt1:A");

    // 5. Dropping rt1 leaves rt2 functioning normally
    drop(rt1);
    let val = rt2.evaluate_script("10 + 20").unwrap();
    assert!(matches!(val, JsValue::Number(n) if n == 30.0));
}

/// A runtime dropped or cancelled while a dynamic import is pending must cleanly
/// unwind its executor state, cancel pending futures, and release resources
/// without panicking, leaking memory, or triggering use-after-free.
#[test]
fn cancellation_and_teardown_during_pending_import_cleans_up_safely() {
    // Case A: Dynamic import is cancelled via error supply, runtime recovers and stays usable
    {
        let mut rt = runtime();
        rt.evaluate_script(
            "import('./cancel.js').then(function () { log.push('RESOLVED'); }, function (e) { log.push('cancelled:' + e.name); });",
        )
        .unwrap();
        assert_eq!(rt.take_module_requests(), vec!["https://site.test/page/cancel.js"]);

        // Supply error to reject the pending fetch
        rt.supply_module(
            "https://site.test/page/cancel.js",
            Err("Module fetch cancelled".to_string()),
        );
        assert_eq!(log(&mut rt), "cancelled:TypeError");

        // Runtime remains completely usable
        let res = rt.evaluate_script("'alive'").unwrap();
        assert!(matches!(res, JsValue::String(s) if s == "alive"));
    }

    // Case B: Runtime is dropped directly while dynamic import is in-flight
    {
        let mut rt = runtime();
        rt.evaluate_script(
            "import('./never_supplied.js').then(function (m) { log.push(m); });",
        )
        .unwrap();
        assert_eq!(rt.take_module_requests(), vec!["https://site.test/page/never_supplied.js"]);
        // Dropping the runtime with a pending import must not panic or trigger undefined behavior
        drop(rt);
    }
}

// ── One module map per realm (FRAME-MODULE-MAP) ─────────────────────────────
//
// A same-origin frame is a realm of the page's runtime with its own document,
// and a module map is a document's (HTML §8.1.5.5). Chrome 148: a second frame
// at the same module URLs runs them again, and a frame's import of a module
// the page already ran runs it again in the frame
// (docs/diagnostics/2026-11-21/frame_module_realm_cft148.json).

fn realm_log(rt: &mut JsRuntime, realm: crate::RealmId) -> String {
    let outer = rt.enter_realm(realm);
    let out = log(rt);
    rt.enter_realm(outer);
    out
}

#[test]
fn each_realm_runs_the_same_module_urls_once_of_its_own() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/main.js", "import { dep } from './dep.js'; log.push('main:' + dep);"),
        ("https://site.test/dep.js", "log.push('dep'); export const dep = 'v';"),
    ]);
    let (_, state) = run(&mut rt, &mut site, "https://site.test/main.js");
    assert_eq!(state, ModuleState::Done);
    let frame = rt.create_realm().unwrap();
    let outer = rt.enter_realm(frame);
    rt.evaluate_script("var log = [];").unwrap();
    let (handle, state) = run(&mut rt, &mut site, "https://site.test/main.js");
    assert_eq!(state, ModuleState::Done);
    // Started again in the same realm: the same module, not run twice.
    let again = rt.begin_module("https://site.test/main.js", site.files["https://site.test/main.js"]).unwrap();
    assert_eq!(again, handle);
    assert_eq!(rt.poll_module(&again), ModuleState::Done);
    rt.enter_realm(outer);
    assert_eq!(log(&mut rt), "dep,main:v");
    assert_eq!(realm_log(&mut rt, frame), "dep,main:v");
    assert_eq!(site.asked, vec!["https://site.test/dep.js", "https://site.test/dep.js"], "fetched once per realm");
}

/// An import a frame's realm is waiting for is answered in that realm even
/// when the page's turn takes the request and supplies it (the live loop
/// drains the runtime's requests from the page's bindings).
#[test]
fn a_frame_realms_import_supplied_from_the_page_is_parsed_in_the_frame() {
    let mut rt = runtime();
    let mut site = Site::new(&[
        ("https://site.test/main.js", "import { dep } from './dep.js'; log.push('main:' + dep);"),
        ("https://site.test/dep.js", "log.push('dep'); export const dep = 'v';"),
    ]);
    let frame = rt.create_realm().unwrap();
    let outer = rt.enter_realm(frame);
    rt.evaluate_script("var log = [];").unwrap();
    let handle = rt.begin_module("https://site.test/main.js", site.files["https://site.test/main.js"]).unwrap();
    rt.enter_realm(outer);
    site.serve(&mut rt);
    let outer = rt.enter_realm(frame);
    assert_eq!(rt.poll_module(&handle), ModuleState::Done);
    rt.enter_realm(outer);
    assert_eq!(realm_log(&mut rt, frame), "dep,main:v");
    assert_eq!(log(&mut rt), "", "nothing ran in the page");
}

/// A dropped realm's modules go with it; a new realm at the same URLs runs
/// them again.
#[test]
fn a_dropped_realms_modules_go_with_it() {
    let mut rt = runtime();
    let mut site = Site::new(&[("https://site.test/a.js", "log.push('a');")]);
    let first = rt.create_realm().unwrap();
    let outer = rt.enter_realm(first);
    rt.evaluate_script("var log = [];").unwrap();
    let (root, state) = run(&mut rt, &mut site, "https://site.test/a.js");
    assert_eq!(state, ModuleState::Done);
    rt.enter_realm(outer);
    assert!(rt.drop_realm(first));
    assert!(matches!(rt.poll_module(&root), ModuleState::Failed(_)));
    let second = rt.create_realm().unwrap();
    let outer = rt.enter_realm(second);
    rt.evaluate_script("var log = [];").unwrap();
    assert_eq!(run(&mut rt, &mut site, "https://site.test/a.js").1, ModuleState::Done);
    rt.enter_realm(outer);
    assert_eq!(realm_log(&mut rt, second), "a");
}

// ---- integrity rules, per document (Chrome for Testing 148.0.7778.216, recorded on local pages)

const V: &str = "https://site.test/v.js";

fn served(url: &str, source: &str) -> Result<FetchedModule, String> {
    Ok(FetchedModule { final_url: url.into(), source: source.into() })
}

fn wanted(url: &str, integrity: &str) -> WantedModule {
    WantedModule { url: url.into(), integrity: Some(integrity.into()), blob: None }
}

const IMPORT_V: &str = "import('/v.js').then(function () { log.push('ran'); }, function () { log.push('refused'); });";

#[test]
fn each_realm_holds_a_module_to_its_own_rule() {
    let mut rt = runtime();
    rt.evaluate_script(IMPORT_V).unwrap();
    let frame = rt.create_realm().unwrap();
    let outer = rt.enter_realm(frame);
    rt.evaluate_script("var log = [];").unwrap();
    rt.name_module(V, Some("sha256-x"));
    rt.evaluate_script(IMPORT_V).unwrap();
    rt.enter_realm(outer);
    assert_eq!(rt.take_module_requests(), vec![V.into(), wanted(V, "sha256-x")]);
    rt.supply_module(V, served(V, "log.push('v');"));
    assert_eq!(log(&mut rt), "v,ran");
    assert_eq!(realm_log(&mut rt, frame), "", "the page's answer is not the frame's");
    rt.supply_module(&wanted(V, "sha256-x"), Err("integrity".into()));
    assert_eq!(realm_log(&mut rt, frame), "refused");
    // The rules go with the document.
    assert!(rt.drop_realm(frame));
    let second = rt.create_realm().unwrap();
    let outer = rt.enter_realm(second);
    assert_eq!(rt.module_integrity(V), None);
    rt.enter_realm(outer);
}

#[test]
fn each_realm_has_its_own_import_map() {
    let map = r#"{ "imports": { "lib": "/lib.js" }, "integrity": { "/v.js": "sha256-map" } }"#;
    let mut rt = runtime_with_map(map);
    let frame = rt.create_realm().unwrap();
    let outer = rt.enter_realm(frame);
    assert_eq!(rt.module_integrity(V), None);
    rt.evaluate_script("var log = []; import('lib').catch(function (e) { log.push(e.name); });").unwrap();
    rt.enter_realm(outer);
    assert_eq!(realm_log(&mut rt, frame), "TypeError");
    assert_eq!(rt.module_integrity(V).as_deref(), Some("sha256-map"));
}

/// The URL is not fetched again, and the import settles.
#[test]
fn a_module_that_failed_stays_failed() {
    let mut rt = runtime();
    rt.evaluate_script(IMPORT_V).unwrap();
    assert_eq!(rt.take_module_requests(), vec![V]);
    rt.supply_module(V, Err("status 404".into()));
    rt.evaluate_script(IMPORT_V).unwrap();
    assert!(rt.take_module_requests().is_empty());
    assert_eq!(log(&mut rt), "refused,refused");
}

#[test]
fn a_redirect_does_not_answer_for_a_url_with_another_rule() {
    let mut rt = runtime_with_map(r#"{ "integrity": { "/v.js": "sha256-x" } }"#);
    rt.evaluate_script("import('/to-v.js').then(function () { log.push('moved'); });").unwrap();
    let asked = rt.take_module_requests();
    assert_eq!(asked, vec!["https://site.test/to-v.js"]);
    rt.supply_module(&asked[0], served(V, "log.push('v');"));
    assert_eq!(log(&mut rt), "v,moved");
    rt.evaluate_script(IMPORT_V).unwrap();
    assert_eq!(rt.take_module_requests(), vec![wanted(V, "sha256-x")]);
}

/// A script element's module is the one of the URL it named, and resolves its imports where it was served from.
#[test]
fn a_started_module_that_moved_is_the_module_of_the_url_asked_for() {
    let mut rt = runtime();
    rt.name_module("https://site.test/a.js", Some("sha256-x"));
    let source = "import './dep.js'; log.push(import.meta.url);";
    let handle = rt.begin_module_served("https://site.test/a.js", "https://site.test/moved/b.js", source).unwrap();
    let asked = rt.take_module_requests();
    assert_eq!(asked, vec!["https://site.test/moved/dep.js"]);
    rt.supply_module(&asked[0], served("https://site.test/moved/dep.js", ""));
    assert_eq!(rt.poll_module(&handle), ModuleState::Done);
    rt.evaluate_script("import('/a.js'); import('/moved/b.js');").unwrap();
    assert_eq!(rt.take_module_requests(), vec!["https://site.test/moved/b.js"]);
    assert_eq!(log(&mut rt), "https://site.test/moved/b.js");
}

/// An inserted module script's `src` is a URL, not a specifier.
#[test]
fn an_import_map_does_not_change_an_elements_src() {
    let mut rt = runtime_with_map(r#"{ "imports": { "/v.js": "/w.js" } }"#);
    rt.register_module_script_function("element").unwrap();
    rt.evaluate_script(&format!("import(element('{V}', 'sha256-x'));")).unwrap();
    assert_eq!(rt.take_module_requests(), vec![wanted(V, "sha256-x")]);
    rt.evaluate_script(IMPORT_V).unwrap();
    assert_eq!(rt.take_module_requests(), vec!["https://site.test/w.js"]);
    // A page's own use of the engine's prefix names nothing.
    rt.evaluate_script("import('rk-module-src:https://site.test/other.js').catch(function (e) { log.push(e.name); });").unwrap();
    assert!(rt.take_module_requests().iter().all(|w| w.url.starts_with("rk-module-src:")));
}

// ---- one source, the modules of several realms

/// Runs `url` in a new realm with `ready` run before it: the realm and how that ended.
fn in_new_realm(rt: &mut JsRuntime, site: &mut Site, ready: &str, url: &str) -> (crate::RealmId, ModuleState) {
    let realm = rt.create_realm().unwrap();
    let outer = rt.enter_realm(realm);
    rt.evaluate_script(&format!("var log = []; {ready}")).unwrap();
    let (_, state) = run(rt, site, url);
    rt.enter_realm(outer);
    (realm, state)
}

fn evaluate_in(rt: &mut JsRuntime, realm: crate::RealmId, script: &str) {
    let outer = rt.enter_realm(realm);
    rt.evaluate_script(script).unwrap();
    rt.enter_realm(outer);
}

const COUNTER: &str = "https://site.test/counter.js";
const USER: &str = "https://site.test/user.js";
const COUNTER_FILES: [(&str, &str); 2] = [
    (COUNTER, "export let n = 0; export function add() { n++; return n; } export const site = () => (t => t)`x`; log.push('counter');"),
    (USER, "import { n, add, site } from './counter.js'; log.push('user'); window.add = () => { add(); log.push(n); }; window.site = site;"),
];

#[test]
fn realms_share_a_modules_source_and_nothing_it_made() {
    let mut rt = runtime();
    let mut site = Site::new(&COUNTER_FILES);
    let before = rt.total_parses();
    let ready = "var window = globalThis;";
    let (first, state) = in_new_realm(&mut rt, &mut site, ready, USER);
    assert_eq!(state, ModuleState::Done);
    let parsed = rt.total_parses() - before;
    let (second, state) = in_new_realm(&mut rt, &mut site, ready, USER);
    assert_eq!(state, ModuleState::Done);
    // Each realm also parses its `ready` script. The two modules are parsed for the first one.
    assert_eq!((parsed, rt.total_parses() - before - parsed), (3, 1));
    // Long enough for compiled code, which they share.
    evaluate_in(&mut rt, first, "for (var i = 0; i < 40; i++) add(); log = log.slice(0, 2).concat(log.slice(-1));");
    evaluate_in(&mut rt, second, "add();");
    assert_eq!(realm_log(&mut rt, first), "counter,user,40");
    assert_eq!(realm_log(&mut rt, second), "counter,user,1");
    // A tagged template's object is one of its realm, and the same one each time there.
    for realm in [first, second] {
        evaluate_in(&mut rt, realm, "log = [site() === site(), site() instanceof Array, site().raw instanceof Array];");
        assert_eq!(realm_log(&mut rt, realm), "true,true,true");
    }
}

#[test]
fn a_module_that_throws_in_one_realm_runs_in_the_next() {
    const URL: &str = "https://site.test/may.js";
    let mut rt = runtime();
    let mut site = Site::new(&[(URL, "log.push('ran');\nif (fails) throw new Error('no');\nlog.push('after');")]);
    let (first, state) = in_new_realm(&mut rt, &mut site, "var fails = true;", URL);
    assert!(matches!(&state, ModuleState::Threw(text) if text.contains("no")), "{state:?}");
    let (second, state) = in_new_realm(&mut rt, &mut site, "var fails = false;", URL);
    assert_eq!(state, ModuleState::Done);
    let (third, state) = in_new_realm(&mut rt, &mut site, "var fails = true;", URL);
    assert!(matches!(state, ModuleState::Threw(_)), "{state:?}");
    assert_eq!([first, second, third].map(|realm| realm_log(&mut rt, realm)), ["ran", "ran,after", "ran"]);
}

#[test]
fn a_module_that_waits_does_so_in_each_realm() {
    const URL: &str = "https://site.test/waits.js";
    let mut rt = runtime();
    let mut site = Site::new(&[(URL, "log.push('ran'); await new Promise(r => { globalThis.go = r; }); log.push('after');")]);
    let (first, state) = in_new_realm(&mut rt, &mut site, "", URL);
    assert_eq!(state, ModuleState::Evaluating);
    let (second, state) = in_new_realm(&mut rt, &mut site, "", URL);
    assert_eq!(state, ModuleState::Evaluating);
    evaluate_in(&mut rt, second, "go();");
    assert_eq!([first, second].map(|realm| realm_log(&mut rt, realm)), ["ran", "ran,after"]);
    evaluate_in(&mut rt, first, "go();");
    assert_eq!([first, second].map(|realm| realm_log(&mut rt, realm)), ["ran,after", "ran,after"]);
}

/// The same source at two addresses: each names its own, in `import.meta` and in an error.
#[test]
fn a_modules_address_is_its_own_also_when_its_source_is_not() {
    let source = "log.push(import.meta.url, new Error('x').stack.includes(import.meta.url));";
    let addresses = [
        "https://site.test/one.js",
        "https://site.test/two.js",
        "https://site.test/page/index.html#inline-module-1",
        "https://site.test/page/index.html#inline-module-2",
    ];
    let mut rt = runtime();
    for _ in 0..2 {
        let realm = rt.create_realm().unwrap();
        let outer = rt.enter_realm(realm);
        rt.evaluate_script("var log = [];").unwrap();
        for address in addresses {
            let handle = rt.begin_module(address, source).unwrap();
            assert_eq!(rt.poll_module(&handle), ModuleState::Done);
        }
        // Asked for at one address and served from another: the second is the module's.
        let handle = rt.begin_module_served("https://site.test/asked.js", addresses[1], source).unwrap();
        assert_eq!(rt.poll_module(&handle), ModuleState::Done);
        rt.enter_realm(outer);
        let expected: Vec<String> = addresses.iter().chain([&addresses[1]]).map(|a| format!("{a},true")).collect();
        assert_eq!(realm_log(&mut rt, realm), expected.join(","));
    }
}

#[test]
fn a_changed_byte_is_another_module() {
    const URL: &str = "https://site.test/v.js";
    let mut rt = runtime();
    let mut seen = Vec::new();
    for source in ["log.push(1);", "log.push(2);", "log.push(;", "log.push(1);"] {
        let realm = rt.create_realm().unwrap();
        let outer = rt.enter_realm(realm);
        rt.evaluate_script("var log = [];").unwrap();
        match rt.begin_module(URL, source) {
            Ok(handle) => assert_eq!(rt.poll_module(&handle), ModuleState::Done),
            Err(error) => seen.push(error.split(':').next().unwrap_or_default().to_string()),
        }
        rt.enter_realm(outer);
        seen.push(realm_log(&mut rt, realm));
    }
    assert_eq!(seen, ["1", "2", "SyntaxError", "", "1"]);
}

// ---- a frame's module that waits, settled while the page's realm is the active one

/// A frame, and `log` in it. The page has it as `frame`.
fn frame_of(rt: &mut JsRuntime) -> crate::RealmId {
    let page = rt.current_realm();
    let frame = rt.create_realm().unwrap();
    rt.expose_realm_global(page, "frame", frame).unwrap();
    rt.evaluate_script("frame.log = new frame.Array();").unwrap();
    frame
}

/// Starts `url` in `frame`: what it needs waits for a call of the `go` it leaves in its global.
fn start_in(rt: &mut JsRuntime, frame: crate::RealmId, url: &str) -> ModuleHandle {
    let mut site = Site::new(&[
        ("https://site.test/dep.js", "log.push('waits'); export const v = await new Promise(a => { globalThis.go = a; }); log.push('goes on');"),
        ("https://site.test/main.js", "import { v } from './dep.js'; log.push('main ' + v);"),
        ("https://site.test/later.js", "import { v } from './dep.js'; await 0; log.push('later ' + v);"),
    ]);
    let page = rt.enter_realm(frame);
    let (handle, state) = run(rt, &mut site, url);
    rt.enter_realm(page);
    assert_eq!(state, ModuleState::Evaluating);
    handle
}

/// The logs are Chrome 148's. `modules`: whether the page has modules of its own.
#[test]
fn a_frames_module_that_waited_ends_in_the_frame() {
    for modules in [false, true] {
        for (url, went_on) in [("https://site.test/main.js", "main 5"), ("https://site.test/later.js", "later 5")] {
            let mut rt = runtime();
            if modules {
                let mut own = Site::new(&[("https://site.test/own.js", "import './two.js'; log.push('own');"), ("https://site.test/two.js", "log.push('two');")]);
                assert_eq!(run(&mut rt, &mut own, "https://site.test/own.js").1, ModuleState::Done);
            }
            let page_log = log(&mut rt);
            let frame = frame_of(&mut rt);
            let handle = start_in(&mut rt, frame, url);
            rt.evaluate_script("frame.go(5);").unwrap();
            assert_eq!(rt.poll_module(&handle), ModuleState::Done, "{url}, {modules}");
            assert_eq!(realm_log(&mut rt, frame), format!("waits,goes on,{went_on}"));
            assert_eq!(log(&mut rt), page_log, "nothing ran in the page");
        }
    }
}

/// Chrome 148 lets a removed frame's modules go on. Here a dropped realm is over, and its modules with it.
#[test]
fn a_dropped_frames_module_that_waited_does_nothing() {
    let mut rt = runtime();
    let frame = frame_of(&mut rt);
    start_in(&mut rt, frame, "https://site.test/main.js");
    rt.evaluate_script("var go = frame.go, theirs = frame.log;").unwrap();
    assert!(rt.drop_realm(frame));
    rt.evaluate_script("go(5);").unwrap();
    rt.evaluate_script("log.push(theirs.includes('main 5'), log.includes('main 5'));").unwrap();
    assert!(log(&mut rt).ends_with("false,false"), "{}", log(&mut rt));
}

/// A module's function makes the namespace object at its first use, which may be after its realm was dropped. The page
/// calls it. Its own modules, if it has any, are not taken for the frame's: it gets an error, and its jobs go on.
#[test]
fn a_dropped_frames_namespace_is_not_made_from_the_pages_modules() {
    for (modules, dropped) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut rt = runtime();
        let mut site = Site::new(&[
            ("https://site.test/own.js", "import * as two from './two.js'; log.push(two.v);"),
            ("https://site.test/two.js", "export const v = 1;"),
            ("https://site.test/dep.js", "export const v = 7;"),
            ("https://site.test/main.js", "import * as ns from './dep.js'; globalThis.look = () => { const all = ns; return Object.keys(all).join() + all.v; };"),
        ]);
        if modules {
            assert_eq!(run(&mut rt, &mut site, "https://site.test/own.js").1, ModuleState::Done);
        }
        let frame = frame_of(&mut rt);
        let page = rt.enter_realm(frame);
        assert_eq!(run(&mut rt, &mut site, "https://site.test/main.js").1, ModuleState::Done);
        rt.enter_realm(page);
        rt.evaluate_script("var look = frame.look;").unwrap();
        if dropped {
            assert!(rt.drop_realm(frame));
        }
        let look = "function see() { try { log.push(look()); } catch (e) { log.push(e.name); } }";
        rt.evaluate_script(&format!("{look} see(); Promise.resolve().then(see); Promise.resolve().then(() => log.push('on'));")).unwrap();
        let seen = if dropped { "TypeError" } else { "v7" };
        assert_eq!(log(&mut rt), format!("{}{seen},{seen},on", if modules { "1," } else { "" }));
    }
}

/// How many modules each of the realms parses that load one of `rounds` after the other.
fn parsed_by_realms(rounds: &[&[(String, String)]]) -> Vec<u64> {
    let mut rt = runtime();
    let mut parsed = Vec::new();
    for modules in rounds {
        let frame = frame_of(&mut rt);
        let page = rt.enter_realm(frame);
        let before = rt.total_parses();
        for (url, source) in *modules {
            rt.begin_module(url, source).expect("parses");
        }
        parsed.push(rt.total_parses() - before);
        rt.enter_realm(page);
    }
    parsed
}

/// A page may load more modules than are kept, each time in the same order.
#[test]
fn a_full_module_cache_keeps_what_it_has() {
    let of = |n: usize, source: &dyn Fn(usize) -> String| -> Vec<_> {
        (0..n).map(|i| (format!("https://site.test/{i}.js"), source(i))).collect()
    };
    let small = of(4200, &|i| format!("export const f = () => {i};"));
    assert_eq!(parsed_by_realms(&[&small, &small]), [4200, 104]);
    // Functions hold their text anyway. Without one only the cache does, and not for more than 8 MiB.
    let words = "x".repeat(900 << 10);
    let code = of(12, &|i| format!("export const f = () => {i}; '{words}'"));
    assert_eq!(parsed_by_realms(&[&code, &code]), [12, 0]);
    let data = of(12, &|i| format!("export const n = {i}; '{words}'"));
    let other = of(12, &|i| format!("export const m = {i}; '{words}'"));
    assert_eq!(parsed_by_realms(&[&data, &data, &other, &other]), [12, 3, 12, 3]);
    // One that is too long costs the others nothing.
    let mut long = of(4, &|i| format!("export const n = {i};"));
    long.push(("https://site.test/long.js".into(), format!("export const n = 1; '{}'", "x".repeat(9 << 20))));
    assert_eq!(parsed_by_realms(&[&long, &long]), [5, 1]);
}

/// What is behind a `blob:` URL goes with each request for it, and is the store's own bytes, not a copy for each.
#[test]
fn the_requests_for_one_blob_share_its_bytes() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_blob_random(|n| Some(vec![7; n]));
    let (url, kept) = rt.sg.blobs.borrow_mut().make(0, Some((vec![b' '; 1000], "text/javascript".to_string())));
    assert!(kept);
    rt.evaluate_script(&format!("import('{url}#1').catch(() => 0); import('{url}#2').catch(() => 0);")).unwrap();
    let blobs: Vec<_> = rt.take_module_requests().into_iter().map(|wanted| wanted.blob.expect("its bytes").bytes).collect();
    assert_eq!(blobs.len(), 2);
    assert!(std::sync::Arc::ptr_eq(&blobs[0], &blobs[1]));
}
