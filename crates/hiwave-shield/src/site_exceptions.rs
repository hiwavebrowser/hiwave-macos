//! Per-site shield exceptions: sites where the user lets ads and trackers through.
//!
//! An exception is keyed by the registrable domain (eTLD+1, from the public suffix list) of the
//! TOP-LEVEL page: every request a page on that site makes is allowed, and the same third party on
//! any other site stays blocked. A host with no registrable domain (an IP address, `localhost`, a
//! bare public suffix) is its own site.

use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
use url::Url;

/// The site of `host`: its registrable domain, lowercased, or the host itself when it has none.
fn site_of_domain(host: &str) -> Option<String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some(psl::domain_str(&host).map(str::to_string).unwrap_or(host))
}

/// The site a page at `url` belongs to, or `None` for a URL that is not a web page (`data:`,
/// `about:`, `file:`, the app's own pages).
pub fn site_of_url(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
        return None;
    }
    match url.host()? {
        url::Host::Domain(d) => site_of_domain(d),
        // `[::1]` for IPv6, as the URL writes it.
        ip => Some(ip.to_string()),
    }
}

/// The site a user typed or the chrome sent: a URL (`https://www.bbc.co.uk/news`) or a bare host
/// (`www.bbc.co.uk`, `127.0.0.1:8080`, `[::1]`). `None` when it names no web site.
pub fn site_of_input(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() || input.chars().any(char::is_whitespace) {
        return None;
    }
    let url = if input.contains("://") { Url::parse(input).ok()? } else { Url::parse(&format!("http://{input}/")).ok()? };
    site_of_url(&url)
}

/// The exception list, shared by the app (which edits and saves it) and every content view's
/// request interceptor (which reads it on each request). Clones share one list.
#[derive(Clone, Default, Debug)]
pub struct SiteExceptions {
    sites: Arc<RwLock<BTreeSet<String>>>,
}

/// The sites the user blocked, shared in the same way: nothing of them is loaded into any page.
pub type BlockedSites = SiteExceptions;

impl SiteExceptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// A list holding `sites`, each normalized as [`site_of_input`]; entries that name no site are
    /// dropped.
    pub fn from_sites<I: IntoIterator<Item = S>, S: AsRef<str>>(sites: I) -> Self {
        let list = Self::new();
        list.replace(sites);
        list
    }

    /// Make the list `sites` (normalized), replacing what it held.
    pub fn replace<I: IntoIterator<Item = S>, S: AsRef<str>>(&self, sites: I) {
        let set: BTreeSet<String> = sites.into_iter().filter_map(|s| site_of_input(s.as_ref())).collect();
        if let Ok(mut guard) = self.sites.write() {
            *guard = set;
        }
    }

    /// Add `site` (normalized). The normalized site, and whether it was new; `None` when the input
    /// names no site.
    pub fn add(&self, site: &str) -> Option<(String, bool)> {
        let site = site_of_input(site)?;
        let added = self.sites.write().map(|mut s| s.insert(site.clone())).unwrap_or(false);
        Some((site, added))
    }

    /// Remove `site` (normalized). The normalized site, and whether it was there.
    pub fn remove(&self, site: &str) -> Option<(String, bool)> {
        let site = site_of_input(site)?;
        let removed = self.sites.write().map(|mut s| s.remove(&site)).unwrap_or(false);
        Some((site, removed))
    }

    /// Whether `site` (already a site, as [`site_of_url`] gives it) is excepted.
    pub fn contains_site(&self, site: &str) -> bool {
        self.sites.read().map(|s| s.contains(site)).unwrap_or(false)
    }

    /// Whether a page at `url` is on an excepted site.
    pub fn allows_page(&self, url: &Url) -> bool {
        site_of_url(url).is_some_and(|site| self.contains_site(&site))
    }

    /// The excepted sites, sorted.
    pub fn list(&self) -> Vec<String> {
        self.sites.read().map(|s| s.iter().cloned().collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(url: &str) -> Option<String> {
        site_of_url(&Url::parse(url).unwrap())
    }

    #[test]
    fn a_subdomain_belongs_to_its_registrable_domain() {
        assert_eq!(site("https://www.yahoo.com/news/"), Some("yahoo.com".into()));
        assert_eq!(site("https://a.b.c.yahoo.com/"), Some("yahoo.com".into()));
        assert_eq!(site("https://yahoo.com/"), Some("yahoo.com".into()));
        assert_eq!(site("https://WWW.Yahoo.COM./"), Some("yahoo.com".into()));
    }

    #[test]
    fn a_multi_label_public_suffix_keeps_one_label_more() {
        assert_eq!(site("https://www.bbc.co.uk/"), Some("bbc.co.uk".into()));
        assert_eq!(site("https://news.bbc.co.uk/"), Some("bbc.co.uk".into()));
        assert_ne!(site("https://www.bbc.co.uk/"), site("https://www.itv.co.uk/"), "co.uk is not one site");
        // Private-section suffixes are sites' boundaries too.
        assert_eq!(site("https://alice.github.io/"), Some("alice.github.io".into()));
        assert_ne!(site("https://alice.github.io/"), site("https://bob.github.io/"));
    }

    #[test]
    fn an_ip_host_or_localhost_is_its_own_site() {
        assert_eq!(site("http://127.0.0.1:8080/x"), Some("127.0.0.1".into()));
        assert_eq!(site("http://[::1]:3000/"), Some("[::1]".into()));
        assert_eq!(site("http://localhost:8000/"), Some("localhost".into()));
        assert_eq!(site("http://app.localhost/"), Some("app.localhost".into()));
    }

    #[test]
    fn a_page_that_is_not_on_the_web_has_no_site() {
        assert_eq!(site("data:text/html,hi"), None);
        assert_eq!(site("about:blank"), None);
        assert_eq!(site("file:///tmp/x.html"), None);
        assert_eq!(site("hiwave://newtab"), None);
    }

    #[test]
    fn typed_input_is_a_url_or_a_host() {
        assert_eq!(site_of_input("https://www.bbc.co.uk/news?x=1"), Some("bbc.co.uk".into()));
        assert_eq!(site_of_input(" www.Yahoo.com "), Some("yahoo.com".into()));
        assert_eq!(site_of_input("127.0.0.1:8080"), Some("127.0.0.1".into()));
        assert_eq!(site_of_input("[::1]"), Some("[::1]".into()));
        assert_eq!(site_of_input("localhost"), Some("localhost".into()));
        // An internationalized name is kept as the URL writes it (punycode).
        assert_eq!(site_of_input("www.bücher.de"), Some("xn--bcher-kva.de".into()));
        // An IDN public suffix (.рф): psl matches it in punycode.
        assert_eq!(site_of_input("https://www.example.xn--p1ai/"), Some("example.xn--p1ai".into()));
        assert_eq!(site_of_input("www.пример.рф"), Some("xn--e1afmkfd.xn--p1ai".into()));
        assert_ne!(site_of_input("a.example.xn--p1ai"), site_of_input("b.other.xn--p1ai"), ".рф is not one site");
        assert_eq!(site_of_input(""), None);
        assert_eq!(site_of_input("not a host"), None);
        assert_eq!(site_of_input("about:blank"), None);
        assert_eq!(site_of_input("javascript://x"), None);
    }

    #[test]
    fn an_exception_covers_its_whole_site_and_no_other() {
        let list = SiteExceptions::new();
        assert_eq!(list.add("https://www.yahoo.com/"), Some(("yahoo.com".into(), true)));
        assert_eq!(list.add("news.yahoo.com"), Some(("yahoo.com".into(), false)), "the same site");
        assert!(list.allows_page(&Url::parse("https://finance.yahoo.com/q").unwrap()));
        assert!(!list.allows_page(&Url::parse("https://yahoo.co.jp/").unwrap()));
        assert!(!list.allows_page(&Url::parse("https://notyahoo.com/").unwrap()));
        assert!(!list.allows_page(&Url::parse("data:text/html,x").unwrap()));
        assert_eq!(list.remove("yahoo.com"), Some(("yahoo.com".into(), true)));
        assert_eq!(list.remove("yahoo.com"), Some(("yahoo.com".into(), false)));
        assert!(!list.allows_page(&Url::parse("https://www.yahoo.com/").unwrap()));
        assert_eq!(list.add("no site here"), None);
    }

    #[test]
    fn clones_share_one_list_and_replace_normalizes() {
        let app = SiteExceptions::from_sites(["www.example.com", "bad input", "B.example.org"]);
        let view = app.clone();
        assert_eq!(view.list(), vec!["example.com".to_string(), "example.org".to_string()]);
        app.replace(["127.0.0.1"]);
        assert_eq!(view.list(), vec!["127.0.0.1".to_string()]);
        assert!(view.contains_site("127.0.0.1"));
    }
}
