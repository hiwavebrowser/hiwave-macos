//! What an email field's value is once the user typed in it: the domain in its ASCII form, as Chrome 148 gives
//! it to script, to validation and to a submission, while the field goes on showing what was typed
//! (docs/diagnostics/2026-12-23/email_idn_cft148.json). A value script set, or a default one, stays as it is.

use rustkit_dom::Node;
use url::quirks::{domain_to_ascii, domain_to_unicode};

/// `value`, typed into `node`; the same when it is not an email field, or an address cannot be converted.
pub(super) fn typed_value(node: &Node, value: String) -> String {
    let email = || node.get_attribute("type").is_some_and(|t| t.eq_ignore_ascii_case("email"));
    if value.is_ascii() || !email() {
        return value;
    }
    let mut converted = false;
    let mut convert = |address: &str| {
        let address = trim(address);
        let ascii = to_ascii(address);
        converted |= ascii.is_some();
        ascii.unwrap_or_else(|| address.to_string())
    };
    let typed = if node.get_attribute("multiple").is_some() {
        value.split(',').map(&mut convert).collect::<Vec<_>>().join(",")
    } else {
        convert(&value)
    };
    if converted { typed } else { value }
}

fn trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' '))
}

/// The address with its domain in ASCII, when that makes it a valid one.
fn to_ascii(address: &str) -> Option<String> {
    let (local, domain) = address.split_once('@')?;
    let local_ok = |b: u8| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b);
    if domain.is_ascii() || local.is_empty() || !local.bytes().all(local_ok) {
        return None;
    }
    let host = |c: char| !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    if !domain.chars().all(host) {
        return None;
    }
    // UTS #46 as Chrome asks for it here: transitional, so the four deviation characters are mapped (the URL
    // parser keeps them), and with the hyphen and length checks, which the URL parser leaves out. The label at
    // the end keeps a domain that ends in a number from being read as an IPv4 address.
    let mapped = domain.replace(['ß', 'ẞ'], "ss").replace('ς', "σ").replace(['\u{200c}', '\u{200d}'], "");
    let ascii = domain_to_ascii(&format!("{mapped}.a"));
    let hyphens_ok = |label: &str| {
        let at = |i| label.chars().nth(i) == Some('-');
        !label.starts_with('-') && !label.ends_with('-') && !(at(2) && at(3))
    };
    let label_ok = |label: &str| {
        (1..=63).contains(&label.len()) && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let ascii = ascii.strip_suffix(".a")?;
    let ok = ascii.len() <= 253 && ascii.split('.').all(label_ok) && domain_to_unicode(&format!("{ascii}.a")).split('.').all(hyphens_ok);
    ok.then(|| format!("{local}@{ascii}"))
}
