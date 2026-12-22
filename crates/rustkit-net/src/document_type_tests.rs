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
        ("text/csv; charset=utf-8", File),
        ("text/calendar", File),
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
    // A quoted parameter is one value, whatever it holds.
    for name in [r#"", text/html""#, r#""a\", text/html;""#, r#""a\\\", text/html""#, r#""open, text/html"#] {
        assert_eq!(of(&[(CT, &format!("text/plain; name={name}"))], PAGE), Text, "{name}");
    }
    assert_eq!(of(&[(CT, r#"text/plain; name="a\\", text/html"#)], PAGE), Html, "the quote is closed");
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
            (b"<html\nlang=en>", Html),
            (b"<!DOCTYPE html\r\n>", Html),
            (b"<body\tclass=a>", Html),
            (b"%PDF-1.7 words", File),
            (b"%!PS-Adobe-3.0 words", File),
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
    // Plain text is at most text, and binary only by the values servers send for a file they do not know.
    assert_eq!(of(&[(CT, "text/plain")], b"PK\x03\x04"), File);
    assert_eq!(of(&[(CT, "text/plain; charset=UTF-8")], b"PK\x03\x04"), File);
    assert_eq!(of(&[(CT, "text/plain")], b"\x89PNG\r\n\x1a\n...."), Image);
    assert_eq!(of(&[(CT, "text/plain")], b"BMW, a car"), Text);
    assert_eq!(of(&[(CT, "text/plain; charset=utf-16")], b"a\0b\0"), Text);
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

/// Servers leave out the semicolon, or add a comment.
#[test]
fn a_type_ends_before_what_follows_it() {
    for content_type in ["text/html charset=utf-8", "text/html\tcharset=utf-8", "text/html (a page)", " text/html ;x", "text/html(x)"] {
        assert_eq!(of(&[(CT, content_type)], PAGE), Html, "{content_type:?}");
    }
    for not_a_type in ["text/ht<ml", "te\"xt/html", "text/html/x", "/html", "text/"] {
        assert_eq!(of(&[(CT, not_a_type)], b"words"), Text, "{not_a_type:?} is none: sniffed");
        assert_eq!(of(&[(CT, "text/plain"), (CT, not_a_type)], PAGE), Text, "{not_a_type:?} does not count");
    }
}

#[test]
fn text_is_decoded_by_its_type_and_only_html_by_its_markup() {
    let latin = "text/plain; charset=iso-8859-1";
    assert_eq!(Text.text(&headers(&[(CT, latin)]), b"caf\xe9"), "caf\u{e9}");
    assert_eq!(Text.text(&headers(&[(CT, "text/plain; charset=utf-16le")]), b"a\0b\0"), "ab");
    assert_eq!(Text.text(&headers(&[(CT, latin), (CT, "text/plain; charset=utf-8")]), "caf\u{e9}".as_bytes()), "caf\u{e9}", "the last");
    let meta = b"<meta charset=windows-1251>\xcf";
    assert!(Html.text(&headers(&[(CT, "text/html")]), meta).ends_with('\u{41f}'));
    assert!(Text.text(&headers(&[(CT, "text/css")]), meta).ends_with('\u{cf}'));
}
