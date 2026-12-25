//! Curated script filters: page scripts the shield keeps from running, site by site.
//!
//! The network lists block requests; a few sites answer a blocked request by breaking the page
//! from an inline script, which no request rule reaches. These rules name such a script by text
//! it contains, in uBlock Origin's HTML-filter syntax (`site##^script:has-text(text)`), for that
//! site and its subdomains only. A matching script is not run at all, as if the page never had
//! it; no web API is replaced or faked.
//!
//! Every rule here is written by HiWave for a breakage we reproduced; none is copied from
//! uBlock Origin's or any other list. Settings > Shield names each one to the user
//! (`hiwave-app/src/ui/settings.html`, kept in step by a test below).

use url::Url;

/// The curated list, disclosed here in full. `!` lines are comments.
pub const CURATED_SCRIPT_FILTERS: &str = r#"! HiWave curated script filters (hiwave-shield/src/script_filters.rs)
! yahoo.com: the AdShield anti-adblock bootstrap removes <body> when a script host the shield
! blocks fails to load, leaving a blank page. The text is its storage key as the running script
! has it, with real quotes, so the page's own data that only quotes it (escaped) still runs.
yahoo.com##^script:has-text("benji_as_bfa")
! weather.com: the Admiral anti-adblock bootstrap tries its loader script four times; when the
! shield blocks them, it covers the page with a "disable your adblocker" overlay. The text is a
! name the running script has with real quotes; the flight data that carries it escaped still runs.
weather.com##^script:has-text("__apEarlyInstalled")
"#;

/// One rule: on `site` and its subdomains, a script containing `text` does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFilterRule {
    pub site: String,
    pub text: String,
}

/// A line of a script-filter list that is not a rule this parser runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFilterError {
    pub line: String,
    pub why: &'static str,
}

impl std::fmt::Display for ScriptFilterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "script filter `{}`: {}", self.line, self.why)
    }
}

/// The rules of a list in [`CURATED_SCRIPT_FILTERS`]'s syntax. A line that is not one is an
/// error, not skipped: a rule that silently matched nothing would look like it worked.
pub fn parse(list: &str) -> Result<Vec<ScriptFilterRule>, ScriptFilterError> {
    list.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('!'))
        .map(|line| {
            let error = |why| ScriptFilterError { line: line.to_string(), why };
            let (site, rest) = line.split_once("##^script:has-text(").ok_or(error("not site##^script:has-text(text)"))?;
            let text = rest.strip_suffix(')').ok_or(error("no closing parenthesis"))?;
            if site.is_empty() || site.contains(',') {
                return Err(error("one site per rule"));
            }
            // uBlock's `/regex/` form: this parser matches plain text only, so it would
            // look for the slashes literally and never match.
            if text.len() >= 2 && text.starts_with('/') && text.ends_with('/') {
                return Err(error("regular expressions are not supported; use plain text"));
            }
            if text.is_empty() {
                return Err(error("empty text"));
            }
            Ok(ScriptFilterRule { site: site.to_ascii_lowercase(), text: text.to_string() })
        })
        .collect()
}

/// The texts that keep a script from running on a page at `host`.
pub fn for_host(host: &str) -> Vec<String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let rules = parse(CURATED_SCRIPT_FILTERS).unwrap_or_else(|error| {
        // `the_curated_list_parses_whole` keeps this from shipping.
        log::error!("{error}");
        Vec::new()
    });
    rules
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
        let rules = parse(CURATED_SCRIPT_FILTERS).expect("the curated list parses");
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

    /// WEATHER-ADBLOCK (2026-12-24): the Admiral bootstrap on weather.com, nowhere else.
    #[test]
    fn the_weather_rule_is_for_weather_com_and_its_subdomains_only() {
        let rule = vec!["\"__apEarlyInstalled\"".to_string()];
        for host in ["weather.com", "www.weather.com", "WEATHER.com.", "radar.weather.com"] {
            assert_eq!(for_host(host), rule, "{host}");
        }
        for host in ["notweather.com", "weather.com.evil.example", "weather.co.uk", "www.yahoo.com", ""] {
            assert!(!for_host(host).contains(&rule[0]), "{host}");
        }
    }

    #[test]
    fn a_regex_or_malformed_rule_is_an_error_not_a_rule_that_matches_nothing() {
        let error = parse("example.com##^script:has-text(/adshield\\d+/)").unwrap_err();
        assert!(error.why.contains("regular expressions"), "{error}");
        for line in ["example.com##^script:has-text(x", "example.com##.ad", "##^script:has-text(x)", "a.com,b.com##^script:has-text(x)"] {
            assert!(parse(line).is_err(), "{line}");
        }
        // A lone slash is text, not a regex.
        assert_eq!(parse("example.com##^script:has-text(/)").unwrap()[0].text, "/");
    }

    /// Settings > Shield lists every rule's site and what it stops (the user-facing disclosure).
    #[test]
    fn settings_discloses_every_rule() {
        let settings = include_str!("../../hiwave-app/src/ui/settings.html");
        for rule in parse(CURATED_SCRIPT_FILTERS).unwrap() {
            assert!(settings.contains(&format!("<code>{}</code>", rule.site)), "settings.html does not name {}", rule.site);
        }
    }

}
