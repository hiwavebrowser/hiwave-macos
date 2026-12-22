//! OPEN-URL: links opened from other apps. macOS hands the app the URLs of a clicked link (or of
//! `open https://...`) both when HiWave is running and when the link launches it; each opens in a
//! new tab. The URLs come from any app on the machine, so they are untrusted: only `http(s)` with a
//! host, of bounded length, and only so many per event. The browser's own pages, `file:`,
//! `javascript:` and `data:` never open this way.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// More than this in one event (a script opening hundreds of links) opens the first ones only.
pub(crate) const MAX_URLS_PER_EVENT: usize = 16;
/// Longer URLs are refused, not cut: a cut URL is a different address.
pub(crate) const MAX_URL_LEN: usize = 32 * 1024;

/// Across events: at most this many tabs from other apps in any `EXTERNAL_TAB_WINDOW` (a script
/// running `open https://...` in a loop); the rest are dropped and logged. Chrome asks instead.
pub(crate) const MAX_EXTERNAL_TABS: usize = 20;
pub(crate) const EXTERNAL_TAB_WINDOW: Duration = Duration::from_secs(10);

/// The app-wide count of tabs opened for other apps, over a sliding window.
#[derive(Debug, Default)]
pub(crate) struct TabBudget {
    opened: VecDeque<Instant>,
}

impl TabBudget {
    /// Whether one more tab may open at `now`, counting it if so.
    pub(crate) fn admit(&mut self, now: Instant) -> bool {
        while self.opened.front().is_some_and(|&at| now.saturating_duration_since(at) >= EXTERNAL_TAB_WINDOW) {
            self.opened.pop_front();
        }
        if self.opened.len() >= MAX_EXTERNAL_TABS {
            return false;
        }
        self.opened.push_back(now);
        true
    }
}

/// The URLs from one open event that may become tabs, in order, re-parsed and serialized here.
pub(crate) fn accepted<'a>(urls: impl IntoIterator<Item = &'a str>) -> VecDeque<String> {
    urls.into_iter()
        .filter(|raw| raw.len() <= MAX_URL_LEN)
        .filter_map(|raw| url::Url::parse(raw).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()))
        .map(String::from)
        .filter(|s| s.len() <= MAX_URL_LEN)
        .take(MAX_URLS_PER_EVENT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_urls_with_a_host_are_accepted() {
        let got = accepted([
            "https://example.com/a?b=c#d",
            "http://127.0.0.1:8080/",
            "javascript:alert(1)",
            "file:///etc/hosts",
            "data:text/html,<script>x</script>",
            "hiwave://settings",
            "about:blank",
            "ftp://example.com/",
            "mailto:someone@example.com",
            "https://",
            "not a url",
            "",
        ]);
        assert_eq!(got, ["https://example.com/a?b=c#d", "http://127.0.0.1:8080/"]);
    }

    #[test]
    fn urls_are_normalised_by_the_parser() {
        assert_eq!(accepted(["HTTPS://Example.COM"]), ["https://example.com/"]);
        assert_eq!(accepted(["https://example.com/a b"]), ["https://example.com/a%20b"]);
    }

    #[test]
    fn userinfo_is_kept_as_given() {
        // As in Chrome; logs drop it (`page_url_for_log`).
        assert_eq!(
            accepted(["https://a@b.example/", "http://user:pass@host.example/p"]),
            ["https://a@b.example/", "http://user:pass@host.example/p"]
        );
    }

    #[test]
    fn tabs_across_events_are_bounded_per_window() {
        let mut budget = TabBudget::default();
        let t0 = Instant::now();
        assert!((0..MAX_EXTERNAL_TABS).all(|i| budget.admit(t0 + Duration::from_millis(i as u64))));
        assert!(!budget.admit(t0 + Duration::from_secs(1)), "one over the limit in the window");
        assert!(!budget.admit(t0 + EXTERNAL_TAB_WINDOW - Duration::from_millis(1)));
        assert!(budget.admit(t0 + EXTERNAL_TAB_WINDOW), "the first one has left the window");
        assert!(!budget.admit(t0 + EXTERNAL_TAB_WINDOW), "and only that one");
    }

    #[test]
    fn long_urls_and_long_lists_are_bounded() {
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_LEN));
        assert!(accepted([long.as_str()]).is_empty(), "refused, not cut");
        let many: Vec<String> = (0..100).map(|i| format!("https://example.com/{i}")).collect();
        let got = accepted(many.iter().map(String::as_str));
        assert_eq!(got.len(), MAX_URLS_PER_EVENT);
        assert_eq!(got[0], "https://example.com/0", "the first ones, in order");
    }
}
