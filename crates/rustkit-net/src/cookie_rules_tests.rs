//! The jar against Chrome 148's recording (tools/parity_oracle/cookie_rules_log.mjs): `__Host-`, `__Secure-` and
//! `__Http-` names, Secure and HttpOnly cookies set again, and `Domain`. Suite: `cargo test -p rustkit-net --lib`.
//! Here and not in rustkit-http, which has no JSON reader.

use rustkit_http::{CookieJar, CookieSource, SiteAccess};
use url::Url;

/// Where ours differs: a host-only cookie and a `Domain` one of the same name, domain and path are two cookies in
/// Chrome and one here, in the jar and on disk.
const KNOWN: [(&str, &str); 1] = [("script beside httponly, parent domain", "a=1")];

#[test]
fn the_jar_keeps_what_chrome_keeps() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/cookie_rules_cases.json")).unwrap();
    let cases = recorded["cases"].as_object().unwrap();
    assert_eq!(cases.len(), 91);
    let mut wrong = Vec::new();
    for (name, case) in cases {
        let jar = CookieJar::new();
        let mut sent = String::new();
        for step in case["steps"].as_array().unwrap() {
            if step[0] == "wait" {
                std::thread::sleep(std::time::Duration::from_millis(step[1].as_u64().unwrap()));
                continue;
            }
            let url = Url::parse(step[0].as_str().unwrap()).unwrap();
            // What the request carries, before its response sets anything.
            sent = jar.header_for(&url, false, SiteAccess::SameSite).unwrap_or_default();
            if let Some(cookie) = step[1].as_str() {
                let source = if step[2] == "script" { CookieSource::Script } else { CookieSource::Http };
                jar.set(&url, cookie, source, SiteAccess::SameSite);
            }
        }
        let known = KNOWN.iter().find(|(known, _)| known == name).map(|(_, ours)| *ours);
        if sent != known.unwrap_or(case["sent"].as_str().unwrap()) {
            wrong.push(format!("{name}: Chrome {}, ours {sent:?}", case["sent"]));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
