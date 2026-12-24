//! The About page's version badge. The version is the workspace's Cargo version, the same one the
//! User-Agent (`identity::HIWAVE_VERSION`), Info.plist and the DMG name carry. A packaged build
//! (scripts/package/build_app.sh) also names its commit, so a build from develop after a release is
//! told apart from the release; the commit is shown here only, never sent in the User-Agent.

use std::sync::LazyLock;

/// The About page as shipped in the binary; `{{HIWAVE_VERSION}}` marks the badge.
const ABOUT_TEMPLATE: &str = include_str!("ui/about.html");
const BADGE: &str = "{{HIWAVE_VERSION}}";

/// A short or full commit id, lower-case hex: anything else in the variable is ignored.
fn commit_ok(commit: &str) -> bool {
    (7..=40).contains(&commit.len()) && commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The commit the packaging script built from (`HIWAVE_BUILD_COMMIT` at compile time), if any.
pub(crate) fn build_commit() -> Option<&'static str> {
    option_env!("HIWAVE_BUILD_COMMIT").filter(|c| commit_ok(c))
}

/// `v1.7.0 (3f2a9c1d0)` for a packaged build, `v1.7.0 (dev build)` for any other.
pub(crate) fn label(version: &str, commit: Option<&str>) -> String {
    match commit.filter(|c| commit_ok(c)) {
        Some(c) => format!("v{version} ({c})"),
        None => format!("v{version} (dev build)"),
    }
}

/// `template` with its badge filled in.
fn filled(template: &str) -> String {
    template.replace(BADGE, &label(env!("CARGO_PKG_VERSION"), build_commit()))
}

/// The About page with its badge filled in.
pub(crate) fn about_html() -> &'static str {
    static PAGE: LazyLock<String> = LazyLock::new(|| filled(ABOUT_TEMPLATE));
    PAGE.as_str()
}

/// Settings nothing reads yet: there is one theme, and no weekly report is made. Their rows stay in
/// settings.html, which its Chrome baseline was captured with, and are not shown.
const HIDE_UNCONNECTED: &str = "<script>['theme', 'analyticsWeeklyReport', 'analyticsReportDay'].forEach(function (id) { \
     document.getElementById(id).closest('.setting-row').style.display = 'none'; });</script>";

/// The Settings page, whose footer carries the same badge, without the rows nothing reads.
pub(crate) fn settings_html() -> &'static str {
    static PAGE: LazyLock<String> =
        LazyLock::new(|| filled(crate::SETTINGS_HTML).replace("</body>", &format!("{HIDE_UNCONNECTED}</body>")));
    PAGE.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_badge_names_the_version_and_a_packaged_builds_commit() {
        assert_eq!(label("1.7.0", Some("3f2a9c1d0")), "v1.7.0 (3f2a9c1d0)");
        assert_eq!(label("1.7.0", None), "v1.7.0 (dev build)");
        for bad in ["", "abc", "3F2A9C1D0", "3f2a9c1d0<b>", "../../etc"] {
            assert_eq!(label("1.7.0", Some(bad)), "v1.7.0 (dev build)", "{bad:?}");
        }
    }

    #[test]
    fn the_about_page_and_the_user_agent_carry_one_version() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(rustkit_engine::identity::HIWAVE_VERSION, version);
        assert_eq!(ABOUT_TEMPLATE.matches(BADGE).count(), 1, "one badge in ui/about.html");
        let page = about_html();
        assert!(page.contains(&format!(">{}<", label(version, build_commit()))), "the badge is filled in");
        assert!(!page.contains(BADGE) && !page.contains("0.1.0-alpha"));
        assert_eq!(crate::SETTINGS_HTML.matches(BADGE).count(), 1, "one badge in ui/settings.html");
        let settings = settings_html();
        assert!(settings.contains(&format!("HiWave {}<", label(version, build_commit()))), "the footer is filled in");
        assert!(!settings.contains(BADGE));
        let ua = rustkit_engine::identity::user_agent();
        assert!(ua.ends_with(&format!(" HiWave/{version}")), "{ua}");
        if let Some(c) = build_commit() {
            assert!(!ua.contains(c), "the commit stays out of the User-Agent");
        }
    }
}
