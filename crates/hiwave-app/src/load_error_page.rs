//! The page shown when a load fails: what could not be opened, why, and a link that tries again.
//!
//! It is one of the app's own documents (`load_html`), so it has no origin of the site that failed,
//! and it holds no script. Everything in it that comes from the address is escaped.

use rustkit_engine::{FailureReason, LoadFailure};

/// `text` as HTML text or a quoted attribute value.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The heading and the reason; `host` is already escaped.
fn words(reason: FailureReason, host: &str) -> (&'static str, String) {
    const UNREACHED: &str = "This site can\u{2019}t be reached";
    const BROKEN: &str = "This page isn\u{2019}t working";
    match reason {
        FailureReason::HostNotFound => (UNREACHED, format!("No site was found at {host}. Check the address for typing mistakes.")),
        FailureReason::NoConnection => {
            (UNREACHED, format!("HiWave could not connect to {host}, or the connection was lost. Check your internet connection."))
        }
        FailureReason::TimedOut => (UNREACHED, format!("{host} took too long to answer.")),
        FailureReason::NotSecure => {
            ("This connection isn\u{2019}t secure", format!("HiWave could not confirm that this is really {host}, so it did not open the page."))
        }
        FailureReason::TooManyRedirects => (BROKEN, format!("{host} sent HiWave from one address to another too many times.")),
        FailureReason::Blocked => ("This page was blocked", format!("HiWave did not open this address on {host}.")),
        FailureReason::TooLarge => (BROKEN, format!("The page {host} sent is too large to open.")),
        FailureReason::Status(code) => (BROKEN, format!("{host} answered with an error and no page (HTTP {code}).")),
        FailureReason::BadAnswer => (BROKEN, format!("HiWave could not read the answer from {host}.")),
    }
}

/// The page for `failure`.
pub(crate) fn html(failure: &LoadFailure) -> String {
    // The host and its port, never a user name or password in the address.
    let host = failure.url.host_str().unwrap_or("this address");
    let host = failure.url.port().map_or(host.to_string(), |port| format!("{host}:{port}"));
    let host = escape(&host);
    let (heading, why) = words(failure.reason, &host);
    let again = escape(failure.url.as_str());
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{host}</title><style>\
         body{{margin:0;background:#fff;color:#202124;font:16px/1.5 -apple-system,sans-serif}}\
         main{{max-width:600px;margin:0 auto;padding:100px 24px}}h1{{font-size:24px;font-weight:500;margin:0 0 12px}}\
         p{{margin:0 0 24px;overflow-wrap:anywhere}}\
         a{{display:inline-block;padding:8px 20px;border-radius:6px;background:#0b57d0;color:#fff;text-decoration:none}}\
         </style></head><body><main><h1>{heading}</h1><p>{why}</p><a href=\"{again}\">Reload</a></main></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str, reason: FailureReason) -> String {
        html(&LoadFailure { url: url::Url::parse(url).unwrap(), reason })
    }

    const REASONS: [FailureReason; 9] = [
        FailureReason::HostNotFound,
        FailureReason::NoConnection,
        FailureReason::TimedOut,
        FailureReason::NotSecure,
        FailureReason::TooManyRedirects,
        FailureReason::Blocked,
        FailureReason::TooLarge,
        FailureReason::Status(503),
        FailureReason::BadAnswer,
    ];

    #[test]
    fn it_names_the_host_and_links_to_the_same_address() {
        for reason in REASONS {
            let page = page("https://example.com:8443/a?x=1&y=2", reason);
            assert!(page.contains("<title>example.com:8443</title>"), "{reason:?}");
            assert!(page.contains("href=\"https://example.com:8443/a?x=1&amp;y=2\""), "{reason:?}: {page}");
        }
        assert!(page("http://example.com/", FailureReason::Status(503)).contains("HTTP 503"));
    }

    /// Whatever the address holds, the page has the same tags and no more.
    #[test]
    fn nothing_in_the_address_becomes_markup() {
        let tags = |page: &str| page.matches('<').count();
        for reason in REASONS {
            let plain = tags(&page("http://example.com/", reason));
            for url in [
                "http://example.com/\"><script>alert(1)</script>",
                "http://example.com/?q=\"><img src=x onerror=alert(1)>",
                "http://example.com/?q=' onmouseover='x",
                "http://example.com/#\"><b>x</b>",
                "http://example.com/#'><b>&lt;",
                "http://us<er:pa\"ss@example.com/",
            ] {
                let page = page(url, reason);
                assert_eq!(tags(&page), plain, "{url}");
                let href = page.split("href=\"").nth(1).unwrap().split('"').next().unwrap();
                assert!(!href.contains(['<', '>', '\'']), "{url}: {href}");
                assert!(page.contains(&format!("href=\"{href}\">Reload</a>")), "{url}: the attribute ended early");
            }
        }
        assert_eq!(escape("<a href='x'>\"&"), "&lt;a href=&#39;x&#39;&gt;&quot;&amp;");
    }

    #[test]
    fn a_name_or_password_in_the_address_is_not_shown() {
        let page = page("http://bank.example:secret@evil.example/", FailureReason::TimedOut);
        let shown = page.split("<main>").nth(1).unwrap().split("<a ").next().unwrap();
        assert!(shown.contains("evil.example") && !shown.contains("bank") && !shown.contains("secret"), "{shown}");
    }

    /// No script element, no handler attribute, and one link, to the address.
    #[test]
    fn it_holds_no_script() {
        for reason in REASONS {
            let page = page("http://example.com/a", reason).to_lowercase();
            for tag in page.split('<').skip(1).map(|tag| tag.split('>').next().unwrap()) {
                assert!(!tag.starts_with("script"), "{reason:?}: {tag}");
                assert!(!tag.split_whitespace().skip(1).any(|attr| attr.starts_with("on")), "{reason:?}: {tag}");
            }
            assert_eq!(page.matches("href=").count(), 1, "{reason:?}");
            assert!(page.contains("href=\"http://example.com/a\""), "{reason:?}");
        }
    }
}
