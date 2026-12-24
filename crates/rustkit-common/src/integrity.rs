//! Subresource Integrity (W3C SRI): the `integrity` metadata of a request and the check of a response body
//! against it. No fetching here: the loaders decide what is eligible (CORS) and pass the body in.
//!
//! What counts as metadata follows Chrome for Testing 148.0.7778.216
//! (docs/diagnostics/2026-12-21/sri_cft148.json): names are case-sensitive and may be spelled `sha-256-`;
//! the digest is standard or URL-safe base64 with any padding; what follows `?` is ignored; an item that
//! does not parse is skipped, and metadata with no usable item asks for nothing.
//!
//! `ed25519-` items ask for a signed response. Signatures are not verified here, so such a resource is
//! refused, as Chrome refuses an unsigned one.

use base64::Engine as _;
use sha2::{Digest, Sha256, Sha384, Sha512};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Algorithm {
    Sha256,
    Sha384,
    Sha512,
}

impl Algorithm {
    fn digest(self, body: &[u8]) -> String {
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes);
        match self {
            Algorithm::Sha256 => encode(&Sha256::digest(body)),
            Algorithm::Sha384 => encode(&Sha384::digest(body)),
            Algorithm::Sha512 => encode(&Sha512::digest(body)),
        }
    }
}

/// Why a resource with integrity metadata was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IntegrityError {
    #[error("integrity needs a same-origin or CORS response")]
    NotEligible,
    #[error("no integrity digest matches the resource")]
    Mismatch,
    #[error("integrity asks for a signed response")]
    Unsigned,
}

/// The parsed value of an `integrity` attribute or option.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrityMetadata {
    /// Only the strongest algorithm named: the weaker ones are not consulted.
    strongest: Option<(Algorithm, Vec<String>)>,
    signed: bool,
}

const PREFIXES: [(&str, Option<Algorithm>); 7] = [
    ("sha256-", Some(Algorithm::Sha256)),
    ("sha-256-", Some(Algorithm::Sha256)),
    ("sha384-", Some(Algorithm::Sha384)),
    ("sha-384-", Some(Algorithm::Sha384)),
    ("sha512-", Some(Algorithm::Sha512)),
    ("sha-512-", Some(Algorithm::Sha512)),
    ("ed25519-", None),
];

impl IntegrityMetadata {
    pub fn parse(value: &str) -> Self {
        let mut out = Self::default();
        for item in value.split([' ', '\t', '\n', '\r', '\x0c']) {
            let Some((algorithm, rest)) = PREFIXES.iter().find_map(|(name, a)| Some((*a, item.strip_prefix(name)?))) else {
                continue;
            };
            let digest = rest.split('?').next().unwrap_or_default();
            if digest.is_empty() || !digest.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/-_=".contains(&b)) {
                continue;
            }
            let Some(algorithm) = algorithm else {
                out.signed = true;
                continue;
            };
            let digest = digest.trim_end_matches('=').replace('-', "+").replace('_', "/");
            match &mut out.strongest {
                Some((best, _)) if *best > algorithm => {}
                Some((best, digests)) if *best == algorithm => digests.push(digest),
                _ => out.strongest = Some((algorithm, vec![digest])),
            }
        }
        out
    }

    /// Nothing usable was asked for: any response will do.
    pub fn is_empty(&self) -> bool {
        self.strongest.is_none() && !self.signed
    }

    /// Check `body` (after content decoding, before any text decoding). `eligible`: the response is
    /// same-origin, or passed the CORS check.
    pub fn check(&self, body: &[u8], eligible: bool) -> Result<(), IntegrityError> {
        if self.is_empty() {
            return Ok(());
        }
        if !eligible {
            return Err(IntegrityError::NotEligible);
        }
        if let Some((algorithm, digests)) = &self.strongest {
            let actual = algorithm.digest(body);
            if !digests.contains(&actual) {
                return Err(IntegrityError::Mismatch);
            }
        }
        if self.signed {
            return Err(IntegrityError::Unsigned);
        }
        Ok(())
    }
}

/// [`IntegrityMetadata::check`] for an attribute that may be missing.
pub fn check(attribute: Option<&str>, body: &[u8], eligible: bool) -> Result<(), IntegrityError> {
    attribute.map_or(Ok(()), |value| IntegrityMetadata::parse(value).check(body, eligible))
}

/// [`check`] of a base64 body the page made itself (a `blob:` URL). One that does not decode is refused.
pub fn check_base64(value: &str, body: &str) -> Result<(), IntegrityError> {
    let body = base64::engine::general_purpose::STANDARD.decode(body).map_err(|_| IntegrityError::Mismatch)?;
    check(Some(value), &body, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    // `openssl dgst -sha256 -binary | base64` of "abc" and of "other".
    const ABC256: &str = "sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=";
    const ABC384: &str = "sha384-ywB1P0WjXou1oD1pmsZQBycsMqsO3tFjGotgWkP/W+2AhgcroefMI1i67KE0yCWn";
    const ABC512: &str =
        "sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==";
    const OTHER256: &str = "sha256-2SmKENGwc1g33EvYXaxkGw887yekfl1TpU8vP1svz/o=";

    fn abc(value: &str) -> Result<(), IntegrityError> {
        check(Some(value), b"abc", true)
    }

    #[test]
    fn each_algorithm_matches_and_refuses() {
        for good in [ABC256, ABC384, ABC512] {
            assert_eq!(abc(good), Ok(()), "{good}");
            assert_eq!(check(Some(good), b"abd", true), Err(IntegrityError::Mismatch), "{good}");
        }
    }

    #[test]
    fn any_digest_of_the_strongest_algorithm_will_do_and_weaker_ones_are_ignored() {
        assert_eq!(abc(&format!("{OTHER256} {ABC256}")), Ok(()));
        assert_eq!(abc(&format!("{OTHER256}\t\n\x0c{ABC384}")), Ok(()));
        assert_eq!(abc(&format!("{ABC256} sha512-AAAA")), Err(IntegrityError::Mismatch));
        assert_eq!(abc(&format!("sha512-AAAA {ABC256}")), Err(IntegrityError::Mismatch));
    }

    #[test]
    fn what_does_not_parse_asks_for_nothing() {
        let upper = OTHER256.replace("sha256", "SHA256");
        for none in ["", "  ", "junk", "md5-AAAA", "sha256-", "sha256-!!!!", "sha256-?x", "ed25519-!!", &upper, &format!("{OTHER256}!"), &format!("\u{a0}{OTHER256}")] {
            assert!(IntegrityMetadata::parse(none).is_empty(), "{none:?}");
            assert_eq!(check(Some(none), b"abc", false), Ok(()), "{none:?}");
        }
        assert_eq!(check(None, b"abc", false), Ok(()));
        assert_eq!(abc(&format!("junk {OTHER256}")), Err(IntegrityError::Mismatch));
    }

    #[test]
    fn a_digest_may_be_url_safe_unpadded_overpadded_or_carry_options() {
        let url_safe = format!("sha512-{}", ABC512[7..].replace('+', "-").replace('/', "_"));
        let dashed = ABC256.replace("sha256", "sha-256");
        for good in [&url_safe, ABC256.trim_end_matches('='), &format!("{ABC256}="), &format!("{ABC256}?a=1?b"), &dashed] {
            assert_eq!(abc(good), Ok(()), "{good}");
        }
        for bad in ["sha256-A", "sha256-AAAA", "sha256-AA=A", "sha256-=AAA", "sha256-==", "sha-512-AAAA"] {
            assert_eq!(abc(bad), Err(IntegrityError::Mismatch), "{bad}");
        }
    }

    #[test]
    fn a_response_that_is_neither_same_origin_nor_cors_is_refused_whatever_it_holds() {
        assert_eq!(check(Some(ABC256), b"abc", false), Err(IntegrityError::NotEligible));
    }

    #[test]
    fn a_signature_cannot_be_verified_so_it_is_refused() {
        assert_eq!(abc("ed25519-AAAA"), Err(IntegrityError::Unsigned));
        assert_eq!(abc(&format!("ed25519-AAAA {ABC256}")), Err(IntegrityError::Unsigned));
        assert_eq!(abc(&format!("ed25519-AAAA {OTHER256}")), Err(IntegrityError::Mismatch));
    }
}
