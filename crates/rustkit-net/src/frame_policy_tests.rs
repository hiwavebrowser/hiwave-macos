//! `frame_policy::frame_embedding` against Chrome for Testing 148's answers
//! (`tools/parity_oracle/frame_embed_policy_cases.json`), and `FrameSrc` against
//! its answers in `frame_src_cases.json`. Run by
//! `cargo test -p rustkit-net --lib`.

use crate::frame_policy::{frame_embedding, FrameEmbedding, FrameSrc};
use crate::security::Origin;
use url::Url;

const CASES: &str = include_str!("../../../tools/parity_oracle/frame_embed_policy_cases.json");
/// The cases write PORT for the oracle server's port.
const PORT: &str = "8123";

/// The origin of the document a chain entry names.
fn document_origin(entry: &str) -> Origin {
    if entry == "data:" || entry.starts_with("sandbox:") { Origin::Opaque(entry.into()) } else { origin(entry) }
}

/// The origin a response came from, which a sandboxed frame does not change.
fn origin(entry: &str) -> Origin {
    let host = entry.trim_start_matches("sandbox:");
    // An entry written as an origin is that origin; a host alone is `http` on the oracle server's port.
    let url = if host.contains("://") { format!("{host}/") } else { format!("http://{host}:{PORT}/") };
    Origin::from_url(&Url::parse(&url).expect("url"))
}

/// Every case of the oracle file answers as Chrome 148 did: the leaf document
/// is shown or refused.
#[test]
fn every_header_case_is_shown_or_refused_as_in_chrome() {
    let file: serde_json::Value = serde_json::from_str(CASES).expect("cases json");
    assert_eq!(file["chrome"], "148.0.7778.216");
    let cases = file["cases"].as_array().expect("cases");
    assert!(cases.len() >= 140, "the oracle file has its cases ({})", cases.len());
    let mut wrong = Vec::new();
    let (mut shown, mut refused) = (0, 0);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let chain: Vec<&str> = case["chain"].as_array().expect("chain").iter().map(|h| h.as_str().expect("host")).collect();
        let (leaf, above) = chain.split_last().expect("a chain has a leaf");
        // Parent first, top-level document last.
        let ancestors: Vec<Origin> = above.iter().rev().map(|h| document_origin(h)).collect();
        let headers: Vec<(String, String)> = case["headers"]
            .as_array()
            .expect("headers")
            .iter()
            .map(|h| (h[0].as_str().expect("name").to_ascii_lowercase(), h[1].as_str().expect("value").replace("PORT", PORT)))
            .collect();
        let values = |wanted: &str| -> Vec<&str> {
            headers.iter().filter(|(n, _)| n == wanted).map(|(_, v)| v.as_str()).collect()
        };
        let (parent, above) = ancestors.split_first().expect("a framed document has a parent");
        let got = frame_embedding(&origin(leaf), parent, above, &values("content-security-policy"), &values("x-frame-options"));
        let chrome = case["loaded"].as_bool().expect("loaded");
        if chrome { shown += 1 } else { refused += 1 }
        if got.is_allowed() != chrome {
            wrong.push(format!("{name}: ours {got:?}, Chrome {}", if chrome { "shows it" } else { "refuses it" }));
        }
    }
    assert!(shown >= 30 && refused >= 30, "the file has both answers ({shown} shown, {refused} refused)");
    assert!(wrong.is_empty(), "{} of {} cases differ from Chrome 148:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// Which header refused is reported, and `frame-ancestors` is the one read when both are sent.
#[test]
fn the_refusing_header_is_named() {
    let (a, b) = (origin("a.test"), origin("b.test"));
    assert_eq!(frame_embedding(&b, &a, &[], &[], &["DENY"]), FrameEmbedding::RefusedByXFrameOptions);
    assert_eq!(frame_embedding(&b, &a, &[], &["frame-ancestors 'none'"], &[]), FrameEmbedding::RefusedByFrameAncestors);
    assert_eq!(frame_embedding(&b, &a, &[], &["frame-ancestors 'none'"], &["DENY"]), FrameEmbedding::RefusedByFrameAncestors);
    assert_eq!(frame_embedding(&b, &a, &[], &[], &[]), FrameEmbedding::Allowed);
}

/// An ancestor with an opaque origin (a sandboxed or `data:` document) matches no source, and is
/// not same-origin with anything, as the `opaque-*` cases record from Chrome.
#[test]
fn an_opaque_ancestor_matches_no_source() {
    let b = origin("b.test");
    let opaque = Origin::Opaque("sandbox".into());
    assert!(!frame_embedding(&b, &opaque, &[], &["frame-ancestors *"], &[]).is_allowed());
    assert!(!frame_embedding(&b, &opaque, &[], &["frame-ancestors 'self'"], &[]).is_allowed());
    assert!(!frame_embedding(&b, &opaque, &[], &[], &["SAMEORIGIN"]).is_allowed());
    assert!(frame_embedding(&b, &opaque, &[], &[], &[]).is_allowed());
}

fn at(url: &str) -> Origin {
    Origin::from_url(&Url::parse(url).expect("url"))
}

/// A source's scheme and port are matched together. Each row is one of the oracle file's `tls-*`,
/// `plain-*` and `mixed-*` cases (Chrome 148), written out so a failure names the row.
#[test]
fn a_scheme_and_a_port_are_upgraded_together_or_not_at_all() {
    // (response, ancestor, source, shown)
    let rows = [
        ("https://b.test", "https://a.test:8443", "http://a.test:8443", false),
        ("https://b.test", "https://a.test:8443", "https://a.test:8443", true),
        ("https://b.test", "https://a.test:8443", "http://a.test", false),
        ("https://b.test", "https://a.test:8443", "http://a.test:*", true),
        ("https://b.test", "https://a.test:8443", "a.test", false),
        ("https://b.test", "https://a.test", "http://a.test:443", false),
        ("https://b.test", "https://a.test", "http://a.test:80", true),
        ("https://b.test", "https://a.test", "http://a.test", true),
        ("https://b.test", "https://a.test", "http://a.test:*", true),
        ("https://b.test", "https://a.test", "https://a.test:80", false),
        ("https://b.test", "https://a.test", "a.test:80", false),
        ("https://b.test", "https://a.test", "a.test:443", true),
        ("http://b.test", "http://a.test", "https://a.test", false),
        ("http://b.test", "http://a.test", "a.test:443", false),
        ("http://b.test", "http://a.test", "http://a.test:80", true),
        // A source without a scheme takes the response's, here `http`.
        ("http://a.test", "https://a.test", "a.test", true),
        ("http://a.test", "https://a.test", "a.test:80", true),
        ("http://a.test", "https://a.test", "a.test:443", false),
        ("http://a.test:8080", "https://a.test:8443", "a.test", false),
        // `'self'` is the response's origin as a source.
        ("http://a.test", "https://a.test", "'self'", true),
        ("http://a.test:8443", "https://a.test:8443", "'self'", false),
        ("https://b.test", "https://a.test", "'self'", false),
        ("https://a.test", "https://a.test", "'self'", true),
    ];
    let mut wrong = Vec::new();
    for (response, ancestor, source, shown) in rows {
        let policy = format!("frame-ancestors {source}");
        let got = frame_embedding(&at(response), &at(ancestor), &[], &[&policy], &[]);
        if got.is_allowed() != shown {
            wrong.push(format!("{response} under {ancestor} with `{source}`: {got:?}, Chrome {}", if shown { "shows it" } else { "refuses it" }));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `X-Frame-Options: SAMEORIGIN` compares origins exactly: no upgrade from `http` to `https`.
#[test]
fn x_frame_options_sameorigin_takes_no_upgrade() {
    assert!(!frame_embedding(&at("http://a.test"), &at("https://a.test"), &[], &[], &["SAMEORIGIN"]).is_allowed());
    assert!(frame_embedding(&at("https://a.test"), &at("https://a.test"), &[], &[], &["SAMEORIGIN"]).is_allowed());
    // A trailing comma adds an empty token, and `sameorigin` beside another token refuses.
    assert!(!frame_embedding(&at("https://a.test"), &at("https://a.test"), &[], &[], &["SAMEORIGIN,"]).is_allowed());
}

/// Every ancestor is checked: the parent and each document above it.
#[test]
fn the_parent_and_every_document_above_it_must_match() {
    let (a, b, c) = (at("https://a.test"), at("https://b.test"), at("https://c.test"));
    let policy = ["frame-ancestors https://b.test"];
    assert!(frame_embedding(&c, &b, &[], &policy, &[]).is_allowed());
    assert!(!frame_embedding(&c, &b, &[a.clone()], &policy, &[]).is_allowed());
    assert!(!frame_embedding(&c, &a, &[b.clone()], &policy, &[]).is_allowed());
    assert!(frame_embedding(&c, &b, &[b.clone()], &policy, &[]).is_allowed());
}

/// Every `frame-src` source against every URL, from three pages, as Chrome 148 answers.
#[test]
fn every_frame_src_source_matches_what_it_does_in_chrome() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../../../tools/parity_oracle/frame_src_cases.json")).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let urls: Vec<Url> = file["urls"].as_array().unwrap().iter().map(|u| Url::parse(u.as_str().unwrap()).unwrap()).collect();
    let rows = file["rows"].as_array().unwrap();
    assert!(rows.len() >= 190, "the file has its rows ({})", rows.len());
    let mut wrong = Vec::new();
    for row in rows {
        let (page, source, chrome) = (row[0].as_str().unwrap(), row[1].as_str().unwrap(), row[2].as_str().unwrap());
        let policies = FrameSrc::new(&Url::parse(page).unwrap(), [format!("frame-src {source}").as_str()]);
        for (url, chrome) in urls.iter().zip(chrome.chars()) {
            if policies.allows(url, false) != (chrome == '1') {
                wrong.push(format!("{page} `{source}` {url}: Chrome {chrome}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} answers differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}

/// Which directive is asked, several policies, a redirect's path, and what makes no request. The pages of
/// `frame_load_cases.json` have the same in the engine.
#[test]
fn a_page_s_policies_are_all_asked_by_their_first_directive() {
    let page = Url::parse("http://a.test/").unwrap();
    let file = Url::parse("http://a.test/f.html").unwrap();
    let allows = |policies: &[&str]| FrameSrc::new(&page, policies.iter().copied()).allows(&file, false);
    for shown in [&[][..], &["img-src x"], &["child-src 'none'; frame-src 'self'"], &["default-src 'none'; child-src 'self'"], &["frame-src 'self'; frame-src 'none'"], &["frame-src \u{e9}"]] {
        assert!(allows(shown), "{shown:?}");
    }
    for refused in [&["frame-src"][..], &["default-src 'none'"], &["child-src 'none'; default-src *"], &["frame-src 'self'", "frame-src 'none'"], &["frame-src 'self', default-src 'none'"]] {
        assert!(!allows(refused), "{refused:?}");
    }
    let one_file = FrameSrc::new(&page, ["frame-src a.test/other.html"]);
    assert!(!one_file.allows(&file, false) && one_file.allows(&file, true));
    assert!(!one_file.allows(&Url::parse("http://b.test/other.html").unwrap(), true));
    assert!(FrameSrc::new(&page, ["frame-src 'none'"]).allows(&Url::parse("about:blank").unwrap(), false));
    let with_meta = FrameSrc::new(&page, ["frame-src 'self'"]).and(["frame-src 'none'"]);
    assert!(!with_meta.allows(&file, false));
}
