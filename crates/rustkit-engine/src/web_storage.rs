//! WEB-STORAGE-ORIGIN: `localStorage` and `sessionStorage` for the whole
//! process.
//!
//! SITE-STORAGE: every area is keyed by its [`Partition`] (top-level site, origin), and
//! `localStorage` is also kept on disk when the app names a directory
//! ([`set_dir`]): an area is read from the file the first time a document asks for it, and
//! every change is written after. `sessionStorage` stays in memory, per tab.
//!
//! `localStorage` is the origin's: every document of that origin, in every
//! view and every engine (the app runs one engine per content view, some on
//! their own threads), reads and writes the same area. `sessionStorage` is
//! the origin's within one tab: a view keeps its [`Tab`] across
//! navigations, so its session areas outlive them and a reload.
//!
//! A write that changes the area queues a `storage` event for every other
//! document that has the area: for `localStorage` in every tab, for
//! `sessionStorage` in the same one (Chrome 148; the writer gets none). Each engine takes its views' events at its next script
//! turn and dispatches them ([`take_events`]).

use rustkit_storage::{LocalStore, Partition};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Chrome 148's quota per area: 10 MiB counted as UTF-16, keys and values
/// (`tools/parity_oracle/web_storage_log.mjs`: four 1 Mi-character values fit,
/// the fifth throws `QuotaExceededError`).
pub(crate) const QUOTA_BYTES: usize = 10 * 1024 * 1024;

/// What may wait for one document ([`Waiting`]): six times what its area can hold.
const MAX_WAITING_BYTES: usize = 64 * 1024 * 1024;

/// Which storage a call is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Area {
    Local,
    Session,
}

/// One area: items in insertion order (`key(n)`; Chrome's own order is its
/// hash map's) and their size in UTF-16 bytes.
#[derive(Default, Clone)]
struct Items {
    order: Vec<String>,
    values: HashMap<String, Arc<str>>,
    bytes: usize,
    /// `localStorage`: every key the file has for the area is here, so one that is not is new to the file.
    whole: bool,
    /// `localStorage`: what was taken out while the file was out of reach.
    gone: Gone,
    /// `localStorage` that is in memory only, as the file could not be read: the keys whose values the file has from
    /// this run all the same. They follow the area.
    written: HashSet<String>,
}

/// What a page took out of an area while its file was out of reach: taken out of the file once that is there.
#[derive(Default, Clone)]
struct Gone {
    /// The area was cleared: nothing the file has of it stays.
    all: bool,
    keys: HashSet<String>,
    bytes: usize,
}

impl Gone {
    /// What one key costs besides its text, so that many short ones have a bound too.
    const PER_KEY: usize = 100;

    /// Keys of up to one quota's size are kept.
    fn add(&mut self, key: &str) {
        let bytes = self.bytes + utf16_bytes(key) + Self::PER_KEY;
        if !self.all && bytes <= QUOTA_BYTES && self.keys.insert(key.to_string()) {
            self.bytes = bytes;
        }
    }
}

fn utf16_bytes(s: &str) -> usize {
    s.encode_utf16().count() * 2
}

impl Items {
    fn get(&self, key: &str) -> Option<String> {
        self.values.get(key).map(|value| value.to_string())
    }

    /// The old value, or `Err` when the area would go over quota.
    fn set(&mut self, key: &str, value: &str) -> Result<Option<Arc<str>>, ()> {
        let old = self.values.get(key).cloned();
        let before = old.as_deref().map_or(0, |v| utf16_bytes(key) + utf16_bytes(v));
        let after = utf16_bytes(key) + utf16_bytes(value);
        if after > before && self.bytes - before + after > QUOTA_BYTES {
            return Err(());
        }
        self.bytes = self.bytes - before + after;
        if old.is_none() {
            self.order.push(key.to_string());
        }
        self.values.insert(key.to_string(), value.into());
        Ok(old)
    }

    fn remove(&mut self, key: &str) -> Option<Arc<str>> {
        let old = self.values.remove(key)?;
        self.bytes -= utf16_bytes(key) + utf16_bytes(&old);
        self.order.retain(|k| k != key);
        Some(old)
    }
}

/// A `storage` event to dispatch: one for all the documents that hear it, its values the area's own.
#[derive(Debug, PartialEq)]
pub(crate) struct StorageEvent {
    pub area: Area,
    pub key: Option<String>,
    pub old_value: Option<Arc<str>>,
    pub new_value: Option<Arc<str>>,
    /// The writing document's URL.
    pub url: String,
}

impl StorageEvent {
    fn bytes(&self) -> usize {
        let value = |v: &Option<Arc<str>>| v.as_ref().map_or(0, |v| v.len());
        let key = self.key.as_ref().map_or(0, String::len);
        std::mem::size_of::<Self>() + key + value(&self.old_value) + value(&self.new_value) + self.url.len()
    }
}

/// The events a document has not taken yet, in the order of the writes. Full, it ends there: the later ones are let
/// go until these are taken. So there is no gap within them, but there is one before the next ones.
#[derive(Default)]
struct Waiting {
    events: Vec<Arc<StorageEvent>>,
    bytes: usize,
    full: bool,
}

impl Waiting {
    /// Whether `event` was the first one without room. One of any size has room when nothing else waits.
    fn push(&mut self, event: &Arc<StorageEvent>, limit: usize) -> bool {
        if self.full {
            return false;
        }
        let bytes = self.bytes + event.bytes();
        self.full = bytes > limit && !self.events.is_empty();
        if !self.full {
            self.bytes = bytes;
            self.events.push(event.clone());
        }
        self.full
    }
}

impl IntoIterator for Waiting {
    type Item = Arc<StorageEvent>;
    type IntoIter = std::vec::IntoIter<Arc<StorageEvent>>;
    fn into_iter(self) -> Self::IntoIter {
        self.events.into_iter()
    }
}

/// Who calls: the tab whose `sessionStorage` it has, and the document in that tab, by its view's key. A tab's own
/// page has the tab's key.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Caller {
    pub tab: u64,
    pub document: u64,
}

impl From<u64> for Caller {
    fn from(tab: u64) -> Self {
        Self { tab, document: tab }
    }
}

/// A live document: its partition, its tab and its undelivered events.
struct Shown {
    partition: Partition,
    tab: u64,
    events: Waiting,
    /// The log has said that `events` was full.
    told: bool,
}

#[derive(Default)]
struct Store {
    local: HashMap<Partition, Items>,
    session: HashMap<(u64, Partition), Items>,
    /// The live documents, by [`Caller::document`].
    shown: HashMap<u64, Shown>,
    /// Where `localStorage` is kept on disk; `None`: memory only.
    disk: Option<Arc<dyn Disk>>,
    /// The same store as `disk`, as the file it is (to close it when it is replaced).
    open: Option<Arc<LocalStore>>,
    /// Partitions whose area could not be read from disk: memory only for the run.
    memory_only: HashSet<Partition>,
    /// A read failed: no more reads this run.
    reads_off: bool,
    /// Why saved site data exists that this process cannot reach (the file would not open, or
    /// did not close): a clear cannot remove it, so it must not report success.
    unreachable: Option<String>,
    /// [`set_dir`] is at work: it opens or closes a file.
    replacing: bool,
    /// All site data was cleared while the file was out of reach: it is cleared before it is used.
    clear_first: bool,
    /// Held by [`in_turn`].
    turn: Arc<Mutex<()>>,
    /// Bumped by every clear of all areas: a disk read begun before it is stale.
    clear_generation: u64,
    /// The tests' [`MAX_WAITING_BYTES`].
    #[cfg(test)]
    waiting_limit: Option<usize>,
}

impl Store {
    fn waiting_limit(&self) -> usize {
        #[cfg(test)]
        if let Some(limit) = self.waiting_limit {
            return limit;
        }
        MAX_WAITING_BYTES
    }

    /// `key` was taken out of `partition`'s `localStorage` area, which `had` it or not: take it out of the file too,
    /// unless the file is known not to have it.
    fn remove_saved(&mut self, partition: &Partition, key: &str, had: bool) {
        let out_of_reach = self.replacing || self.unreachable.is_some();
        if let (Some(disk), Some(area)) = (&self.disk, self.local.get_mut(partition)) {
            if area.written.contains(key) {
                return disk.remove(partition, key);
            }
        }
        let disk = disk_for(self, Area::Local, partition);
        let Some(area) = self.local.get_mut(partition) else { return };
        match disk {
            Some(disk) if had || !area.whole || !disk.healthy() => disk.remove(partition, key),
            None if out_of_reach => area.gone.add(key),
            _ => {}
        }
    }

    /// [`Self::remove_saved`] for all of the area.
    fn clear_saved(&mut self, partition: &Partition, had: bool) {
        let out_of_reach = self.replacing || self.unreachable.is_some();
        if let (Some(disk), Some(area)) = (&self.disk, self.local.get_mut(partition)) {
            area.written.iter().for_each(|key| disk.remove(partition, key));
        }
        let disk = disk_for(self, Area::Local, partition);
        let Some(area) = self.local.get_mut(partition) else { return };
        match disk {
            Some(disk) if had || !area.whole || !disk.healthy() => {
                disk.clear(partition);
                area.whole = true;
            }
            None if out_of_reach => area.gone = Gone { all: true, ..Gone::default() },
            _ => {}
        }
    }
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn lock(shared: &Mutex<Store>) -> std::sync::MutexGuard<'_, Store> {
    shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    f(&mut lock(store()))
}

/// A view's browsing context for storage: its session areas and its
/// events. Dropping it (the view goes) drops both.
#[derive(Debug)]
pub(crate) struct Tab(u64);

impl Tab {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Tab(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn id(&self) -> u64 {
        self.0
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        let id = self.0;
        with(|s| {
            s.shown.remove(&id);
            s.session.retain(|(tab, _), _| *tab != id);
        });
    }
}

/// The app's tabs share a key space with the views' own [`Tab`]s: an app
/// tab's key has this bit set (#1839 R2: the app shows every tab in one
/// content view, so `sessionStorage` is keyed by the app's tab, which it
/// names with [`crate::Engine::set_storage_tab`]).
const APP_TAB: u64 = 1 << 63;

/// The store key of the app's tab `app_tab`.
pub(crate) fn app_tab_key(app_tab: u64) -> u64 {
    APP_TAB | app_tab
}

/// The app closed tab `app_tab`: its `sessionStorage` areas go, and it
/// hears no more events.
pub(crate) fn close_app_tab(app_tab: u64) {
    let key = app_tab_key(app_tab);
    with(|s| {
        s.shown.remove(&key);
        s.session.retain(|(tab, _), _| *tab != key);
    });
}

/// The tab no longer shows a document (another tab took its view): it
/// hears no events until it shows one again.
pub(crate) fn hide(tab: u64) {
    with(|s| {
        s.shown.remove(&tab);
    });
}

/// How many `sessionStorage` areas the store holds for the app's tab
/// `app_tab` (tests: closing a tab drops them).
pub(crate) fn session_areas_of_app_tab(app_tab: u64) -> usize {
    let key = app_tab_key(app_tab);
    with(|s| s.session.keys().filter(|(tab, _)| *tab == key).count())
}

/// The tab now shows a document of `partition`: it hears that partition's
/// events from here on, and any it had not taken are dropped.
pub(crate) fn show(tab: u64, partition: &Partition) {
    show_in(tab.into(), partition);
}

/// [`show`] for any document of a tab, its page's or a frame's.
pub(crate) fn show_in(caller: Caller, partition: &Partition) {
    with(|s| {
        s.shown.insert(caller.document, Shown { partition: partition.clone(), tab: caller.tab, events: Waiting::default(), told: false });
    });
}

/// The events queued for `document` since it last took them.
pub(crate) fn take_events(document: u64) -> impl Iterator<Item = Arc<StorageEvent>> {
    with(|s| s.shown.get_mut(&document).map(|shown| std::mem::take(&mut shown.events)).unwrap_or_default()).into_iter()
}

/// True when some event waits for `document`.
pub(crate) fn has_events(document: u64) -> bool {
    any_has_events(&[document])
}

/// True when some event waits for one of `documents`.
pub(crate) fn any_has_events(documents: &[u64]) -> bool {
    with(|s| documents.iter().any(|document| s.shown.get(document).is_some_and(|shown| !shown.events.events.is_empty())))
}

fn items<'a>(s: &'a mut Store, area: Area, tab: u64, partition: &Partition) -> &'a mut Items {
    match area {
        // Read from disk before the lock was taken (`ensure_loaded`); absent only after a clear,
        // when the file is empty too.
        Area::Local => s.local.entry(partition.clone()).or_default(),
        Area::Session => s.session.entry((tab, partition.clone())).or_default(),
    }
}

/// The disk behind `localStorage` ([`LocalStore`]; a fake in tests).
pub(crate) trait Disk: Send + Sync {
    fn load(&self, partition: &Partition) -> Result<Vec<(String, String)>, String>;
    /// `added`: the file does not have the key.
    fn set(&self, partition: &Partition, key: &str, value: &Arc<str>, added: bool);
    fn remove(&self, partition: &Partition, key: &str);
    fn clear(&self, partition: &Partition);
    /// Queues the clear now; the answer waits for the file to confirm it.
    fn begin_clear_all(&self) -> Box<dyn FnOnce() -> Result<(), String> + Send>;
    fn flush(&self, timeout: std::time::Duration) -> bool;
    /// Every write so far went well: the file has nothing that was taken out of an area.
    fn healthy(&self) -> bool;
}

impl Disk for LocalStore {
    fn load(&self, partition: &Partition) -> Result<Vec<(String, String)>, String> {
        LocalStore::load(self, partition).map_err(|e| e.to_string())
    }
    fn set(&self, partition: &Partition, key: &str, value: &Arc<str>, added: bool) {
        if added {
            self.add(partition, key, value.clone())
        } else {
            LocalStore::set(self, partition, key, value.clone())
        }
    }
    fn remove(&self, partition: &Partition, key: &str) {
        LocalStore::remove(self, partition, key)
    }
    fn clear(&self, partition: &Partition) {
        LocalStore::clear(self, partition)
    }
    fn begin_clear_all(&self) -> Box<dyn FnOnce() -> Result<(), String> + Send> {
        let pending = LocalStore::begin_clear_all(self);
        Box::new(move || pending.wait(FLUSH_TIMEOUT).map_err(|e| e.to_string()))
    }
    fn flush(&self, timeout: std::time::Duration) -> bool {
        LocalStore::flush(self, timeout)
    }
    fn healthy(&self) -> bool {
        LocalStore::healthy(self)
    }
}

/// Have `partition`'s `localStorage` area in memory, reading it from disk the first time. The
/// read runs with the store unlocked, so a slow disk holds up only the document that asked. A
/// read that fails or times out turns disk reads off for the run, and that partition (and any
/// read after) stays memory-only: nothing it does may overwrite or clear data it never saw.
/// What a file answers counts only while it is the one in use.
fn ensure_loaded(shared: &Mutex<Store>, area: Area, partition: &Partition) {
    if area != Area::Local {
        return;
    }
    loop {
        let (disk, generation) = {
            let mut s = lock(shared);
            if s.local.contains_key(partition) {
                return;
            }
            match s.disk.clone() {
                Some(disk) if !s.reads_off => (disk, s.clear_generation),
                disk => {
                    if disk.is_some() {
                        s.memory_only.insert(partition.clone());
                    }
                    s.local.insert(partition.clone(), Items::default());
                    return;
                }
            }
        };
        let read = disk.load(partition);
        let mut s = lock(shared);
        if s.local.contains_key(partition) {
            return;
        }
        let same_file = s.disk.as_ref().is_some_and(|now| Arc::ptr_eq(now, &disk));
        if !same_file && s.disk.is_some() {
            // Another file is in use by now: that one says what is saved.
            continue;
        }
        let mut loaded = Items::default();
        match read {
            // Site data was cleared while this read ran: what it found is gone from the file too.
            Ok(_) if s.clear_generation != generation => loaded.whole = same_file,
            Ok(rows) => {
                loaded.whole = same_file;
                for (key, value) in rows {
                    // Past one quota's worth (a hand-edited file, a late takeover) a row stays in the file only.
                    loaded.whole &= loaded.set(&key, &value).is_ok();
                }
            }
            Err(error) if same_file => {
                if !s.reads_off {
                    tracing::error!(%error, "site storage: a localStorage read failed; storage not yet read stays in memory this run");
                }
                s.reads_off = true;
                s.memory_only.insert(partition.clone());
            }
            // The file was closed under the read, and no other is in use yet.
            Err(_) => {}
        }
        s.local.insert(partition.clone(), loaded);
        return;
    }
}

/// Where a change to `partition`'s area goes on disk: nowhere for `sessionStorage` or a memory-only one.
fn disk_for(s: &Store, area: Area, partition: &Partition) -> Option<Arc<dyn Disk>> {
    if area == Area::Session || s.memory_only.contains(partition) {
        return None;
    }
    s.disk.clone()
}

/// Queue what `event` makes for every other document that has the area. None: nothing is made.
fn notify(s: &mut Store, area: Area, writer: Caller, partition: &Partition, event: impl FnOnce() -> StorageEvent) {
    let hears = |document: &u64, shown: &Shown| {
        *document != writer.document && shown.partition == *partition && (area == Area::Local || shown.tab == writer.tab)
    };
    if !s.shown.iter().any(|(document, shown)| hears(document, shown)) {
        return;
    }
    let event = Arc::new(event());
    let limit = s.waiting_limit();
    for (document, shown) in s.shown.iter_mut() {
        if hears(document, shown) && shown.events.push(&event, limit) && !std::mem::replace(&mut shown.told, true) {
            tracing::warn!(document, limit, "site storage: a document has too many storage events waiting; it misses the next ones");
        }
    }
}

/// One Storage operation from script. `op` is `get`, `set`, `remove`,
/// `clear`, `key`, `length` or `keys`; `Err` is a quota failure.
pub(crate) enum Answer {
    Value(Option<String>),
    Length(usize),
    Keys(Vec<String>),
    Done,
}

pub(crate) fn call(
    area: Area,
    caller: impl Into<Caller>,
    origin: &Partition,
    url: &str,
    op: &str,
    key: Option<&str>,
    value: Option<&str>,
) -> Result<Answer, ()> {
    call_in(store(), area, caller, origin, url, op, key, value)
}

#[allow(clippy::too_many_arguments)]
fn call_in(
    shared: &Mutex<Store>,
    area: Area,
    caller: impl Into<Caller>,
    origin: &Partition,
    url: &str,
    op: &str,
    key: Option<&str>,
    value: Option<&str>,
) -> Result<Answer, ()> {
    let caller = caller.into();
    let tab = caller.tab;
    ensure_loaded(shared, area, origin);
    let mut guard = lock(shared);
    let s = &mut *guard;
    let key = key.unwrap_or("");
    let answer = match op {
        "get" => Answer::Value(items(s, area, tab, origin).get(key)),
        "length" => Answer::Length(items(s, area, tab, origin).order.len()),
        "keys" => Answer::Keys(items(s, area, tab, origin).order.clone()),
        "key" => {
            let n: usize = key.parse().unwrap_or(usize::MAX);
            Answer::Value(items(s, area, tab, origin).order.get(n).cloned())
        }
        "set" => {
            let value = value.unwrap_or("");
            let area_items = items(s, area, tab, origin);
            let old = area_items.set(key, value)?;
            let added = old.is_none() && area_items.whole;
            let new = area_items.values.get(key).cloned();
            let changed = old.as_deref() != Some(value);
            let written = area_items.written.contains(key);
            let disk = disk_for(s, area, origin).or_else(|| s.disk.clone().filter(|_| written));
            if let (Some(disk), Some(new)) = (disk, &new) {
                // After a write that failed the file may lack what the area has.
                if changed || !disk.healthy() {
                    disk.set(origin, key, new, added);
                }
            }
            if changed {
                notify(s, area, caller, origin, || StorageEvent {
                    area,
                    key: Some(key.to_string()),
                    old_value: old,
                    new_value: new,
                    url: url.to_string(),
                });
            }
            Answer::Done
        }
        "remove" => {
            let old = items(s, area, tab, origin).remove(key);
            if area == Area::Local {
                s.remove_saved(origin, key, old.is_some());
            }
            if old.is_some() {
                notify(s, area, caller, origin, || StorageEvent {
                    area,
                    key: Some(key.to_string()),
                    old_value: old,
                    new_value: None,
                    url: url.to_string(),
                });
            }
            Answer::Done
        }
        "clear" => {
            let area_items = items(s, area, tab, origin);
            let had = !area_items.order.is_empty();
            *area_items = Items { whole: area_items.whole, written: std::mem::take(&mut area_items.written), ..Items::default() };
            if area == Area::Local {
                s.clear_saved(origin, had);
            }
            if had {
                notify(s, area, caller, origin, || StorageEvent {
                    area,
                    key: None,
                    old_value: None,
                    new_value: None,
                    url: url.to_string(),
                });
            }
            Answer::Done
        }
        _ => Answer::Done,
    };
    Ok(answer)
}

/// How long opening the file waits while another run holds it: a run that is quitting lets go
/// within moments, and a quick restart should not fall back to memory for that.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Open the file, waiting up to [`LOCK_WAIT`] while another run holds it.
fn open_waiting(dir: &std::path::Path) -> Result<LocalStore, rustkit_storage::StorageError> {
    let deadline = std::time::Instant::now() + LOCK_WAIT;
    loop {
        match LocalStore::open(dir) {
            Err(rustkit_storage::StorageError::Locked(_)) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            opened => return opened,
        }
    }
}

/// SITE-STORAGE: keep `localStorage` in `dir` from now on (`None`: memory only). The areas
/// already in memory are written to it, so turning persistence on mid-run keeps them, and the
/// file's items they lack are merged in, so a late takeover (another run held the file at
/// start) loses neither. Waits up to [`LOCK_WAIT`] for a run that is quitting. An error
/// (a damaged or unwritable file, or another instance holding it) leaves storage in memory for
/// this run and the file untouched; what pages take out meanwhile is taken out of the file when a
/// later call gets it. The file in use is closed first: `Err` when its writer did not stop in
/// time, and then its files must not be deleted.
pub(crate) fn set_dir(dir: Option<&std::path::Path>) -> Result<(), String> {
    set_dir_in(store(), dir)
}

fn set_dir_in(shared: &Mutex<Store>, dir: Option<&std::path::Path>) -> Result<(), String> {
    in_turn(shared, || {
        let result = replace_file(shared, dir);
        lock(shared).replacing = false;
        result
    })
}

/// Do `f`, which replaces or deletes the file or clears all of it, when no other such thing is at work.
fn in_turn<R>(shared: &Mutex<Store>, f: impl FnOnce() -> R) -> R {
    let turn = lock(shared).turn.clone();
    let _turn = turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f()
}

/// [`set_dir_in`], in its turn.
fn replace_file(shared: &Mutex<Store>, dir: Option<&std::path::Path>) -> Result<(), String> {
    if let Some(dir) = dir {
        let file = dir.join(rustkit_storage::local::FILE);
        if lock(shared).open.as_ref().is_some_and(|open| open.path() == file) {
            return Ok(());
        }
    }
    // Close the current file before opening one: the new store needs its lock.
    let old = {
        let mut s = lock(shared);
        s.disk = None;
        s.replacing = true;
        s.memory_only.clear();
        s.reads_off = false;
        s.open.take()
    };
    if let Some(old) = old {
        if !old.close(FLUSH_TIMEOUT) {
            lock(shared).unreachable = Some("the saved site data file is still being written".into());
            return Err("the localStorage writer did not stop in time".into());
        }
    }
    let Some(dir) = dir else { return Ok(()) };
    let opened = match open_waiting(dir) {
        Ok(opened) => Arc::new(opened),
        Err(error) => {
            lock(shared).unreachable = Some(match error {
                rustkit_storage::StorageError::Locked(_) => "another HiWave window is using the saved site data".into(),
                _ => "the saved site data file could not be opened".into(),
            });
            return Err(error.to_string());
        }
    };
    take_over(shared, opened.clone(), Some(opened))
}

/// Use `file` from now on. A late takeover: areas pages already use get the file's items they do
/// not have (what a page wrote or took out meanwhile wins), and the file gets theirs. `Err` when
/// it was to be cleared first and could not be: then it is not used.
fn take_over(shared: &Mutex<Store>, file: Arc<dyn Disk>, open: Option<Arc<LocalStore>>) -> Result<(), String> {
    if lock(shared).clear_first {
        if let Err(error) = file.begin_clear_all()() {
            lock(shared).unreachable = Some("the saved site data could not be cleared".into());
            return Err(error);
        }
        lock(shared).clear_first = false;
    }
    // Read outside the lock, as `ensure_loaded` does, until no area came into use meanwhile.
    let (mut saved, mut failed) = (HashMap::new(), false);
    let mut guard = loop {
        let s = lock(shared);
        let unread: Vec<Partition> = s.local.keys().filter(|partition| !saved.contains_key(*partition)).cloned().collect();
        if unread.is_empty() {
            break s;
        }
        drop(s);
        for partition in unread {
            // After one that failed no more are tried, as in `ensure_loaded`: each can take as long as a read may.
            let rows = if failed { Err("an earlier read failed".to_string()) } else { file.load(&partition) };
            failed |= rows.is_err();
            saved.insert(partition, rows);
        }
    };
    let s = &mut *guard;
    for (partition, rows) in saved {
        let Some(area) = s.local.get_mut(&partition) else { continue };
        area.written.clear();
        let gone = std::mem::take(&mut area.gone);
        if gone.all {
            file.clear(&partition);
        }
        gone.keys.iter().for_each(|key| file.remove(&partition, key));
        let rows = match rows {
            _ if gone.all => Vec::new(),
            Ok(rows) => rows,
            Err(error) => {
                tracing::error!(%error, "site storage: a localStorage read failed; that area stays in memory this run");
                area.whole = false;
                // What was taken out and then set again is the page's own: the file gets the new value.
                for key in area.order.iter().filter(|key| gone.keys.contains(*key)) {
                    file.set(&partition, key, &area.values[key], false);
                    area.written.insert(key.clone());
                }
                s.memory_only.insert(partition);
                continue;
            }
        };
        area.whole = true;
        for (key, value) in rows {
            if !gone.keys.contains(&key) {
                // Past one quota's worth memory wins, and the row stays in the file only.
                area.whole &= area.values.contains_key(&key) || area.set(&key, &value).is_ok();
            }
        }
        for key in &area.order {
            if let Some(value) = area.values.get(key) {
                file.set(&partition, key, value, false);
            }
        }
    }
    s.unreachable = None;
    s.disk = Some(file);
    s.open = open;
    Ok(())
}

/// SITE-STORAGE: delete the saved `localStorage` files in `dir` (keeping site data was turned
/// off; call after `set_dir(None)`). `Err` when they are still in use, by this process or another
/// instance: they stay, and the next start that can open them deletes them.
pub(crate) fn delete_dir_files(dir: &std::path::Path) -> Result<(), String> {
    in_turn(store(), || delete_dir_files_in(store(), dir))
}

fn delete_dir_files_in(shared: &Mutex<Store>, dir: &std::path::Path) -> Result<(), String> {
    if lock(shared).open.is_some() {
        return Err("the saved site data file is open".into());
    }
    match rustkit_storage::local::delete_files(dir) {
        Ok(()) => {
            let mut s = lock(shared);
            (s.unreachable, s.clear_first) = (None, false);
            Ok(())
        }
        Err(rustkit_storage::StorageError::Locked(_)) => {
            let why = "another HiWave window is using the saved site data";
            lock(shared).unreachable = Some(why.into());
            Err(why.into())
        }
        Err(error) => {
            lock(shared).unreachable = Some("the saved site data file could not be deleted".into());
            Err(error.to_string())
        }
    }
}

/// How long a flush, a clear and a close wait for the writer.
const FLUSH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// "Clear browsing data": every `localStorage` area, in memory and on disk. Session areas are
/// the open tabs' own and stay. No `storage` event fires, as in Chrome. `Err` when the file
/// could not be cleared: the caller must not report it cleared. While [`set_dir`] is at work it
/// waits for that, and clears the file that is in use then. A file that is out of reach is
/// cleared when a later [`set_dir`] gets it, before anything of it is used; the answer is `Err`.
pub(crate) fn clear_all_local() -> Result<(), String> {
    clear_all_in(store())
}

fn clear_all_in(shared: &Mutex<Store>) -> Result<(), String> {
    in_turn(shared, || {
        // Queued under the lock, so every read that starts after this queues behind the clear.
        let (pending, unreachable) = {
            let mut s = lock(shared);
            s.local.clear();
            s.clear_generation += 1;
            s.clear_first |= s.disk.is_none() && s.unreachable.is_some();
            (s.disk.as_ref().map(|disk| disk.begin_clear_all()), s.unreachable.clone())
        };
        match (pending, unreachable) {
            (Some(wait), _) => wait(),
            (None, Some(why)) => Err(why),
            (None, None) => Ok(()),
        }
    })
}

/// Wait for queued `localStorage` writes to reach the file (app exit). True when every one since
/// the file was opened did, or when nothing is kept on disk.
pub(crate) fn flush() -> bool {
    let disk = with(|s| s.disk.clone());
    disk.map_or(true, |disk| disk.flush(FLUSH_TIMEOUT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn what_waits_for_a_document_is_bounded_and_ends_at_the_bound() {
        let site = p("https://a.test", "https://a.test");
        let shared = Mutex::new(Store { waiting_limit: Some(4000), ..Default::default() });
        for document in [2, 3] {
            let shown = Shown { partition: site.clone(), tab: 1, events: Default::default(), told: false };
            lock(&shared).shown.insert(document, shown);
        }
        let write = |n: usize, size: usize| {
            let value = format!("{n}:{}", "x".repeat(size));
            assert!(call_in(&shared, Area::Local, 1, &site, "", "set", Some("k"), Some(&value)).is_ok());
        };
        let heard = |document: u64| -> Vec<String> {
            let mut s = lock(&shared);
            let events = std::mem::take(&mut s.shown.get_mut(&document).unwrap().events);
            events.into_iter().filter_map(|event| Some(event.new_value.as_deref()?.split(':').next()?.to_string())).collect()
        };
        (0..40).for_each(|n| write(n, 500));
        // A small one after the bound would stand out of its order.
        write(40, 1);
        {
            let s = lock(&shared);
            let waiting = |document: u64| &s.shown[&document].events.events;
            assert!(Arc::ptr_eq(&waiting(2)[0], &waiting(3)[0]), "one event for both");
            let (new, old) = (waiting(2)[0].new_value.as_ref().unwrap(), waiting(2)[1].old_value.as_ref().unwrap());
            assert!(Arc::ptr_eq(new, old), "one copy of a value");
        }
        let (one, other) = (heard(2), heard(3));
        assert!((2..=7).contains(&one.len()), "{one:?}");
        assert_eq!(one, (0..one.len()).map(|n| n.to_string()).collect::<Vec<_>>(), "the first ones, in order");
        assert_eq!(one, other);
        // Once they are taken there is room again.
        write(41, 1);
        assert_eq!(heard(2), ["41"]);
        // One event larger than the bound is heard when nothing else waits.
        write(42, 9000);
        write(43, 1);
        assert_eq!(heard(2), ["42"]);
    }

    fn p(top: &str, origin: &str) -> Partition {
        Partition { top_site: top.into(), origin: origin.into() }
    }

    #[test]
    fn one_origin_under_two_top_level_sites_has_two_local_areas() {
        let tab = Tab::new();
        let a = p("https://a-site.test", "https://w-partition.test");
        let b = p("https://b-site.test", "https://w-partition.test");
        let set = |partition: &Partition, value: &str| call(Area::Local, tab.id(), partition, "https://w-partition.test/", "set", Some("k"), Some(value));
        let get = |partition: &Partition| match call(Area::Local, tab.id(), partition, "", "get", Some("k"), None) {
            Ok(Answer::Value(v)) => v,
            _ => panic!("get"),
        };
        assert!(set(&a, "under a").is_ok());
        assert_eq!(get(&b), None, "the area under another site is empty");
        assert!(set(&b, "under b").is_ok());
        assert_eq!(get(&a).as_deref(), Some("under a"));
        assert_eq!(get(&b).as_deref(), Some("under b"));
    }

    /// A disk whose reads block until released or fail outright, and which records every change.
    #[derive(Default)]
    struct FakeDisk {
        saved: Vec<(String, String)>,
        fail_reads: bool,
        fail_clears: bool,
        /// A write has failed.
        unhealthy: AtomicBool,
        /// Held by the test while a read should block.
        gate: Mutex<()>,
        reading: AtomicBool,
        reads: AtomicU64,
        changes: Mutex<Vec<String>>,
        /// The store this disk backs, to check a clear is queued while it is locked.
        store: Mutex<std::sync::Weak<Mutex<Store>>>,
        cleared_while_locked: Mutex<Vec<bool>>,
    }

    impl Disk for FakeDisk {
        fn load(&self, _: &Partition) -> Result<Vec<(String, String)>, String> {
            self.reading.store(true, Ordering::SeqCst);
            self.reads.fetch_add(1, Ordering::SeqCst);
            drop(self.gate.lock().unwrap());
            if self.fail_reads {
                return Err("read timed out".into());
            }
            Ok(self.saved.clone())
        }
        fn set(&self, _: &Partition, key: &str, value: &Arc<str>, added: bool) {
            self.changes.lock().unwrap().push(format!("{} {key}={value}", if added { "add" } else { "set" }));
        }
        fn remove(&self, _: &Partition, key: &str) {
            self.changes.lock().unwrap().push(format!("remove {key}"));
        }
        fn clear(&self, _: &Partition) {
            self.changes.lock().unwrap().push("clear".into());
        }
        fn begin_clear_all(&self) -> Box<dyn FnOnce() -> Result<(), String> + Send> {
            self.changes.lock().unwrap().push("clear_all".into());
            if let Some(store) = self.store.lock().unwrap().upgrade() {
                let locked = matches!(store.try_lock(), Err(std::sync::TryLockError::WouldBlock));
                self.cleared_while_locked.lock().unwrap().push(locked);
            }
            let fail = self.fail_clears;
            Box::new(move || if fail { Err("disk full".into()) } else { Ok(()) })
        }
        fn flush(&self, _: std::time::Duration) -> bool {
            true
        }
        fn healthy(&self) -> bool {
            !self.unhealthy.load(Ordering::SeqCst)
        }
    }

    fn until(ready: impl Fn() -> bool) {
        while !ready() {
            std::thread::yield_now();
        }
    }

    fn store_on(disk: Arc<FakeDisk>) -> Arc<Mutex<Store>> {
        let shared = Arc::new(Mutex::new(Store { disk: Some(disk.clone()), ..Default::default() }));
        *disk.store.lock().unwrap() = Arc::downgrade(&shared);
        shared
    }

    fn op(shared: &Mutex<Store>, area: Area, partition: &Partition, op: &str, key: Option<&str>, value: Option<&str>) -> Answer {
        call_in(shared, area, 1, partition, "", op, key, value).ok().expect("not over quota")
    }

    #[test]
    fn a_slow_disk_read_does_not_hold_up_other_storage_calls() {
        let disk = Arc::new(FakeDisk { saved: vec![("k".into(), "v".into())], ..Default::default() });
        let shared = store_on(disk.clone());
        let held = disk.gate.lock().unwrap();
        let slow = {
            let shared = shared.clone();
            std::thread::spawn(move || match op(&shared, Area::Local, &p("https://slow.test", "https://slow.test"), "get", Some("k"), None) {
                Answer::Value(v) => v,
                _ => None,
            })
        };
        while !disk.reading.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        // Another document's sessionStorage, and a localStorage area already in memory, answer
        // while the read is stuck.
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let other = p("https://fast.test", "https://fast.test");
                op(&shared, Area::Session, &other, "set", Some("a"), Some("1"));
                shared.lock().unwrap().local.insert(other.clone(), Items::default());
                op(&shared, Area::Local, &other, "set", Some("a"), Some("1"));
                let _ = done_tx.send(());
            });
        }
        assert!(
            done_rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok(),
            "a storage call waited for another partition's disk read"
        );
        drop(held);
        assert_eq!(slow.join().unwrap().as_deref(), Some("v"));
    }

    #[test]
    fn a_partition_whose_read_failed_never_writes_or_clears_the_disk() {
        let disk = Arc::new(FakeDisk { saved: vec![("token".into(), "saved".into())], fail_reads: true, ..Default::default() });
        let shared = store_on(disk.clone());
        let page = p("https://a.test", "https://a.test");
        assert!(matches!(op(&shared, Area::Local, &page, "get", Some("token"), None), Answer::Value(None)));
        op(&shared, Area::Local, &page, "set", Some("token"), Some("default"));
        op(&shared, Area::Local, &page, "remove", Some("token"), None);
        op(&shared, Area::Local, &page, "set", Some("x"), Some("1"));
        op(&shared, Area::Local, &page, "clear", None, None);
        // After a failed read, no partition is read again this run, and none of them write.
        let later = p("https://b.test", "https://b.test");
        op(&shared, Area::Local, &later, "set", Some("y"), Some("2"));
        op(&shared, Area::Local, &later, "clear", None, None);
        assert!(disk.changes.lock().unwrap().is_empty(), "saved data it never saw was overwritten: {:?}", disk.changes.lock().unwrap());
        assert!(matches!(op(&shared, Area::Local, &page, "get", Some("x"), None), Answer::Value(None)), "memory still works");
    }

    /// What the disk hears when a page sets `keys` in turn and takes each back.
    fn heard(disk: &FakeDisk, shared: &Mutex<Store>, page: &Partition, keys: &[&str]) -> Vec<String> {
        for key in keys {
            op(shared, Area::Local, page, "set", Some(key), Some("1"));
            op(shared, Area::Local, page, "remove", Some(key), None);
        }
        std::mem::take(&mut *disk.changes.lock().unwrap())
    }

    /// A key is called new to the file only when everything the file has of the area is in memory.
    #[test]
    fn a_key_is_new_to_the_file_only_in_an_area_read_whole() {
        let page = p("https://a.test", "https://a.test");
        let saved = |rows: &[(&str, usize)]| -> Vec<(String, String)> { rows.iter().map(|(key, size)| (key.to_string(), "x".repeat(*size))).collect() };
        let disk = Arc::new(FakeDisk { saved: saved(&[("k", 1)]), ..Default::default() });
        let shared = store_on(disk.clone());
        assert_eq!(heard(&disk, &shared, &page, &["k", "n"]), ["set k=1", "remove k", "add n=1", "remove n"]);
        op(&shared, Area::Local, &page, "set", Some("m"), Some("1"));
        op(&shared, Area::Local, &page, "clear", None, None);
        assert_eq!(heard(&disk, &shared, &page, &["n"]), ["add m=1", "clear", "add n=1", "remove n"]);

        // A row past the quota stays in the file only.
        let disk = Arc::new(FakeDisk { saved: saved(&[("k", 1), ("big", QUOTA_BYTES / 2)]), ..Default::default() });
        assert_eq!(heard(&disk, &store_on(disk.clone()), &page, &["big"]), ["set big=1", "remove big"]);

        // An area that was there before the file was.
        let shared = Mutex::new(Store::default());
        op(&shared, Area::Local, &page, "length", None, None);
        let disk = Arc::new(FakeDisk { saved: saved(&[("k", 1)]), ..Default::default() });
        lock(&shared).disk = Some(disk.clone());
        assert_eq!(heard(&disk, &shared, &page, &["k"]), ["set k=1", "remove k"]);
    }

    /// What an area does not know of its file is taken out of it too.
    #[test]
    fn a_key_that_only_the_file_has_goes_when_it_is_removed_or_all_is_cleared() {
        let page = p("https://a.test", "https://a.test");
        let disk = Arc::new(FakeDisk { saved: vec![("k".into(), "1".into()), ("big".into(), "x".repeat(QUOTA_BYTES / 2))], ..Default::default() });
        let shared = store_on(disk.clone());
        let told = |does: &str, key: Option<&str>| {
            op(&shared, Area::Local, &page, does, key, None);
            std::mem::take(&mut *disk.changes.lock().unwrap())
        };
        assert_eq!(get_in(&shared, &page, "big"), None, "no room");
        assert_eq!(told("remove", Some("big")), ["remove big"]);
        assert_eq!(told("remove", Some("k")), ["remove k"]);
        assert_eq!(told("clear", None), ["clear"], "the area is empty, the file may not be");
        // From here on all that the file has is known, until a write fails.
        assert!(told("clear", None).is_empty() && told("remove", Some("big")).is_empty());
        disk.unhealthy.store(true, Ordering::SeqCst);
        assert_eq!(told("remove", Some("big")), ["remove big"]);
        assert_eq!(told("clear", None), ["clear"]);
        for _ in 0..2 {
            set_in(&shared, &page, "k", "1");
            assert_eq!(std::mem::take(&mut *disk.changes.lock().unwrap()).len(), 1, "the same value again is written too");
        }
        op(&shared, Area::Session, &page, "remove", Some("big"), None);
        assert!(told("length", None).is_empty());
    }

    /// A read that fails because its file was replaced says nothing about the new one.
    #[test]
    fn a_read_of_a_file_that_was_replaced_is_made_again_from_the_new_one() {
        let page = p("https://a.test", "https://a.test");
        let old = Arc::new(FakeDisk { fail_reads: true, ..Default::default() });
        let shared = store_on(old.clone());
        let held = old.gate.lock().unwrap();
        let reader = {
            let (shared, page) = (shared.clone(), page.clone());
            std::thread::spawn(move || get_in(&shared, &page, "k"))
        };
        until(|| old.reading.load(Ordering::SeqCst));
        let new = Arc::new(FakeDisk { saved: vec![("k".into(), "saved".into())], ..Default::default() });
        lock(&shared).disk = Some(new.clone());
        drop(held);
        assert_eq!(reader.join().unwrap().as_deref(), Some("saved"));
        let other = p("https://b.test", "https://b.test");
        assert_eq!(get_in(&shared, &other, "k").as_deref(), Some("saved"), "reads go on");
        set_in(&shared, &page, "k", "new");
        assert_eq!(*new.changes.lock().unwrap(), ["set k=new"]);
    }

    /// An area that comes into use while a file is taken over gets the file's items as well.
    #[test]
    fn a_takeover_merges_the_areas_that_come_into_use_meanwhile() {
        let file = Arc::new(FakeDisk { saved: vec![("k".into(), "saved".into()), ("l".into(), "saved".into())], ..Default::default() });
        let shared = Arc::new(Mutex::new(Store { replacing: true, ..Default::default() }));
        let (first, late) = (p("https://a.test", "https://a.test"), p("https://b.test", "https://b.test"));
        set_in(&shared, &first, "m", "1");
        let held = file.gate.lock().unwrap();
        let taker = {
            let (shared, file) = (shared.clone(), file.clone());
            std::thread::spawn(move || take_over(&shared, file, None).unwrap())
        };
        until(|| file.reading.load(Ordering::SeqCst));
        set_in(&shared, &late, "m", "1");
        op(&shared, Area::Local, &late, "remove", Some("l"), None);
        op(&shared, Area::Local, &first, "remove", Some("l"), None);
        drop(held);
        taker.join().unwrap();
        for site in [&first, &late] {
            assert_eq!(["k", "l", "m"].map(|key| get_in(&shared, site, key)), [Some("saved".into()), None, Some("1".into())]);
        }
    }

    #[test]
    fn a_failed_clear_of_all_site_data_is_reported() {
        let disk = Arc::new(FakeDisk { fail_clears: true, ..Default::default() });
        let result = clear_all_in(&store_on(disk.clone()));
        assert!(result.is_err(), "the clear failed on disk, so it must not be reported as done");
        assert_eq!(*disk.changes.lock().unwrap(), ["clear_all"]);
    }

    /// A throwaway profile directory, never a real one, removed when dropped.
    struct TempProfile(std::path::PathBuf);

    impl TempProfile {
        fn new(name: &str) -> TempProfile {
            TempProfile(std::env::temp_dir().join(format!("rk-ws-{name}-{}-{}", std::process::id(), Tab::new().id())))
        }
    }

    impl Drop for TempProfile {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn get_in(shared: &Mutex<Store>, partition: &Partition, key: &str) -> Option<String> {
        match call_in(shared, Area::Local, Tab::new().id(), partition, "", "get", Some(key), None) {
            Ok(Answer::Value(v)) => v,
            _ => panic!("get failed"),
        }
    }

    fn set_in(shared: &Mutex<Store>, partition: &Partition, key: &str, value: &str) {
        assert!(call_in(shared, Area::Local, Tab::new().id(), partition, "https://q-restart.test/", "set", Some(key), Some(value)).is_ok());
    }

    /// Quit and reopen at once: the new run starts while the last one is still closing its file.
    #[test]
    fn a_quick_restart_waits_for_the_file_the_last_run_is_closing() {
        let dir = TempProfile::new("quick");
        let site = p("https://q-restart.test", "https://q-restart.test");
        let first = Arc::new(Mutex::new(Store::default()));
        set_dir_in(&first, Some(&dir.0)).unwrap();
        set_in(&first, &site, "k", "saved");
        let quitting = first.clone();
        let closer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            set_dir_in(&quitting, None).unwrap();
        });
        let second = Mutex::new(Store::default());
        let opened = set_dir_in(&second, Some(&dir.0));
        closer.join().unwrap();
        assert!(opened.is_ok(), "the new run fell back to memory: {opened:?}");
        assert_eq!(get_in(&second, &site, "k").as_deref(), Some("saved"));
    }

    /// The last run held the file past the wait: this run starts in memory, and when it takes the
    /// file over later, what pages wrote meanwhile and what the file holds both stay.
    #[test]
    fn a_late_takeover_merges_the_file_with_what_pages_wrote_meanwhile() {
        let dir = TempProfile::new("late");
        let site = p("https://q-restart.test", "https://q-restart.test");
        let first = Mutex::new(Store::default());
        set_dir_in(&first, Some(&dir.0)).unwrap();
        set_in(&first, &site, "k", "saved");
        let second = Mutex::new(Store::default());
        assert!(set_dir_in(&second, Some(&dir.0)).is_err(), "the first run still has the file");
        set_in(&second, &site, "late", "meanwhile");
        set_dir_in(&first, None).unwrap();
        set_dir_in(&second, Some(&dir.0)).expect("taken over once free");
        assert_eq!(get_in(&second, &site, "k").as_deref(), Some("saved"), "the file's items were not merged in");
        assert_eq!(get_in(&second, &site, "late").as_deref(), Some("meanwhile"));
        set_dir_in(&second, None).unwrap();
        let third = Mutex::new(Store::default());
        set_dir_in(&third, Some(&dir.0)).unwrap();
        assert_eq!(get_in(&third, &site, "k").as_deref(), Some("saved"));
        assert_eq!(get_in(&third, &site, "late").as_deref(), Some("meanwhile"), "the takeover did not save what pages wrote");
    }

    /// Taken over late, the file can hold more than one quota: a row memory has no room for goes when its key does.
    #[test]
    fn a_key_removed_after_a_late_takeover_stays_removed() {
        let dir = TempProfile::new("full");
        let site = p("https://q-restart.test", "https://q-restart.test");
        let large = "x".repeat(QUOTA_BYTES / 2 - 100);
        let first = Mutex::new(Store::default());
        set_dir_in(&first, Some(&dir.0)).unwrap();
        (0..50).for_each(|n| set_in(&first, &site, &format!("k{n}"), &large[..large.len() / 51]));
        let second = Mutex::new(Store::default());
        assert!(set_dir_in(&second, Some(&dir.0)).is_err(), "the first run still has the file");
        set_in(&second, &site, "large", &large);
        written(&first);
        set_dir_in(&first, None).unwrap();
        set_dir_in(&second, Some(&dir.0)).expect("taken over once free");
        for n in 0..50 {
            let key = format!("k{n}");
            assert_eq!(get_in(&second, &site, &key), None, "no room");
            op(&second, Area::Local, &site, "set", Some(&key), Some(""));
            op(&second, Area::Local, &site, "remove", Some(&key), None);
        }
        written(&second);
        set_dir_in(&second, None).unwrap();
        assert_eq!(keys_in(&dir, &site), ["large"]);
    }

    /// Wait for the file without the short limit of a close: these tests write megabytes.
    fn written(shared: &Mutex<Store>) {
        let disk = lock(shared).disk.clone().unwrap();
        assert!(disk.flush(std::time::Duration::from_secs(120)));
    }

    /// The keys the closed file has.
    fn keys_in(dir: &TempProfile, site: &Partition) -> Vec<String> {
        LocalStore::open(&dir.0).unwrap().load(site).unwrap().into_iter().map(|(key, _)| key).collect()
    }

    /// The same for a key that was never in memory, and for all of them.
    #[test]
    fn what_a_full_area_has_no_room_for_goes_from_the_file_too() {
        let dir = TempProfile::new("unfit");
        let site = p("https://q-restart.test", "https://q-restart.test");
        let half = "x".repeat(QUOTA_BYTES / 4);
        let first = Mutex::new(Store::default());
        set_dir_in(&first, Some(&dir.0)).unwrap();
        ["a", "b", "c"].iter().for_each(|key| set_in(&first, &site, key, if *key == "a" { &half } else { "1" }));
        let second = Mutex::new(Store::default());
        assert!(set_dir_in(&second, Some(&dir.0)).is_err(), "the first run still has the file");
        set_in(&second, &site, "large", &half[..half.len() - 20]);
        set_in(&second, &site, "more", &half[..half.len() - 20]);
        written(&first);
        set_dir_in(&first, None).unwrap();
        set_dir_in(&second, Some(&dir.0)).expect("taken over once free");
        assert_eq!(get_in(&second, &site, "a"), None, "no room");
        op(&second, Area::Local, &site, "remove", Some("a"), None);
        written(&second);
        set_dir_in(&second, None).unwrap();
        assert_eq!(keys_in(&dir, &site), ["b", "c", "large", "more"]);
    }

    /// What pages take out while another run has the file is taken out of it at the takeover.
    #[test]
    fn what_was_removed_while_the_file_was_out_of_reach_stays_removed() {
        let dir = TempProfile::new("gone");
        let sites = ["a", "b", "c"].map(|name| p(&format!("https://{name}.test"), &format!("https://{name}.test")));
        let first = Mutex::new(Store::default());
        set_dir_in(&first, Some(&dir.0)).unwrap();
        for site in &sites {
            ["k", "l", "m"].iter().for_each(|key| set_in(&first, site, key, "saved"));
        }
        let second = Mutex::new(Store::default());
        assert!(set_dir_in(&second, Some(&dir.0)).is_err(), "the first run still has the file");
        op(&second, Area::Local, &sites[0], "remove", Some("k"), None);
        op(&second, Area::Local, &sites[0], "remove", Some("l"), None);
        set_in(&second, &sites[0], "l", "new");
        op(&second, Area::Local, &sites[1], "clear", None, None);
        op(&second, Area::Local, &sites[2], "length", None, None);
        set_dir_in(&first, None).unwrap();
        set_dir_in(&second, Some(&dir.0)).expect("taken over once free");
        assert_eq!(get_in(&second, &sites[0], "k"), None);
        assert_eq!(get_in(&second, &sites[0], "l").as_deref(), Some("new"));
        assert_eq!(get_in(&second, &sites[1], "k"), None);
        set_dir_in(&second, None).unwrap();
        assert_eq!(sites.each_ref().map(|site| keys_in(&dir, site).join(" ")), ["m l", "", "k l m"]);
    }

    /// A clear of all site data that could not reach the file says so, and is done before the file is used.
    #[test]
    fn a_clear_of_all_site_data_out_of_reach_is_done_at_the_takeover() {
        let dir = TempProfile::new("clear-later");
        let [used, unused] = ["a", "b"].map(|name| p(&format!("https://{name}.test"), &format!("https://{name}.test")));
        let first = Mutex::new(Store::default());
        set_dir_in(&first, Some(&dir.0)).unwrap();
        [&used, &unused].iter().for_each(|site| set_in(&first, site, "k", "saved"));
        let second = Mutex::new(Store::default());
        assert!(set_dir_in(&second, Some(&dir.0)).is_err(), "the first run still has the file");
        assert!(clear_all_in(&second).is_err(), "not cleared yet");
        set_in(&second, &used, "l", "after the clear");
        set_dir_in(&first, None).unwrap();
        set_dir_in(&second, Some(&dir.0)).expect("taken over once free");
        assert_eq!((get_in(&second, &used, "k"), get_in(&second, &unused, "k")), (None, None));
        set_dir_in(&second, None).unwrap();
        assert_eq!((keys_in(&dir, &used), keys_in(&dir, &unused)), (vec!["l".to_string()], vec![]));

        // A file that cannot be cleared is not used.
        let refuses = Arc::new(FakeDisk { fail_clears: true, ..Default::default() });
        let shared = Mutex::new(Store { clear_first: true, ..Default::default() });
        assert!(take_over(&shared, refuses, None).is_err() && lock(&shared).disk.is_none());
        assert!(clear_all_in(&shared).is_err() && lock(&shared).clear_first);
    }

    /// What was taken out reaches a file whose areas cannot be read, and nothing else does.
    #[test]
    fn what_was_removed_reaches_a_file_that_cannot_be_read() {
        let sites = ["a", "b"].map(|name| p(&format!("https://{name}.test"), &format!("https://{name}.test")));
        let shared = Mutex::new(Store { replacing: true, ..Default::default() });
        set_in(&shared, &sites[0], "l", "1");
        op(&shared, Area::Local, &sites[0], "remove", Some("k"), None);
        set_in(&shared, &sites[0], "k", "new");
        let file = Arc::new(FakeDisk { fail_reads: true, ..Default::default() });
        take_over(&shared, file.clone(), None).unwrap();
        assert_eq!(*file.changes.lock().unwrap(), ["remove k", "set k=new"], "and not `l`, which the file may have too");
        // That key goes on following the area, and only that one.
        let told = |does: &str, key: Option<&str>, value: Option<&str>| {
            file.changes.lock().unwrap().clear();
            op(&shared, Area::Local, &sites[0], does, key, value);
            file.changes.lock().unwrap().clone()
        };
        assert_eq!(told("set", Some("k"), Some("newer")), ["set k=newer"]);
        assert_eq!(told("set", Some("l"), Some("2")), [""; 0]);
        assert_eq!(told("remove", Some("l"), None), [""; 0]);
        assert_eq!(told("remove", Some("k"), None), ["remove k"]);
        assert_eq!(told("set", Some("k"), Some("3")), ["set k=3"]);
        assert_eq!(told("clear", None, None), ["remove k"]);
        assert_eq!(told("set", Some("k"), Some("4")), ["set k=4"]);

        let shared = Mutex::new(Store { replacing: true, ..Default::default() });
        op(&shared, Area::Local, &sites[1], "clear", None, None);
        set_in(&shared, &sites[1], "l", "1");
        let file = Arc::new(FakeDisk { fail_reads: true, ..Default::default() });
        take_over(&shared, file.clone(), None).unwrap();
        assert_eq!(*file.changes.lock().unwrap(), ["clear", "set l=1"], "a cleared area needs no reading");
    }

    /// A disk that does not answer costs a takeover one read, not one for each area.
    #[test]
    fn a_takeover_gives_up_reading_after_one_failure() {
        let shared = Mutex::new(Store { replacing: true, ..Default::default() });
        for n in 0..5 {
            op(&shared, Area::Local, &p(&format!("https://{n}.test"), "https://x.test"), "length", None, None);
        }
        let file = Arc::new(FakeDisk { fail_reads: true, ..Default::default() });
        take_over(&shared, file.clone(), None).unwrap();
        assert_eq!((file.reads.load(Ordering::SeqCst), lock(&shared).memory_only.len()), (1, 5));
    }

    /// A key taken out while the file is being closed is taken out of it when it is opened again.
    #[test]
    fn what_is_removed_during_a_close_stays_removed() {
        let dir = TempProfile::new("closing");
        let site = p("https://q-restart.test", "https://q-restart.test");
        let shared = Mutex::new(Store::default());
        set_dir_in(&shared, Some(&dir.0)).unwrap();
        ["k", "l"].iter().for_each(|key| set_in(&shared, &site, key, "saved"));
        // Without the end of `set_dir_in`: as it is while the file closes.
        replace_file(&shared, None).unwrap();
        op(&shared, Area::Local, &site, "remove", Some("k"), None);
        set_dir_in(&shared, None).unwrap();
        set_dir_in(&shared, Some(&dir.0)).unwrap();
        assert_eq!(get_in(&shared, &site, "k"), None);
        set_dir_in(&shared, None).unwrap();
        assert_eq!(keys_in(&dir, &site), ["l"]);
    }

    /// "Clear browsing data" while the file is being taken over clears that file, and its answer waits for it.
    #[test]
    fn a_clear_of_all_site_data_during_a_takeover_clears_the_file() {
        let dir = TempProfile::new("clear-takeover");
        let site = p("https://q-restart.test", "https://q-restart.test");
        let first = Mutex::new(Store::default());
        set_dir_in(&first, Some(&dir.0)).unwrap();
        set_in(&first, &site, "k", "saved");
        // A takeover begins with reads allowed again: that shows that it has begun.
        let second = Arc::new(Mutex::new(Store { reads_off: true, ..Default::default() }));
        op(&second, Area::Local, &site, "length", None, None);
        let taker = {
            let (second, dir) = (second.clone(), dir.0.clone());
            std::thread::spawn(move || set_dir_in(&second, Some(&dir)))
        };
        until(|| !lock(&second).reads_off);
        let clearer = {
            let second = second.clone();
            std::thread::spawn(move || clear_all_in(&second))
        };
        // The store, the taker and the clearer, which waits for its turn.
        until(|| Arc::strong_count(&lock(&second).turn) == 3);
        set_dir_in(&first, None).unwrap();
        taker.join().unwrap().expect("taken over within the wait");
        clearer.join().unwrap().expect("cleared");
        assert_eq!(get_in(&second, &site, "k"), None);
        set_dir_in(&second, None).unwrap();
        assert!(keys_in(&dir, &site).is_empty());
    }

    #[test]
    fn clearing_while_another_instance_holds_the_file_is_reported_with_the_reason() {
        // A throwaway profile directory, never a real one.
        let dir = std::env::temp_dir().join(format!("rk-ws-locked-{}-{}", std::process::id(), Tab::new().id()));
        struct Gone(std::path::PathBuf);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Gone(dir);
        let first = LocalStore::open(&dir.0).unwrap();
        let second = Mutex::new(Store::default());
        assert!(set_dir_in(&second, Some(&dir.0)).is_err(), "the first instance holds the file");
        let error = clear_all_in(&second).err().expect("the saved data is still on disk");
        assert!(error.contains("another HiWave window"), "{error}");
        // Turning the setting off here must not delete the first instance's files either.
        set_dir_in(&second, None).unwrap();
        assert!(delete_dir_files_in(&second, &dir.0).is_err());
        assert!(dir.0.join(rustkit_storage::local::FILE).exists());
        assert!(clear_all_in(&second).is_err(), "still unreachable, still not cleared");
        drop(first);
        delete_dir_files_in(&second, &dir.0).expect("deleted once free");
        assert!(clear_all_in(&second).is_ok(), "nothing left on disk");
    }

    #[test]
    fn a_read_begun_before_a_clear_of_all_site_data_does_not_bring_values_back() {
        let disk = Arc::new(FakeDisk { saved: vec![("token".into(), "old".into())], ..Default::default() });
        let shared = store_on(disk.clone());
        let held = disk.gate.lock().unwrap();
        let page = p("https://a.test", "https://a.test");
        let reader = {
            let shared = shared.clone();
            let page = page.clone();
            std::thread::spawn(move || match op(&shared, Area::Local, &page, "get", Some("token"), None) {
                Answer::Value(v) => v,
                _ => None,
            })
        };
        while !disk.reading.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        clear_all_in(&shared).unwrap();
        drop(held);
        assert_eq!(reader.join().unwrap(), None, "the in-flight read saw the cleared value");
        assert!(matches!(op(&shared, Area::Local, &page, "get", Some("token"), None), Answer::Value(None)));
    }

    /// R2 6449632789: the clear is queued before the store is unlocked, so no read can start in
    /// between and be answered with the rows the clear removes.
    #[test]
    fn the_clear_of_all_site_data_is_queued_while_the_store_is_locked() {
        let disk = Arc::new(FakeDisk::default());
        let shared = store_on(disk.clone());
        clear_all_in(&shared).unwrap();
        assert_eq!(*disk.cleared_while_locked.lock().unwrap(), [true]);
    }
}

