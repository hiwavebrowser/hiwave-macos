//! `localStorage` on disk: one SQLite file for every partition's area.
//!
//! The engine keeps each area in memory once read, and that copy is what script sees. This store
//! is where an area is read from the first time and where every change goes after. One thread
//! owns the connection, so a read is ordered after every write queued before it (a read after
//! "clear site data" never sees what was cleared).

use crate::Partition;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// The file, in the directory handed to [`LocalStore::open`].
pub const FILE: &str = "local_storage.sqlite";
const SCHEMA_VERSION: i64 = 1;
/// How long a read waits for the writer thread before it gives up (a full disk, a lock another
/// process holds): the page gets an empty area and a logged error, never a hang.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Why the store cannot be used. The file is left exactly as it was: user data is never deleted
/// or moved aside without the user asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    /// The file is not a database this build can read (damaged, or not SQLite).
    Corrupt(String),
    /// The file or directory cannot be used now (permissions, disk, a newer schema, a timeout).
    Unavailable(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::Corrupt(why) => write!(f, "site storage is damaged: {why}"),
            StorageError::Unavailable(why) => write!(f, "site storage is unavailable: {why}"),
        }
    }
}

impl std::error::Error for StorageError {}

fn classify(error: rusqlite::Error) -> StorageError {
    use rusqlite::ErrorCode;
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => StorageError::Corrupt(error.to_string()),
        _ => StorageError::Unavailable(error.to_string()),
    }
}

enum Op {
    Load(Partition, mpsc::Sender<Result<Vec<(String, String)>, StorageError>>),
    Set(Partition, String, String),
    Remove(Partition, String),
    Clear(Partition),
    ClearAll,
    Flush(mpsc::Sender<()>),
}

/// The `localStorage` file of one profile.
pub struct LocalStore {
    tx: Mutex<mpsc::Sender<Op>>,
    path: PathBuf,
    healthy: Arc<AtomicBool>,
}

impl LocalStore {
    /// Open (or create) `dir/local_storage.sqlite`. The directory is made 0700 and the file 0600.
    pub fn open(dir: &Path) -> Result<Self, StorageError> {
        crate::private_dir(dir).map_err(|e| StorageError::Unavailable(e.to_string()))?;
        let path = dir.join(FILE);
        crate::private_file(&path).map_err(|e| StorageError::Unavailable(e.to_string()))?;
        let conn = connect(&path)?;
        let (tx, rx) = mpsc::channel();
        let healthy = Arc::new(AtomicBool::new(true));
        let writer_health = healthy.clone();
        std::thread::Builder::new()
            .name("site-storage-local".into())
            .spawn(move || run(conn, rx, writer_health))
            .map_err(|e| StorageError::Unavailable(e.to_string()))?;
        Ok(LocalStore { tx: Mutex::new(tx), path, healthy })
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
        self.tx.lock().unwrap_or_else(|p| p.into_inner()).send(op).is_ok()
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
    pub fn set(&self, partition: &Partition, key: &str, value: &str) {
        self.send(Op::Set(partition.clone(), key.to_string(), value.to_string()));
    }

    pub fn remove(&self, partition: &Partition, key: &str) {
        self.send(Op::Remove(partition.clone(), key.to_string()));
    }

    /// Empty the partition's area.
    pub fn clear(&self, partition: &Partition) {
        self.send(Op::Clear(partition.clone()));
    }

    /// Empty every area ("clear browsing data").
    pub fn clear_all(&self) {
        self.send(Op::ClearAll);
    }

    /// Wait up to `timeout` for every queued write to reach the file. True when they did.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (reply, done) = mpsc::channel();
        self.send(Op::Flush(reply)) && done.recv_timeout(timeout).is_ok()
    }
}

fn connect(path: &Path) -> Result<Connection, StorageError> {
    let conn = Connection::open(path).map_err(classify)?;
    conn.busy_timeout(Duration::from_secs(2)).map_err(classify)?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(classify)?;
    if check != "ok" {
        return Err(StorageError::Corrupt(format!("quick_check: {check}")));
    }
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
    Ok(conn)
}

fn run(mut conn: Connection, rx: mpsc::Receiver<Op>, healthy: Arc<AtomicBool>) {
    while let Ok(first) = rx.recv() {
        // Writes that queued up together go in one transaction.
        let mut batch = vec![first];
        while batch.len() < 512 {
            match rx.try_recv() {
                Ok(op) => batch.push(op),
                Err(_) => break,
            }
        }
        let mut replies = Vec::new();
        let result = (|| -> rusqlite::Result<()> {
            let tx = conn.transaction()?;
            for op in batch {
                match op {
                    Op::Load(partition, reply) => {
                        let mut statement = tx.prepare_cached(
                            "SELECT key, value FROM items WHERE top_site = ?1 AND origin = ?2 ORDER BY seq",
                        )?;
                        let rows = statement
                            .query_map(params![partition.top_site, partition.origin], |r| Ok((r.get(0)?, r.get(1)?)))
                            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                            .map_err(classify);
                        replies.push(Reply::Load(reply, rows));
                    }
                    Op::Set(partition, key, value) => {
                        tx.execute(
                            "INSERT INTO items (top_site, origin, seq, key, value)
                             VALUES (?1, ?2, (SELECT coalesce(max(seq), 0) + 1 FROM items WHERE top_site = ?1 AND origin = ?2), ?3, ?4)
                             ON CONFLICT (top_site, origin, key) DO UPDATE SET value = excluded.value",
                            params![partition.top_site, partition.origin, key, value],
                        )?;
                    }
                    Op::Remove(partition, key) => {
                        tx.execute(
                            "DELETE FROM items WHERE top_site = ?1 AND origin = ?2 AND key = ?3",
                            params![partition.top_site, partition.origin, key],
                        )?;
                    }
                    Op::Clear(partition) => {
                        tx.execute(
                            "DELETE FROM items WHERE top_site = ?1 AND origin = ?2",
                            params![partition.top_site, partition.origin],
                        )?;
                    }
                    Op::ClearAll => {
                        tx.execute("DELETE FROM items", [])?;
                    }
                    Op::Flush(reply) => replies.push(Reply::Flush(reply)),
                }
            }
            tx.commit()
        })();
        if let Err(error) = result {
            if healthy.swap(false, Ordering::Relaxed) {
                tracing::error!(error = %error, "site storage: a localStorage write failed; changes stay in memory for this run");
            }
        }
        for reply in replies {
            match reply {
                Reply::Load(reply, rows) => {
                    let _ = reply.send(rows);
                }
                Reply::Flush(reply) => {
                    let _ = reply.send(());
                }
            }
        }
    }
}

enum Reply {
    Load(mpsc::Sender<Result<Vec<(String, String)>, StorageError>>, Result<Vec<(String, String)>, StorageError>),
    Flush(mpsc::Sender<()>),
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
        store.clear_all();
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
}
