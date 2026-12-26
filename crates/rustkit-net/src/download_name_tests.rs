//! Names against Chrome for Testing 148.0.7778.216 (`tools/parity_oracle/anchor_download_cases.mjs`),
//! and against pages and servers that mean harm.

use super::*;
use crate::document_type::DocumentType;

const CASES: &str = include_str!("../../../tools/parity_oracle/anchor_download_cases.json");

/// Chrome names we differ from on purpose, with ours.
const DIFFERENT: &[(&str, &str)] = &[
    // Chrome still held the name `CON.txt` of the probe's case before it.
    ("name \"con.txt\"", "con.txt"),
    // We do not read RFC 2047 words, which RFC 6266 does not allow here.
    ("header attachment; filename=\"=?UTF-8?Q?enc.txt?=\"", "=_UTF-8_Q_enc.txt_="),
    // Chrome read the untyped bytes as text.
    ("name noext type undefined", "noext"),
];

fn name(url: &str, disposition: Option<&[u8]>, attribute: Option<&str>, content_type: Option<&str>) -> String {
    file_name(&NameHints { url: &Url::parse(url).unwrap(), disposition, attribute, content_type })
}

/// Every case in which Chrome saved one file: the same name.
#[test]
fn a_file_is_called_what_chrome_calls_it() {
    let cases: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let (mut wrong, mut checked) = (Vec::new(), 0);
    for case in cases["cases"].as_array().unwrap() {
        let files = case["chrome"]["files"].as_array().unwrap();
        let [file] = files.as_slice() else { continue };
        let (file, _) = file.as_str().unwrap().rsplit_once('=').unwrap();
        if file == "(unconfirmed)" || case.get("existing").is_some() {
            continue;
        }
        let response = &case["response"];
        let final_url = response["redirect"].as_str().or(case["href"].as_str()).unwrap();
        let url = match final_url {
            "blob" => "blob:http://127.0.0.1/66783f20-b053-4b0a-9af7-dda14f01e1c4".to_string(),
            url => url.replace("{A}", "http://127.0.0.1").replace("{B}", "http://127.0.0.1:81"),
        };
        // Node writes a header's characters as bytes.
        let disposition = response["cd"].as_str().map(|cd| cd.chars().map(|c| c as u8).collect::<Vec<_>>());
        let content_type = response["type"].as_str().or(url.starts_with("data:application/json").then_some("application/json")).or(url.starts_with("data:text").then_some("text/plain"));
        let another = case["href"].as_str().unwrap().starts_with("{B}");
        let attribute = case["download"].as_str().filter(|_| !another);
        let ours = name(&url, disposition.as_deref(), attribute, content_type);
        checked += 1;
        let case = case["name"].as_str().unwrap();
        let want = DIFFERENT.iter().find(|(of, _)| *of == case).map_or(file, |(_, ours)| ours);
        if ours != want {
            wrong.push(format!("{case}: {ours:?} (Chrome {file:?})"));
        }
    }
    assert!(checked > 60, "only {checked} cases");
    assert!(wrong.is_empty(), "{} of {checked} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Whether a response is a file: every plain link of the probe.
#[test]
fn a_response_is_saved_when_chrome_saves_it() {
    let cases: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap().iter().filter(|c| c["download"].is_null()) {
        let response = &case["response"];
        if response.get("status").is_some() {
            continue;
        }
        let saved = !case["chrome"]["files"].as_array().unwrap().is_empty();
        let mut headers = http::HeaderMap::new();
        if let Some(cd) = response["cd"].as_str() {
            let cd: Vec<u8> = cd.chars().map(|c| c as u8).collect();
            headers.insert(http::header::CONTENT_DISPOSITION, http::HeaderValue::from_bytes(&cd).unwrap());
        }
        if let Some(kind) = response["type"].as_str() {
            headers.insert(http::header::CONTENT_TYPE, kind.parse().unwrap());
        }
        if (DocumentType::of(&headers, b"words", |_| false) == DocumentType::File) != saved {
            wrong.push(format!("{} (Chrome saves it: {saved})", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Names that would leave the directory, hide the file, or show as another one.
const HOSTILE: &[&str] = &[
    "../../../../etc/passwd", "..\\..\\evil.dll", "/etc/cron.d/x", "~/.zshrc", "~", ".", "..", "...", "", " ", ". .", "./.", ".ssh/authorized_keys",
    ".bashrc", "..hidden", " .hidden", "\u{200b}.hidden", "\u{feff}.hidden", ".\u{200b}./x", "a\0b.txt", "a\nb.txt", "a\r\nb", "\u{202e}gpj.exe", "cv\u{202e}fdp.app",
    "x\u{2066}y\u{2069}.txt", "invoice.pdf\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}.command", "a/../../b", "%2e%2e%2fx", "C:\\Windows\\x.exe", "\\\\server\\share", "file.txt:stream",
    "x.txt.", "x.txt. . .", "\u{85}.x", "\u{2028}.x", "-rf", "$(id).txt", "`id`", "a|b", "<img src=x onerror=alert(1)>.html", "\u{e0001}\u{e0041}.txt",
];

fn assert_harmless(name: &str, from: &str) {
    let path = Path::new(name);
    assert_eq!(path.components().count(), 1, "{from:?} -> {name:?}: one part");
    assert_eq!(path.file_name().and_then(|n| n.to_str()), Some(name), "{from:?} -> {name:?}: a plain name");
    assert!(!name.starts_with('.') && !name.starts_with('~'), "{from:?} -> {name:?}: hidden, or a home");
    assert!(!name.ends_with('.') && !name.ends_with(' '), "{from:?} -> {name:?}: its end is dropped elsewhere");
    assert!(!name.chars().any(|c| c.is_control() || is_invisible(c) || "/\\:".contains(c)), "{from:?} -> {name:?}: a character that hides something");
    assert!(name.len() <= MAX_NAME, "{from:?} -> {} bytes", name.len());
}

#[test]
fn a_hostile_name_is_made_harmless_wherever_it_comes_from() {
    let dir = tempfile::tempdir().unwrap();
    let long = ["x".repeat(5000), format!("{}.{}", "é".repeat(3000), "e".repeat(3000)), format!(".{}", "y".repeat(400))];
    for hostile in HOSTILE.iter().map(|s| s.to_string()).chain(long) {
        let quoted = format!("attachment; filename=\"{}\"", hostile.replace('\\', "\\\\").replace('"', "\\\""));
        let encoded: String = hostile.bytes().map(|b| format!("%{b:02X}")).collect();
        let extended = format!("attachment; filename*=UTF-8''{encoded}");
        for made in [
            name("https://site.test/", None, Some(&hostile), Some("text/plain")),
            name("https://site.test/", Some(quoted.as_bytes()), None, None),
            name("https://site.test/", Some(extended.as_bytes()), None, None),
            name(&format!("https://site.test/{encoded}"), None, None, Some("application/octet-stream")),
        ] {
            assert_harmless(&made, &hostile);
            let path = claim(dir.path(), &made).unwrap_or_else(|e| panic!("{hostile:?} -> {made:?}: {e}"));
            assert_eq!(path.parent(), Some(dir.path()), "{hostile:?}");
            assert!(path.is_file(), "{hostile:?}");
            std::fs::remove_file(path).unwrap();
        }
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing else was made");
}

#[test]
fn bytes_that_are_no_text_or_no_header_do_not_panic() {
    for bad in [&b"attachment; filename=\"\\"[..], b";;;=;", b"attachment; filename*=x", b"attachment; filename*=''", b"attachment; filename=%", b"attachment; filename=%4", b"\xff\xfe; filename=\xff\xfe\x00", b"=", b"\"", b""] {
        assert_harmless(&name("https://site.test/", Some(bad), None, None), "header");
    }
}

#[test]
fn a_taken_name_is_never_written_to() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "mine").unwrap();
    std::os::unix::fs::symlink(dir.path().join("elsewhere"), dir.path().join("a (1).txt")).unwrap();
    let path = claim(dir.path(), "a.txt").unwrap();
    assert_eq!(path.file_name().unwrap(), "a (2).txt", "neither the file nor the dangling link is used");
    assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "mine");
    assert!(!dir.path().join("elsewhere").exists(), "the link was not followed");
}
