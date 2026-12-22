//! Who started top-level loads, for `SameSite` cookies: the user, a page, or the load a reload, a history step or
//! a tab shown again repeats.

use std::sync::Mutex;

use rustkit_net::CookieSite;
use url::Url;

/// Who asks for a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadBy {
    /// The user, in the browser: the address bar, a bookmark, a link in another app.
    User,
    /// A page: the one that armed this load (a link, a form, script). With none armed it is an unknown page.
    Page,
    /// Something loaded or asked for before: a reload, back or forward, a tab shown again or copied. It keeps who
    /// started it then; a URL never seen in this run (a restored session's) is the user's.
    Again,
    /// A caller of [`crate::Engine::load_url`] itself: the page that armed this load, else the user.
    Direct,
}

/// How many (tab, URL) pairs are remembered, for every view together.
const MAX_SOURCES: usize = 4096;

/// Who last asked for each URL in each of the app's tabs, newest last. A page's request is noted when it is made,
/// so a load that comes later, in another view, or never, does not lose it.
#[derive(Debug, Default)]
pub(crate) struct LoadSources {
    seen: Vec<(Option<u64>, Url, CookieSite)>,
    /// Some were forgotten: a URL not found may be one of them.
    forgot: bool,
}

static SOURCES: Mutex<LoadSources> = Mutex::new(LoadSources { seen: Vec::new(), forgot: false });

/// Note who asked for `url` in the app's tab `tab`.
pub(crate) fn note(tab: Option<u64>, url: &Url, site: &CookieSite) {
    SOURCES.lock().unwrap_or_else(|e| e.into_inner()).note(tab, url, site);
}

/// Who asked for `url`, for a load that repeats it in the app's tab `tab`.
pub(crate) fn of(tab: Option<u64>, url: &Url) -> CookieSite {
    SOURCES.lock().unwrap_or_else(|e| e.into_inner()).of(tab, url)
}

/// Forget every URL (clearing browsing data).
pub(crate) fn clear() {
    *SOURCES.lock().unwrap_or_else(|e| e.into_inner()) = LoadSources { seen: Vec::new(), forgot: true };
}

fn key(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

impl LoadSources {
    fn note(&mut self, tab: Option<u64>, url: &Url, site: &CookieSite) {
        let url = key(url);
        self.seen.retain(|(t, u, _)| *t != tab || *u != url);
        self.seen.push((tab, url, site.clone()));
        if self.seen.len() > MAX_SOURCES {
            self.seen.remove(0);
            self.forgot = true;
        }
    }

    /// This tab's own, else any tab's (a new or copied tab). A URL nobody asked for with the origin of one that
    /// was is a `pushState` entry of it.
    fn of(&self, tab: Option<u64>, url: &Url) -> CookieSite {
        let wanted = key(url);
        let newest = |is: &dyn Fn(Option<u64>, &Url) -> bool| {
            self.seen.iter().rev().find(|(t, u, _)| is(*t, u)).map(|(_, _, site)| site.clone())
        };
        newest(&|t, u| t == tab && *u == wanted)
            .or_else(|| newest(&|_, u| *u == wanted))
            .or_else(|| newest(&|t, u| t == tab && u.origin() == wanted.origin()))
            .or_else(|| newest(&|_, u| u.origin() == wanted.origin()))
            .unwrap_or(if self.forgot { CookieSite::Navigation { from: None } } else { CookieSite::User })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn page() -> CookieSite {
        CookieSite::Navigation { from: Some(url("https://a.test/")) }
    }

    #[test]
    fn a_repeated_load_keeps_who_started_it() {
        let mut sources = LoadSources::default();
        assert_eq!(sources.of(None, &url("https://b.test/")), CookieSite::User, "a restored tab");
        sources.note(None, &url("https://b.test/x#1"), &page());
        assert_eq!(sources.of(None, &url("https://b.test/x#2")), page());
        assert_eq!(sources.of(None, &url("https://b.test/pushed")), page(), "a pushState entry");
        sources.note(None, &url("https://b.test/x"), &CookieSite::User);
        assert_eq!(sources.of(None, &url("https://b.test/x")), CookieSite::User, "the newest load decides");
    }

    #[test]
    fn a_tab_has_its_own_and_a_new_one_takes_the_newest() {
        let mut sources = LoadSources::default();
        sources.note(Some(1), &url("https://b.test/"), &CookieSite::User);
        sources.note(Some(2), &url("https://b.test/"), &page());
        assert_eq!(sources.of(Some(1), &url("https://b.test/")), CookieSite::User, "another tab's page changes nothing here");
        assert_eq!(sources.of(Some(3), &url("https://b.test/")), page(), "a tab that has not loaded it");
    }

    #[test]
    fn a_forgotten_load_is_an_unknown_pages() {
        let mut sources = LoadSources::default();
        for i in 0..=MAX_SOURCES {
            sources.note(None, &url(&format!("https://s{i}.test/")), &CookieSite::User);
        }
        assert_eq!(sources.of(None, &url("https://s0.test/")), CookieSite::Navigation { from: None });
        assert_eq!(sources.of(None, &url("https://s1.test/")), CookieSite::User);
    }
}
