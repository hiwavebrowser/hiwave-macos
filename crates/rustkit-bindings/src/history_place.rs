//! The tab's history as one document sees it. The embedder keeps the history
//! (it outlives documents); the document is told its place in it
//! ([`crate::DomBindings::set_history_place`]) and says what it changes
//! ([`crate::DomBindings::take_history_changes`]). See `web_history.js`.

use serde::Serialize;

/// Where the document goes in the tab's history.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct HistoryPlace {
    /// Entries before the document's own, and after them.
    pub before: usize,
    pub after: usize,
    /// The entry shown again, with those around it that were the same
    /// document's; empty for a new entry.
    pub entries: Vec<HistoryEntry>,
    /// Which of `entries` is shown.
    pub at: usize,
}

impl HistoryPlace {
    /// The place for the document at `url`. A page that answers from another
    /// address than its entry's (a redirect) is another document: it gets
    /// none of the entry's state, and the entries around it are not its own.
    pub fn for_document(self, url: &url::Url) -> Self {
        if self.entries.is_empty() || self.entries.get(self.at).is_some_and(|e| same_page(&e.url, url)) {
            return self;
        }
        Self { before: self.before + self.at, after: self.after + self.entries.len() - self.at - 1, ..Default::default() }
    }
}

/// Whether both are the same address, up to the fragment.
pub fn same_page(entry: &str, url: &url::Url) -> bool {
    entry.split('#').next() == url.as_str().split('#').next()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistoryEntry {
    pub url: String,
    /// `history.state` as text (`freeze` in `web_history.js`), if not null.
    pub state: Option<String>,
}

/// What a page did to the tab's history, or asks of it.
#[derive(Debug, Clone, PartialEq)]
pub enum HistoryChange {
    /// `pushState`, or a fragment followed: a new entry after this one.
    Push(HistoryEntry),
    /// `replaceState`.
    Replace(HistoryEntry),
    /// The document went to another of its own entries.
    Moved(i32),
    /// `history.go()` to another document's entry. Nothing has moved yet.
    Step(i32),
}
