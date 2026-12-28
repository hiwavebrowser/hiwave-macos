//! Verifies that all of HiWave's own browser setup scripts in `crates/rustkit-bindings/src/` parse and compile
//! cleanly on Striped Gorilla's real bytecode compiler (no stand-ins).
use sg_bytecode::{compile, Function};
use std::collections::BTreeMap;
use std::path::Path;

fn collect_stubs(f: &Function, all: &mut BTreeMap<&'static str, u32>, total: &mut u32) {
    *total += 1;
    if let Some(what) = f.not_built {
        *all.entry(what).or_default() += 1;
    }
    for g in &f.functions {
        collect_stubs(g, all, total);
    }
}

fn wrap_host_script(text: &str) -> String {
    format!("this.__own = (function (__rk, __a, __realm) {{\n{text}\n}})")
}

#[test]
fn browser_own_scripts_compile_without_unexpected_stubs() {
    std::thread::Builder::new()
        .name("own-scripts-compile".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustkit-bindings/src");
            let read_dir_js = |dir: &str| {
                let mut found: Vec<_> = std::fs::read_dir(root.join(dir))
                    .expect("bindings js directory")
                    .map(|e| e.unwrap().path())
                    .filter(|p| p.extension().is_some_and(|x| x == "js"))
                    .collect();
                found.sort();
                found
            };

            let mut units: Vec<(String, String)> = Vec::new();
            for path in read_dir_js(".").into_iter().chain(read_dir_js("dom")) {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                units.push((name, std::fs::read_to_string(&path).unwrap()));
            }
            let dom_js: String = read_dir_js("dom/js").iter().map(|p| std::fs::read_to_string(p).unwrap()).collect();
            units.push(("dom/js/01-09".into(), dom_js));
            assert!(units.len() >= 50, "expected at least 50 browser script units, found {}", units.len());

            // Known legacy units that intentionally use `with (...)` (deferred until `with` lands).
            let allowed_stub_units = ["web_legacy.js", "web_scripts.js"];
            let mut failures = Vec::new();
            let mut whole = 0u32;

            for (name, text) in &units {
                match compile(&wrap_host_script(text), 8 * 1024 * 1024) {
                    Err(e) => failures.push(format!("{name} ({} bytes): compile failed: {e:?}", text.len())),
                    Ok(main) => {
                        let (mut stubs, mut funcs) = (BTreeMap::new(), 0);
                        collect_stubs(&main, &mut stubs, &mut funcs);
                        if stubs.is_empty() {
                            whole += 1;
                        } else if !allowed_stub_units.contains(&name.as_str()) {
                            failures.push(format!("{name} ({funcs} funcs): unexpected stubs: {stubs:?}"));
                        }
                    }
                }
            }

            assert!(
                failures.is_empty(),
                "browser script compilation regressions ({whole}/{} whole):\n{}",
                units.len(),
                failures.join("\n")
            );
            assert!(whole + (allowed_stub_units.len() as u32) >= units.len() as u32);
        })
        .expect("spawn compiler thread")
        .join()
        .expect("own_scripts_compile panicked");
}
