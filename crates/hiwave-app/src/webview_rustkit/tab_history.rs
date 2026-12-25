//! Where one tab has been. The view keeps one of these for the tab it shows
//! and one for every other tab it has shown ([`TabHistories`]). A page is
//! added when it replaces the one on screen, not when it is asked for: an
//! address that never answers is nowhere to go back to. Chrome 148 does both.

use std::cell::RefCell;
use std::collections::HashMap;

use url::Url;

/// How a load changes the history once its page is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    /// A new entry after the current one; what was ahead goes.
    Add,
    /// The current entry's page instead of it.
    Replace,
    /// Back or Forward to the entry here.
    At(usize),
}

#[derive(Debug, Default)]
pub(super) struct TabHistory {
    entries: Vec<Url>,
    index: usize,
    /// The load on its way, by its navigation id, and the address asked for.
    /// It stays when the load ends without its page, until the next load.
    coming: Option<(u64, Entry, Url)>,
    /// The entries and the current one before [`Self::apply_unseen`].
    before: Option<(Vec<Url>, usize)>,
}

impl TabHistory {
    /// What a load of `url` does. The address of the page on screen again is
    /// that page loaded again, and adds nothing.
    pub(super) fn entry_for(&self, url: &Url, replace: bool) -> Entry {
        match self.entries.get(self.index) {
            Some(current) if replace || current == url => Entry::Replace,
            _ => Entry::Add,
        }
    }

    /// The entry `delta` steps from here, counted from the one a Back or
    /// Forward still on its way (`loading`) goes to.
    pub(super) fn step(&self, delta: isize, loading: bool) -> Option<(Entry, Url)> {
        let from = match self.coming {
            Some((_, Entry::At(to), _)) if loading => to,
            _ => self.index,
        };
        let to = from.checked_add_signed(delta)?;
        Some((Entry::At(to), self.entries.get(to)?.clone()))
    }

    pub(super) fn expect(&mut self, nav_id: u64, entry: Entry, url: Url) {
        self.coming = Some((nav_id, entry, url));
    }

    /// Whether a page asked for has not come.
    pub(super) fn waits(&self) -> bool {
        self.coming.is_some()
    }

    /// Reload asked for `url`, as `nav_id`: the load on its way again, or
    /// the page on screen, which stays the entry it is.
    pub(super) fn asked_again(&mut self, nav_id: u64, url: &str) {
        self.before = None;
        match &mut self.coming {
            Some((nav, _, asked)) if asked.as_str() == url => *nav = nav_id,
            _ => self.coming = None,
        }
    }

    /// The page of load `nav_id` is there, at `url` (after any redirect).
    /// Whether that load was one of this history's.
    pub(super) fn arrived(&mut self, nav_id: u64, url: &Url) -> bool {
        let Some((_, entry, _)) = self.coming.take_if(|(nav, ..)| *nav == nav_id) else { return false };
        self.apply(entry, url.clone());
        true
    }

    /// The page on screen.
    pub(super) fn current(&self) -> Option<&Url> {
        self.entries.get(self.index)
    }

    /// [`Self::apply`] for a load whose end is not reported: it may be answered with no page.
    pub(super) fn apply_unseen(&mut self, entry: Entry, url: Url) {
        self.before = Some((self.entries.clone(), self.index));
        self.apply(entry, url);
    }

    /// The last [`Self::apply_unseen`] was answered with no page.
    pub(super) fn undo_unseen(&mut self) {
        if let Some((entries, index)) = self.before.take() {
            (self.entries, self.index) = (entries, index);
        }
    }

    /// The load of `url` broke before its page was there, and the page that
    /// says so is on screen in its place: an entry like any page.
    /// Whether that load was one of this history's.
    pub(super) fn broke(&mut self, url: &Url) -> bool {
        let Some((_, entry, url)) = self.coming.take_if(|(.., asked)| asked == url) else { return false };
        self.apply(entry, url);
        true
    }

    /// The path of every entry, and which one is on screen.
    #[cfg(test)]
    pub(super) fn paths(&self) -> (Vec<&str>, usize) {
        (self.entries.iter().map(Url::path).collect(), self.index)
    }

    pub(super) fn apply(&mut self, entry: Entry, url: Url) {
        self.coming = None;
        match entry {
            Entry::At(to) if to < self.entries.len() => {
                self.index = to;
                self.entries[to] = url;
            }
            Entry::Replace if self.index < self.entries.len() => self.entries[self.index] = url,
            _ => {
                self.entries.truncate(self.index + 1);
                self.entries.push(url);
                self.index = self.entries.len() - 1;
            }
        }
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

    fn visited(paths: &[&str]) -> TabHistory {
        let mut history = TabHistory::default();
        for path in paths {
            history.apply(Entry::Add, url(path));
        }
        history
    }

    #[test]
    fn a_load_answered_with_no_page_leaves_the_entries_as_they_were() {
        let mut history = visited(&["a", "b", "c"]);
        history.apply(Entry::At(1), url("b"));
        history.apply_unseen(Entry::Add, url("file"));
        assert_eq!(history.paths(), (vec!["/a", "/b", "/file"], 2));
        history.undo_unseen();
        history.undo_unseen();
        assert_eq!(history.paths(), (vec!["/a", "/b", "/c"], 1));
        assert_eq!(history.current(), Some(&url("b")));
    }

    fn at(history: &TabHistory, delta: isize, loading: bool) -> Option<String> {
        history.step(delta, loading).map(|(_, url)| url.path()[1..].to_string())
    }

    #[test]
    fn a_load_is_an_entry_once_its_page_is_there() {
        let mut history = visited(&["a", "b"]);
        history.expect(7, Entry::Add, url("c"));
        assert_eq!(at(&history, -1, true).as_deref(), Some("a"), "from the page on screen");
        assert!(!history.arrived(6, &url("old")), "another load's page");
        assert!(history.arrived(7, &url("c")));
        assert_eq!(at(&history, -1, false).as_deref(), Some("b"));
        assert!(!history.arrived(7, &url("c")), "once");
        history.expect(8, Entry::Add, url("d"));
        history.asked_again(9, url("d").as_str());
        assert!(history.arrived(9, &url("d")));
        history.expect(10, Entry::Add, url("e"));
        history.asked_again(11, url("d").as_str());
        assert!(!history.arrived(11, &url("d")), "the page on screen again");
    }

    #[test]
    fn steps_count_from_the_entry_a_step_on_its_way_goes_to() {
        let mut history = visited(&["a", "b", "c"]);
        let (back, _) = history.step(-1, false).unwrap();
        history.expect(9, back, url("b"));
        assert_eq!(at(&history, -1, true).as_deref(), Some("a"));
        assert_eq!(at(&history, -1, false).as_deref(), Some("b"), "the step was stopped");
        assert_eq!(at(&history, 2, true), None);
        assert!(history.arrived(9, &url("b")));
        assert_eq!((at(&history, 1, false).as_deref(), at(&history, -2, false)), (Some("c"), None));
        assert_eq!(at(&history, isize::MIN, false), None);
        assert_eq!(at(&history, isize::MAX, false), None);
    }

    #[test]
    fn a_new_page_drops_what_was_ahead_and_the_same_address_does_not() {
        let mut history = visited(&["a", "b", "c"]);
        history.apply(Entry::At(0), url("a"));
        assert_eq!(history.entry_for(&url("a"), false), Entry::Replace);
        assert_eq!(history.entry_for(&url("d"), true), Entry::Replace);
        history.apply(Entry::Replace, url("a"));
        assert_eq!(at(&history, 2, false).as_deref(), Some("c"));
        let entry = history.entry_for(&url("d"), false);
        history.apply(entry, url("d"));
        assert_eq!((at(&history, 1, false), at(&history, -1, false).as_deref()), (None, Some("a")));
        assert_eq!(TabHistory::default().entry_for(&url("a"), true), Entry::Add);
    }

    #[test]
    fn a_load_that_broke_is_an_entry_and_one_that_only_ended_is_not() {
        let mut history = visited(&["a", "b"]);
        history.expect(7, Entry::Add, url("c"));
        assert!(!history.broke(&url("b")), "the page on screen broke, not the one asked for");
        assert!(history.broke(&url("c")) && !history.broke(&url("c")), "once");
        assert_eq!(at(&history, -1, false).as_deref(), Some("b"));
        history.expect(8, Entry::At(0), url("a"));
        assert!(history.broke(&url("a")));
        assert_eq!((at(&history, -1, false), at(&history, 2, false).as_deref()), (None, Some("c")));
    }

    #[test]
    fn each_tab_has_its_own_history() {
        let mut tabs = TabHistories { shown: visited(&["a", "b"]), ..Default::default() };
        tabs.shown.expect(3, Entry::Add, url("late"));
        tabs.switch(1, 2);
        assert_eq!(at(&tabs.shown, 0, false), None);
        tabs.shown.apply(Entry::Add, url("other"));
        tabs.switch(2, 1);
        assert_eq!(at(&tabs.shown, -1, false).as_deref(), Some("a"));
        assert!(!tabs.shown.arrived(3, &url("late")), "left while it was on its way");
        tab_closed(1);
        tabs.switch(1, 2);
        assert_eq!(at(&tabs.shown, 0, false).as_deref(), Some("other"));
        tabs.switch(2, 1);
        assert_eq!(at(&tabs.shown, 0, false), None, "closed");
    }
}
