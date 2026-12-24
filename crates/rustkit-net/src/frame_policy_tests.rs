//! `frame_policy::frame_embedding` against Chrome for Testing 148's answers
//! (`tools/parity_oracle/frame_embed_policy_cases.json`). Run by
//! `cargo test -p rustkit-net --lib`.

use crate::frame_policy::{frame_embedding, FrameEmbedding};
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
        let got = frame_embedding(&origin(leaf), &ancestors, &values("content-security-policy"), &values("x-frame-options"));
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
    let up = [a.clone()];
    assert_eq!(frame_embedding(&b, &up, &[], &["DENY"]), FrameEmbedding::RefusedByXFrameOptions);
    assert_eq!(frame_embedding(&b, &up, &["frame-ancestors 'none'"], &[]), FrameEmbedding::RefusedByFrameAncestors);
    assert_eq!(frame_embedding(&b, &up, &["frame-ancestors 'none'"], &["DENY"]), FrameEmbedding::RefusedByFrameAncestors);
    assert_eq!(frame_embedding(&b, &up, &[], &[]), FrameEmbedding::Allowed);
}

/// An ancestor with an opaque origin (a sandboxed or `data:` document) matches no source, and is
/// not same-origin with anything, as the `opaque-*` cases record from Chrome.
#[test]
fn an_opaque_ancestor_matches_no_source() {
    let b = origin("b.test");
    let opaque = [Origin::Opaque("sandbox".into())];
    assert!(!frame_embedding(&b, &opaque, &["frame-ancestors *"], &[]).is_allowed());
    assert!(!frame_embedding(&b, &opaque, &["frame-ancestors 'self'"], &[]).is_allowed());
    assert!(!frame_embedding(&b, &opaque, &[], &["SAMEORIGIN"]).is_allowed());
    assert!(frame_embedding(&b, &opaque, &[], &[]).is_allowed());
}
