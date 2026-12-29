//! The key every area of site data is stored under.

use url::Url;

/// (top-level site, origin): Chrome's storage partition. `top_site` is the schemeful site of the
/// top-level document (`https://example.com` for `https://www.example.com:8443/`); `origin` is the
/// document's own, serialized.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Partition {
    pub top_site: String,
    pub origin: String,
}

impl Partition {
    /// The partition of a document at `url` whose top-level document is at `top`. `None` when
    /// either origin is opaque (`data:`, `about:blank`, sandboxed): such a document has no
    /// storage, as in Chrome.
    pub fn new(top: &Url, url: &Url) -> Option<Self> {
        let origin = url.origin();
        if !origin.is_tuple() {
            return None;
        }
        Some(Partition { top_site: site(top)?, origin: origin.ascii_serialization() })
    }

    /// The partition of a top-level document at `url`.
    pub fn top_level(url: &Url) -> Option<Self> {
        Self::new(url, url)
    }
}

/// The schemeful site of `url`: its scheme and registrable domain (eTLD+1), or its whole host for
/// an IP address, `localhost` or a host with no registrable domain. `None` for an opaque origin.
pub fn site(url: &Url) -> Option<String> {
    if !url.origin().is_tuple() {
        return None;
    }
    let host = match url.host()? {
        url::Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            psl::domain_str(&domain).map(str::to_string).unwrap_or(domain)
        }
        url::Host::Ipv4(ip) => ip.to_string(),
        url::Host::Ipv6(ip) => format!("[{ip}]"),
    };
    Some(format!("{}://{host}", url.scheme()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn the_top_site_is_the_registrable_domain_with_its_scheme() {
        assert_eq!(site(&url("https://www.example.co.uk:8443/a")).as_deref(), Some("https://example.co.uk"));
        assert_eq!(site(&url("https://news.yahoo.com/")).as_deref(), Some("https://yahoo.com"));
        assert_eq!(site(&url("http://127.0.0.1:9000/")).as_deref(), Some("http://127.0.0.1"));
        assert_eq!(site(&url("http://localhost:3000/")).as_deref(), Some("http://localhost"));
        assert_ne!(site(&url("http://example.com/")), site(&url("https://example.com/")));
    }

    #[test]
    fn one_origin_under_two_sites_is_two_partitions() {
        let frame = url("https://widgets.example/frame");
        let a = Partition::new(&url("https://a.test/"), &frame).unwrap();
        let b = Partition::new(&url("https://b.test/"), &frame).unwrap();
        assert_eq!(a.origin, b.origin);
        assert_ne!(a, b);
        assert_eq!(Partition::top_level(&url("https://www.a.test/x")).unwrap().top_site, "https://a.test");
    }

    #[test]
    fn an_opaque_origin_has_no_partition() {
        for s in ["data:text/html,x", "about:blank"] {
            assert_eq!(Partition::top_level(&url(s)), None, "{s}");
            assert_eq!(Partition::new(&url("https://a.test/"), &url(s)), None, "{s}");
        }
    }
}
