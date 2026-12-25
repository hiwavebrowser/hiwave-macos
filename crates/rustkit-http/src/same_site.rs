//! Who a request's cookies are for (`SameSite`, RFC 6265bis §5.2 and §5.6.7).
//!
//! A request says who asks ([`CookieSite`]); each hop turns that into what the jar may send and keep there
//! ([`SiteAccess`]), from the hop's own URL and method. A request that does not say is treated as another
//! site's. Values are Chrome for Testing 148.0.7778.216's (tools/parity_oracle/samesite_cases.json).
//!
//! A site is a scheme and a registrable domain ([`crate::fetch_site::same_site`]).

use http::Method;
use url::Url;

use crate::fetch_site::same_site;

/// Who asks for a request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CookieSite {
    /// Not said: as if from another site.
    #[default]
    Unstated,
    /// A top-level load the user started: the address bar, a bookmark, a link in another app.
    User,
    /// A top-level load a document started: a link, a form, script. `None`: which one is not known, or it has
    /// an opaque origin.
    Navigation { from: Option<Url> },
    /// Anything a document loads or its script asks for, and a frame's own document.
    Document {
        /// The top page's URL when it and every document between it and the request are of one site, else
        /// `None` ([`CookieSite::of_documents`]).
        top: Option<Url>,
        /// The document that asked.
        from: Option<Url>,
        /// The top page, whatever the sites between: [`CookieSite::top_page`].
        page: Option<Url>,
    },
    /// Decided already, for a request that travels to another URL than the one it is for (a replay proxy).
    Decided(SiteAccess),
}

/// What the jar may send to, and keep from, one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SiteAccess {
    /// Every cookie.
    SameSite,
    /// A top-level GET (or another safe method) from another site: all but `Strict`.
    Navigation,
    /// A top-level POST from another site: `None`, and one set without the attribute in the last two minutes.
    UnsafeNavigation,
    /// Only `None`.
    CrossSite,
}

/// The URL whose site a document's is: a `blob:` document's is its creator's.
fn site_url(url: &Url) -> Option<Url> {
    let url = if url.scheme() == "blob" { Url::parse(url.path()).ok()? } else { url.clone() };
    (url.scheme() != "blob" && url.origin().is_tuple()).then_some(url)
}

fn one_site(a: &Url, b: &Url) -> bool {
    matches!((site_url(a), site_url(b)), (Some(a), Some(b)) if same_site(&a, &b))
}

impl CookieSite {
    /// A request made in the last of `documents`, given from the top page down to it. An `about:` document
    /// has its parent's site.
    pub fn of_documents<'a>(documents: impl IntoIterator<Item = Option<&'a Url>>) -> Self {
        let mut top: Option<Url> = None;
        let mut from: Option<Url> = None;
        let mut one = true;
        for (depth, url) in documents.into_iter().enumerate() {
            if depth > 0 && url.is_some_and(|u| u.scheme() == "about") {
                continue;
            }
            from = url.and_then(site_url);
            if depth == 0 {
                top = from.clone();
            }
            one &= matches!((&top, &from), (Some(top), Some(from)) if same_site(top, from));
        }
        Self::Document { top: top.clone().filter(|_| one), from, page: top }
    }

    /// A frame's own document. `holders` are the documents above the frame, from the top page down; `asker` is the
    /// document that sent the frame there: its parent for `src`, itself for its own link, form or script. Both
    /// must be ours: an asker of our site does not make a frame inside another site's ours.
    pub fn of_frame<'a>(holders: impl IntoIterator<Item = Option<&'a Url>>, asker: Option<&Url>) -> Self {
        match Self::of_documents(holders) {
            Self::Document { top, page, .. } => Self::Document { top, from: asker.and_then(site_url), page },
            other => other,
        }
    }

    /// The page at the top of the request's documents, also when another site's stand between. `None` for a
    /// top-level load, and for a page with no site (an opaque origin).
    pub fn top_page(&self) -> Option<&Url> {
        match self {
            Self::Document { page, .. } => page.as_ref(),
            _ => None,
        }
    }

    /// The document that asked, for a request of a document's.
    pub fn asker(&self) -> Option<&Url> {
        match self {
            Self::Document { from, .. } => from.as_ref(),
            _ => None,
        }
    }

    /// The access of the hop that sends `method` to `url`.
    pub fn access(&self, url: &Url, method: &Method) -> SiteAccess {
        match self {
            Self::Unstated => SiteAccess::CrossSite,
            Self::User => SiteAccess::SameSite,
            Self::Decided(access) => *access,
            Self::Navigation { from } => {
                if from.as_ref().is_some_and(|from| one_site(from, url)) {
                    SiteAccess::SameSite
                } else if method.is_safe() {
                    SiteAccess::Navigation
                } else {
                    SiteAccess::UnsafeNavigation
                }
            }
            Self::Document { top, from, .. } => {
                let ours = |of: &Option<Url>| of.as_ref().is_some_and(|of| one_site(of, url));
                if ours(top) && ours(from) {
                    SiteAccess::SameSite
                } else {
                    SiteAccess::CrossSite
                }
            }
        }
    }

    /// The access of `document.cookie` in the document at `url`.
    pub fn script_access(&self, url: &Url) -> SiteAccess {
        self.access(url, &Method::GET)
    }
}

#[cfg(test)]
#[path = "same_site_tests.rs"]
mod tests;
