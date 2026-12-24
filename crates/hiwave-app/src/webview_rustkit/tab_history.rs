//! Where one tab has been. The view keeps one of these for the tab it shows
//! and one for every other tab it has shown ([`TabHistories`]). A page is
//! added when it replaces the one on screen, not when it is asked for: an
//! address that never answers is nowhere to go back to. The entries a page
//! adds itself (`pushState`, a fragment) are here too. Chrome 148 does the
//! same (`tools/parity_oracle/history_steps_cases.json`).

use std::cell::RefCell;
use std::collections::HashMap;

use rustkit_engine::{same_page, HistoryChange, HistoryEntry, HistoryPlace};
use url::Url;

/// Chrome 148 keeps this many entries in a tab and drops the oldest.
const MOST_ENTRIES: usize = 50;

/// How a load changes the history once its page is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    /// A new entry after the current one; what was ahead goes.
    Add,
    /// The current entry's page instead of it.
    Replace,
    /// Back or Forward to the entry here, or this one loaded again.
    At(usize),
}

#[derive(Debug, Clone)]
struct Visit {
    entry: HistoryEntry,
    /// Entries of one document have the same number.
    document: u64,
}

/// A load on its way.
#[derive(Debug, Clone)]
struct Coming {
    nav_id: u64,
    entry: Entry,
    /// The address asked for.
    url: Url,
    /// The page on screen asked for it (not the user, not a history step).
    by_page: bool,
}

#[derive(Debug, Default)]
pub(super) struct TabHistory {
    visits: Vec<Visit>,
    index: usize,
    /// It stays when the load ends without its page, until the next load.
    coming: Option<Coming>,
    documents: u64,
    /// The navigation that brought the page on screen, if that page is the
    /// current entry's.
    shown: u64,
}

/// What a page's `history.go()` calls come to.
#[derive(Debug, PartialEq)]
pub(super) enum Steps {
    /// Load the entry here.
    To(Entry, Url),
    /// Back where the page is: a step still on its way is called off.
    Stay,
    Nothing,
}

impl TabHistory {
    fn url(&self, at: usize) -> Option<Url> {
        Url::parse(&self.visits.get(at)?.entry.url).ok()
    }

    /// What a load of `url` does. The address of the page on screen again
    /// (`location.reload()`, a link to itself) is that entry again, state and all.
    pub(super) fn entry_for(&self, url: &Url, replace: bool) -> Entry {
        match self.visits.get(self.index) {
            Some(current) if current.entry.url == url.as_str() => Entry::At(self.index),
            Some(_) if replace => Entry::Replace,
            _ => Entry::Add,
        }
    }

    /// Where the next step counts from: the entry a Back or Forward still on
    /// its way (`loading`) goes to, else the current one.
    fn from(&self, loading: bool) -> usize {
        match self.coming {
            Some(Coming { entry: Entry::At(to), .. }) if loading => to,
            _ => self.index,
        }
    }

    /// The browser's Back (`-1`) or Forward: the document before or after
    /// this one, not the entries a page added itself.
    pub(super) fn step(&self, delta: isize, loading: bool) -> Option<(Entry, Url)> {
        let from = self.from(loading);
        let document = self.visits.get(from)?.document;
        let to = if delta < 0 {
            self.visits[..from].iter().rposition(|v| v.document != document)?
        } else {
            from + self.visits[from..].iter().position(|v| v.document != document)?
        };
        Some((Entry::At(to), self.url(to)?))
    }

    /// The page of navigation `nav_id` called `history.go()` with `deltas`,
    /// each to an entry of another document. As in Chrome 148, a page the
    /// user has not just used (`user`) cannot end a load the browser
    /// started: an address the user gave, Back, or a step before this one.
    pub(super) fn page_steps(&self, nav_id: u64, deltas: &[i32], user: bool, loading: bool) -> Steps {
        if nav_id != self.shown {
            return Steps::Nothing;
        }
        let coming = self.coming.as_ref().filter(|_| loading);
        let mut held = !user && coming.is_some_and(|c| !c.by_page);
        let mut target = None;
        for delta in deltas {
            let from = target.unwrap_or_else(|| self.from(loading));
            let to = usize::try_from(*delta).map_or_else(|_| from.checked_sub(delta.unsigned_abs() as usize), |d| from.checked_add(d));
            if let Some(to) = to.filter(|to| !held && *to < self.visits.len()) {
                target = Some(to);
                held = !user;
            }
        }
        match target {
            Some(to) if to == self.index => Steps::Stay,
            Some(to) => self.url(to).map_or(Steps::Nothing, |url| Steps::To(Entry::At(to), url)),
            None => Steps::Nothing,
        }
    }

    pub(super) fn expect(&mut self, nav_id: u64, entry: Entry, url: Url, by_page: bool) {
        self.coming = Some(Coming { nav_id, entry, url, by_page });
    }

    /// Whether a page asked for has not come.
    pub(super) fn waits(&self) -> bool {
        self.coming.is_some()
    }

    /// What a reload of `url` does: the load on its way over again, if that
    /// is its address, else the page on screen, which stays the entry it is.
    pub(super) fn again(&self, url: &Url) -> Option<Entry> {
        match &self.coming {
            Some(coming) if coming.url == *url => Some(coming.entry),
            _ => (self.shown != 0).then_some(Entry::At(self.index)),
        }
    }

    /// It is loaded again, as `nav_id`.
    pub(super) fn asked_again(&mut self, nav_id: u64, url: Url) {
        match self.again(&url) {
            Some(entry) => self.expect(nav_id, entry, url, false),
            None => self.coming = None,
        }
    }

    /// Where the document of a load goes, for its page.
    pub(super) fn place(&self, entry: Entry) -> HistoryPlace {
        let len = self.visits.len();
        match entry {
            Entry::At(to) if to < len => {
                let own = self.document_range(to);
                HistoryPlace {
                    before: own.start,
                    after: len - own.end,
                    at: to - own.start,
                    entries: self.visits[own].iter().map(|v| v.entry.clone()).collect(),
                }
            }
            Entry::Replace if self.index < len => HistoryPlace { before: self.index, after: len - self.index - 1, ..Default::default() },
            _ => HistoryPlace { before: (self.index + 1).min(len).min(MOST_ENTRIES - 1), ..Default::default() },
        }
    }

    fn document_range(&self, at: usize) -> std::ops::Range<usize> {
        let document = self.visits[at].document;
        let start = self.visits[..at].iter().rposition(|v| v.document != document).map_or(0, |i| i + 1);
        let end = self.visits[at..].iter().position(|v| v.document != document).map_or(self.visits.len(), |i| at + i);
        start..end
    }

    /// The page of load `nav_id` is there, at `url` (after any redirect).
    /// Whether that load was one of this history's.
    pub(super) fn arrived(&mut self, nav_id: u64, url: &Url) -> bool {
        self.shown = 0;
        let Some(coming) = self.coming.take_if(|coming| coming.nav_id == nav_id) else { return false };
        self.apply(coming.entry, url);
        self.shown = nav_id;
        true
    }

    /// The path of every entry, and which one is on screen.
    #[cfg(test)]
    pub(super) fn paths(&self) -> (Vec<String>, usize) {
        ((0..self.visits.len()).filter_map(|at| Some(self.url(at)?.path().to_string())).collect(), self.index)
    }

    pub(super) fn apply(&mut self, entry: Entry, url: &Url) {
        self.coming = None;
        self.documents += 1;
        let visit = Visit { entry: HistoryEntry { url: url.to_string(), state: None }, document: self.documents };
        match entry {
            Entry::At(to) if to < self.visits.len() => {
                self.index = to;
                // The same page again keeps its state, and is one document
                // with the entries it added.
                if !same_page(&self.visits[to].entry.url, url) {
                    self.visits[to] = visit;
                }
            }
            Entry::Replace if self.index < self.visits.len() => self.visits[self.index] = visit,
            _ => self.push(visit),
        }
    }

    fn push(&mut self, visit: Visit) {
        self.visits.truncate(self.index + 1);
        self.visits.push(visit);
        if self.visits.len() > MOST_ENTRIES {
            self.visits.remove(0);
        }
        self.index = self.visits.len() - 1;
    }

    /// What the page of navigation `nav_id` did to its own entries. Whether
    /// that page is the current entry's.
    pub(super) fn changed(&mut self, nav_id: u64, change: HistoryChange) -> bool {
        let Some(document) = self.visits.get(self.index).map(|v| v.document).filter(|_| nav_id == self.shown) else {
            return false;
        };
        match change {
            HistoryChange::Push(entry) => self.push(Visit { entry, document }),
            HistoryChange::Replace(entry) => self.visits[self.index].entry = entry,
            HistoryChange::Moved(delta) => {
                let to = self.index as i64 + i64::from(delta);
                if let Some(to) = usize::try_from(to).ok().filter(|to| self.document_range(self.index).contains(to)) {
                    self.index = to;
                }
            }
            HistoryChange::Step(_) => {}
        }
        true
    }
}

/// The histories of the tabs one view shows in turn.
#[derive(Debug, Default)]
pub(super) struct TabHistories {
    pub(super) shown: TabHistory,
    others: HashMap<u64, TabHistory>,
}

impl TabHistories {
    /// The view goes from tab `from` to tab `to`. A load on its way for
    /// `from` is not one of its pages.
    pub(super) fn switch(&mut self, from: u64, to: u64) {
        let next = self.others.remove(&to).unwrap_or_default();
        let mut left = std::mem::replace(&mut self.shown, next);
        left.coming = None;
        left.shown = 0;
        self.others.insert(from, left);
        for closed in CLOSED.take() {
            self.others.remove(&closed);
        }
    }
}

thread_local! {
    /// The tabs closed since a view last changed tabs (the window's thread).
    static CLOSED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// Tab `tab` closed: its history goes with it.
pub(crate) fn tab_closed(tab: u64) {
    CLOSED.with_borrow_mut(|closed| closed.push(tab));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(path: &str) -> Url {
        Url::parse(&format!("https://site.test/{path}")).unwrap()
    }

    fn entry(path: &str, state: Option<&str>) -> HistoryEntry {
        HistoryEntry { url: url(path).to_string(), state: state.map(String::from) }
    }

    /// Pages loaded one after the other; the last one's navigation id is
    /// how many there are.
    fn visited(paths: &[&str]) -> TabHistory {
        let mut history = TabHistory::default();
        for (i, path) in paths.iter().enumerate() {
            history.expect(i as u64 + 1, Entry::Add, url(path), false);
            assert!(history.arrived(i as u64 + 1, &url(path)));
        }
        history
    }

    fn at(history: &TabHistory, delta: isize, loading: bool) -> Option<String> {
        history.step(delta, loading).map(|(_, url)| url.path()[1..].to_string())
    }

    fn current(history: &TabHistory) -> Option<&str> {
        history.visits.get(history.index).map(|v| v.entry.url.rsplit('/').next().unwrap())
    }

    fn to(steps: Steps) -> Option<String> {
        match steps {
            Steps::To(_, url) => Some(url.path()[1..].to_string()),
            Steps::Stay => Some("stay".into()),
            Steps::Nothing => None,
        }
    }

    #[test]
    fn a_load_is_an_entry_once_its_page_is_there() {
        let mut history = visited(&["a", "b"]);
        history.expect(7, Entry::Add, url("c"), false);
        assert_eq!(at(&history, -1, true).as_deref(), Some("a"), "from the page on screen");
        assert!(!history.arrived(6, &url("old")), "another load's page");
        assert!(history.arrived(7, &url("c")));
        assert_eq!(at(&history, -1, false).as_deref(), Some("b"));
        assert!(!history.arrived(7, &url("c")), "once");
        history.expect(8, Entry::Add, url("d"), false);
        history.asked_again(9, url("d"));
        assert!(history.arrived(9, &url("d")));
        history.expect(10, Entry::Add, url("e"), false);
        history.asked_again(11, url("d"));
        assert!(history.arrived(11, &url("d")));
        assert_eq!(history.paths(), (["/a", "/b", "/c", "/d"].map(String::from).to_vec(), 3), "the page on screen again");
    }

    #[test]
    fn steps_count_from_the_entry_a_step_on_its_way_goes_to() {
        let mut history = visited(&["a", "b", "c"]);
        let (back, _) = history.step(-1, false).unwrap();
        history.expect(9, back, url("b"), false);
        assert_eq!(at(&history, -1, true).as_deref(), Some("a"));
        assert_eq!(at(&history, -1, false).as_deref(), Some("b"), "the step was stopped");
        assert!(history.arrived(9, &url("b")));
        assert_eq!((at(&history, 1, false).as_deref(), at(&history, -1, false).as_deref()), (Some("c"), Some("a")));
    }

    #[test]
    fn a_new_page_drops_what_was_ahead_and_the_same_address_does_not() {
        let mut history = visited(&["a", "b", "c"]);
        history.apply(Entry::At(0), &url("a"));
        assert_eq!(history.entry_for(&url("a"), false), Entry::At(0));
        assert_eq!(history.entry_for(&url("a"), true), Entry::At(0));
        assert_eq!(history.entry_for(&url("d"), true), Entry::Replace);
        history.apply(Entry::Replace, &url("e"));
        assert_eq!((current(&history), at(&history, 1, false).as_deref()), (Some("e"), Some("b")));
        let entry = history.entry_for(&url("d"), false);
        history.apply(entry, &url("d"));
        assert_eq!((at(&history, 1, false), at(&history, -1, false).as_deref()), (None, Some("e")));
        assert_eq!(TabHistory::default().entry_for(&url("a"), true), Entry::Add);
    }

    #[test]
    fn each_tab_has_its_own_history() {
        let mut tabs = TabHistories { shown: visited(&["a", "b"]), ..Default::default() };
        tabs.shown.expect(3, Entry::Add, url("late"), false);
        tabs.switch(1, 2);
        assert_eq!(current(&tabs.shown), None);
        tabs.shown.apply(Entry::Add, &url("other"));
        tabs.switch(2, 1);
        assert_eq!(at(&tabs.shown, -1, false).as_deref(), Some("a"));
        assert!(!tabs.shown.arrived(3, &url("late")), "left while it was on its way");
        assert_eq!(tabs.shown.page_steps(2, &[-1], true, false), Steps::Nothing, "not on screen again yet");
        tab_closed(1);
        tabs.switch(1, 2);
        assert_eq!(current(&tabs.shown), Some("other"));
        tabs.switch(2, 1);
        assert_eq!(current(&tabs.shown), None, "closed");
    }

    /// Chrome 148: the "one turn", "on its way" and "in a click" rows of
    /// `history_steps_cases.json`.
    #[test]
    fn a_page_steps_as_in_chrome() {
        let history = visited(&["a", "b", "c"]);
        let go = |deltas: &[i32], user| to(history.page_steps(3, deltas, user, false));
        assert_eq!(go(&[-1], false).as_deref(), Some("b"));
        assert_eq!(go(&[-2], false).as_deref(), Some("a"));
        assert_eq!((go(&[-3], true), go(&[1], true), go(&[i32::MIN], true), go(&[i32::MAX], true)), (None, None, None, None));
        assert_eq!(go(&[-1, -1], false).as_deref(), Some("b"), "the first one wins");
        assert_eq!(go(&[-1, -1], true).as_deref(), Some("a"), "in a click they add up");
        assert_eq!(go(&[-9, -1], false).as_deref(), Some("b"));
        assert_eq!(go(&[-2, -2], true).as_deref(), Some("a"));
        assert_eq!(go(&[-1, 1], true).as_deref(), Some("stay"));
        assert_eq!(history.page_steps(2, &[-1], true, false), Steps::Nothing, "a page that is gone");
    }

    #[test]
    fn an_unused_page_does_not_end_a_load_the_browser_started() {
        for (entry, by_page, user, want) in [
            (Entry::Add, false, false, None),
            (Entry::Add, false, true, Some("b")),
            (Entry::Add, true, false, Some("b")),
            (Entry::At(1), false, false, None),
            (Entry::At(1), false, true, Some("a")),
        ] {
            let mut history = visited(&["a", "b", "c"]);
            history.expect(9, entry, url("on-its-way"), by_page);
            assert_eq!(to(history.page_steps(3, &[-1], user, true)).as_deref(), want, "{entry:?} {by_page} {user}");
            assert_eq!(to(history.page_steps(3, &[-1], user, false)).as_deref(), Some("b"), "it has ended");
        }
    }

    #[test]
    fn a_page_adds_entries_of_its_own() {
        let mut history = visited(&["z", "a"]);
        for n in ["1", "2"] {
            assert!(history.changed(2, HistoryChange::Push(entry(&format!("a{n}"), Some(n)))));
        }
        assert!(!history.changed(1, HistoryChange::Push(entry("late", None))), "a page that is gone");
        // The browser's Back is to the document before.
        assert_eq!(at(&history, -1, false).as_deref(), Some("z"));
        history.expect(3, Entry::Add, url("b"), true);
        assert_eq!(history.place(Entry::Add), HistoryPlace { before: 4, ..Default::default() });
        assert!(history.arrived(3, &url("b")));
        let Steps::To(back, _) = history.page_steps(3, &[-2], false, false) else { panic!() };
        let place = history.place(back);
        let own = vec![entry("a", None), entry("a1", Some("1")), entry("a2", Some("2"))];
        assert_eq!(place, HistoryPlace { before: 1, after: 1, at: 1, entries: own });
        // Sent on elsewhere, the page gets nothing of the entry's.
        assert_eq!(place.clone().for_document(&url("login")), HistoryPlace { before: 2, after: 2, ..Default::default() });
        assert_eq!(place.clone().for_document(&url("a1#part")), place);
        history.expect(4, back, url("a1"), false);
        assert!(history.arrived(4, &url("a1")));
        assert!(history.changed(4, HistoryChange::Moved(1)));
        assert_eq!(current(&history), Some("a2"));
        history.changed(4, HistoryChange::Moved(9));
        assert_eq!(current(&history), Some("a2"));
        assert_eq!(at(&history, 1, false).as_deref(), Some("b"));
        history.changed(4, HistoryChange::Moved(-1));
        history.changed(4, HistoryChange::Push(entry("a3", None)));
        assert_eq!((current(&history), at(&history, 1, false)), (Some("a3"), None));
        // Loaded again it keeps its state.
        history.changed(4, HistoryChange::Replace(entry("a3", Some("3"))));
        history.asked_again(5, url("a3"));
        assert!(history.arrived(5, &url("a3")));
        assert_eq!(history.visits[history.index].entry, entry("a3", Some("3")));
    }

    #[test]
    fn a_tab_keeps_fifty_entries() {
        let mut history = visited(&["y", "z", "a"]);
        for n in 0..60 {
            history.changed(3, HistoryChange::Push(entry(&format!("a{n}"), None)));
        }
        assert_eq!((history.visits.len(), current(&history)), (50, Some("a59")));
        assert_eq!(history.place(Entry::Add).before, 49);
        history.expect(4, Entry::Add, url("b"), false);
        assert!(history.arrived(4, &url("b")));
        assert_eq!(to(history.page_steps(4, &[-45], false, false)).as_deref(), Some("a15"));
    }
}
