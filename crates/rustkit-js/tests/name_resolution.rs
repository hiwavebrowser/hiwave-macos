//! GLOBAL/LEXICAL NAME RESOLUTION (overlap item 4), HIWAVE PATCH (name-resolution): a name read
//! from a remembered or fast-path binding still means what the full resolution gives, in the cases
//! that move a name: a later script's `let` that shadows a global property, a `const`, a deleted
//! and re-created global, a getter on the global object replaced by a data property, `with`
//! (a name the object has, has not, loses part-way, hides by @@unscopables, or shadows a global),
//! vars a direct eval adds, shadows or deletes, TDZ reads by a closure, and outer variables read
//! in loops (nested, block-scoped). Each site is read several times so a memo from the first read
//! is used by the later ones.
//!
//! The expected text is Chrome for Testing 148.0.7778.216's result for the same scripts
//! (`name_resolution_probe.js`, run as <script> elements in order), from
//! `tools/parity_oracle/name_resolution_log.mjs`. Runs in `cargo test -p rustkit-js` (CI and the
//! batch gate).

use rustkit_js::{JsRuntime, JsValue};

const PROBE: &str = include_str!("name_resolution_probe.js");

const EXPECTED: &str = "1|prop|object|6|5|ReferenceError|prop|lexical|late|lexical|prop|1|object|const|TypeError|80|ReferenceError|7|0datadata|3|local,local,local|obj,obj,obj|a,local,local|local|shadow,shadow,1|none,none,none,e,e,e|outer,outer,eval,eval|1,none|1,local|1|ReferenceError,ReferenceError,v,v|30|ababab|0,1,2";

#[test]
fn names_resolve_as_chrome_resolves_them_across_scripts() {
    let mut rt = JsRuntime::new().unwrap();
    for (i, script) in PROBE.split("//--- script\n").enumerate() {
        rt.evaluate_script(script).unwrap_or_else(|e| panic!("script {i}: {e:?}"));
    }
    match rt.evaluate_script("__out.join('|')").unwrap() {
        JsValue::String(s) => assert_eq!(s, EXPECTED),
        other => panic!("{other:?}"),
    }
}
