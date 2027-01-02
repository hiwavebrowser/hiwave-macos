//! `localStorage` on disk: one SQLite file for every partition's area.
//!
//! The engine keeps each area in memory once read, and that copy is what script sees. This store
//! is where an area is read from the first time and where every change goes after. One thread
//! owns the connection, so a read is ordered after every write queued before it (a read after
//! "clear site data" never sees what was cleared). A key written again while it waits for that
//! thread waits with its last value (`waiting`).
//!
//! The connection holds SQLite's exclusive lock for as long as it is open, so a second app
//! instance on the same profile cannot open the file: it gets [`StorageError::Unavailable`] and
//! runs memory-only. Deleted rows are overwritten (`secure_delete`) and a clear truncates the
//! write-ahead log, so cleared values do not linger in the files.

use crate::waiting::{Op, Waiting};
use crate::Partition;
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// The file, in the directory handed to [`LocalStore::open`].
pub const FILE: &str = "local_storage.sqlite";
const SCHEMA_VERSION: i64 = 1;
/// How long a read waits for the writer thread before it gives up (a full disk, a lock another
/// process holds): the page gets an empty area and a logged error, never a hang.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// How many operations are written in one transaction.
const PIECE: usize = 512;

/// Why the store cannot be used. The file is left exactly as it was: user data is never deleted
/// or moved aside without the user asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    /// The file is not a database this build can read (damaged, or not SQLite).
    Corrupt(String),
    /// The file or directory cannot be used now (permissions, disk, a newer schema, a timeout).
    Unavailable(String),
    /// Another process (a second HiWave instance on the profile) has the file open.
    Locked(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::Corrupt(why) => write!(f, "site storage is damaged: {why}"),
            StorageError::Unavailable(why) => write!(f, "site storage is unavailable: {why}"),
            StorageError::Locked(why) => write!(f, "site storage is in use by another HiWave window: {why}"),
        }
    }
}

impl std::error::Error for StorageError {}

fn classify(error: rusqlite::Error) -> StorageError {
    use rusqlite::ErrorCode;
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => StorageError::Corrupt(error.to_string()),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => StorageError::Locked(error.to_string()),
        _ => StorageError::Unavailable(error.to_string()),
    }
}

/// The `localStorage` file of one profile.
pub struct LocalStore {
    waiting: Arc<Waiting>,
    path: PathBuf,
    healthy: Arc<AtomicBool>,
    /// A close was asked for (so `Drop` does not wait for it a second time).
    close_sent: AtomicBool,
}

impl LocalStore {
    /// Open (or create) `dir/local_storage.sqlite`. The directory is made 0700 and the file 0600.
    pub fn open(dir: &Path) -> Result<Self, StorageError> {
        crate::private_dir(dir).map_err(|e| StorageError::Unavailable(e.to_string()))?;
        let path = dir.join(FILE);
        crate::private_file(&path).map_err(|e| StorageError::Unavailable(e.to_string()))?;
        let conn = connect(&path)?;
        let waiting = Arc::new(Waiting::default());
        let healthy = Arc::new(AtomicBool::new(true));
        let (writes, writer_health) = (waiting.clone(), healthy.clone());
        std::thread::Builder::new()
            .name("site-storage-local".into())
            .spawn(move || run(conn, &writes, writer_health))
            .map_err(|e| StorageError::Unavailable(e.to_string()))?;
        Ok(LocalStore { waiting, path, healthy, close_sent: AtomicBool::new(false) })
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// False once a write has failed: what was written since lives in memory for this run only.
    pub fn healthy(&self) -> bool {
        self.healthy.load(Ordering::Relaxed)
    }

    fn send(&self, op: Op) -> bool {
        self.waiting.push(op)
    }

    /// The partition's items, in the order they were first set.
    pub fn load(&self, partition: &Partition) -> Result<Vec<(String, String)>, StorageError> {
        let (reply, answer) = mpsc::channel();
        if !self.send(Op::Load(partition.clone(), reply)) {
            return Err(StorageError::Unavailable("the storage thread is gone".into()));
        }
        answer
            .recv_timeout(READ_TIMEOUT)
            .unwrap_or_else(|_| Err(StorageError::Unavailable("the read timed out".into())))
    }

    /// Store `value` under `key`; a key already there keeps its place in the order.
    pub fn set(&self, partition: &Partition, key: &str, value: impl Into<Arc<str>>) {
        self.waiting.set(partition, key, value.into(), false);
    }

    /// [`Self::set`] for a key the file does not have either: removed before it was written, it is not written at all.
    pub fn add(&self, partition: &Partition, key: &str, value: impl Into<Arc<str>>) {
        self.waiting.set(partition, key, value.into(), true);
    }

    pub fn remove(&self, partition: &Partition, key: &str) {
        // After a write that failed the file may hold what the area has lost: every removal is written then.
        self.waiting.remove(partition, key, self.healthy());
    }

    /// Empty the partition's area.
    pub fn clear(&self, partition: &Partition) {
        self.waiting.clear(partition);
    }

    /// Empty every area ("clear browsing data") and wait up to `timeout` for the values to be gone
    /// from the files. `Err` when they may not be.
    pub fn clear_all(&self, timeout: Duration) -> Result<(), StorageError> {
        self.begin_clear_all().wait(timeout)
    }

    /// Queue the clear of every area now (every later read queues behind it), and wait for it with
    /// [`PendingClear::wait`].
    pub fn begin_clear_all(&self) -> PendingClear {
        let (reply, done) = mpsc::channel();
        PendingClear(self.send(Op::ClearAll(reply)).then_some(done))
    }

    /// Write what is queued, close the file and stop the writer, waiting up to `timeout`. True
    /// when the file is closed; only then may it be deleted. Later calls do nothing.
    pub fn close(&self, timeout: Duration) -> bool {
        let (reply, done) = mpsc::channel();
        self.close_sent.store(true, Ordering::Relaxed);
        if !self.send(Op::Close(reply)) {
            return true;
        }
        // Disconnected: the writer is gone, and its connection with it.
        !matches!(done.recv_timeout(timeout), Err(mpsc::RecvTimeoutError::Timeout))
    }

    /// Wait up to `timeout` for every queued write to reach the file. True when every write since the store was
    /// opened did.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (reply, done) = mpsc::channel();
        self.send(Op::Flush(reply)) && done.recv_timeout(timeout) == Ok(true)
    }
}

/// A clear of every area, queued; [`Self::wait`] for the file to confirm it.
pub struct PendingClear(Option<mpsc::Receiver<Result<(), StorageError>>>);

impl PendingClear {
    pub fn wait(self, timeout: Duration) -> Result<(), StorageError> {
        let Some(done) = self.0 else {
            return Err(StorageError::Unavailable("the storage thread is gone".into()));
        };
        done.recv_timeout(timeout)
            .unwrap_or_else(|_| Err(StorageError::Unavailable("the clear timed out".into())))
    }
}

impl Drop for LocalStore {
    /// Release the file's lock before returning, so the profile can be opened again at once.
    fn drop(&mut self) {
        // After a close that timed out, the writer ends on its own; do not wait for it again.
        if !self.close_sent.load(Ordering::Relaxed) {
            self.close(Duration::from_secs(2));
        }
        self.waiting.no_more();
    }
}

/// Delete the profile's `localStorage` files (the user turned keeping site data off). Refused
/// with [`StorageError::Locked`] while another process has them open, so a second instance never
/// unlinks a file under the first; the caller retries at the next start. A damaged file is
/// deleted: the user asked for it to go.
pub fn delete_files(dir: &Path) -> Result<(), StorageError> {
    let names = [FILE.to_string(), format!("{FILE}-wal"), format!("{FILE}-shm"), format!("{FILE}-journal")];
    if !names.iter().any(|name| dir.join(name).exists()) {
        return Ok(());
    }
    if dir.join(FILE).exists() {
        match LocalStore::open(dir) {
            Err(error @ StorageError::Locked(_)) => return Err(error),
            Ok(store) => {
                if !store.close(Duration::from_secs(2)) {
                    return Err(StorageError::Unavailable("the file did not close in time".into()));
                }
            }
            Err(_) => {}
        }
    }
    for name in &names {
        match std::fs::remove_file(dir.join(name)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(StorageError::Unavailable(error.to_string())),
        }
    }
    Ok(())
}

fn connect(path: &Path) -> Result<Connection, StorageError> {
    let conn = Connection::open(path).map_err(classify)?;
    // No wait for the lock: another instance holding it means this one runs memory-only.
    conn.busy_timeout(Duration::ZERO).map_err(classify)?;
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE").map_err(classify)?;
    conn.pragma_update(None, "secure_delete", "ON").map_err(classify)?;
    // Reading the schema checks the header and first page only, so startup does not scale with
    // the file; damage deeper in shows up as a failed read or write later, and the run goes
    // memory-only then.
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).map_err(classify)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(classify)?;
    if version > SCHEMA_VERSION {
        return Err(StorageError::Unavailable(format!("schema {version} is newer than this build's {SCHEMA_VERSION}")));
    }
    conn.pragma_update(None, "journal_mode", "WAL").map_err(classify)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS items (
             top_site TEXT NOT NULL, origin TEXT NOT NULL, seq INTEGER NOT NULL,
             key TEXT NOT NULL, value TEXT NOT NULL,
             PRIMARY KEY (top_site, origin, key));
         PRAGMA user_version = 1;",
    )
    .map_err(classify)?;
    conn.busy_timeout(Duration::from_secs(2)).map_err(classify)?;
    Ok(conn)
}

/// Tells the store that the writer is gone, also when it panicked.
struct Ends<'a>(&'a Waiting);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.end();
    }
}

fn run(mut conn: Connection, waiting: &Waiting, healthy: Arc<AtomicBool>) {
    let _ends = Ends(waiting);
    let mut places = Places::default();
    while let Some(taken) = waiting.take() {
        let mut taken = taken.peekable();
        let mut closing = None;
        while closing.is_none() && taken.peek().is_some() {
            // The close is no part of a piece: it is done whatever becomes of the writes before it.
            let until_close = std::iter::from_fn(|| match taken.next()? {
                Op::Close(reply) => {
                    closing = Some(reply);
                    None
                }
                op => Some(op),
            });
            let piece: Vec<Op> = until_close.take(PIECE).collect();
            write(&mut conn, &piece, &mut places, &healthy);
        }
        if let Some(reply) = closing {
            if let Err((_, error)) = conn.close() {
                tracing::error!(%error, "site storage: the localStorage file did not close cleanly");
            }
            let _ = reply.send(());
            return;
        }
    }
}

/// The last place given to an item, by area. One that is too high does no harm.
type Places = HashMap<Partition, i64>;

/// Do `piece` in one transaction, then answer who asked for something in it. One that fails is done again in halves, in
/// order, so that in the end only the write that cannot be made is lost.
fn write(conn: &mut Connection, piece: &[Op], places: &mut Places, healthy: &AtomicBool) {
    let fails = |error: &rusqlite::Error| {
        if healthy.swap(false, Ordering::Relaxed) {
            tracing::error!(%error, "site storage: a localStorage write failed; changes stay in memory for this run");
        }
    };
    let mut replies = Vec::new();
    let mut result = transact(conn, piece, places, &mut replies).inspect_err(fails);
    if result.is_err() {
        places.clear();
        match piece {
            [_, _, ..] => {
                let (first, rest) = piece.split_at(piece.len() / 2);
                write(conn, first, places, healthy);
                return write(conn, rest, places, healthy);
            }
            // The key was removed before its new value came, and that can be done without it.
            [Op::Set(partition, set)] if set.removed_first => result = remove(conn, partition, &set.key),
            _ => {}
        }
    }
    if result.is_ok() && piece.iter().any(|op| matches!(op, Op::Clear(_) | Op::ClearAll(_))) {
        result = truncate_log(conn).inspect_err(fails);
    }
    let failed = result.err().map(|e| StorageError::Unavailable(e.to_string()));
    for reply in replies {
        match reply {
            Reply::Load(reply, rows) => {
                let _ = reply.send(rows);
            }
            Reply::Flush(reply) => {
                let _ = reply.send(healthy.load(Ordering::Relaxed));
            }
            Reply::Cleared(reply) => {
                let _ = reply.send(failed.clone().map_or(Ok(()), Err));
            }
        }
    }
}

fn transact(conn: &mut Connection, piece: &[Op], places: &mut Places, replies: &mut Vec<Reply>) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for op in piece {
        match op {
            Op::Load(partition, reply) => {
                let mut statement =
                    tx.prepare_cached("SELECT key, value FROM items WHERE top_site = ?1 AND origin = ?2 ORDER BY seq")?;
                let rows = statement
                    .query_map(params![partition.top_site, partition.origin], |r| Ok((r.get(0)?, r.get(1)?)))
                    .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                    .map_err(classify);
                replies.push(Reply::Load(reply.clone(), rows));
            }
            Op::Set(partition, set) => {
                if set.removed_first {
                    remove(&tx, partition, &set.key)?;
                }
                let place = next_place(&tx, places, partition)?;
                tx.execute(
                    "INSERT INTO items (top_site, origin, seq, key, value) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (top_site, origin, key) DO UPDATE SET value = excluded.value",
                    params![partition.top_site, partition.origin, place, &*set.key, &*set.value],
                )?;
            }
            Op::Remove(partition, key) => remove(&tx, partition, key)?,
            Op::Clear(partition) => {
                places.remove(partition);
                tx.execute(
                    "DELETE FROM items WHERE top_site = ?1 AND origin = ?2",
                    params![partition.top_site, partition.origin],
                )?;
            }
            Op::ClearAll(reply) => {
                places.clear();
                tx.execute("DELETE FROM items", [])?;
                replies.push(Reply::Cleared(reply.clone()));
            }
            Op::Flush(reply) => replies.push(Reply::Flush(reply.clone())),
            // `run` has taken it out.
            Op::Close(_) => {}
        }
    }
    tx.commit()
}

/// The place after the last item of `partition`. The file is asked once, so that many new keys do not each read the
/// whole area.
fn next_place(conn: &Connection, places: &mut Places, partition: &Partition) -> rusqlite::Result<i64> {
    if let Some(place) = places.get_mut(partition) {
        *place += 1;
        return Ok(*place);
    }
    let place: i64 = conn.query_row(
        "SELECT coalesce(max(seq), 0) + 1 FROM items WHERE top_site = ?1 AND origin = ?2",
        params![partition.top_site, partition.origin],
        |r| r.get(0),
    )?;
    places.insert(partition.clone(), place);
    Ok(place)
}

/// Move the cleared pages into the main file (where secure_delete zeroed the rows) and cut the log to nothing, so no
/// old copy of a value is left in it.
fn truncate_log(conn: &Connection) -> rusqlite::Result<()> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy == 0 {
        return Ok(());
    }
    Err(rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
        Some("the write-ahead log could not be truncated".into()),
    ))
}

fn remove(conn: &Connection, partition: &Partition, key: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM items WHERE top_site = ?1 AND origin = ?2 AND key = ?3",
        params![partition.top_site, partition.origin, key],
    )?;
    Ok(())
}

enum Reply {
    Load(mpsc::Sender<Result<Vec<(String, String)>, StorageError>>, Result<Vec<(String, String)>, StorageError>),
    Flush(mpsc::Sender<bool>),
    Cleared(mpsc::Sender<Result<(), StorageError>>),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn partition(top: &str, origin: &str) -> Partition {
        Partition { top_site: top.into(), origin: origin.into() }
    }

    const FLUSH: Duration = Duration::from_secs(5);

    #[test]
    fn items_survive_a_reopen_in_first_set_order() {
        let dir = tempfile::tempdir().unwrap();
        let p = partition("https://a.test", "https://a.test");
        {
            let store = LocalStore::open(dir.path()).unwrap();
            store.set(&p, "b", "1");
            store.set(&p, "a", "2");
            store.set(&p, "b", "3");
            store.set(&p, "gone", "x");
            store.remove(&p, "gone");
            store.set(&p, "\u{1F600}", "\u{0}nul and emoji \u{1F600}");
            assert!(store.flush(FLUSH));
        }
        let store = LocalStore::open(dir.path()).unwrap();
        let items = store.load(&p).unwrap();
        assert_eq!(
            items,
            [("b", "3"), ("a", "2"), ("\u{1F600}", "\u{0}nul and emoji \u{1F600}")]
                .map(|(k, v)| (k.to_string(), v.to_string()))
        );
    }

    /// Writes in any order, as fast as they come, leave what the same writes leave one by one.
    #[test]
    fn the_file_ends_as_if_every_write_had_its_turn() {
        let dir = tempfile::tempdir().unwrap();
        let sites = [partition("https://a.test", "https://a.test"), partition("https://b.test", "https://a.test")];
        let mut areas: [Vec<(String, String)>; 2] = Default::default();
        let mut state = 7u32;
        let mut next = |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) % below
        };
        refuses_bad(dir.path());
        let mut store = LocalStore::open(dir.path()).unwrap();
        for n in 0..6000 {
            let at = next(2) as usize;
            let (site, area, key) = (&sites[at], &mut areas[at], format!("k{}", next(5)));
            let place = area.iter().position(|(k, _)| *k == key);
            match (next(200), place) {
                (0, _) => {
                    store.clear(site);
                    area.clear();
                }
                (1, _) => {
                    let cleared = store.begin_clear_all();
                    areas.iter_mut().for_each(Vec::clear);
                    store.add(&sites[0], "after", "the clear");
                    areas[0].push(("after".into(), "the clear".into()));
                    cleared.wait(FLUSH).unwrap();
                }
                (2, _) => assert_eq!(store.load(site).unwrap(), *area, "after {n} writes"),
                (3, _) => assert_eq!(store.flush(FLUSH), store.healthy()),
                (4, _) => {
                    drop(store);
                    store = LocalStore::open(dir.path()).unwrap();
                }
                (5, _) => fails(&store, site),
                (6..80, Some(place)) => {
                    store.remove(site, &key);
                    area.remove(place);
                }
                (_, Some(place)) => {
                    store.set(site, &key, n.to_string());
                    area[place].1 = n.to_string();
                }
                (_, None) => {
                    // Who does not know whether the file has the key says `set`.
                    if next(3) == 0 {
                        store.set(site, &key, n.to_string());
                    } else {
                        store.add(site, &key, n.to_string());
                    }
                    area.push((key, n.to_string()));
                }
            }
        }
        drop(store);
        let store = LocalStore::open(dir.path()).unwrap();
        assert_eq!(sites.map(|site| store.load(&site).unwrap()), areas);
    }

    /// The profile's file refuses a write of the key `bad`.
    fn refuses_bad(dir: &Path) {
        drop(LocalStore::open(dir).unwrap());
        let trigger = "CREATE TRIGGER no BEFORE INSERT ON items WHEN new.key = 'bad' BEGIN SELECT RAISE(ABORT, 'no'); END";
        Connection::open(dir.join(FILE)).unwrap().execute_batch(trigger).unwrap();
    }

    /// A write that fails, in a piece with what waits before it. No flush from then on says that every write reached the file.
    fn fails(store: &LocalStore, site: &Partition) {
        store.add(site, "bad", "v");
        assert!(!store.flush(FLUSH) && !store.flush(FLUSH) && !store.healthy());
    }

    /// Have a writer do what `fill` leaves waiting and then close.
    fn write_and_close(dir: &Path, fill: impl FnOnce(&Waiting)) -> bool {
        let waiting = Waiting::default();
        fill(&waiting);
        let (reply, done) = mpsc::channel();
        assert!(waiting.push(Op::Close(reply)));
        let conn = connect(&dir.join(FILE)).unwrap();
        std::thread::spawn(move || run(conn, &waiting, Arc::new(AtomicBool::new(true))));
        done.recv_timeout(FLUSH).is_ok()
    }

    /// What waits when the store closes is written in pieces; a write that fails takes neither the others nor the close
    /// with it.
    #[test]
    fn a_write_that_fails_costs_only_itself_and_the_file_still_closes() {
        let dir = tempfile::tempdir().unwrap();
        let p = partition("https://a.test", "https://a.test");
        refuses_bad(dir.path());
        let keys = |keys: std::ops::Range<usize>| keys.map(|n| format!("k{n}"));
        assert!(write_and_close(dir.path(), |waiting| {
            keys(0..PIECE + 9).for_each(|key| waiting.set(&p, &key, "v".into(), true));
            waiting.set(&p, "bad", "v".into(), true);
            keys(PIECE + 9..PIECE + 12).for_each(|key| waiting.set(&p, &key, "v".into(), true));
        }));
        let store = LocalStore::open(dir.path()).expect("the lock is free");
        let kept: Vec<String> = store.load(&p).unwrap().into_iter().map(|(key, _)| key).collect();
        assert!(kept.into_iter().eq(keys(0..PIECE + 12)), "all but the one that failed, in order");
    }

    /// A value the file refuses leaves the other writes of its piece as they are: another origin's clear and new values,
    /// removals, and a clear of everything.
    #[test]
    fn a_value_that_cannot_be_written_leaves_the_other_writes_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (partition("https://a.test", "https://a.test"), partition("https://b.test", "https://b.test"));
        let saved = || {
            let store = LocalStore::open(dir.path()).unwrap();
            [&a, &b].map(|p| store.load(p).unwrap().into_iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join(" "))
        };
        drop(LocalStore::open(dir.path()).unwrap());
        assert!(write_and_close(dir.path(), |waiting| {
            ["bad", "k", "l", "m"].iter().for_each(|key| waiting.set(&a, key, "old".into(), true));
            ["k", "l"].iter().for_each(|key| waiting.set(&b, key, "old".into(), true));
        }));
        refuses_bad(dir.path());
        assert!(write_and_close(dir.path(), |waiting| {
            waiting.clear(&b);
            waiting.set(&b, "l", "new".into(), true);
            waiting.remove(&a, "k", true);
            waiting.set(&a, "k", "new".into(), false);
            waiting.remove(&a, "bad", true);
            waiting.set(&a, "bad", "new".into(), false);
            waiting.set(&b, "k", "new".into(), true);
            waiting.remove(&a, "l", true);
        }));
        assert_eq!(saved(), ["m=old k=new", "l=new k=new"]);

        let ((flush, flushed), (clear, cleared)) = (mpsc::channel(), mpsc::channel());
        assert!(write_and_close(dir.path(), |waiting| {
            waiting.set(&b, "bad", "v".into(), true);
            waiting.push(Op::Flush(flush));
            waiting.push(Op::ClearAll(clear));
            waiting.set(&b, "k", "after".into(), true);
        }));
        assert_eq!((flushed.recv(), cleared.recv()), (Ok(false), Ok(Ok(()))));
        assert_eq!(saved(), ["", "k=after"]);
    }

    /// Once a write has failed the file may hold what was removed: a key new to the area is not new to the file.
    #[test]
    fn what_is_written_after_a_failed_write_is_in_the_file_as_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let p = partition("https://a.test", "https://a.test");
        refuses_bad(dir.path());
        let store = LocalStore::open(dir.path()).unwrap();
        let keys: Vec<String> = (0..300).map(|n| format!("k{n}")).collect();
        keys.iter().for_each(|key| store.set(&p, key, "old"));
        assert!(store.flush(FLUSH));
        fails(&store, &p);
        for key in &keys {
            store.add(&p, key, "new");
            store.remove(&p, key);
        }
        store.add(&p, "last", "new");
        drop(store);
        let store = LocalStore::open(dir.path()).unwrap();
        assert!(store.load(&p).unwrap() == [("last".to_string(), "new".to_string())], "a removed key is still there");
    }

    #[test]
    fn partitions_do_not_share_and_clear_empties_one_or_all() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalStore::open(dir.path()).unwrap();
        let a = partition("https://a.test", "https://w.test");
        let b = partition("https://b.test", "https://w.test");
        store.set(&a, "k", "under a");
        store.set(&b, "k", "under b");
        assert_eq!(store.load(&a).unwrap(), [("k".to_string(), "under a".to_string())]);
        store.clear(&a);
        assert!(store.load(&a).unwrap().is_empty());
        assert_eq!(store.load(&b).unwrap().len(), 1);
        store.clear_all(FLUSH).unwrap();
        assert!(store.load(&b).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_directory_and_file_are_the_users_only() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("profile").join("site-storage");
        let store = LocalStore::open(&dir).unwrap();
        store.set(&partition("https://a.test", "https://a.test"), "k", "v");
        assert!(store.flush(FLUSH));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(FILE)), 0o600);
        // SQLite gives its side files the main file's mode.
        assert!(dir.join(format!("{FILE}-wal")).exists(), "WAL mode");
        for side in ["-wal", "-shm", "-journal"] {
            let path = dir.join(format!("{FILE}{side}"));
            if path.exists() {
                assert_eq!(mode(&path), 0o600, "{side}");
            }
        }
    }

    /// Every byte of the profile's storage files, open or not.
    fn raw_bytes(dir: &Path) -> Vec<u8> {
        let mut all = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            all.extend(std::fs::read(entry.unwrap().path()).unwrap());
        }
        all
    }

    fn contains(haystack: &[u8], needle: &str) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    #[test]
    fn cleared_values_are_gone_from_every_file() {
        const KEY: &str = "known-key-7f3a91";
        const VALUE: &str = "known-secret-value-5c2e88d0";
        let dir = tempfile::tempdir().unwrap();
        let a = partition("https://a.test", "https://a.test");
        let b = partition("https://b.test", "https://b.test");
        let store = LocalStore::open(dir.path()).unwrap();
        for n in 0..50 {
            store.set(&a, &format!("{KEY}{n}"), format!("{VALUE}{n}"));
        }
        store.set(&b, "other", "kept");
        assert!(store.flush(FLUSH));
        assert!(contains(&raw_bytes(dir.path()), VALUE), "the value reached the files before the clear");

        store.clear(&a);
        assert!(store.flush(FLUSH));
        let bytes = raw_bytes(dir.path());
        assert!(!contains(&bytes, VALUE) && !contains(&bytes, KEY), "a cleared area left its values in the files");
        assert!(contains(&bytes, "kept"), "another partition's items stay");

        store.set(&b, KEY, VALUE);
        assert!(store.flush(FLUSH));
        store.clear_all(FLUSH).expect("clear_all reports success");
        assert!(!contains(&raw_bytes(dir.path()), VALUE), "open: clear_all left values in the files");
        assert!(store.close(FLUSH));
        assert!(!contains(&raw_bytes(dir.path()), VALUE), "closed: clear_all left values in the files");
    }

    #[test]
    fn a_clear_that_cannot_run_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalStore::open(dir.path()).unwrap();
        assert!(store.close(FLUSH));
        assert!(store.clear_all(FLUSH).is_err(), "the writer is gone: the clear must not claim success");
    }

    #[test]
    fn a_second_instance_on_the_profile_cannot_open_it() {
        let dir = tempfile::tempdir().unwrap();
        let first = LocalStore::open(dir.path()).unwrap();
        let p = partition("https://a.test", "https://a.test");
        first.set(&p, "k", "v");
        assert!(first.flush(FLUSH));
        let error = LocalStore::open(dir.path()).err().expect("the first instance holds the file");
        assert!(matches!(error, StorageError::Locked(_)), "{error}");
        assert!(first.close(FLUSH));
        let again = LocalStore::open(dir.path()).expect("free once the first closed it");
        assert_eq!(again.load(&p).unwrap().len(), 1);
    }

    #[test]
    fn a_damaged_file_is_an_error_and_is_left_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let junk = b"this is not a database, and it is the user's".repeat(200);
        std::fs::write(&path, &junk).unwrap();
        let error = LocalStore::open(dir.path()).err().expect("a damaged file does not open");
        assert!(matches!(error, StorageError::Corrupt(_)), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), junk, "the file is untouched");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing moved or added");
    }

    #[cfg(unix)]
    #[test]
    fn an_unwritable_directory_is_an_error_not_a_panic() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let locked = root.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let error = LocalStore::open(&locked.join("site-storage")).err().expect("cannot open");
        assert!(matches!(error, StorageError::Unavailable(_)), "{error}");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn a_newer_schema_is_not_written_to() {
        let dir = tempfile::tempdir().unwrap();
        drop(LocalStore::open(dir.path()).unwrap());
        Connection::open(dir.path().join(FILE)).unwrap().execute_batch("PRAGMA user_version = 99").unwrap();
        let error = LocalStore::open(dir.path()).err().expect("newer schema");
        assert!(matches!(error, StorageError::Unavailable(ref why) if why.contains("newer")), "{error}");
    }

    #[test]
    fn files_another_instance_has_open_are_not_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let first = LocalStore::open(dir.path()).unwrap();
        first.set(&partition("https://a.test", "https://a.test"), "k", "v");
        assert!(first.flush(FLUSH));
        let error = delete_files(dir.path()).err().expect("the first instance has the file open");
        assert!(matches!(error, StorageError::Locked(_)), "{error}");
        assert!(dir.path().join(FILE).exists(), "not deleted under the first instance");
        drop(first);
        delete_files(dir.path()).expect("free once the first closed it");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "every file is gone");
    }
}
