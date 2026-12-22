//! Who started a view's top-level loads, for `SameSite` cookies: the user, a page, or the load a reload, a
//! history step or a tab shown again repeats.

use rustkit_net::CookieSite;
use url::Url;

/// Who asks for a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadBy {
    /// The user, in the browser: the address bar, a bookmark, a link in another app.
    User,
    /// A page: the one that armed this load (a link, a form, script). With none armed it is an unknown page.
    Page,
    /// Something loaded before: a reload, back or forward, a tab shown again. It keeps who started it then; a
    /// URL this view never loaded (a restored session's) is the user's.
    Again,
}

/// How many URLs a view remembers.
const MAX_SOURCES: usize = 256;

/// Who last started the load of each URL of a view, newest last.
#[derive(Debug, Default)]
pub(crate) struct LoadSources {
    seen: Vec<(Url, CookieSite)>,
    /// Some were forgotten: a URL not found may be one of them.
    forgot: bool,
}

fn key(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

impl LoadSources {
    pub(crate) fn note(&mut self, url: &Url, site: &CookieSite) {
        let url = key(url);
        self.seen.retain(|(u, _)| *u != url);
        self.seen.push((url, site.clone()));
        if self.seen.len() > MAX_SOURCES {
            self.seen.remove(0);
            self.forgot = true;
        }
    }

    /// Who started `url`'s last load. A URL that was never loaded but has the origin of one that was is a
    /// `pushState` entry of it.
    pub(crate) fn of(&self, url: &Url) -> CookieSite {
        let wanted = key(url);
        let newest = |is: &dyn Fn(&Url) -> bool| self.seen.iter().rev().find(|(u, _)| is(u)).map(|(_, site)| site.clone());
        newest(&|u| *u == wanted)
            .or_else(|| newest(&|u| u.origin() == wanted.origin()))
            .unwrap_or(if self.forgot { CookieSite::Navigation { from: None } } else { CookieSite::User })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn a_repeated_load_keeps_who_started_it() {
        let page = CookieSite::Navigation { from: Some(url("https://a.test/")) };
        let mut sources = LoadSources::default();
        assert_eq!(sources.of(&url("https://b.test/")), CookieSite::User, "a restored tab");
        sources.note(&url("https://b.test/x#1"), &page);
        assert_eq!(sources.of(&url("https://b.test/x#2")), page);
        assert_eq!(sources.of(&url("https://b.test/pushed")), page, "a pushState entry");
        sources.note(&url("https://b.test/x"), &CookieSite::User);
        assert_eq!(sources.of(&url("https://b.test/x")), CookieSite::User, "the newest load decides");
    }

    #[test]
    fn a_forgotten_load_is_an_unknown_pages() {
        let mut sources = LoadSources::default();
        for i in 0..=MAX_SOURCES {
            sources.note(&url(&format!("https://s{i}.test/")), &CookieSite::User);
        }
        assert_eq!(sources.of(&url("https://s0.test/")), CookieSite::Navigation { from: None });
        assert_eq!(sources.of(&url("https://s1.test/")), CookieSite::User);
    }
}
