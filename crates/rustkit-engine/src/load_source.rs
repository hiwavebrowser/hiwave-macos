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
    /// Something loaded or asked for before, by its URL: a tab shown again or copied. It keeps who asked for that URL
    /// last; one never seen in this run (a restored session's) is the user's.
    Again,
    /// Back, forward or a reload of the page this navigation of the view brought: whoever asked for that one. One
    /// that is not remembered is an unknown page's.
    Repeat(u64),
    /// A caller of [`crate::Engine::load_url`] itself: the page that armed this load, else the user.
    Direct,
}

impl LoadBy {
    /// A load that repeats navigation `nav_id`, or, when that is not known, whatever loaded the URL last.
    pub fn repeating(nav_id: Option<u64>) -> Self {
        nav_id.map_or(Self::Again, Self::Repeat)
    }
}

/// How many navigations are remembered, all views together.
const MAX_LOADS: usize = 4096;

/// Who asked for each navigation, oldest first, by the counter its number is from ([`counter`]). Outside the engine: a
/// page's new thread goes on with the numbers of the one that failed.
#[derive(Debug, Default)]
struct Loads(std::collections::VecDeque<(usize, u64, CookieSite)>);

static LOADS: std::sync::Mutex<Loads> = std::sync::Mutex::new(Loads(std::collections::VecDeque::new()));

impl Loads {
    fn note(&mut self, counter: usize, nav_id: u64, site: &CookieSite) {
        self.0.push_back((counter, nav_id, site.clone()));
        if self.0.len() > MAX_LOADS {
            self.0.pop_front();
        }
    }

    fn of(&self, counter: usize, nav_id: u64) -> CookieSite {
        let found = self.0.iter().rev().find(|(of, nav, _)| (*of, *nav) == (counter, nav_id));
        found.map_or(CookieSite::Navigation { from: None }, |(.., site)| site.clone())
    }

    /// Forget the pages: what one of them asked for is an unknown page's from now on.
    fn clear(&mut self) {
        self.0.retain(|(.., site)| *site == CookieSite::User);
    }
}

fn loads() -> std::sync::MutexGuard<'static, Loads> {
    LOADS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Which counter `nav_seq` is. An address used again is no mix-up: the newer note of a number wins.
fn counter(nav_seq: &std::sync::Arc<std::sync::atomic::AtomicU64>) -> usize {
    std::sync::Arc::as_ptr(nav_seq) as usize
}

pub(crate) fn note_load(nav_seq: &std::sync::Arc<std::sync::atomic::AtomicU64>, nav_id: u64, site: &CookieSite) {
    loads().note(counter(nav_seq), nav_id, site);
}

pub(crate) fn of_load(nav_seq: &std::sync::Arc<std::sync::atomic::AtomicU64>, nav_id: u64) -> CookieSite {
    loads().of(counter(nav_seq), nav_id)
}

/// How many URLs are remembered for one tab, and for all of them together.
const MAX_IN_TAB: usize = 256;
const MAX_SOURCES: usize = 4096;

/// Who last asked for each URL in each of the app's tabs, newest last. A page's request is noted when it is made,
/// so a load that comes later, in another view, or never, does not lose it.
///
/// A page can add entries at will, so what it can push out must never read as the user's: only a tab's own entry
/// says [`CookieSite::User`], and a tab that lost entries gives no URL the benefit of the doubt.
#[derive(Debug, Default)]
pub(crate) struct LoadSources {
    seen: Vec<(Option<u64>, Url, CookieSite)>,
    /// The tabs that lost entries: a URL not found may be one of them.
    forgot: Vec<Option<u64>>,
}

static SOURCES: Mutex<LoadSources> = Mutex::new(LoadSources { seen: Vec::new(), forgot: Vec::new() });

fn with<R>(run: impl FnOnce(&mut LoadSources) -> R) -> R {
    run(&mut SOURCES.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Note who asked for `url` in the app's tab `tab`.
pub(crate) fn note(tab: Option<u64>, url: &Url, site: &CookieSite) {
    with(|s| s.note(tab, url, site));
}

/// Who asked for `url`, for a load that repeats it in the app's tab `tab`.
pub(crate) fn of(tab: Option<u64>, url: &Url) -> CookieSite {
    with(|s| s.of(tab, url))
}

/// The app made tab `tab` for `url`, which the page at `from` asked for ([`crate::OpenRequest`]).
pub fn note_opened_tab(tab: u64, url: &str, from: Option<&Url>) {
    if let Ok(url) = Url::parse(url) {
        note(Some(tab), &url, &CookieSite::Navigation { from: from.cloned() });
    }
}

/// The app made tab `to` as a copy of tab `from`: its page was asked for by whoever asked for that one's.
pub fn copy_load_sources(from: u64, to: u64) {
    with(|s| s.copy(from, to));
}

/// Forget every URL (clearing browsing data).
pub(crate) fn clear() {
    loads().clear();
    with(|s| {
        let tabs: Vec<_> = s.seen.drain(..).map(|(tab, ..)| tab).collect();
        tabs.into_iter().for_each(|tab| s.lost(tab));
    });
}

fn key(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

impl LoadSources {
    fn lost(&mut self, tab: Option<u64>) {
        if !self.forgot.contains(&tab) {
            self.forgot.push(tab);
        }
    }

    fn note(&mut self, tab: Option<u64>, url: &Url, site: &CookieSite) {
        let url = key(url);
        self.seen.retain(|(t, u, _)| *t != tab || *u != url);
        self.seen.push((tab, url, site.clone()));
        let full = self.seen.iter().filter(|(t, ..)| *t == tab).count() > MAX_IN_TAB;
        let oldest = if full { self.seen.iter().position(|(t, ..)| *t == tab) } else { (self.seen.len() > MAX_SOURCES).then_some(0) };
        if let Some(at) = oldest {
            let (tab, ..) = self.seen.remove(at);
            self.lost(tab);
        }
    }

    fn copy(&mut self, from: u64, to: u64) {
        let entries: Vec<_> = self.seen.iter().filter(|(t, ..)| *t == Some(from)).cloned().collect();
        for (_, url, site) in entries {
            self.note(Some(to), &url, &site);
        }
        if self.forgot.contains(&Some(from)) {
            self.lost(Some(to));
        }
    }

    /// This tab's own entry; else one of its origin, whose `pushState` made the URL. Another tab's says only that
    /// a page asked. A URL nobody asked for is a restored session's, the user's, unless entries were lost.
    fn of(&self, tab: Option<u64>, url: &Url) -> CookieSite {
        let wanted = key(url);
        let newest = |is: &dyn Fn(Option<u64>, &Url, &CookieSite) -> bool| {
            self.seen.iter().rev().find(|(t, u, site)| is(*t, u, site)).map(|(_, _, site)| site.clone())
        };
        let same = |u: &Url| *u == wanted;
        let origin = |u: &Url| u.origin() == wanted.origin();
        let page = |site: &CookieSite| *site != CookieSite::User;
        let whole = !self.forgot.contains(&tab);
        newest(&|t, u, _| t == tab && same(u))
            .or_else(|| newest(&|t, u, site| t == tab && origin(u) && (whole || page(site))))
            .or_else(|| newest(&|t, u, site| t != tab && same(u) && page(site)))
            .or_else(|| newest(&|t, u, site| t != tab && origin(u) && page(site)))
            .unwrap_or(if self.forgot.is_empty() { CookieSite::User } else { CookieSite::Navigation { from: None } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNKNOWN: CookieSite = CookieSite::Navigation { from: None };

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn page() -> CookieSite {
        CookieSite::Navigation { from: Some(url("https://a.test/")) }
    }

    /// `n` entries a page adds in `tab`.
    fn fill(sources: &mut LoadSources, tab: Option<u64>, n: usize) {
        for i in 0..n {
            sources.note(tab, &url(&format!("https://a.test/{i}")), &page());
        }
    }

    #[test]
    fn a_navigation_that_is_not_remembered_is_an_unknown_pages() {
        let mut loads = Loads::default();
        loads.note(1, 1, &CookieSite::User);
        loads.note(1, 2, &page());
        assert_eq!((loads.of(1, 1), loads.of(1, 2), loads.of(1, 3)), (CookieSite::User, page(), UNKNOWN));
        assert_eq!(loads.of(2, 1), UNKNOWN, "another counter's");
        loads.note(1, 1, &page());
        assert_eq!(loads.of(1, 1), page(), "the newer note");
        for nav in 0..MAX_LOADS as u64 {
            loads.note(1, 10 + nav, &page());
        }
        assert_eq!(loads.of(1, 1), UNKNOWN);
        loads.note(1, 9000, &CookieSite::User);
        loads.clear();
        assert_eq!((loads.of(1, 20), loads.of(1, 9000)), (UNKNOWN, CookieSite::User));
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
    fn another_tabs_entry_is_never_the_users_here() {
        for lost in [false, true] {
            let mut sources = LoadSources::default();
            if lost {
                fill(&mut sources, Some(9), MAX_IN_TAB + 1);
            }
            sources.note(Some(2), &url("https://b.test/x"), &page());
            sources.note(Some(1), &url("https://b.test/"), &CookieSite::User);
            sources.note(Some(1), &url("https://b.test/x"), &CookieSite::User);
            assert_eq!(sources.of(Some(1), &url("https://b.test/x")), CookieSite::User, "its own");
            assert_eq!(sources.of(Some(3), &url("https://b.test/x")), page(), "lost={lost}: the page's, not the newer one");
            assert_eq!(sources.of(Some(3), &url("https://b.test/x?2")), page(), "lost={lost}: the same origin");
        }
    }

    #[test]
    fn a_page_that_fills_the_list_gains_nothing() {
        let mut sources = LoadSources::default();
        sources.note(Some(1), &url("https://b.test/"), &CookieSite::User);
        // A page in tab 2 opens tab 3 at `x`, then fills its own share.
        sources.note(Some(2), &url("https://b.test/x"), &page());
        fill(&mut sources, Some(2), MAX_IN_TAB);
        sources.note(Some(1), &url("https://b.test/home"), &CookieSite::User);
        assert_eq!(sources.of(Some(3), &url("https://b.test/x")), UNKNOWN);
        assert_eq!(sources.of(Some(1), &url("https://b.test/")), CookieSite::User, "another tab's own is kept");
        // And in one tab: its lost page entry does not read as the user's newer one of that origin.
        sources.note(Some(2), &url("https://b.test/home"), &CookieSite::User);
        assert_eq!(sources.of(Some(2), &url("https://b.test/x")), UNKNOWN);
    }

    #[test]
    fn many_tabs_push_out_the_oldest_and_leave_no_doubt() {
        let mut sources = LoadSources::default();
        sources.note(Some(0), &url("https://b.test/x"), &page());
        for tab in 1..=(MAX_SOURCES / MAX_IN_TAB) as u64 {
            fill(&mut sources, Some(tab), MAX_IN_TAB);
        }
        assert_eq!(sources.seen.len(), MAX_SOURCES);
        assert_eq!(sources.of(Some(0), &url("https://b.test/x")), UNKNOWN);
    }

    #[test]
    fn a_copied_tab_has_its_originals_entries() {
        let mut sources = LoadSources::default();
        sources.note(Some(1), &url("https://b.test/x"), &CookieSite::User);
        sources.note(Some(2), &url("https://b.test/x"), &page());
        sources.copy(1, 3);
        sources.copy(2, 4);
        assert_eq!(sources.of(Some(3), &url("https://b.test/x")), CookieSite::User);
        assert_eq!(sources.of(Some(4), &url("https://b.test/x")), page());
        let mut sources = LoadSources::default();
        sources.note(Some(2), &url("https://b.test/x"), &page());
        fill(&mut sources, Some(2), MAX_IN_TAB);
        sources.copy(2, 5);
        sources.note(Some(5), &url("https://b.test/"), &CookieSite::User);
        assert_eq!(sources.of(Some(5), &url("https://b.test/x")), UNKNOWN, "what the original lost, the copy lacks");
    }
}
