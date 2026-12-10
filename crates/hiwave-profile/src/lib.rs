//! The browsing profile on disk (PROFILE-PERSISTENCE, design
//! docs/design/PROFILE_PERSISTENCE.md). Phase 1: the persistent cookies of
//! the app's one content cookie jar.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rustkit_http::CookieJar;

/// Where the key that encrypts the profile comes from.
pub trait KeySource {
    fn key(&self) -> Result<[u8; 32], String>;
}

/// A fixed key (tests and tools).
pub struct FixedKey(pub [u8; 32]);

impl KeySource for FixedKey {
    fn key(&self) -> Result<[u8; 32], String> {
        Ok(self.0)
    }
}

/// The persistent cookies of one jar, kept in `cookies.sqlite`.
pub struct CookieProfile {}

impl CookieProfile {
    pub fn attach(jar: &Arc<CookieJar>, dir: &Path, key: &dyn KeySource) -> Option<CookieProfile> {
        let _ = (jar, dir, key);
        None
    }

    pub fn flush(&self, within: Duration) -> bool {
        let _ = within;
        false
    }
}

#[cfg(test)]
mod cookie_tests;
