//! What each response is shown as.

use super::*;
use DocumentType::{File, Html, Image, Json, Media, Text};

fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        headers.append(*name, value.parse().unwrap());
    }
    headers
}

fn of(pairs: &[(&'static str, &str)], body: &[u8]) -> DocumentType {
    DocumentType::of(&headers(pairs), body, |t| t.starts_with("video/mp4"))
}

const PAGE: &[u8] = b"<!doctype html><p>page";
const CT: &str = "content-type";

#[test]
fn a_named_type_decides_whatever_the_body_looks_like() {
    for (content_type, want) in [
        ("text/html", Html),
        ("TEXT/HTML; charset=utf-8", Html),
        ("application/xhtml+xml", Html),
        ("text/plain", Text),
        ("text/plain; charset=iso-8859-1", Text),
        ("text/css", Text),
        ("text/anything-else", Text),
        ("text/xml", Text),
        ("application/xml", Text),
        ("application/rss+xml", Text),
        ("application/javascript", Text),
        ("multipart/mixed; boundary=\"a,b\"", Text),
        ("application/json", Json),
        ("application/problem+json", Json),
        ("image/png", Image),
        ("image/svg+xml", Image),
        ("video/mp4", Media),
        ("video/webm", File),
        ("application/octet-stream", File),
        ("application/zip", File),
        ("application/pdf", File),
        ("font/woff2", File),
        ("application/html", File),
    ] {
        assert_eq!(of(&[(CT, content_type)], PAGE), want, "{content_type}");
        assert_eq!(of(&[(CT, content_type), ("x-content-type-options", "nosniff")], PAGE), want, "{content_type}, nosniff");
        for disposition in ["attachment", "ATTACHMENT; filename=a.html", "attachment;filename=\"x\"", "something"] {
            assert_eq!(of(&[(CT, content_type), ("content-disposition", disposition)], PAGE), File, "{content_type}, {disposition}");
        }
        for disposition in ["inline", "Inline; filename=a", "filename=a", ""] {
            assert_eq!(of(&[(CT, content_type), ("content-disposition", disposition)], PAGE), want, "{content_type}, {disposition:?}");
        }
    }
}

/// Several types: the last that is one (Fetch "extract a MIME type").
#[test]
fn of_several_types_the_last_counts() {
    assert_eq!(of(&[(CT, "text/html"), (CT, "text/plain")], PAGE), Text);
    assert_eq!(of(&[(CT, "text/plain"), (CT, "text/html")], PAGE), Html);
    assert_eq!(of(&[(CT, "text/html, text/plain")], PAGE), Text);
    assert_eq!(of(&[(CT, "text/plain, */*, nonsense")], PAGE), Text);
    assert_eq!(of(&[(CT, "text/plain; a=\", text/html\"")], PAGE), Text);
}

#[test]
fn a_body_with_no_type_is_sniffed_unless_the_response_forbids_it() {
    let none: &[(&'static str, &str)] = &[];
    for pairs in [none, &[(CT, "")], &[(CT, "nonsense")], &[(CT, "*/*")], &[(CT, "unknown/unknown")], &[(CT, "application/unknown")]] {
        for (body, want) in [
            (PAGE, Html),
            (b" \n\t<HTML>", Html),
            (b"<!-- c -->", Html),
            (b"<p>x", Html),
            (b"<pre>x", Text),
            (b"<custom>", Text),
            (b"hello <p>", Text),
            (b"", Text),
            (b"\x89PNG\r\n\x1a\n....", Image),
            (b"GIF89a..", Image),
            (b"PK\x03\x04", File),
            (b"\xEF\xBB\xBFtext", Text),
        ] {
            assert_eq!(of(pairs, body), want, "{pairs:?} {:?}", String::from_utf8_lossy(body));
            let mut guarded = pairs.to_vec();
            guarded.push(("x-content-type-options", "NoSniff"));
            assert!(matches!(of(&guarded, body), Text | File), "{guarded:?} {:?}", String::from_utf8_lossy(body));
        }
    }
    // Plain text is at most text.
    assert_eq!(of(&[(CT, "text/plain")], b"PK\x03\x04"), File);
}

/// Nothing in a body, a URL or a file name is markup in our own pages.
#[test]
fn our_pages_hold_text_and_urls_only_as_text() {
    let nasty = "</pre></title><b id=m>&\"' onerror=x";
    for (kind, tags) in [(Text, 10), (Json, 12), (Image, 9), (Media, 9)] {
        for url in ["https://a.test/x'\"><b>.png?q='\"<b>#'<b>\"", "https://a.test/%3Cb%3E", "data:image/png,'\"<b>"] {
            let markup = kind.markup(nasty.into(), &Url::parse(url).unwrap());
            assert!(!markup.contains("<b>") && !markup.contains("<b "), "{kind:?} {markup}");
            assert_eq!(markup.matches('<').count(), markup.matches('>').count(), "{markup}");
            assert!(markup.matches('<').count() <= tags, "{kind:?} {markup}");
        }
    }
    assert_eq!(File.markup(nasty.into(), &Url::parse("https://a.test/").unwrap()), "");
}
