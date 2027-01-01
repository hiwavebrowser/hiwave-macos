//! Who a request's cookies are for (`SameSite`, RFC 6265bis §5.2 and §5.6.7).
//!
//! A request says who asks ([`CookieSite`]); each hop turns that into what the jar may send and keep there
//! ([`SiteAccess`]), from the hop's own URL and method. A request that does not say is treated as another
//! site's. Values are Chrome for Testing 148.0.7778.216's (tools/parity_oracle/samesite_cases.json).
//!
//! A site is a scheme and a registrable domain ([`crate::fetch_site::same_site`]).

use http::Method;
use url::Url;

use crate::fetch_site::{same_site, site};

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
        place: Place,
    },
    /// Decided already, for a request that travels to another URL than the one it is for (a replay proxy).
    Decided(CookieScope),
}

/// Where in a page a document's request is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// By the page, or in a frame with documents of its site only.
    Page,
    /// It is a frame's own document, and the documents above the frame are all of the page's site.
    Frame,
    /// In a frame with another site's document above the request.
    Foreign,
}

/// Which of a site's partitioned cookies a request reaches: the page's site, and whether another site is between the
/// page and the request (or is the request's own). Values are Chrome's (tools/parity_oracle/cookie_partition_cases.json).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Partition {
    page: String,
    cross_site: bool,
}

/// What one request, or a document's script, reaches in the jar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieScope {
    pub access: SiteAccess,
    /// `None`: not known, and then no partitioned cookie is sent or kept.
    pub(crate) partition: Option<Partition>,
    /// Only the partition's cookies, and every cookie is one: in a frame with another site's document.
    pub(crate) apart: bool,
}

impl From<SiteAccess> for CookieScope {
    fn from(access: SiteAccess) -> Self {
        Self { access, partition: None, apart: false }
    }
}

impl CookieScope {
    /// Whether it reaches the cookies of its partition only.
    pub fn apart(&self) -> bool {
        self.apart
    }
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
        let (mut one, mut framed) = (true, false);
        for (depth, url) in documents.into_iter().enumerate() {
            if depth > 0 && url.is_some_and(|u| u.scheme() == "about") {
                continue;
            }
            framed |= depth > 0;
            from = url.and_then(site_url);
            if depth == 0 {
                top = from.clone();
            }
            one &= matches!((&top, &from), (Some(top), Some(from)) if same_site(top, from));
        }
        let place = if framed && !one { Place::Foreign } else { Place::Page };
        Self::Document { top: top.clone().filter(|_| one), from, page: top, place }
    }

    /// A frame's own document. `holders` are the documents above the frame, from the top page down; `asker` is the
    /// document that sent the frame there: its parent for `src`, itself for its own link, form or script. Both
    /// must be ours: an asker of our site does not make a frame inside another site's ours.
    pub fn of_frame<'a>(holders: impl IntoIterator<Item = Option<&'a Url>>, asker: Option<&Url>) -> Self {
        match Self::of_documents(holders) {
            Self::Document { top, page, place, .. } => {
                let place = if place == Place::Page { Place::Frame } else { place };
                Self::Document { top, from: asker.and_then(site_url), page, place }
            }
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
            Self::Decided(scope) => scope.access,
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

    /// What the hop that sends `method` to `url` reaches in the jar. The one place that decides a partition.
    pub fn scope(&self, url: &Url, method: &Method) -> CookieScope {
        let access = self.access(url, method);
        let (page, cross_site, place) = match self {
            Self::Unstated => return access.into(),
            Self::Decided(scope) => return scope.clone(),
            Self::User | Self::Navigation { .. } => (Some(url), false, Place::Page),
            // Who sent a frame there does not count, as it does for `SameSite`.
            Self::Document { top, page, place, .. } => (page.as_ref(), !top.as_ref().is_some_and(|top| one_site(top, url)), *place),
        };
        CookieScope {
            access,
            partition: page.and_then(site).map(|page| Partition { page, cross_site }),
            apart: place == Place::Foreign || (place == Place::Frame && cross_site),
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
