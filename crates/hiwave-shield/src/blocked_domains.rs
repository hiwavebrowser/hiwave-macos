//! The domains the user blocked from a tab. Each stands for itself and its subdomains, and for no more: blocking
//! `docs.example.com` leaves `example.com` alone. A public suffix that is a site itself (`github.io`) stands for that
//! site only: what is under it belongs to others.

use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
use url::Url;

/// What blocking the tab at `url` blocks: its host, without a leading `www.` when what is left is a domain of its own.
/// `None` when it shows no web page.
pub fn domain_to_block(url: &Url) -> Option<String> {
    let host = web_host(url)?;
    let short = host.strip_prefix("www.").filter(|rest| psl::domain_str(rest).is_some());
    Some(short.unwrap_or(host).to_string())
}

/// The host of a request over the network, without the dot a full name may end with.
fn web_host(url: &Url) -> Option<&str> {
    let host = url.host_str().filter(|_| matches!(url.scheme(), "http" | "https" | "ws" | "wss"))?;
    Some(host.strip_suffix('.').unwrap_or(host))
}

/// The list, shared by the app (which edits and saves it) and every content view's request interceptor (which asks it on
/// each request). Clones share one list.
#[derive(Clone, Default, Debug)]
pub struct BlockedDomains {
    domains: Arc<RwLock<BTreeSet<String>>>,
}

impl BlockedDomains {
    /// Make the list `domains`, each as it stands.
    pub fn replace<I: IntoIterator<Item = S>, S: AsRef<str>>(&self, domains: I) {
        let domains = domains.into_iter().map(|d| d.as_ref().trim_end_matches('.').to_ascii_lowercase()).collect();
        *self.domains.write().unwrap_or_else(|e| e.into_inner()) = domains;
    }

    /// The entry that blocks a request to `url`: its host, or a domain that is over it.
    pub fn entry_for(&self, url: &Url) -> Option<String> {
        let domains = self.domains.read().unwrap_or_else(|e| e.into_inner());
        if domains.is_empty() {
            return None;
        }
        let host = web_host(url)?;
        if domains.contains(host) {
            return Some(host.to_string());
        }
        // The labels of an address are no domains.
        let named = matches!(url.host(), Some(url::Host::Domain(_)));
        let mut over = host.match_indices('.').filter(|_| named).map(|(dot, _)| &host[dot + 1..]);
        over.find(|name| domains.contains(*name) && psl::domain_str(name).is_some()).map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn a_tab_is_blocked_by_its_host_without_www() {
        let of = |text: &str| domain_to_block(&url(text));
        assert_eq!(of("https://www.example.com/a").as_deref(), Some("example.com"));
        assert_eq!(of("https://docs.example.com./a").as_deref(), Some("docs.example.com"));
        assert_eq!(of("https://www.news.bbc.co.uk/").as_deref(), Some("news.bbc.co.uk"));
        // What is left would be a public suffix, and block every site under it.
        assert_eq!(of("https://www.com/").as_deref(), Some("www.com"));
        assert_eq!(of("https://www.co.uk/").as_deref(), Some("www.co.uk"));
        assert_eq!(of("http://127.0.0.1:8000/").as_deref(), Some("127.0.0.1"));
        for no_site in ["about:blank", "hiwave://newtab", "file:///tmp/a", "data:text/plain,a"] {
            assert_eq!(of(no_site), None, "{no_site}");
        }
    }

    #[test]
    fn an_entry_blocks_itself_and_its_subdomains() {
        let list = BlockedDomains::default();
        list.replace(["docs.example.com", "www.old.test", "0.0.1", "127.0.0.1", "not a host"]);
        let of = |text: &str| list.clone().entry_for(&url(text));
        assert_eq!(of("https://docs.example.com/a").as_deref(), Some("docs.example.com"));
        assert_eq!(of("wss://a.b.DOCS.example.com.:8443/").as_deref(), Some("docs.example.com"));
        assert_eq!(of("https://cdn.www.old.test/").as_deref(), Some("www.old.test"));
        assert_eq!(of("http://127.0.0.1:8000/").as_deref(), Some("127.0.0.1"));
        for other in ["https://example.com/", "https://mail.example.com/", "https://old.test/", "https://xdocs.example.com/", "http://9.0.0.1/", "data:,docs.example.com"] {
            assert_eq!(of(other), None, "{other}");
        }
        list.replace(["github.io", "co.uk", "alice.github.io"]);
        assert_eq!(of("https://github.io/").as_deref(), Some("github.io"));
        assert_eq!(of("https://a.alice.github.io/").as_deref(), Some("alice.github.io"));
        assert_eq!((of("https://bob.github.io/"), of("https://www.bbc.co.uk/")), (None, None), "somebody else's");
        list.replace(["old.test"]);
        assert_eq!((of("https://docs.example.com/a"), of("https://www.old.test/").as_deref()), (None, Some("old.test")));
    }
}
