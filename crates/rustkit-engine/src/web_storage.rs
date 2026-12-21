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
//! A `localStorage` write that changes the area queues a `storage` event
//! for every other tab showing a document of that origin (Chrome 148; the
//! writer gets none). Each engine takes its views' events at its next script
//! turn and dispatches them ([`take_events`]).

use rustkit_storage::{LocalStore, Partition};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Chrome 148's quota per area: 10 MiB counted as UTF-16, keys and values
/// (`tools/parity_oracle/web_storage_log.mjs`: four 1 Mi-character values fit,
/// the fifth throws `QuotaExceededError`).
pub(crate) const QUOTA_BYTES: usize = 10 * 1024 * 1024;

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
    values: HashMap<String, String>,
    bytes: usize,
}

fn utf16_bytes(s: &str) -> usize {
    s.encode_utf16().count() * 2
}

impl Items {
    fn get(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    /// The old value, or `Err` when the area would go over quota.
    fn set(&mut self, key: &str, value: &str) -> Result<Option<String>, ()> {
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
        self.values.insert(key.to_string(), value.to_string());
        Ok(old)
    }

    fn remove(&mut self, key: &str) -> Option<String> {
        let old = self.values.remove(key)?;
        self.bytes -= utf16_bytes(key) + utf16_bytes(&old);
        self.order.retain(|k| k != key);
        Some(old)
    }
}

/// A `storage` event for one tab to dispatch.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StorageEvent {
    pub key: Option<String>,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    /// The writing document's URL.
    pub url: String,
}

#[derive(Default)]
struct Store {
    local: HashMap<Partition, Items>,
    session: HashMap<(u64, Partition), Items>,
    /// Each live tab's current document partition and its undelivered events.
    tabs: HashMap<u64, (Partition, Vec<StorageEvent>)>,
    /// Where `localStorage` is kept on disk; `None`: memory only.
    disk: Option<Arc<LocalStore>>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut guard)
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
            s.tabs.remove(&id);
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
        s.tabs.remove(&key);
        s.session.retain(|(tab, _), _| *tab != key);
    });
}

/// The tab no longer shows a document (another tab took its view): it
/// hears no events until it shows one again.
pub(crate) fn hide(tab: u64) {
    with(|s| {
        s.tabs.remove(&tab);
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
    with(|s| {
        s.tabs.insert(tab, (partition.clone(), Vec::new()));
    });
}

/// The events queued for `tab` since it last took them.
pub(crate) fn take_events(tab: u64) -> Vec<StorageEvent> {
    with(|s| s.tabs.get_mut(&tab).map(|(_, queue)| std::mem::take(queue)).unwrap_or_default())
}

/// True when some event waits for `tab`.
pub(crate) fn has_events(tab: u64) -> bool {
    with(|s| s.tabs.get(&tab).is_some_and(|(_, queue)| !queue.is_empty()))
}

fn items<'a>(s: &'a mut Store, area: Area, tab: u64, partition: &Partition) -> &'a mut Items {
    match area {
        Area::Local => {
            if !s.local.contains_key(partition) {
                let loaded = load(s.disk.as_deref(), partition);
                s.local.insert(partition.clone(), loaded);
            }
            s.local.entry(partition.clone()).or_default()
        }
        Area::Session => s.session.entry((tab, partition.clone())).or_default(),
    }
}

/// A `localStorage` area as the file has it. A file that cannot be read gives an empty area for
/// this run (logged); the file itself is left alone.
fn load(disk: Option<&LocalStore>, partition: &Partition) -> Items {
    let mut area = Items::default();
    let Some(disk) = disk else { return area };
    match disk.load(partition) {
        Ok(rows) => {
            for (key, value) in rows {
                // The file holds no more than one quota's worth; a hand-edited one is cut there.
                let _ = area.set(&key, &value);
            }
        }
        Err(error) => tracing::error!(%error, "site storage: a localStorage area could not be read; it starts empty this run"),
    }
    area
}

fn notify(s: &mut Store, writer: u64, partition: &Partition, event: StorageEvent) {
    for (tab, (shown, queue)) in s.tabs.iter_mut() {
        if *tab != writer && shown == partition {
            queue.push(event.clone());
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
    tab: u64,
    origin: &Partition,
    url: &str,
    op: &str,
    key: Option<&str>,
    value: Option<&str>,
) -> Result<Answer, ()> {
    with(|s| {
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
                let old = items(s, area, tab, origin).set(key, value)?;
                if area == Area::Local && old.as_deref() != Some(value) {
                    if let Some(disk) = &s.disk {
                        disk.set(origin, key, value);
                    }
                    let event = StorageEvent {
                        key: Some(key.to_string()),
                        old_value: old,
                        new_value: Some(value.to_string()),
                        url: url.to_string(),
                    };
                    notify(s, tab, origin, event);
                }
                Answer::Done
            }
            "remove" => {
                let old = items(s, area, tab, origin).remove(key);
                if area == Area::Local && old.is_some() {
                    if let Some(disk) = &s.disk {
                        disk.remove(origin, key);
                    }
                    let event = StorageEvent { key: Some(key.to_string()), old_value: old, new_value: None, url: url.to_string() };
                    notify(s, tab, origin, event);
                }
                Answer::Done
            }
            "clear" => {
                let area_items = items(s, area, tab, origin);
                let had = !area_items.order.is_empty();
                *area_items = Items::default();
                if area == Area::Local && had {
                    if let Some(disk) = &s.disk {
                        disk.clear(origin);
                    }
                    let event = StorageEvent { key: None, old_value: None, new_value: None, url: url.to_string() };
                    notify(s, tab, origin, event);
                }
                Answer::Done
            }
            _ => Answer::Done,
        };
        Ok(answer)
    })
}

/// SITE-STORAGE: keep `localStorage` in `dir` from now on (`None`: memory only). The areas
/// already in memory are written to it, so turning persistence on mid-run keeps them. An error
/// (a damaged or unwritable file) leaves storage in memory for this run and the file untouched.
pub(crate) fn set_dir(dir: Option<&std::path::Path>) -> Result<(), String> {
    let disk = match dir {
        Some(dir) => Some(Arc::new(LocalStore::open(dir).map_err(|e| e.to_string())?)),
        None => None,
    };
    let old = with(|s| {
        if let Some(disk) = &disk {
            for (partition, area) in &s.local {
                for key in &area.order {
                    if let Some(value) = area.values.get(key) {
                        disk.set(partition, key, value);
                    }
                }
            }
        }
        std::mem::replace(&mut s.disk, disk)
    });
    if let Some(old) = old {
        old.flush(FLUSH_TIMEOUT);
    }
    Ok(())
}

/// How long [`flush`] and a store swap wait for the writer.
const FLUSH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// "Clear browsing data": every `localStorage` area, in memory and on disk. Session areas are
/// the open tabs' own and stay. No `storage` event fires, as in Chrome.
pub(crate) fn clear_all_local() {
    with(|s| {
        s.local.clear();
        if let Some(disk) = &s.disk {
            disk.clear_all();
        }
    });
}

/// Wait for queued `localStorage` writes to reach the file (app exit). True when they did, or
/// when nothing is kept on disk.
pub(crate) fn flush() -> bool {
    let disk = with(|s| s.disk.clone());
    disk.map_or(true, |disk| disk.flush(FLUSH_TIMEOUT))
}

/// Tests: forget a `localStorage` area held in memory, as a restart of the app would; the next
/// document of its partition reads it from disk again.
#[cfg(test)]
pub(crate) fn forget_in_memory(partition: &Partition) {
    with(|s| {
        s.local.remove(partition);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
