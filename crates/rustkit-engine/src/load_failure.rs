//! Why a page load ended without a page, for the page the app shows instead.

use rustkit_net::NetError;
use url::Url;

/// A load of `url` that failed. Not for a load that was stopped or replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
    /// The address that was asked for, or the last hop of its redirects.
    pub url: Url,
    pub reason: FailureReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureReason {
    /// The host has no address.
    HostNotFound,
    /// No connection, or it was lost.
    NoConnection,
    TimedOut,
    /// The certificate or the secure connection was not accepted.
    NotSecure,
    TooManyRedirects,
    /// Refused here, by the shield or the address rules.
    Blocked,
    TooLarge,
    /// An error answer with nothing in it.
    Status(u16),
    /// The answer could not be read.
    BadAnswer,
}

impl LoadFailure {
    /// `None` for a load that was cancelled.
    pub(crate) fn of(url: &Url, error: &NetError) -> Option<Self> {
        let reason = match crate::inspector::net_error_kind(error) {
            "cancelled" => return None,
            "dns" => FailureReason::HostNotFound,
            "timeout" => FailureReason::TimedOut,
            "tls" => FailureReason::NotSecure,
            "redirect" => FailureReason::TooManyRedirects,
            "policy" | "cors" => FailureReason::Blocked,
            "over_budget" => FailureReason::TooLarge,
            "http" | "invalid_url" => FailureReason::BadAnswer,
            _ => FailureReason::NoConnection,
        };
        Some(Self { url: url.clone(), reason })
    }
}
