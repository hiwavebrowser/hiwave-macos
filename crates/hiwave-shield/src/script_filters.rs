//! Curated script filters: page scripts the shield keeps from running, site by site.
//!
//! The network lists block requests; a few sites answer a blocked request by breaking the page
//! from an inline script, which no request rule reaches. These rules name such a script by text
//! it contains, in uBlock Origin's HTML-filter syntax (`site##^script:has-text(text)`), for that
//! site and its subdomains only. A matching script is not run at all, as if the page never had
//! it; no web API is replaced or faked.

use url::Url;

/// The curated list, disclosed here in full. `!` lines are comments.
pub const CURATED_SCRIPT_FILTERS: &str = r#"! HiWave curated script filters (hiwave-shield/src/script_filters.rs)
! yahoo.com: the AdShield anti-adblock bootstrap removes <body> when a script host the shield
! blocks fails to load, leaving a blank page. The text is its storage key as the running script
! has it, with real quotes, so the page's own data that only quotes it (escaped) still runs.
yahoo.com##^script:has-text("benji_as_bfa")
"#;

/// One rule: on `site` and its subdomains, a script containing `text` does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFilterRule {
    pub site: String,
    pub text: String,
}

/// The rules of a list in [`CURATED_SCRIPT_FILTERS`]'s syntax; a line that is not one is skipped.
pub fn parse(list: &str) -> Vec<ScriptFilterRule> {
    list.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('!'))
        .filter_map(|line| {
            let (site, rest) = line.split_once("##^script:has-text(")?;
            let text = rest.strip_suffix(')')?;
            (!site.is_empty() && !site.contains(',') && !text.is_empty())
                .then(|| ScriptFilterRule { site: site.to_ascii_lowercase(), text: text.to_string() })
        })
        .collect()
}

/// The texts that keep a script from running on a page at `host`.
pub fn for_host(host: &str) -> Vec<String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    parse(CURATED_SCRIPT_FILTERS)
        .into_iter()
        .filter(|rule| host == rule.site || host.strip_suffix(rule.site.as_str()).is_some_and(|sub| sub.ends_with('.')))
        .map(|rule| rule.text)
        .collect()
}

/// [`for_host`] for a document's URL: none for a URL without a host.
pub fn for_url(url: &Url) -> Vec<String> {
    url.host_str().map(for_host).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curated_list_parses_whole() {
        let rules = parse(CURATED_SCRIPT_FILTERS);
        let lines = CURATED_SCRIPT_FILTERS.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('!')).count();
        assert_eq!(rules.len(), lines, "a rule line did not parse: {rules:?}");
    }

    #[test]
    fn the_yahoo_rule_is_for_yahoo_and_its_subdomains_only() {
        let rule = vec!["\"benji_as_bfa\"".to_string()];
        for host in ["yahoo.com", "www.yahoo.com", "WWW.Yahoo.com.", "news.yahoo.com"] {
            assert_eq!(for_host(host), rule, "{host}");
        }
        for host in ["notyahoo.com", "yahoo.com.evil.example", "www.example.com", "yahoo.co.jp", ""] {
            assert!(for_host(host).is_empty(), "{host}");
        }
        assert_eq!(for_url(&Url::parse("https://www.yahoo.com/news").unwrap()), rule);
        assert!(for_url(&Url::parse("about:blank").unwrap()).is_empty());
    }
}
