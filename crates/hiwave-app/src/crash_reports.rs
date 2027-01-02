//! CRASH-REPORTS (docs/design/CRASH_REPORTS.md): the app's side of `hiwave-crash`: where reports
//! are kept, the notice after a crash, and the page that shows them.

use std::path::{Path, PathBuf};

use hiwave_crash::{Build, Reports};

use crate::ChromeUi;

/// How a crash ends the app in a real-window check.
#[cfg(feature = "test-hooks")]
const TEST_CRASH_EXIT: i32 = 86;

/// `<data dir>/profile/crash-reports`.
pub(crate) fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("profile").join("crash-reports")
}

/// Finish the last run's reports, then watch this one. Early in `main`: what fails after this is
/// reported.
pub(crate) fn start() -> Reports {
    let dir = dir(&crate::state::AppConfig::default().data_dir);
    let reports = Reports::open(&dir);
    hiwave_crash::install(
        &dir,
        Build { version: env!("CARGO_PKG_VERSION"), commit: crate::about_version::build_commit() },
    );
    // The real-window checks: no crash window of the system's over the screen they share.
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("HIWAVE_TEST_CRASH_EXIT").is_some() {
        hiwave_crash::end_crashes_with_exit(TEST_CRASH_EXIT);
        tracing::info!(code = TEST_CRASH_EXIT, "A crash ends with an exit code (HIWAVE_TEST_CRASH_EXIT)");
    }
    reports
}

/// Tell the person once about reports they have not heard of. Not under a test harness, which
/// drives the chrome by position.
pub(crate) fn announce(reports: &Reports, chrome: &impl ChromeUi) {
    if !reports.unnoticed() || std::env::var_os("HIWAVE_TEST_HOOKS").is_some() {
        return;
    }
    tracing::info!("Crash reports from an earlier run: telling the person");
    chrome.send_state("crash", "\"new\"".into());
    reports.set_noticed();
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// `hiwave://crash-report`: every saved report, newest first, as text. No script.
pub(crate) fn page(reports: &Reports) -> String {
    let all = reports.read_all();
    let mut body = String::new();
    if all.is_empty() {
        body.push_str("<p>There are no crash reports on this computer.</p>");
    } else {
        let home = dirs::home_dir().map(|h| h.display().to_string()).unwrap_or_default();
        let dir = reports.dir().display().to_string();
        let shown = dir.strip_prefix(&home).filter(|_| !home.is_empty()).map_or(dir.clone(), |rest| format!("~{rest}"));
        body.push_str(&format!(
            "<p>These files are only on this computer, in <code>{}</code>. HiWave never sends them. \
             To report a problem, read one first, then copy what you want to share.</p>",
            escape(&shown)
        ));
        for report in &all {
            body.push_str(&format!("<pre>{}</pre>", escape(report)));
        }
    }
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"UTF-8\"><title>Crash reports</title><style>\
         body{{margin:32px auto;max-width:960px;padding:0 24px;background:#020611;color:#f8fafc;font:14px -apple-system,sans-serif}}\
         h1{{color:#38bdf8;letter-spacing:-0.02em}}\
         p{{line-height:1.5;color:#cbd5e1}}\
         pre{{margin:16px 0;padding:16px;background:#0b162e;border:1px solid rgba(148,163,184,0.2);border-radius:12px;\
         font:12px 'SF Mono',Menlo,monospace;white-space:pre-wrap;overflow-wrap:anywhere}}\
         </style></head><body><h1>Crash reports</h1>{body}</body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_shows_reports_as_text() {
        let dir = tempfile::tempdir().unwrap();
        let reports = Reports::open(dir.path());
        assert!(page(&reports).contains("no crash reports"));
        std::fs::write(dir.path().join("crash-20260101-000000-1-panic.txt"), "<script>x</script> & more").unwrap();
        let page = page(&reports);
        assert!(page.contains("&lt;script&gt;x&lt;/script&gt; &amp; more") && !page.contains("<script"), "{page}");
    }
}
