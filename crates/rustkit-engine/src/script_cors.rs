//! SCRIPT-CROSSORIGIN-MODE: a classic `<script crossorigin>` is a CORS request.
//!
//! Before, it went out as the destination's default, `no-cors`, and its errors were always muted when it
//! came from another origin. Chrome for Testing 148.0.7778.216
//! (docs/diagnostics/2026-12-16/request-dest-headers/chrome-148.json `/r/cors.js`, and
//! `chrome-148-crossorigin.json` from `crossorigin_probe.mjs`): the request reads `Sec-Fetch-Mode: cors`;
//! a cross-origin response the CORS check refuses is a network error (the script does not run, the element
//! fires `error`); one it allows runs with its errors reported in full. `anonymous`, an empty value and any
//! value but `use-credentials` send cookies to the same origin only; `use-credentials` sends them always.
//! The check is the policy's ([`rustkit_net::CorsChecker`]); the `Origin` header is
//! `rustkit_net::fetch_metadata`'s.

use rustkit_net::{CorsChecker, CorsResult, CredentialsMode, Request, Response};
use url::Url;

/// The credentials mode of a script whose `crossorigin` attribute is `attr` (None: no attribute, no CORS).
pub(crate) fn credentials(attr: Option<&str>) -> Option<CredentialsMode> {
    let attr = attr?;
    Some(if attr.trim().eq_ignore_ascii_case("use-credentials") {
        CredentialsMode::Include
    } else {
        CredentialsMode::SameOrigin
    })
}

/// `request` as a CORS request with `credentials`.
pub(crate) fn cors_request(mut request: Request, credentials: CredentialsMode) -> Request {
    request.mode = Some(rustkit_net::policy::RequestMode::Cors);
    request.credentials = credentials;
    request
}

/// The CORS check on a crossorigin script's response, for the document at `document`: `Ok` when it may run.
/// A response that stayed in the document's origin all the way needs no check.
pub(crate) fn check(document: Option<&Url>, response: &Response, credentials: CredentialsMode) -> Result<(), String> {
    let Some(document) = document else {
        return Err("no document origin".into());
    };
    let origin = document.origin();
    let same = response.redirect_chain.iter().all(|(url, _)| url.origin() == origin) && response.url.origin() == origin;
    if same {
        return Ok(());
    }
    let header = |name: &str| response.headers.get(name).and_then(|v| v.to_str().ok());
    match CorsChecker::new().check_response(
        &origin.ascii_serialization(),
        header("access-control-allow-origin"),
        header("access-control-allow-credentials"),
        credentials == CredentialsMode::Include,
    ) {
        CorsResult::Allowed => Ok(()),
        CorsResult::Denied(why) => Err(why),
        other => Err(format!("{other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::credentials;
    use rustkit_net::CredentialsMode;

    #[test]
    fn the_attribute_picks_the_credentials_mode() {
        assert_eq!(credentials(None), None);
        assert_eq!(credentials(Some("")), Some(CredentialsMode::SameOrigin));
        assert_eq!(credentials(Some("anonymous")), Some(CredentialsMode::SameOrigin));
        assert_eq!(credentials(Some("bogus")), Some(CredentialsMode::SameOrigin));
        assert_eq!(credentials(Some(" Use-Credentials ")), Some(CredentialsMode::Include));
    }
}
