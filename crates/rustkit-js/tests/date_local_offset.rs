//! Local dates on the days the clocks change, in five time zones. Pinned against Chrome for Testing 148.0.7778.216
//! (`tools/parity_oracle/date_local_offset_cases.json`, `js_cases_log.mjs --write`).
#![cfg(unix)]
use rustkit_js::{JsRuntime, JsValue};

fn cases() -> Vec<serde_json::Value> {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/date_local_offset_cases.json")).expect("cases");
    data["cases"].as_array().expect("cases").clone()
}

/// The cases of the zone this process runs in. The test below starts it once per zone; run alone, it has nothing to check.
#[test]
fn cases_of_this_process_zone() {
    let Ok(zone) = std::env::var("DATE_LOCAL_OFFSET_ZONE") else { return };
    let mut rt = JsRuntime::new().unwrap();
    let (mut wrong, mut ran) = (Vec::new(), 0);
    for c in cases().iter().filter(|c| c["zone"] == zone.as_str()) {
        ran += 1;
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = match rt.evaluate_script(c["js"].as_str().unwrap()) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        let mut lines = got.lines().zip(chrome.lines()).filter(|(g, c)| g != c);
        if got != chrome {
            wrong.push(format!("{}: rustkit, chrome {:?}", c["name"], lines.next()));
        }
    }
    assert!(ran > 0, "no cases for {zone}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn local_dates_near_clock_changes_are_as_in_chrome() {
    let mut zones: Vec<String> = cases().iter().map(|c| c["zone"].as_str().unwrap().to_owned()).collect();
    zones.dedup();
    let mut wrong = String::new();
    for zone in zones {
        // A process reads its time zone once.
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cases_of_this_process_zone", "--nocapture"])
            .env("TZ", &zone)
            .env("DATE_LOCAL_OFFSET_ZONE", &zone)
            .output()
            .unwrap();
        if !out.status.success() {
            wrong += &format!("== {zone}\n{}\n", String::from_utf8_lossy(&out.stderr));
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}
