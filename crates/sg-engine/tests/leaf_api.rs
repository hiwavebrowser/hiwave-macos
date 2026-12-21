//! SG1 section 10: the `Engine` trait and its `Outcome` live in a leaf crate, so the heap, object model and interpreter
//! can implement and test against it without pulling Boa (through `rustkit-js`) into their dependency graph.
//! Run by `cargo test -p sg-engine --test leaf_api` (the engine suite of the sg-* crates).

use std::process::Command;

fn workspace_packages() -> Vec<serde_json::Value> {
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--no-deps", "--manifest-path"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .output()
        .expect("run cargo metadata");
    assert!(out.status.success(), "cargo metadata failed: {}", String::from_utf8_lossy(&out.stderr));
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).expect("metadata is JSON");
    meta["packages"].as_array().expect("packages").clone()
}

fn dependencies_of(packages: &[serde_json::Value], name: &str) -> Option<Vec<String>> {
    let package = packages.iter().find(|p| p["name"] == name)?;
    let deps = package["dependencies"].as_array().expect("dependencies");
    Some(deps.iter().map(|d| d["name"].as_str().expect("dependency name").to_owned()).collect())
}

#[test]
fn the_engine_trait_lives_in_a_leaf_crate_with_no_dependencies() {
    let packages = workspace_packages();
    let api = dependencies_of(&packages, "sg-engine-api").expect("crate sg-engine-api is a workspace member");
    assert!(api.is_empty(), "sg-engine-api must be a leaf, it depends on {api:?}");
}

#[test]
fn sg_engine_reaches_boa_and_the_api_but_the_api_does_not_reach_boa() {
    let packages = workspace_packages();
    let shell = dependencies_of(&packages, "sg-engine").expect("sg-engine is a workspace member");
    assert!(shell.iter().any(|d| d == "sg-engine-api"), "sg-engine depends on {shell:?}");
    assert!(shell.iter().any(|d| d == "rustkit-js"), "BoaEngine stays in sg-engine: {shell:?}");
}

#[test]
fn the_names_sg_engine_exports_are_the_api_crates_types() {
    // One trait, not two: a type implementing it through either path is the same engine.
    fn same<T: sg_engine_api::Engine>() {}
    same::<sg_engine::BoaEngine>();
    let outcome: sg_engine_api::Outcome = sg_engine::Outcome { lines: vec![], end: sg_engine::End::Normal };
    assert_eq!(outcome.render(), "# ok\n");
}
