//! The process-wide IndexedDB host the page bindings call (`DomBindings::set_indexed_db`).
//!
//! One SQLite file per database, under `<dir>/<n>.sqlite`; `catalog.sqlite` maps
//! (partition, name) to `n`, so a file name says nothing about the site. With no directory (a
//! private window, or another instance holds the profile) every database lives in memory.
//!
//! Each call is one JSON request and one JSON answer; `{"e": name, "m": message}` is an error
//! the page sees as a `DOMException`. Keys cross as tagged arrays (`["n", "1.5"]`, `["d", ms]`,
//! `["s", hex UTF-16 units]`, `["b", hex bytes]`, `["a", [..]]`); values are the bindings'
//! structured-clone text, opaque here.
//!
//! At most [`MAX_OPEN_FILES`] database files are open at once: an idle one (no running
//! transaction) is closed to make room, and a transaction that finds none idle waits. So one
//! origin opening many databases cannot exhaust file handles.

use crate::backend::{self, Database, Direction, IdbError, Range};
use crate::key::Key;
use crate::schedule::{Mode, Scheduler};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Database files open at once, process-wide.
pub const MAX_OPEN_FILES: usize = 32;
/// Database files one top-level site may hold open, so one page cannot take every file.
pub const MAX_FILES_PER_SITE: usize = 8;
/// How long a transaction or an open may wait for a file before it fails.
pub const WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);
/// Bytes a top-level site may keep in IndexedDB (the plan's cap; Chrome's per-site share of
/// free disk is larger on a big disk).
pub const QUOTA_BYTES: u64 = 1 << 30;
/// The largest value one `put` may store, and the largest request.
pub const MAX_VALUE_BYTES: usize = 128 << 20;
pub const MAX_REQUEST_BYTES: usize = MAX_VALUE_BYTES + (1 << 20);
/// The longest database, object store or index name, in bytes.
pub const MAX_NAME_BYTES: usize = 16 << 10;
/// Databases one partition may have.
pub const MAX_DATABASES: usize = 256;

type DbKey = (String, String);

struct Db {
    /// `None`: in memory, never closed (closing would lose it), or `fresh`.
    path: Option<PathBuf>,
    db: Option<Database>,
    sched: Scheduler,
    conns: BTreeSet<u64>,
    last_used: u64,
    /// An upgrade from version 0 aborted: the database goes once its last connection closes.
    doomed: bool,
    /// On disk, but with no file or catalog row yet: both are made when it gets a file.
    fresh: bool,
    /// Made by an open still in progress: refused, and deleted, if it does not fit the quota.
    new: bool,
    /// Its file was opened before: a later failure to open it fails the request.
    opened: bool,
}

struct Conn {
    db: DbKey,
    realm: u64,
}

struct Txn {
    db: DbKey,
    conn: u64,
    mode: Mode,
    /// Store names it may touch (all, for a versionchange transaction).
    scope: BTreeSet<String>,
    started: bool,
    waiting_since: Option<std::time::Instant>,
    /// SQLite ended its transaction after an error: it accepts nothing more.
    lost: bool,
}

#[derive(Default)]
struct Host {
    dir: Option<PathBuf>,
    catalog: Option<Connection>,
    /// Why saved databases may exist that cannot be reached: a clear cannot remove them.
    unreachable: Option<String>,
    /// A clear of everything could not reach the saved databases: it is done before they are used.
    clear_first: bool,
    /// The directory [`set_dir`] was given while databases lived in memory: they stay there, and a clear takes it.
    kept_out: Option<PathBuf>,
    dbs: HashMap<DbKey, Db>,
    conns: HashMap<u64, Conn>,
    txns: HashMap<u64, Txn>,
    next: u64,
    tick: u64,
    /// Databases waiting for a file under the process-wide cap, first come first served, each
    /// with when it last asked (a waiter that stops asking is dropped).
    waiters: Vec<(DbKey, std::time::Instant)>,
    /// When each realm's open of a database started waiting.
    open_waits: HashMap<(u64, DbKey), std::time::Instant>,
    /// Transactions that failed to start: their connection, and the error their `start` answers.
    failed: HashMap<u64, (u64, Value)>,
    /// Per site, each database's pages in use (counted once per run, then kept up to date).
    sizes: HashMap<String, HashMap<DbKey, u64>>,
    /// Tests: a smaller quota, wait limit and per-site file share.
    quota_override: Option<u64>,
    wait_override: Option<std::time::Duration>,
    site_cap_override: Option<usize>,
}

/// Bytes a database's catalog row costs (the name is kept twice, with its unique index).
fn row_bytes(key: &DbKey) -> u64 {
    2 * key.1.len() as u64 + 256
}

/// A closed file's bytes on disk, with its WAL.
fn file_bytes(path: &Path) -> u64 {
    let len = |suffix: &str| {
        let mut f = path.as_os_str().to_owned();
        f.push(suffix);
        std::fs::metadata(PathBuf::from(f)).map_or(0, |m| m.len())
    };
    len("") + len("-wal")
}

fn lost_err() -> Value {
    err("UnknownError", "The transaction was lost to a storage error.")
}

/// Quota figures for one request.
struct Budget {
    /// The site's bytes before it, this database's included.
    used: u64,
    /// This database's bytes before it.
    before: u64,
    quota: u64,
}

/// The top-level site of a partition ("<top site> <origin>").
fn site_of(partition: &str) -> &str {
    partition.split(' ').next().unwrap_or(partition)
}

fn host() -> MutexGuard<'static, Host> {
    static HOST: OnceLock<Mutex<Host>> = OnceLock::new();
    HOST.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn err(name: &str, message: &str) -> Value {
    json!({ "e": name, "m": message })
}

fn storage_err(e: IdbError) -> Value {
    match e {
        IdbError::Constraint(m) => err("ConstraintError", &m),
        IdbError::GeneratorExhausted => err("ConstraintError", "the key generator is exhausted"),
        IdbError::Storage(m) | IdbError::Damaged(m) => err("UnknownError", &m),
    }
}

/// A page's realm: its connections close when it goes (the document was unloaded).
pub struct Realm(u64);

impl Realm {
    pub fn new() -> Realm {
        let mut h = host();
        h.next += 1;
        Realm(h.next)
    }

    /// One request from this realm's page, in `partition`.
    pub fn call(&self, partition: &str, op: &str, args: &str) -> String {
        if args.len() > MAX_REQUEST_BYTES {
            return err("QuotaExceededError", "The request is too large.").to_string();
        }
        // serde_json stops at 128 levels: a deeper key is refused here, before any recursion
        // (stricter than Chrome's 2000).
        let Ok(args) = serde_json::from_str::<Value>(args) else {
            return err("DataError", "The request nests too deeply.").to_string();
        };
        let answer = host().call(self.0, partition, op, &args);
        answer.to_string()
    }
}

impl Default for Realm {
    fn default() -> Self {
        Realm::new()
    }
}

impl Drop for Realm {
    fn drop(&mut self) {
        let mut h = host();
        let conns: Vec<u64> = h.conns.iter().filter(|(_, c)| c.realm == self.0).map(|(id, _)| *id).collect();
        for conn in conns {
            h.close_conn(conn);
        }
        h.open_waits.retain(|(realm, _), _| *realm != self.0);
    }
}

/// Keep databases in `dir` from now on (`None`: in memory). Every open database is closed and
/// its transactions abort, as Chrome does when storage goes away. Databases that pages have in memory are not taken
/// from them: while there is one, all stay in memory for this run, unless a clear of everything waits for `dir`.
pub fn set_dir(dir: Option<&Path>) -> Result<(), String> {
    let mut h = host();
    h.kept_out = None;
    if h.dir.as_deref() == dir {
        return Ok(());
    }
    if let Some(dir) = dir.filter(|_| h.dir.is_none() && !h.dbs.is_empty() && !h.clear_first) {
        (h.kept_out, h.unreachable) = (Some(dir.to_path_buf()), None);
        tracing::info!("IndexedDB stays in memory for this run: pages use databases there");
        return Ok(());
    }
    h.close_all();
    h.dir = None;
    h.catalog = None;
    let Some(dir) = dir else { return Ok(()) };
    let catalog = open_catalog(dir).map_err(|e| e.to_string());
    h.unreachable = catalog.as_ref().err().cloned();
    let catalog = catalog?;
    h.dir = Some(dir.to_path_buf());
    h.catalog = Some(catalog);
    if h.clear_first {
        if let Err(why) = h.clear_files() {
            (h.dir, h.catalog, h.unreachable, h.kept_out) = (None, None, Some(why.clone()), Some(dir.to_path_buf()));
            return Err(why);
        }
        h.clear_first = false;
    }
    Ok(())
}

/// The saved databases are not to be opened now, because of `why`: a clear of everything answers that, and is done when
/// [`set_dir`] gets them.
pub fn out_of_reach(why: &str) {
    host().unreachable = Some(why.to_string());
}

/// Where databases are kept now; `None` while they live in memory.
pub fn disk_dir() -> Option<PathBuf> {
    host().dir.clone()
}

/// Clear browsing data: every database, in memory and on disk. `Ok` only once every file is gone; files that could
/// not be opened or deleted are still there.
pub fn clear_all() -> Result<(), String> {
    let mut h = host();
    h.close_all();
    if h.dir.is_some() {
        return h.clear_files();
    }
    if let Some(dir) = h.kept_out.take() {
        h.clear_first = true;
        drop(h);
        let cleared = set_dir(Some(&dir));
        if cleared.is_err() {
            // The next clear tries it again.
            host().kept_out = Some(dir);
        }
        return cleared;
    }
    h.clear_first |= h.unreachable.is_some();
    h.unreachable.clone().map_or(Ok(()), Err)
}

impl Host {
    /// Delete every saved database, all of them closed.
    fn clear_files(&mut self) -> Result<(), String> {
        let mut failed = None;
        for (_, path) in &self.catalog_files()? {
            if let Err(e) = backend::delete_database(path) {
                failed = Some(e.to_string());
            }
        }
        if let Some(why) = failed {
            return Err(why);
        }
        if let Some(catalog) = &self.catalog {
            catalog.execute("DELETE FROM dbs", []).map_err(|e| e.to_string())?;
            let _ = catalog.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0));
        }
        Ok(())
    }
}

/// Delete the files in `dir` (keeping site data was turned off; call after `set_dir(None)`).
pub fn delete_files(dir: &Path) -> Result<(), String> {
    if host().dir.as_deref() == Some(dir) {
        return Err("the IndexedDB files are open".into());
    }
    let deleted = delete_closed(dir);
    let mut h = host();
    h.unreachable = deleted.as_ref().err().cloned();
    h.clear_first &= deleted.is_err();
    deleted
}

fn delete_closed(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let catalog = open_catalog(dir).map_err(|e| e.to_string())?;
    let numbers: Vec<i64> = {
        let mut stmt = catalog.prepare("SELECT n FROM dbs").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())?
    };
    drop(catalog);
    for n in numbers {
        backend::delete_database(&dir.join(format!("{n}.sqlite"))).map_err(|e| e.to_string())?;
    }
    backend::delete_database(&dir.join(CATALOG)).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

const CATALOG: &str = "catalog.sqlite";

fn open_catalog(dir: &Path) -> rusqlite::Result<Connection> {
    let io = |e: std::io::Error| rusqlite::Error::ToSqlConversionFailure(Box::new(e));
    rustkit_storage::private_dir(dir).map_err(io)?;
    let path = dir.join(CATALOG);
    rustkit_storage::private_file(&path).map_err(io)?;
    let conn = Connection::open(&path)?;
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    conn.pragma_update(None, "secure_delete", "ON")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS dbs (n INTEGER PRIMARY KEY, partition TEXT NOT NULL, name TEXT NOT NULL,
             UNIQUE (partition, name));",
    )?;
    Ok(conn)
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => match s.as_str() {
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            s => s.parse().ok(),
        },
        _ => None,
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A key from its wire form; `None` when invalid or nested deeper than [`crate::key::MAX_DEPTH`].
pub fn key_from_json(v: &Value) -> Option<Key> {
    key_at_depth(v, 0)
}

fn key_at_depth(v: &Value, depth: usize) -> Option<Key> {
    let a = v.as_array()?;
    let payload = a.get(1)?;
    match a.first()?.as_str()? {
        "n" => Key::number(num(payload)?),
        "d" => Key::date(num(payload)?),
        "s" => {
            let bytes = unhex(payload.as_str()?)?;
            if bytes.len() % 2 != 0 {
                return None;
            }
            Some(Key::String(bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect()))
        }
        "b" => Some(Key::Binary(unhex(payload.as_str()?)?)),
        "a" if depth < crate::key::MAX_DEPTH => {
            Some(Key::Array(payload.as_array()?.iter().map(|item| key_at_depth(item, depth + 1)).collect::<Option<_>>()?))
        }
        _ => None,
    }
}

fn number_text(n: f64) -> String {
    if n == f64::INFINITY {
        "Infinity".into()
    } else if n == f64::NEG_INFINITY {
        "-Infinity".into()
    } else {
        format!("{n}")
    }
}

pub fn key_to_json(k: &Key) -> Value {
    match k {
        Key::Number(n) => json!(["n", number_text(*n)]),
        Key::Date(n) => json!(["d", number_text(*n)]),
        Key::String(units) => {
            let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_be_bytes()).collect();
            json!(["s", hex(&bytes)])
        }
        Key::Binary(b) => json!(["b", hex(b)]),
        Key::Array(items) => json!(["a", items.iter().map(key_to_json).collect::<Vec<_>>()]),
    }
}

fn encoded(v: &Value) -> Option<Vec<u8>> {
    key_from_json(v).map(|k| k.encode())
}

fn decoded(bytes: &[u8]) -> Value {
    Key::decode(bytes).map_or(Value::Null, |k| key_to_json(&k))
}

fn range_from(v: &Value) -> Option<Range> {
    if v.is_null() {
        return Some(Range::default());
    }
    let bound = |key: &str, open: &str| -> Option<Option<(Vec<u8>, bool)>> {
        match v.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(k) => Some(Some((encoded(k)?, v.get(open).and_then(Value::as_bool).unwrap_or(false)))),
        }
    };
    Some(Range { lower: bound("l", "lo")?, upper: bound("u", "uo")? })
}

fn direction(v: &Value) -> Direction {
    match v.as_str() {
        Some("nextunique") => Direction::NextUnique,
        Some("prev") => Direction::Prev,
        Some("prevunique") => Direction::PrevUnique,
        _ => Direction::Next,
    }
}

fn int(args: &Value, name: &str) -> i64 {
    args.get(name).and_then(Value::as_i64).unwrap_or(-1)
}

fn id(args: &Value, name: &str) -> u64 {
    args.get(name).and_then(Value::as_u64).unwrap_or(0)
}

fn text<'a>(args: &'a Value, name: &str) -> &'a str {
    args.get(name).and_then(Value::as_str).unwrap_or("")
}

impl Host {
    fn call(&mut self, realm: u64, partition: &str, op: &str, args: &Value) -> Value {
        // An id answers only the realm that made it; any other gets what an unknown id gets.
        let mine = |conn: u64| self.conns.get(&conn).is_some_and(|c| c.realm == realm);
        let foreign = match op {
            "open" | "deleteDatabase" | "databases" => false,
            "close" | "schema" | "txn" => !mine(id(args, "conn")),
            _ => {
                let txn = id(args, "txn");
                let conn = self.txns.get(&txn).map(|t| t.conn).or_else(|| self.failed.get(&txn).map(|(c, _)| *c));
                !conn.is_some_and(mine)
            }
        };
        if foreign {
            return match op {
                "close" | "commit" | "abort" => json!({}),
                "schema" | "txn" => err("InvalidStateError", "closed"),
                "start" => err("InvalidStateError", "finished"),
                _ => err("TransactionInactiveError", "The transaction has finished."),
            };
        }
        match op {
            "open" => self.open(realm, partition, args),
            "deleteDatabase" => self.delete_database(partition, args),
            "databases" => self.databases(partition),
            "close" => {
                self.close_conn(id(args, "conn"));
                json!({})
            }
            "schema" => self.schema(id(args, "conn")),
            "txn" => self.new_txn(args),
            "start" => self.start(id(args, "txn")),
            "commit" => self.finish(id(args, "txn"), true),
            "abort" => self.finish(id(args, "txn"), false),
            _ => self.data(op, args),
        }
    }

    fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn catalog_files(&self) -> Result<Vec<(DbKey, PathBuf)>, String> {
        let (Some(dir), Some(catalog)) = (&self.dir, &self.catalog) else { return Ok(Vec::new()) };
        let mut stmt = catalog.prepare("SELECT n, partition, name FROM dbs").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (n, partition, name) = row.map_err(|e| e.to_string())?;
            out.push(((partition, name), dir.join(format!("{n}.sqlite"))));
        }
        Ok(out)
    }

    /// The file of (partition, name), if it has one; `create` adds it to the catalog.
    fn file_of(&self, key: &DbKey, create: bool) -> Result<Option<PathBuf>, String> {
        let (Some(dir), Some(catalog)) = (&self.dir, &self.catalog) else { return Ok(None) };
        let found: Option<i64> = catalog
            .query_row("SELECT n FROM dbs WHERE partition = ?1 AND name = ?2", params![key.0, key.1], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        let n = match found {
            Some(n) => n,
            None if create => {
                catalog
                    .execute("INSERT INTO dbs (partition, name) VALUES (?1, ?2)", params![key.0, key.1])
                    .map_err(|e| e.to_string())?;
                catalog.last_insert_rowid()
            }
            None => return Ok(None),
        };
        Ok(Some(dir.join(format!("{n}.sqlite"))))
    }

    /// Make sure the database's file is open, closing an idle one if the site's share or the
    /// process-wide cap is used up. `false`: none is idle; try again later.
    fn ensure_open(&mut self, key: &DbKey) -> Result<bool, Value> {
        self.tick += 1;
        let tick = self.tick;
        let unknown = |e: &str| err("UnknownError", e);
        let Some(entry) = self.dbs.get_mut(key) else { return Err(unknown("no such database")) };
        entry.last_used = tick;
        if entry.db.is_some() {
            return Ok(true);
        }
        if entry.path.is_none() && !entry.fresh {
            return Err(unknown("the in-memory database is gone"));
        }
        let site = site_of(&key.0).to_string();
        let site_cap = self.site_cap_override.unwrap_or(MAX_FILES_PER_SITE);
        let open_file = |_: &DbKey, d: &Db| d.path.is_some() && d.db.is_some();
        let busy: BTreeSet<DbKey> = self.txns.values().filter(|t| t.started).map(|t| t.db.clone()).collect();
        let idle_victim = |dbs: &HashMap<DbKey, Db>, same_site: bool| {
            dbs.iter()
                .filter(|(k, d)| open_file(k, d) && !busy.contains(*k) && (!same_site || site_of(&k.0) == site))
                .min_by_key(|(_, d)| d.last_used)
                .map(|(k, _)| k.clone())
        };
        let site_files = self.dbs.iter().filter(|(k, d)| open_file(k, d) && site_of(&k.0) == site).count();
        let victim = if site_files >= site_cap {
            // The site's own share is used up: only its own idle file can make room.
            match idle_victim(&self.dbs, true) {
                Some(v) => Some(v),
                None => return Ok(false),
            }
        } else if self.dbs.iter().filter(|(k, d)| open_file(k, d)).count() >= MAX_OPEN_FILES {
            // Process-wide cap: first come, first served among the databases waiting for a file.
            let now = std::time::Instant::now();
            self.waiters.retain(|(_, asked)| now.duration_since(*asked) < std::time::Duration::from_secs(1));
            match self.waiters.iter_mut().find(|(k, _)| k == key) {
                Some(w) => w.1 = now,
                None => self.waiters.push((key.clone(), now)),
            }
            if self.waiters.first().map(|(k, _)| k) != Some(key) {
                return Ok(false);
            }
            match idle_victim(&self.dbs, false) {
                Some(v) => Some(v),
                None => return Ok(false),
            }
        } else {
            None
        };
        self.waiters.retain(|(k, _)| k != key);
        if let Some(victim) = victim {
            // Dropping it checkpoints and closes the file.
            drop(self.dbs.get_mut(&victim).and_then(|d| d.db.take()));
        }
        let (fresh, first, known) = match self.dbs.get(key) {
            Some(d) => (d.fresh, !d.opened, d.path.clone()),
            None => return Err(unknown("no such database")),
        };
        // A new database gets its catalog row and file only now that it has a file to use.
        let path = match known {
            Some(path) => path,
            None => match self.file_of(key, true) {
                Ok(Some(path)) => path,
                Ok(None) => return Err(unknown("storage went away")),
                Err(e) => return Err(unknown(&e)),
            },
        };
        let (db, path) = match Database::open(&path) {
            Ok(db) => (db, Some(path)),
            // Only a first open of a damaged file, or one from a newer build, falls back: this
            // database lives in memory for this run and the file is left as it is (as
            // SITE-STORAGE does for localStorage). Any other failure fails the request.
            Err(IdbError::Damaged(e)) if first && !fresh => {
                tracing::warn!(error = %e, "IndexedDB file could not be opened; using memory for it");
                (Database::open_in_memory().map_err(storage_err)?, None)
            }
            Err(e) => return Err(storage_err(e)),
        };
        if let Some(entry) = self.dbs.get_mut(key) {
            entry.db = Some(db);
            entry.path = path;
            entry.fresh = false;
            entry.opened = true;
        }
        self.measure(key);
        Ok(true)
    }

    /// Add the database's entry if it has none. A new one is refused past [`MAX_DATABASES`].
    fn entry(&mut self, key: &DbKey) -> Result<(), Value> {
        if self.dbs.contains_key(key) {
            return Ok(());
        }
        let unknown = |e: String| err("UnknownError", &e);
        let path = self.file_of(key, false).map_err(unknown)?;
        let disk = self.dir.is_some();
        if path.is_none() {
            let made = match &self.catalog {
                Some(c) => c
                    .query_row("SELECT count(*) FROM dbs WHERE partition = ?1", [&key.0], |r| r.get::<_, i64>(0))
                    .map_err(|e| unknown(e.to_string()))?,
                None => 0,
            };
            let pending = self.dbs.iter().filter(|((p, _), d)| *p == key.0 && (d.fresh || !disk)).count();
            if made as usize + pending >= MAX_DATABASES {
                return Err(err("QuotaExceededError", "This site has too many databases."));
            }
        }
        let db = if disk { None } else { Some(Database::open_in_memory().map_err(storage_err)?) };
        let new = path.is_none();
        self.dbs.insert(
            key.clone(),
            Db { path, db, sched: Scheduler::default(), conns: BTreeSet::new(), last_used: 0, doomed: false, fresh: disk && new, new, opened: false },
        );
        Ok(())
    }

    /// Drop the entry of an open that failed or gave up, if nothing else uses it; a database
    /// that open was making goes entirely (no file, no catalog row, no count).
    fn drop_unused(&mut self, key: &DbKey) {
        let Some(d) = self.dbs.get(key) else { return };
        if !d.conns.is_empty() || self.txns.values().any(|t| t.db == *key) {
            return;
        }
        if d.new {
            self.dbs.remove(key);
            self.forget(key);
        } else if d.path.is_some() {
            self.dbs.remove(key);
        }
    }

    fn quota(&self) -> u64 {
        self.quota_override.unwrap_or(QUOTA_BYTES)
    }

    /// A site's catalog rows and files.
    fn site_rows(&self, site: &str) -> Result<Vec<(DbKey, PathBuf)>, String> {
        let (Some(dir), Some(catalog)) = (&self.dir, &self.catalog) else { return Ok(Vec::new()) };
        let mut stmt = catalog
            .prepare_cached("SELECT n, partition, name FROM dbs WHERE partition = ?1 OR (partition >= ?2 AND partition < ?3)")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![site, format!("{site} "), format!("{site}!")], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (n, partition, name) = row.map_err(|e| e.to_string())?;
            out.push(((partition, name), dir.join(format!("{n}.sqlite"))));
        }
        Ok(out)
    }

    fn drop_row(&self, key: &DbKey) {
        if let Some(catalog) = &self.catalog {
            let _ = catalog.execute("DELETE FROM dbs WHERE partition = ?1 AND name = ?2", params![key.0, key.1]);
        }
    }

    /// Count a site's databases, once per run. Each closed file is opened, which replays a WAL a
    /// crash left (so nothing counts twice), and measured. A file whose first upgrade never
    /// committed (version 0) is deleted, and a row whose file is gone is dropped.
    fn load_site(&mut self, site: &str) {
        if self.sizes.contains_key(site) {
            return;
        }
        let mut sizes = HashMap::new();
        for (key, path) in self.site_rows(site).unwrap_or_default() {
            if let Some(db) = self.db(&key) {
                sizes.insert(key, db.in_use_bytes());
                continue;
            }
            if !path.exists() {
                self.drop_row(&key);
                continue;
            }
            match Database::open(&path) {
                Ok(db) if db.version().unwrap_or(0) == 0 => {
                    drop(db);
                    match backend::delete_database(&path) {
                        Ok(()) => self.drop_row(&key),
                        Err(_) => {
                            sizes.insert(key, file_bytes(&path));
                        }
                    }
                }
                Ok(db) => {
                    sizes.insert(key, db.in_use_bytes());
                }
                Err(_) => {
                    sizes.insert(key, file_bytes(&path));
                }
            }
        }
        self.sizes.insert(site.to_string(), sizes);
    }

    /// Record what an open database holds now.
    fn measure(&mut self, key: &DbKey) {
        let Some(bytes) = self.db(key).map(Database::in_use_bytes) else { return };
        let site = site_of(&key.0).to_string();
        self.load_site(&site);
        if let Some(sizes) = self.sizes.get_mut(&site) {
            sizes.insert(key.clone(), bytes);
        }
    }

    fn counted(&self, key: &DbKey) -> u64 {
        self.sizes.get(site_of(&key.0)).and_then(|s| s.get(key)).copied().unwrap_or(0)
    }

    /// What a top-level site keeps: each database's pages in use, and its catalog row.
    fn usage(&mut self, site: &str) -> u64 {
        self.load_site(site);
        self.sizes.get(site).map_or(0, |s| s.iter().map(|(k, bytes)| bytes + row_bytes(k)).sum())
    }

    fn db(&self, key: &DbKey) -> Option<&Database> {
        self.dbs.get(key).and_then(|d| d.db.as_ref())
    }

    fn open(&mut self, realm: u64, partition: &str, args: &Value) -> Value {
        let key: DbKey = (partition.to_string(), text(args, "name").to_string());
        if key.1.len() > MAX_NAME_BYTES {
            return err("QuotaExceededError", "The name is too long.");
        }
        let requested = args.get("version").and_then(Value::as_f64);
        let site = site_of(partition).to_string();
        self.load_site(&site);
        if let Err(e) = self.entry(&key) {
            return e;
        }
        match self.ensure_open(&key) {
            Ok(true) => {
                self.open_waits.remove(&(realm, key.clone()));
            }
            Ok(false) => {
                let since = *self.open_waits.entry((realm, key.clone())).or_insert_with(std::time::Instant::now);
                if since.elapsed() >= self.wait_limit() {
                    self.open_waits.remove(&(realm, key.clone()));
                    self.drop_unused(&key);
                    return err("UnknownError", "Too many databases are open.");
                }
                return json!({ "wait": true });
            }
            Err(e) => {
                self.open_waits.remove(&(realm, key.clone()));
                self.drop_unused(&key);
                return e;
            }
        }
        // A new database is charged now that it has a file: refused (and deleted) past the quota.
        if self.dbs.get(&key).is_some_and(|d| d.new) {
            let quota = self.quota();
            if self.usage(&site) > quota {
                self.drop_unused(&key);
                return err("QuotaExceededError", "The site's storage quota is used up.");
            }
            if let Some(d) = self.dbs.get_mut(&key) {
                d.new = false;
            }
        }
        let current = match self.db(&key).map(Database::version) {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                self.drop_unused(&key);
                return storage_err(e);
            }
            None => return err("UnknownError", "the database is not open"),
        };
        if requested.is_some_and(|v| (v as u64) < current) {
            self.drop_unused(&key);
            return err("VersionError", "The requested version is less than the existing version.");
        }
        let target = requested.map_or(current.max(1), |v| v as u64);
        if target == current {
            let conn = self.next_id();
            self.conns.insert(conn, Conn { db: key.clone(), realm });
            if let Some(d) = self.dbs.get_mut(&key) {
                d.conns.insert(conn);
            }
            let mut answer = self.schema(conn);
            answer["conn"] = json!(conn);
            return answer;
        }
        // An upgrade: every other connection must close first, and nothing may be running.
        let entry = &self.dbs[&key];
        if !entry.conns.is_empty() {
            return json!({ "blocked": entry.conns.iter().collect::<Vec<_>>(), "old": current, "version": target });
        }
        if self.txns.values().any(|t| t.db == key) {
            return json!({ "wait": true });
        }
        let conn = self.next_id();
        let txn = self.next_id();
        self.conns.insert(conn, Conn { db: key.clone(), realm });
        self.txns.insert(txn, Txn { db: key.clone(), conn, mode: Mode::VersionChange, scope: BTreeSet::new(), started: true, waiting_since: None, lost: false });
        let begun = {
            let d = self.dbs.get_mut(&key).expect("entry");
            d.conns.insert(conn);
            d.sched.add(txn, Mode::VersionChange, std::iter::empty());
            d.sched.start_ready();
            let db = d.db.as_ref().expect("open");
            db.begin().and_then(|_| db.set_version(target))
        };
        if let Err(e) = begun {
            self.finish(txn, false);
            self.close_conn(conn);
            return storage_err(e);
        }
        self.measure(&key);
        let mut answer = self.schema(conn);
        answer["conn"] = json!(conn);
        answer["txn"] = json!(txn);
        answer["old"] = json!(current);
        answer
    }

    fn schema(&mut self, conn: u64) -> Value {
        let Some(key) = self.conns.get(&conn).map(|c| c.db.clone()) else { return err("InvalidStateError", "closed") };
        match self.ensure_open(&key) {
            Ok(true) => {}
            Ok(false) => return json!({ "wait": true }),
            Err(e) => return e,
        }
        let Some(db) = self.db(&key) else { return err("UnknownError", "closed") };
        let read = || -> backend::Result<Value> {
            let mut stores = Vec::new();
            for s in db.stores()? {
                let indexes: Vec<Value> = db
                    .indexes(s.id)?
                    .into_iter()
                    .map(|i| json!({ "id": i.id, "name": i.name, "keyPath": i.key_path, "unique": i.unique, "multiEntry": i.multi_entry }))
                    .collect();
                stores.push(json!({ "id": s.id, "name": s.name, "keyPath": s.key_path, "autoIncrement": s.auto_increment, "indexes": indexes }));
            }
            Ok(json!({ "version": db.version()?, "stores": stores }))
        };
        read().unwrap_or_else(storage_err)
    }

    fn close_conn(&mut self, conn: u64) {
        let Some(c) = self.conns.remove(&conn) else { return };
        self.failed.retain(|_, (owner, _)| *owner != conn);
        let txns: Vec<u64> = self.txns.iter().filter(|(_, t)| t.conn == conn).map(|(id, _)| *id).collect();
        for txn in txns {
            self.finish(txn, false);
        }
        let idle = match self.dbs.get_mut(&c.db) {
            Some(d) => {
                d.conns.remove(&conn);
                d.conns.is_empty() && (d.path.is_some() || d.doomed)
            }
            None => false,
        };
        // The last connection went: close the file (dropping it empties the WAL).
        if idle && !self.txns.values().any(|t| t.db == c.db) {
            if let Some(d) = self.dbs.remove(&c.db) {
                // A database that fell back to memory leaves its (damaged) file alone.
                let doomed = d.doomed && d.path.is_some();
                drop(d);
                if doomed {
                    self.forget(&c.db);
                }
            }
        }
    }

    /// Delete a closed database's file and its catalog entry, and stop counting it.
    fn forget(&mut self, key: &DbKey) {
        if let Ok(Some(path)) = self.file_of(key, false) {
            if let Err(e) = backend::delete_database(&path) {
                tracing::warn!(error = %e, "IndexedDB file could not be deleted");
                return;
            }
            self.drop_row(key);
        }
        if let Some(sizes) = self.sizes.get_mut(site_of(&key.0)) {
            sizes.remove(key);
        }
    }

    fn close_all(&mut self) {
        let conns: Vec<u64> = self.conns.keys().copied().collect();
        for conn in conns {
            self.close_conn(conn);
        }
        for (_, d) in self.dbs.drain() {
            if let Some(db) = d.db {
                db.checkpoint();
            }
        }
        self.sizes.clear();
        self.waiters.clear();
        self.open_waits.clear();
        self.failed.clear();
    }

    fn delete_database(&mut self, partition: &str, args: &Value) -> Value {
        let key: DbKey = (partition.to_string(), text(args, "name").to_string());
        if let Some(d) = self.dbs.get(&key) {
            if !d.conns.is_empty() {
                return json!({ "blocked": d.conns.iter().collect::<Vec<_>>() });
            }
            if self.txns.values().any(|t| t.db == key) {
                return json!({ "wait": true });
            }
        }
        let held = self.dbs.remove(&key);
        let old = match held.as_ref().and_then(|d| d.db.as_ref()) {
            Some(db) => db.version().unwrap_or(0),
            None => 0,
        };
        drop(held);
        let path = match self.file_of(&key, false) {
            Ok(path) => path,
            Err(e) => return err("UnknownError", &e),
        };
        let Some(path) = path else {
            self.forget(&key);
            return json!({ "old": old });
        };
        let old = if old > 0 {
            old
        } else {
            Database::open(&path).and_then(|db| db.version()).unwrap_or(0)
        };
        if let Err(e) = backend::delete_database(&path) {
            return err("UnknownError", &e.to_string());
        }
        self.forget(&key);
        json!({ "old": old })
    }

    fn databases(&mut self, partition: &str) -> Value {
        let mut out = Vec::new();
        let files = self.catalog_files().unwrap_or_default();
        for ((p, name), path) in files {
            if p != partition {
                continue;
            }
            let version = match self.dbs.get(&(p.clone(), name.clone())).and_then(|d| d.db.as_ref()) {
                Some(db) => db.version().unwrap_or(0),
                None => Database::open(&path).and_then(|db| db.version()).unwrap_or(0),
            };
            if version > 0 {
                out.push(json!({ "name": name, "version": version }));
            }
        }
        if self.dir.is_none() {
            for ((p, name), d) in &self.dbs {
                let version = d.db.as_ref().and_then(|db| db.version().ok()).unwrap_or(0);
                if p == partition && version > 0 {
                    out.push(json!({ "name": name, "version": version }));
                }
            }
        }
        json!({ "list": out })
    }

    fn new_txn(&mut self, args: &Value) -> Value {
        let conn = id(args, "conn");
        let Some(key) = self.conns.get(&conn).map(|c| c.db.clone()) else { return err("InvalidStateError", "closed") };
        let mode = if text(args, "mode") == "readwrite" { Mode::ReadWrite } else { Mode::ReadOnly };
        let scope: Vec<String> = args
            .get("scope")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let txn = self.next_id();
        self.txns.insert(txn, Txn { db: key.clone(), conn, mode, scope: scope.iter().cloned().collect(), started: false, waiting_since: None, lost: false });
        if let Some(d) = self.dbs.get_mut(&key) {
            d.sched.add(txn, mode, scope);
        }
        json!({ "txn": txn })
    }

    /// Whether `txn` runs now. Starts every transaction of its database that may.
    fn start(&mut self, txn: u64) -> Value {
        if let Some((_, answer)) = self.failed.remove(&txn) {
            return answer;
        }
        let Some(key) = self.txns.get(&txn).map(|t| t.db.clone()) else { return err("InvalidStateError", "finished") };
        if self.txns[&txn].started {
            return json!({ "running": true });
        }
        let limit = self.wait_limit();
        match self.ensure_open(&key) {
            Ok(true) => {
                if let Some(t) = self.txns.get_mut(&txn) {
                    t.waiting_since = None;
                }
            }
            Ok(false) => {
                let t = self.txns.get_mut(&txn).expect("checked");
                let since = *t.waiting_since.get_or_insert_with(std::time::Instant::now);
                if since.elapsed() >= limit {
                    self.fail(txn);
                    return err("UnknownError", "Too many databases are open.");
                }
                return json!({ "running": false });
            }
            Err(e) => return e,
        }
        let ready = match self.dbs.get_mut(&key) {
            Some(d) => d.sched.start_ready(),
            None => return err("UnknownError", "closed"),
        };
        for id in ready {
            let write = matches!(self.txns.get(&id).map(|t| t.mode), Some(Mode::ReadWrite));
            if write {
                if let Some(Err(e)) = self.db(&key).map(|db| db.begin()) {
                    // Never run a writer on auto-commit: it fails, and its turn passes on.
                    tracing::warn!(error = %e, "IndexedDB transaction could not start");
                    let conn = self.txns.get(&id).map_or(0, |t| t.conn);
                    self.fail(id);
                    self.failed.insert(id, (conn, storage_err(e)));
                    continue;
                }
            }
            if let Some(t) = self.txns.get_mut(&id) {
                t.started = true;
            }
        }
        if let Some((_, answer)) = self.failed.remove(&txn) {
            return answer;
        }
        json!({ "running": self.txns.get(&txn).is_some_and(|t| t.started) })
    }

    fn wait_limit(&self) -> std::time::Duration {
        self.wait_override.unwrap_or(WAIT_LIMIT)
    }

    /// Drop a transaction that never ran (its BEGIN failed, or it waited too long).
    fn fail(&mut self, txn: u64) {
        if let Some(t) = self.txns.remove(&txn) {
            if let Some(d) = self.dbs.get_mut(&t.db) {
                d.sched.finish(txn);
            }
        }
    }

    fn finish(&mut self, txn: u64, commit: bool) -> Value {
        let Some(t) = self.txns.remove(&txn) else { return json!({}) };
        let mut answer = json!({});
        let mut doomed = false;
        if t.started && t.mode != Mode::ReadOnly {
            if let Some(db) = self.db(&t.db) {
                // A transaction SQLite already ended commits nothing: its writes are gone.
                let lost = t.lost || !db.in_transaction();
                if commit && !lost {
                    if let Err(e) = db.commit() {
                        let _ = db.rollback();
                        answer = storage_err(e);
                    }
                } else {
                    let undone = db.rollback();
                    if commit {
                        answer = lost_err();
                    } else if let Err(e) = undone {
                        answer = storage_err(e);
                    }
                }
                // The spec: an upgrade of a new database that does not commit deletes it.
                let failed = !commit || answer.get("e").is_some();
                doomed = t.mode == Mode::VersionChange && failed && db.version().unwrap_or(0) == 0;
            }
            self.measure(&t.db);
        }
        if doomed {
            if let Some(d) = self.dbs.get_mut(&t.db) {
                d.doomed = true;
            }
        }
        if let Some(d) = self.dbs.get_mut(&t.db) {
            d.sched.finish(txn);
        }
        answer
    }

    fn data(&mut self, op: &str, args: &Value) -> Value {
        let txn = id(args, "txn");
        let Some(t) = self.txns.get(&txn) else { return err("TransactionInactiveError", "The transaction has finished.") };
        if !t.started {
            return err("TransactionInactiveError", "The transaction has not started.");
        }
        let key = t.db.clone();
        let (mode, scope, lost) = (t.mode, t.scope.clone(), t.lost);
        // The page's bindings are not trusted: mode is checked here, scope in `request`.
        if SCHEMA_OPS.contains(&op) && mode != Mode::VersionChange {
            return err("InvalidStateError", "Not in a version change transaction.");
        }
        if WRITE_OPS.contains(&op) && mode == Mode::ReadOnly {
            return err("ReadOnlyError", "The transaction is read-only.");
        }
        if NAMED_OPS.contains(&op) && text(args, "name").len() > MAX_NAME_BYTES {
            return err("QuotaExceededError", "The name is too long.");
        }
        let writer = mode != Mode::ReadOnly;
        let grows = SCHEMA_OPS.contains(&op) || WRITE_OPS.contains(&op);
        let used = if grows { self.usage(site_of(&key.0)) } else { 0 };
        let budget = Budget { used, before: self.counted(&key), quota: self.quota() };
        let Some(db) = self.db(&key) else { return err("UnknownError", "the database is not open") };
        // Nothing runs on auto-commit: once SQLite has ended a writer's transaction (a full
        // disk, an I/O error), the transaction fails and takes no more requests.
        let (answer, now_lost) = if lost || (writer && !db.in_transaction()) {
            (lost_err(), true)
        } else {
            let (answer, undo_failed) = request(db, op, args, mode, &scope, &budget);
            (answer, undo_failed || (writer && !db.in_transaction()))
        };
        if now_lost {
            if let Some(t) = self.txns.get_mut(&txn) {
                t.lost = true;
            }
        }
        if writer {
            self.measure(&key);
        }
        answer
    }
}

const SCHEMA_OPS: &[&str] = &["createStore", "deleteStore", "renameStore", "createIndex", "deleteIndex", "renameIndex", "addIndexEntries"];
const WRITE_OPS: &[&str] = &["put", "delete", "clear", "nextKey"];
const INDEX_OPS: &[&str] = &["iget", "igetAll", "icount", "istep", "deleteIndex", "renameIndex", "addIndexEntries"];
const NAMED_OPS: &[&str] = &["createStore", "renameStore", "createIndex", "renameIndex"];

/// One data or schema request in a running transaction. A request that writes runs in a
/// savepoint: if it fails, or leaves the site past its quota, it is undone whole.
fn request(db: &Database, op: &str, args: &Value, mode: Mode, scope: &BTreeSet<String>, budget: &Budget) -> (Value, bool) {
    match request_inner(db, op, args, mode, scope, budget) {
        Ok(answer) => (answer, false),
        // The request could not be undone: the transaction takes nothing more.
        Err(answer) => (answer, true),
    }
}

/// `Err`: a request that had to be undone could not be.
fn request_inner(db: &Database, op: &str, args: &Value, mode: Mode, scope: &BTreeSet<String>, budget: &Budget) -> Result<Value, Value> {
    let store = int(args, "store");
    let index = int(args, "index");
    if op != "createStore" {
        let owner = match db.stores() {
            Err(e) => return Ok(storage_err(e)),
            Ok(stores) => {
                if INDEX_OPS.contains(&op) {
                    stores.into_iter().find(|s| db.indexes(s.id).map(|ix| ix.iter().any(|i| i.id == index)).unwrap_or(false))
                } else {
                    stores.into_iter().find(|s| s.id == store)
                }
            }
        };
        match owner {
            None => return Ok(err("NotFoundError", "The object store or index was not found.")),
            Some(s) if mode != Mode::VersionChange && !scope.contains(&s.name) => {
                return Ok(err("NotFoundError", "The object store is not in the transaction's scope."));
            }
            Some(_) => {}
        }
    }
    if op == "put" {
        // Every index the put writes must be one of the store's own.
        let own: Vec<i64> = match db.indexes(store) {
            Ok(ix) => ix.into_iter().map(|i| i.id).collect(),
            Err(e) => return Ok(storage_err(e)),
        };
        let named = args.get("indexKeys").and_then(Value::as_array).into_iter().flatten();
        if named.map(|e| e.get(0).and_then(Value::as_i64)).any(|id| !id.is_some_and(|id| own.contains(&id))) {
            return Ok(err("NotFoundError", "An index is not the object store's."));
        }
        if text(args, "value").len() > MAX_VALUE_BYTES {
            return Ok(err("QuotaExceededError", "The value is too large."));
        }
    }
    let Some(range) = range_from(args.get("range").unwrap_or(&Value::Null)) else {
        return Ok(err("DataError", "bad range"));
    };
    let count = args.get("count").and_then(Value::as_u64).map(|c| c.min(u32::MAX as u64) as u32);
    let dir = direction(args.get("dir").unwrap_or(&Value::Null));
    let grows = SCHEMA_OPS.contains(&op) || WRITE_OPS.contains(&op);
    if grows {
        if let Err(e) = db.savepoint() {
            return Ok(storage_err(e));
        }
    }
    let run = || -> backend::Result<Value> {
        Ok(match op {
            "createStore" => {
                let kp = args.get("keyPath").and_then(Value::as_str);
                let auto = args.get("autoIncrement").and_then(Value::as_bool).unwrap_or(false);
                json!({ "id": db.create_store(text(args, "name"), kp, auto)? })
            }
            "deleteStore" => {
                db.delete_store(store)?;
                json!({})
            }
            "renameStore" => {
                db.rename_store(store, text(args, "name"))?;
                json!({})
            }
            "createIndex" => {
                let unique = args.get("unique").and_then(Value::as_bool).unwrap_or(false);
                let multi = args.get("multiEntry").and_then(Value::as_bool).unwrap_or(false);
                json!({ "id": db.create_index(store, text(args, "name"), text(args, "keyPath"), unique, multi)? })
            }
            "addIndexEntries" => {
                let entries: Vec<(Vec<u8>, Vec<u8>)> = args
                    .get("entries")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|e| Some((encoded(e.get(0)?)?, encoded(e.get(1)?)?))).collect())
                    .unwrap_or_default();
                db.add_index_entries(index, &entries)?;
                json!({})
            }
            "deleteIndex" => {
                db.delete_index(index)?;
                json!({})
            }
            "renameIndex" => {
                db.rename_index(index, text(args, "name"))?;
                json!({})
            }
            "nextKey" => json!({ "key": db.generate_key(store)? }),
            "put" => {
                let Some(k) = args.get("key").and_then(key_from_json) else {
                    return Err(IdbError::Storage("bad key".into()));
                };
                let index_keys: Vec<(i64, Vec<Vec<u8>>)> = args
                    .get("indexKeys")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|e| {
                                let id = e.get(0)?.as_i64()?;
                                let keys = e.get(1)?.as_array()?.iter().filter_map(encoded).collect();
                                Some((id, keys))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let no_overwrite = args.get("noOverwrite").and_then(Value::as_bool).unwrap_or(false);
                db.put(store, &k.encode(), text(args, "value"), &index_keys, no_overwrite)?;
                if args.get("bump").and_then(Value::as_bool).unwrap_or(false) {
                    if let Key::Number(n) = k {
                        db.note_explicit_key(store, n)?;
                    }
                }
                json!({})
            }
            "get" => match db.get(store, &range)? {
                Some((k, v)) => json!({ "k": decoded(&k), "v": v }),
                None => json!({}),
            },
            "getAll" => {
                let rows = db.get_all(store, &range, count, dir)?;
                json!({ "r": rows.iter().map(|(k, v)| json!([decoded(k), v])).collect::<Vec<_>>() })
            }
            "count" => json!({ "n": db.count(store, &range)? }),
            "delete" => {
                db.delete(store, &range)?;
                json!({})
            }
            "clear" => {
                db.clear(store)?;
                json!({})
            }
            "iget" => match db.index_get_all(index, &range, Some(1), Direction::Next)?.into_iter().next() {
                Some((k, p, v)) => json!({ "k": decoded(&k), "p": decoded(&p), "v": v }),
                None => json!({}),
            },
            "igetAll" => {
                let rows = db.index_get_all(index, &range, count, dir)?;
                json!({ "r": rows.iter().map(|(k, p, v)| json!([decoded(k), decoded(p), v])).collect::<Vec<_>>() })
            }
            "icount" => json!({ "n": db.index_count(index, &range)? }),
            "step" => {
                let mut after = args.get("after").and_then(encoded);
                let mut found = None;
                for _ in 0..count.unwrap_or(1).max(1) {
                    found = db.store_step(store, &range, dir, after.as_deref())?;
                    match &found {
                        Some((k, _)) => after = Some(k.clone()),
                        None => break,
                    }
                }
                match found {
                    Some((k, v)) => json!({ "k": decoded(&k), "p": decoded(&k), "v": v }),
                    None => json!({}),
                }
            }
            "istep" => {
                let mut after: Option<(Vec<u8>, Vec<u8>)> = match (args.get("after").and_then(encoded), args.get("afterP").and_then(encoded)) {
                    (Some(k), Some(p)) => Some((k, p)),
                    _ => None,
                };
                let mut found = None;
                for _ in 0..count.unwrap_or(1).max(1) {
                    found = db.index_step(index, &range, dir, after.as_ref().map(|(k, p)| (k.as_slice(), p.as_slice())))?;
                    match &found {
                        Some((k, p, _)) => after = Some((k.clone(), p.clone())),
                        None => break,
                    }
                }
                match found {
                    Some((k, p, v)) => json!({ "k": decoded(&k), "p": decoded(&p), "v": v }),
                    None => json!({}),
                }
            }
            _ => return Err(IdbError::Storage(format!("unknown operation {op}"))),
        })
    };
    let done = run();
    if !grows {
        return Ok(done.unwrap_or_else(storage_err));
    }
    match done {
        Err(e) => {
            if db.in_transaction() && db.undo().is_err() {
                return Err(storage_err(e));
            }
            Ok(storage_err(e))
        }
        Ok(answer) => {
            let now = db.in_use_bytes();
            if now > budget.before && budget.used.saturating_sub(budget.before) + now > budget.quota {
                let refused = err("QuotaExceededError", "The site's storage quota is used up.");
                return if db.undo().is_ok() { Ok(refused) } else { Err(refused) };
            }
            // A request whose changes cannot be released is not undone either: lose the transaction.
            db.release().map(|()| answer).map_err(storage_err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// The host is process-wide: tests that drive it run one at a time.
    fn serial() -> MutexGuard<'static, ()> {
        static SERIAL: Mutex<()> = Mutex::new(());
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn call(realm: &Realm, op: &str, args: Value) -> Value {
        call_in(realm, "p", op, args)
    }

    fn call_in(realm: &Realm, partition: &str, op: &str, args: Value) -> Value {
        serde_json::from_str(&realm.call(partition, op, &args.to_string())).unwrap()
    }

    #[test]
    fn keys_cross_as_tagged_json_both_ways() {
        for k in [
            Key::Number(-1.5),
            Key::Number(f64::NEG_INFINITY),
            Key::Date(5.0),
            Key::String(vec![0xD800, 0x41]),
            Key::Binary(vec![0, 255]),
            Key::Array(vec![Key::Number(1.0), Key::Array(vec![])]),
        ] {
            let back = key_from_json(&key_to_json(&k)).unwrap();
            assert_eq!(back, k);
        }
        assert!(key_from_json(&json!(["n", "NaN"])).is_none());
        let mut deep = json!(["n", "1"]);
        for _ in 0..crate::key::MAX_DEPTH {
            deep = json!(["a", [deep]]);
        }
        assert!(key_from_json(&deep).is_some());
        assert!(key_from_json(&json!(["a", [deep]])).is_none(), "one level past the cap");
    }

    /// One test drives the shared host (it is process-wide): memory mode, then disk with the cap.
    #[test]
    fn open_upgrade_put_get_and_the_file_cap() {
        let _serial = serial();
        set_dir(None).unwrap();
        let realm = Realm::new();
        let opened = call(&realm, "open", json!({ "name": "a", "version": 1 }));
        let (conn, txn) = (opened["conn"].as_u64().unwrap(), opened["txn"].as_u64().unwrap());
        assert_eq!(opened["old"], json!(0));
        let store = call(&realm, "createStore", json!({ "txn": txn, "name": "s" }))["id"].as_i64().unwrap();
        let other = call(&realm, "createStore", json!({ "txn": txn, "name": "o" }))["id"].as_i64().unwrap();
        let other_index = call(&realm, "createIndex", json!({ "txn": txn, "store": other, "name": "oi", "keyPath": "\"x\"" }))["id"].as_i64().unwrap();
        call(&realm, "put", json!({ "txn": txn, "store": store, "key": ["n", "1"], "value": "v" }));
        assert_eq!(call(&realm, "commit", json!({ "txn": txn })), json!({}));

        // The host enforces mode and scope whatever the bindings send.
        let ro = call(&realm, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["txn"].as_u64().unwrap();
        call(&realm, "start", json!({ "txn": ro }));
        let one = json!({ "l": ["n", "1"], "u": ["n", "1"] });
        assert_eq!(call(&realm, "put", json!({ "txn": ro, "store": store, "key": ["n", "2"], "value": "x" }))["e"], json!("ReadOnlyError"));
        assert_eq!(call(&realm, "clear", json!({ "txn": ro, "store": store }))["e"], json!("ReadOnlyError"));
        assert_eq!(call(&realm, "createStore", json!({ "txn": ro, "name": "z" }))["e"], json!("InvalidStateError"));
        assert_eq!(call(&realm, "get", json!({ "txn": ro, "store": other, "range": one }))["e"], json!("NotFoundError"));
        call(&realm, "commit", json!({ "txn": ro }));
        let rw = call(&realm, "txn", json!({ "conn": conn, "mode": "readwrite", "scope": ["s"] }))["txn"].as_u64().unwrap();
        assert_eq!(call(&realm, "start", json!({ "txn": rw }))["running"], json!(true));
        assert_eq!(call(&realm, "put", json!({ "txn": rw, "store": other, "key": ["n", "2"], "value": "x" }))["e"], json!("NotFoundError"));
        assert_eq!(call(&realm, "deleteStore", json!({ "txn": rw, "store": store }))["e"], json!("InvalidStateError"));
        // A put on "s" may not add entries to an index of "o", outside the scope.
        let stray = json!({ "txn": rw, "store": store, "key": ["n", "9"], "value": "x", "indexKeys": [[other_index, [["n", "1"]]]] });
        assert_eq!(call(&realm, "put", stray)["e"], json!("NotFoundError"));
        assert_eq!(call(&realm, "put", json!({ "txn": rw, "store": store, "key": ["n", "2"], "value": "x" })), json!({}));

        // Quota: a put past the site's bytes, or a value past the limit, is refused.
        let used = host().usage("p");
        host().quota_override = Some(used + (64 << 10));
        assert_eq!(call(&realm, "put", json!({ "txn": rw, "store": store, "key": ["n", "3"], "value": "y".repeat(1000) })), json!({}));
        let big = call(&realm, "put", json!({ "txn": rw, "store": store, "key": ["n", "4"], "value": "y".repeat(200_000) }));
        assert_eq!(big["e"], json!("QuotaExceededError"));
        host().quota_override = None;
        call(&realm, "commit", json!({ "txn": rw }));

        // A writer whose BEGIN fails does not run on auto-commit: it fails.
        let key: DbKey = ("p".into(), "a".into());
        host().dbs[&key].db.as_ref().unwrap().begin().unwrap();
        let rw = call(&realm, "txn", json!({ "conn": conn, "mode": "readwrite", "scope": ["s"] }))["txn"].as_u64().unwrap();
        assert!(call(&realm, "start", json!({ "txn": rw }))["e"].is_string());
        assert_eq!(call(&realm, "put", json!({ "txn": rw, "store": store, "key": ["n", "5"], "value": "x" }))["e"], json!("TransactionInactiveError"));
        host().dbs[&key].db.as_ref().unwrap().rollback().unwrap();

        // A partition may have at most MAX_DATABASES databases.
        for i in 0..MAX_DATABASES {
            let opened = call_in(&realm, "m", "open", json!({ "name": format!("m{i}"), "version": 1 }));
            call_in(&realm, "m", "commit", json!({ "txn": opened["txn"] }));
            call_in(&realm, "m", "close", json!({ "conn": opened["conn"] }));
        }
        assert_eq!(call_in(&realm, "m", "open", json!({ "name": "one-more", "version": 1 }))["e"], json!("QuotaExceededError"));
        let t = call(&realm, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["txn"].as_u64().unwrap();
        assert_eq!(call(&realm, "start", json!({ "txn": t }))["running"], json!(true));
        assert_eq!(call(&realm, "get", json!({ "txn": t, "store": store, "range": { "l": ["n", "1"], "u": ["n", "1"] } }))["v"], json!("v"));
        call(&realm, "commit", json!({ "txn": t }));
        // A second open at a higher version is blocked by the open connection.
        assert!(call(&realm, "open", json!({ "name": "a", "version": 2 }))["blocked"].is_array());
        assert_eq!(call(&realm, "open", json!({ "name": "a", "version": 0.5 }))["e"], json!("VersionError"));
        drop(realm);

        let dir = tempfile::tempdir().unwrap();
        set_dir(Some(dir.path())).unwrap();
        let realm = Realm::new();
        let mut conns = Vec::new();
        for i in 0..(MAX_OPEN_FILES + 4) {
            let opened = call(&realm, "open", json!({ "name": format!("db{i}"), "version": 1 }));
            let txn = opened["txn"].as_u64().expect("upgrade txn");
            call(&realm, "commit", json!({ "txn": txn }));
            conns.push(opened["conn"].as_u64().unwrap());
        }
        let open_files = host().dbs.values().filter(|d| d.db.is_some()).count();
        assert!(open_files <= MAX_FILES_PER_SITE, "one site holds {open_files} files");
        // An evicted database opens again for its next transaction.
        let t = call(&realm, "txn", json!({ "conn": conns[0], "mode": "readonly", "scope": [] }))["txn"].as_u64().unwrap();
        assert_eq!(call(&realm, "start", json!({ "txn": t }))["running"], json!(true));
        call(&realm, "commit", json!({ "txn": t }));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("1.sqlite")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(call(&realm, "databases", json!({}))["list"].as_array().unwrap().len(), MAX_OPEN_FILES + 4);

        // The site's share busy: its next transaction waits, while another site still gets files.
        let busy: Vec<u64> = conns[..MAX_FILES_PER_SITE]
            .iter()
            .map(|c| {
                let t = call(&realm, "txn", json!({ "conn": c, "mode": "readwrite", "scope": [] }))["txn"].as_u64().unwrap();
                assert_eq!(call(&realm, "start", json!({ "txn": t }))["running"], json!(true));
                t
            })
            .collect();
        let late = call(&realm, "txn", json!({ "conn": conns[MAX_FILES_PER_SITE], "mode": "readonly", "scope": [] }))["txn"].as_u64().unwrap();
        assert_eq!(call(&realm, "start", json!({ "txn": late }))["running"], json!(false));
        let q = "https://q.test https://q.test";
        let opened = call_in(&realm, q, "open", json!({ "name": "q", "version": 1 }));
        assert!(opened["txn"].is_u64(), "another site is not starved: {opened}");
        call_in(&realm, q, "commit", json!({ "txn": opened["txn"] }));
        call(&realm, "commit", json!({ "txn": busy[0] }));
        assert_eq!(call(&realm, "start", json!({ "txn": late }))["running"], json!(true));
        // A waiter fails after the bound instead of waiting forever.
        host().wait_override = Some(std::time::Duration::ZERO);
        let starved = call(&realm, "txn", json!({ "conn": conns[MAX_FILES_PER_SITE + 1], "mode": "readonly", "scope": [] }))["txn"].as_u64().unwrap();
        assert_eq!(call(&realm, "start", json!({ "txn": starved }))["e"], json!("UnknownError"));
        host().wait_override = None;
        for t in busy.iter().skip(1).chain([&late]) {
            call(&realm, "commit", json!({ "txn": t }));
        }

        // An aborted upgrade of a new database deletes it (spec), once its connection closes.
        let file = |name: &str| host().file_of(&("p".to_string(), name.to_string()), false).unwrap();
        let opened = call(&realm, "open", json!({ "name": "gone", "version": 1 }));
        let path = file("gone").unwrap();
        assert!(path.exists());
        call(&realm, "abort", json!({ "txn": opened["txn"] }));
        call(&realm, "close", json!({ "conn": opened["conn"] }));
        assert!(!path.exists());
        assert!(file("gone").is_none());

        // A damaged file: that database lives in memory this run, and the file is left as it is.
        let opened = call(&realm, "open", json!({ "name": "bad", "version": 1 }));
        call(&realm, "commit", json!({ "txn": opened["txn"] }));
        call(&realm, "close", json!({ "conn": opened["conn"] }));
        let path = file("bad").unwrap();
        std::fs::write(&path, b"not a database").unwrap();
        let opened = call(&realm, "open", json!({ "name": "bad", "version": 1 }));
        assert!(opened["txn"].is_u64(), "opened in memory, as new: {opened}");
        call(&realm, "commit", json!({ "txn": opened["txn"] }));
        call(&realm, "close", json!({ "conn": opened["conn"] }));
        assert_eq!(std::fs::read(&path).unwrap(), b"not a database");
        drop(realm);
        clear_all().unwrap();
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with(CATALOG))
            .collect();
        assert!(left.is_empty(), "left: {left:?}");
        set_dir(None).unwrap();
        delete_files(dir.path()).unwrap();
        assert!(!dir.path().join(CATALOG).exists());
    }

    /// A database "a" at version 1 with store "s", in `partition`; returns (conn, store id).
    fn new_db(realm: &Realm, partition: &str, name: &str) -> (u64, i64) {
        let opened = call_in(realm, partition, "open", json!({ "name": name, "version": 1 }));
        let txn = opened["txn"].as_u64().unwrap_or_else(|| panic!("upgrade: {opened}"));
        let store = call_in(realm, partition, "createStore", json!({ "txn": txn, "name": "s" }))["id"].as_i64().unwrap();
        assert_eq!(call_in(realm, partition, "commit", json!({ "txn": txn })), json!({}));
        (opened["conn"].as_u64().unwrap(), store)
    }

    fn writer(realm: &Realm, partition: &str, conn: u64) -> u64 {
        let t = call_in(realm, partition, "txn", json!({ "conn": conn, "mode": "readwrite", "scope": ["s"] }))["txn"].as_u64().unwrap();
        assert_eq!(call_in(realm, partition, "start", json!({ "txn": t }))["running"], json!(true));
        t
    }

    /// Puts 64 KiB values until the quota refuses one; returns how many went in.
    fn fill(realm: &Realm, partition: &str, conn: u64, store: i64, first: u32) -> u32 {
        let t = writer(realm, partition, conn);
        let mut n = 0;
        loop {
            let put = json!({ "txn": t, "store": store, "key": ["n", (first + n).to_string()], "value": "v".repeat(64 << 10) });
            let answer = call_in(realm, partition, "put", put);
            if answer["e"] == json!("QuotaExceededError") {
                break;
            }
            assert_eq!(answer, json!({}));
            n += 1;
            assert!(n < 200, "the quota never refused a put");
        }
        assert_eq!(call_in(realm, partition, "commit", json!({ "txn": t })), json!({}));
        n
    }

    #[test]
    fn a_clear_says_when_the_saved_files_are_out_of_reach() {
        let _serial = serial();
        set_dir(None).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let catalog = dir.path().join(CATALOG);
        std::fs::write(&catalog, b"this is not a database".repeat(200)).unwrap();
        assert!(set_dir(Some(dir.path())).is_err());
        set_dir(None).unwrap();
        assert!(clear_all().is_err(), "the files are still there");
        assert!(delete_files(dir.path()).is_err() && clear_all().is_err());
        std::fs::remove_file(&catalog).unwrap();
        set_dir(Some(dir.path())).unwrap();
        clear_all().unwrap();
        set_dir(None).unwrap();
        delete_files(dir.path()).unwrap();
        clear_all().unwrap();
    }

    /// A takeover leaves pages the databases they have in memory.
    #[test]
    fn databases_in_memory_stay_with_their_pages_until_a_clear() {
        let _serial = serial();
        let (dir, p) = (tempfile::tempdir().unwrap(), "https://qg.test https://qg.test");
        let names = |realm: &Realm| call_in(realm, p, "databases", json!({}))["list"].as_array().unwrap().len();
        set_dir(Some(dir.path())).unwrap();
        new_db(&Realm::new(), p, "saved");
        set_dir(None).unwrap();

        let realm = Realm::new();
        let (conn, _) = new_db(&realm, p, "a");
        set_dir(Some(dir.path())).unwrap();
        assert_eq!(disk_dir(), None);
        let t = writer(&realm, p, conn);
        assert_eq!(call_in(&realm, p, "commit", json!({ "txn": t })), json!({}), "the page goes on with what it has");
        // A clear reaches both, once it can, and from then on the files are used.
        let (catalog, aside) = (dir.path().join(CATALOG), dir.path().join("aside"));
        std::fs::rename(&catalog, &aside).unwrap();
        std::fs::create_dir(&catalog).unwrap();
        assert!(clear_all().is_err() && clear_all().is_err());
        std::fs::remove_dir(&catalog).unwrap();
        std::fs::rename(&aside, &catalog).unwrap();
        clear_all().unwrap();
        assert_eq!((names(&Realm::new()), disk_dir().as_deref()), (0, Some(dir.path())));

        // One that waits for the files takes the databases in memory with it.
        set_dir(None).unwrap();
        out_of_reach("another window has them");
        assert!(clear_all().is_err());
        new_db(&Realm::new(), p, "b");
        set_dir(Some(dir.path())).unwrap();
        assert_eq!((names(&Realm::new()), disk_dir().as_deref()), (0, Some(dir.path())));
        set_dir(None).unwrap();
    }

    /// A clear that could not reach the saved databases is done before they are used again.
    #[test]
    fn a_clear_out_of_reach_is_done_when_the_files_are_opened() {
        let _serial = serial();
        let dir = tempfile::tempdir().unwrap();
        let p = "https://qf.test https://qf.test";
        let saved = || {
            let realm = Realm::new();
            call_in(&realm, p, "databases", json!({}))["list"].as_array().map(Vec::len)
        };
        set_dir(Some(dir.path())).unwrap();
        let realm = Realm::new();
        new_db(&realm, p, "a");
        assert_eq!(saved(), Some(1));
        set_dir(None).unwrap();
        out_of_reach("another window has them");
        assert_eq!(clear_all(), Err("another window has them".to_string()));
        set_dir(Some(dir.path())).unwrap();
        assert_eq!(saved(), Some(0));
        new_db(&realm, p, "b");
        set_dir(None).unwrap();
        set_dir(Some(dir.path())).unwrap();
        assert_eq!(saved(), Some(1), "it is done once");
        set_dir(None).unwrap();
    }

    #[test]
    fn deleting_data_gives_quota_back_open_and_closed() {
        let _serial = serial();
        let dir = tempfile::tempdir().unwrap();
        set_dir(Some(dir.path())).unwrap();
        let realm = Realm::new();
        let p = "https://qa.test https://qa.test";
        let (conn, store) = new_db(&realm, p, "a");
        let used = host().usage("https://qa.test");
        host().quota_override = Some(used + (1 << 20));
        assert!(fill(&realm, p, conn, store, 0) >= 4);
        let t = writer(&realm, p, conn);
        assert_eq!(call_in(&realm, p, "clear", json!({ "txn": t, "store": store })), json!({}));
        call_in(&realm, p, "commit", json!({ "txn": t }));
        assert!(fill(&realm, p, conn, store, 1000) >= 4, "a cleared store takes data again");
        // The same once the database is closed and opened again.
        let t = writer(&realm, p, conn);
        call_in(&realm, p, "clear", json!({ "txn": t, "store": store }));
        call_in(&realm, p, "commit", json!({ "txn": t }));
        call_in(&realm, p, "close", json!({ "conn": conn }));
        let opened = call_in(&realm, p, "open", json!({ "name": "a", "version": 1 }));
        let conn = opened["conn"].as_u64().unwrap();
        assert!(fill(&realm, p, conn, store, 2000) >= 4, "a reopened cleared database takes data again");
        host().quota_override = None;
        drop(realm);
        set_dir(None).unwrap();
    }

    #[test]
    fn every_write_is_charged_and_names_are_capped() {
        let _serial = serial();
        let dir = tempfile::tempdir().unwrap();
        set_dir(Some(dir.path())).unwrap();
        let realm = Realm::new();
        let p = "https://qb.test https://qb.test";
        let (conn, store) = new_db(&realm, p, "a");
        let t = writer(&realm, p, conn);
        for k in 0..64 {
            call_in(&realm, p, "put", json!({ "txn": t, "store": store, "key": ["n", k.to_string()], "value": "x" }));
        }
        call_in(&realm, p, "commit", json!({ "txn": t }));
        call_in(&realm, p, "close", json!({ "conn": conn }));
        let used = host().usage("https://qb.test");
        host().quota_override = Some(used + (256 << 10));
        let opened = call_in(&realm, p, "open", json!({ "name": "a", "version": 2 }));
        let up = opened["txn"].as_u64().unwrap();
        let quota = json!("QuotaExceededError");
        // Store and index names, and index entries, grow the file: each is charged.
        let mut refused = false;
        for i in 0..64 {
            let made = call_in(&realm, p, "createStore", json!({ "txn": up, "name": format!("{i}{}", "n".repeat(MAX_NAME_BYTES - 8)) }));
            if made["e"] == quota {
                refused = true;
                break;
            }
            assert!(made["id"].is_i64(), "{made}");
        }
        assert!(refused, "store names were never charged");
        assert_eq!(call_in(&realm, p, "renameStore", json!({ "txn": up, "store": store, "name": "n".repeat(512 << 10) }))["e"], quota);
        let ix = call_in(&realm, p, "createIndex", json!({ "txn": up, "store": store, "name": "i", "keyPath": "\"x\"" }))["id"].as_i64().unwrap();
        assert_eq!(call_in(&realm, p, "renameIndex", json!({ "txn": up, "index": ix, "name": "n".repeat(512 << 10) }))["e"], quota);
        let long_key = json!(["s", "0041".repeat(8 << 10)]);
        let entries: Vec<Value> = (0..64).map(|k| json!([long_key, ["n", k.to_string()]])).collect();
        assert_eq!(call_in(&realm, p, "addIndexEntries", json!({ "txn": up, "index": ix, "entries": entries }))["e"], quota);
        call_in(&realm, p, "commit", json!({ "txn": up }));
        // A database name past the cap is refused, and names count toward the quota.
        assert_eq!(call_in(&realm, p, "open", json!({ "name": "d".repeat(MAX_NAME_BYTES + 1), "version": 1 }))["e"], quota);
        let mut refused = false;
        for i in 0..64 {
            let opened = call_in(&realm, p, "open", json!({ "name": format!("{i}{}", "d".repeat(MAX_NAME_BYTES - 8)), "version": 1 }));
            if opened["e"] == quota {
                refused = true;
                break;
            }
            call_in(&realm, p, "commit", json!({ "txn": opened["txn"] }));
            call_in(&realm, p, "close", json!({ "conn": opened["conn"] }));
        }
        assert!(refused, "new databases were never charged");
        host().quota_override = None;
        drop(realm);
        set_dir(None).unwrap();
    }

    #[test]
    fn a_storage_error_that_ends_the_sqlite_transaction_fails_the_idb_transaction() {
        let _serial = serial();
        let dir = tempfile::tempdir().unwrap();
        set_dir(Some(dir.path())).unwrap();
        let realm = Realm::new();
        let p = "https://qc.test https://qc.test";
        let (conn, store) = new_db(&realm, p, "a");
        let key: DbKey = (p.into(), "a".into());
        let t = writer(&realm, p, conn);
        call_in(&realm, p, "put", json!({ "txn": t, "store": store, "key": ["n", "1"], "value": "before" }));
        {
            // A full disk: SQLite may roll the whole transaction back by itself.
            let h = host();
            let raw = h.dbs[&key].db.as_ref().unwrap().raw();
            let pages: i64 = raw.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
            raw.execute_batch(&format!("PRAGMA max_page_count = {}", pages + 1)).unwrap();
        }
        let full = call_in(&realm, p, "put", json!({ "txn": t, "store": store, "key": ["n", "2"], "value": "x".repeat(200_000) }));
        assert!(full["e"].is_string(), "{full}");
        {
            let h = host();
            let raw = h.dbs[&key].db.as_ref().unwrap().raw();
            raw.execute_batch("PRAGMA max_page_count = 1073741823").unwrap();
            // Where SQLite kept the transaction, end it as an I/O error would.
            if !raw.is_autocommit() {
                raw.execute_batch("ROLLBACK").unwrap();
            }
        }
        let after = call_in(&realm, p, "put", json!({ "txn": t, "store": store, "key": ["n", "3"], "value": "after" }));
        assert!(after["e"].is_string(), "a write after the loss is refused: {after}");
        assert!(call_in(&realm, p, "commit", json!({ "txn": t }))["e"].is_string(), "the commit fails");
        call_in(&realm, p, "abort", json!({ "txn": t }));
        let r = call_in(&realm, p, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["txn"].as_u64().unwrap();
        call_in(&realm, p, "start", json!({ "txn": r }));
        assert_eq!(call_in(&realm, p, "count", json!({ "txn": r, "store": store }))["n"], json!(0), "nothing was saved");
        call_in(&realm, p, "commit", json!({ "txn": r }));
        drop(realm);
        set_dir(None).unwrap();
    }

    #[test]
    fn ids_answer_only_the_realm_that_made_them() {
        let _serial = serial();
        set_dir(None).unwrap();
        let (a, b) = (Realm::new(), Realm::new());
        let (pa, pb) = ("https://oa.test https://oa.test", "https://ob.test https://ob.test");
        let (conn, store) = new_db(&a, pa, "a");
        let t = writer(&a, pa, conn);
        assert_eq!(call_in(&a, pa, "put", json!({ "txn": t, "store": store, "key": ["n", "1"], "value": "mine" })), json!({}));
        // Another realm naming these ids gets what an unknown id gets, and changes nothing.
        let one = json!({ "l": ["n", "1"], "u": ["n", "1"] });
        assert_eq!(call_in(&b, pb, "get", json!({ "txn": t, "store": store, "range": one.clone() }))["e"], json!("TransactionInactiveError"));
        assert_eq!(call_in(&b, pb, "put", json!({ "txn": t, "store": store, "key": ["n", "2"], "value": "x" }))["e"], json!("TransactionInactiveError"));
        assert_eq!(call_in(&b, pb, "schema", json!({ "conn": conn }))["e"], json!("InvalidStateError"));
        assert_eq!(call_in(&b, pb, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["e"], json!("InvalidStateError"));
        assert_eq!(call_in(&b, pb, "start", json!({ "txn": t }))["e"], json!("InvalidStateError"));
        assert_eq!(call_in(&b, pb, "abort", json!({ "txn": t })), json!({}));
        assert_eq!(call_in(&b, pb, "close", json!({ "conn": conn })), json!({}));
        assert_eq!(call_in(&a, pa, "commit", json!({ "txn": t })), json!({}), "the owner's transaction is still there");
        let r = call_in(&a, pa, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["txn"].as_u64().expect("the owner's connection is still open");
        assert_eq!(call_in(&a, pa, "start", json!({ "txn": r }))["running"], json!(true));
        assert_eq!(call_in(&a, pa, "get", json!({ "txn": r, "store": store, "range": { "l": ["n", "1"], "u": ["n", "1"] } }))["v"], json!("mine"));
        // After the owner closes, its ids answer nobody.
        let open_txn = call_in(&a, pa, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["txn"].as_u64().unwrap();
        call_in(&a, pa, "close", json!({ "conn": conn }));
        assert_eq!(call_in(&b, pb, "schema", json!({ "conn": conn }))["e"], json!("InvalidStateError"));
        assert_eq!(call_in(&b, pb, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["e"], json!("InvalidStateError"));
        assert_eq!(call_in(&b, pb, "start", json!({ "txn": open_txn }))["e"], json!("InvalidStateError"));
        assert_eq!(call_in(&b, pb, "get", json!({ "txn": r, "store": store, "range": one.clone() }))["e"], json!("TransactionInactiveError"));
        drop(a);
        assert_eq!(call_in(&b, pb, "get", json!({ "txn": t, "store": store, "range": one.clone() }))["e"], json!("TransactionInactiveError"));
    }

    /// The store's invariants, checked after every step of random work with injected failures
    /// (a full disk, an I/O error that ends the SQLite transaction, a kill, a timed-out open,
    /// quota refusals, aborts):
    /// 1. nothing is saved outside a live transaction: each database holds exactly what its
    ///    committed transactions wrote;
    /// 2. measured use equals counted use: the site's count is the sum of each database's
    ///    pages in use (open) or bytes on disk (closed), plus its catalog row;
    /// 3. every resource taken is given back: no transaction, connection, waiter, failure
    ///    note, entry or catalog row outlives its owner, and closed files have no WAL left.
    #[test]
    fn invariants_hold_under_random_work_and_injected_failures() {
        let _serial = serial();
        // How often each case ran: quota refusals, lost transactions, commits, kills, time-outs.
        let mut hits = [0u32; 5];
        for seed in 1..=16u64 {
            fuzz_one(seed, &mut hits);
        }
        assert!(hits.iter().all(|&n| n > 0), "a case never ran: {hits:?}");
    }

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    const FUZZ_SITE: &str = "https://fz.test";
    const FUZZ_P: &str = "https://fz.test https://fz.test";

    /// The open transaction: its database, id, what it has written so far, and whether it was lost.
    struct Open {
        db: usize,
        txn: u64,
        pending: BTreeMap<u32, usize>,
        lost: bool,
    }

    fn fuzz_one(seed: u64, hits: &mut [u32; 5]) {
        let root = tempfile::tempdir().unwrap();
        let mut generation = 0;
        let mut dir = root.path().join("g0");
        set_dir(Some(&dir)).unwrap();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut realm = Realm::new();
        // Per database: its committed records (key -> value length), once it exists.
        let mut model: Vec<Option<BTreeMap<u32, usize>>> = vec![None, None, None];
        let mut conns: BTreeMap<usize, (u64, i64)> = BTreeMap::new();
        let mut open: Option<Open> = None;
        host().quota_override = Some(320 << 10);
        let name = |i: usize| format!("d{i}");
        for step in 0..240 {
            // Weighted: writers start, write and commit more often than faults strike.
            const MIX: [u64; 17] = [0, 2, 2, 2, 3, 4, 5, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14];
            let what = MIX[rng.below(MIX.len() as u64) as usize];
            match what {
                // Open (making it if needed) a database that has no connection.
                0 | 1 => {
                    let i = rng.below(3) as usize;
                    if conns.contains_key(&i) || open.is_some() {
                        continue;
                    }
                    let opened = call_in(&realm, FUZZ_P, "open", json!({ "name": name(i), "version": 1 }));
                    if opened["e"] == json!("QuotaExceededError") {
                        assert!(model[i].is_none(), "an existing database was refused: {opened}");
                        continue;
                    }
                    let conn = opened["conn"].as_u64().unwrap_or_else(|| panic!("{opened}"));
                    let store = if let Some(up) = opened["txn"].as_u64() {
                        let made = call_in(&realm, FUZZ_P, "createStore", json!({ "txn": up, "name": "s" }));
                        if made["id"].is_i64() && call_in(&realm, FUZZ_P, "commit", json!({ "txn": up })) == json!({}) {
                            model[i] = Some(BTreeMap::new());
                            made["id"].as_i64().unwrap()
                        } else {
                            call_in(&realm, FUZZ_P, "abort", json!({ "txn": up }));
                            call_in(&realm, FUZZ_P, "close", json!({ "conn": conn }));
                            continue;
                        }
                    } else {
                        opened["stores"][0]["id"].as_i64().unwrap()
                    };
                    conns.insert(i, (conn, store));
                }
                // Start a writer.
                2 => {
                    if open.is_some() {
                        continue;
                    }
                    let Some((&i, &(conn, _))) = conns.iter().nth(rng.below(conns.len().max(1) as u64) as usize) else { continue };
                    let txn = call_in(&realm, FUZZ_P, "txn", json!({ "conn": conn, "mode": "readwrite", "scope": ["s"] }))["txn"].as_u64().unwrap();
                    assert_eq!(call_in(&realm, FUZZ_P, "start", json!({ "txn": txn }))["running"], json!(true));
                    open = Some(Open { db: i, txn, pending: model[i].clone().unwrap(), lost: false });
                }
                // Writes.
                3..=7 => {
                    let Some(o) = open.as_mut() else { continue };
                    let store = conns[&o.db].1;
                    let k = rng.below(24) as u32;
                    let answer = if what == 7 {
                        let range = json!({ "l": ["n", k.to_string()], "u": ["n", k.to_string()] });
                        let a = call_in(&realm, FUZZ_P, "delete", json!({ "txn": o.txn, "store": store, "range": range }));
                        if a == json!({}) {
                            o.pending.remove(&k);
                        }
                        a
                    } else if what == 6 && rng.below(4) == 0 {
                        let a = call_in(&realm, FUZZ_P, "clear", json!({ "txn": o.txn, "store": store }));
                        if a == json!({}) {
                            o.pending.clear();
                        }
                        a
                    } else {
                        let len = 1 + rng.below(64 << 10) as usize;
                        let put = json!({ "txn": o.txn, "store": store, "key": ["n", k.to_string()], "value": "v".repeat(len) });
                        let a = call_in(&realm, FUZZ_P, "put", put);
                        if a == json!({}) {
                            o.pending.insert(k, len);
                        }
                        a
                    };
                    let refused = answer["e"] == json!("QuotaExceededError");
                    hits[0] += u32::from(refused && !o.lost);
                    assert!(answer == json!({}) || refused || o.lost, "step {step}: {answer}");
                    assert!(!o.lost || answer["e"].is_string(), "step {step}: a lost transaction took a request");
                }
                // Commit or abort.
                8 | 9 => {
                    let Some(o) = open.take() else { continue };
                    let commit = what == 8;
                    let answer = call_in(&realm, FUZZ_P, if commit { "commit" } else { "abort" }, json!({ "txn": o.txn }));
                    hits[1] += u32::from(o.lost);
                    if commit && !o.lost {
                        hits[2] += 1;
                        assert_eq!(answer, json!({}), "step {step}");
                        model[o.db] = Some(o.pending);
                    } else if commit {
                        assert!(answer["e"].is_string(), "step {step}: a lost transaction committed");
                    }
                    assert_eq!(read_all(&realm, conns[&o.db]), *model[o.db].as_ref().unwrap(), "seed {seed} step {step}");
                }
                // A full disk.
                10 => {
                    let Some(o) = open.as_mut() else { continue };
                    let key: DbKey = (FUZZ_P.into(), name(o.db));
                    {
                        let h = host();
                        let raw = h.dbs[&key].db.as_ref().unwrap().raw();
                        let pages: i64 = raw.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
                        raw.execute_batch(&format!("PRAGMA max_page_count = {}", pages + 1)).unwrap();
                    }
                    let store = conns[&o.db].1;
                    let put = json!({ "txn": o.txn, "store": store, "key": ["n", "99"], "value": "f".repeat(64 << 10) });
                    let answer = call_in(&realm, FUZZ_P, "put", put);
                    assert!(answer["e"].is_string(), "step {step}: {answer}");
                    let h = host();
                    let db = h.dbs[&key].db.as_ref().unwrap();
                    db.raw().execute_batch("PRAGMA max_page_count = 1073741823").unwrap();
                    o.lost |= !db.in_transaction();
                    assert_eq!(h.txns[&o.txn].lost, o.lost);
                }
                // An I/O error that ends the SQLite transaction; the page carries on.
                11 => {
                    let Some(o) = open.as_mut() else { continue };
                    let key: DbKey = (FUZZ_P.into(), name(o.db));
                    {
                        let h = host();
                        let raw = h.dbs[&key].db.as_ref().unwrap().raw();
                        if !raw.is_autocommit() {
                            raw.execute_batch("ROLLBACK").unwrap();
                        }
                    }
                    o.lost = true;
                    let store = conns[&o.db].1;
                    let put = json!({ "txn": o.txn, "store": store, "key": ["n", "98"], "value": "after" });
                    assert!(call_in(&realm, FUZZ_P, "put", put)["e"].is_string(), "step {step}: a write ran on auto-commit");
                }
                // A kill: the files as they are now become the next run's profile.
                12 => {
                    if rng.below(4) != 0 {
                        continue;
                    }
                    if rng.below(2) == 0 && open.is_none() {
                        // Killed during the first upgrade of a new database.
                        let opened = call_in(&realm, FUZZ_P, "open", json!({ "name": format!("new{step}"), "version": 1 }));
                        assert!(opened["txn"].is_u64() || opened["e"].is_string(), "{opened}");
                    }
                    generation += 1;
                    hits[3] += 1;
                    let next = root.path().join(format!("g{generation}"));
                    std::fs::create_dir(&next).unwrap();
                    for f in std::fs::read_dir(&dir).unwrap() {
                        let f = f.unwrap();
                        std::fs::copy(f.path(), next.join(f.file_name())).unwrap();
                    }
                    set_dir(Some(&next)).unwrap();
                    dir = next;
                    drop(std::mem::replace(&mut realm, Realm::new()));
                    conns.clear();
                    open = None;
                    for (i, m) in model.iter().enumerate() {
                        if let Some(m) = m {
                            let opened = call_in(&realm, FUZZ_P, "open", json!({ "name": name(i), "version": 1 }));
                            let conn = opened["conn"].as_u64().unwrap_or_else(|| panic!("{opened}"));
                            let store = opened["stores"][0]["id"].as_i64().unwrap();
                            assert_eq!(read_all(&realm, (conn, store)), *m, "seed {seed} step {step}: after the kill");
                            conns.insert(i, (conn, store));
                        }
                    }
                }
                // An open that times out waiting for a file must leave nothing behind.
                13 => {
                    let Some(o) = open.as_ref() else { continue };
                    let busy: DbKey = (FUZZ_P.into(), name(o.db));
                    {
                        let mut h = host();
                        for (k, d) in h.dbs.iter_mut() {
                            if *k != busy {
                                drop(d.db.take());
                            }
                        }
                        h.site_cap_override = Some(1);
                        h.wait_override = Some(std::time::Duration::ZERO);
                    }
                    let opened = call_in(&realm, FUZZ_P, "open", json!({ "name": format!("late{step}"), "version": 1 }));
                    {
                        let mut h = host();
                        h.site_cap_override = None;
                        h.wait_override = None;
                    }
                    assert_eq!(opened["e"], json!("UnknownError"), "{opened}");
                    hits[4] += 1;
                    assert!(host().file_of(&(FUZZ_P.into(), format!("late{step}")), false).unwrap().is_none(), "a timed-out open left a row");
                }
                // Close a connection, or the whole realm (a page going away).
                _ => {
                    if rng.below(4) == 0 {
                        drop(std::mem::replace(&mut realm, Realm::new()));
                        conns.clear();
                        open = None;
                    } else if let Some(&i) = conns.keys().next() {
                        if open.as_ref().is_some_and(|o| o.db == i) {
                            open = None;
                        }
                        call_in(&realm, FUZZ_P, "close", json!({ "conn": conns[&i].0 }));
                        conns.remove(&i);
                    }
                }
            }
            check_counts(seed, step);
        }
        drop(realm);
        check_counts(seed, 999);
        {
            let mut h = host();
            assert!(h.txns.is_empty() && h.conns.is_empty() && h.dbs.is_empty(), "seed {seed}: left open");
            assert!(h.failed.is_empty() && h.open_waits.is_empty() && h.waiters.is_empty(), "seed {seed}: left waiting");
            let mut rows: Vec<String> = h.catalog_files().unwrap().into_iter().map(|((_, n), _)| n).collect();
            rows.sort();
            let made: Vec<String> = model.iter().enumerate().filter(|(_, m)| m.is_some()).map(|(i, _)| name(i)).collect();
            // Rows of databases killed mid-upgrade go when the site is next counted.
            h.sizes.clear();
            h.usage(FUZZ_SITE);
            let mut rows_after: Vec<String> = h.catalog_files().unwrap().into_iter().map(|((_, n), _)| n).collect();
            rows_after.sort();
            assert_eq!(rows_after, made, "seed {seed}: catalog rows (before recount: {rows:?})");
            for (_, path) in h.catalog_files().unwrap() {
                let mut wal = path.as_os_str().to_owned();
                wal.push("-wal");
                assert_eq!(std::fs::metadata(PathBuf::from(wal)).map_or(0, |m| m.len()), 0, "seed {seed}: a closed file kept its WAL");
            }
            h.quota_override = None;
        }
        set_dir(None).unwrap();
    }

    /// Every record of a database, read in a read-only transaction: key -> value length.
    fn read_all(realm: &Realm, (conn, store): (u64, i64)) -> BTreeMap<u32, usize> {
        let t = call_in(realm, FUZZ_P, "txn", json!({ "conn": conn, "mode": "readonly", "scope": ["s"] }))["txn"].as_u64().unwrap();
        assert_eq!(call_in(realm, FUZZ_P, "start", json!({ "txn": t }))["running"], json!(true));
        let rows = call_in(realm, FUZZ_P, "getAll", json!({ "txn": t, "store": store }));
        call_in(realm, FUZZ_P, "commit", json!({ "txn": t }));
        rows["r"]
            .as_array()
            .unwrap_or_else(|| panic!("{rows}"))
            .iter()
            .map(|r| (r[0][1].as_str().unwrap().parse().unwrap(), r[1].as_str().unwrap().len()))
            .collect()
    }

    /// Counted use equals measured use, for the fuzz site.
    fn check_counts(seed: u64, step: usize) {
        let mut h = host();
        let counted = h.usage(FUZZ_SITE);
        let mut measured = 0;
        for (key, path) in h.site_rows(FUZZ_SITE).unwrap() {
            measured += row_bytes(&key);
            measured += match h.dbs.get(&key).and_then(|d| d.db.as_ref()) {
                Some(db) => {
                    let pragma = |name: &str| db.raw().query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0)).unwrap() as u64;
                    (pragma("page_count") - pragma("freelist_count")) * pragma("page_size")
                }
                None => file_bytes(&path),
            };
        }
        assert_eq!(counted, measured, "seed {seed} step {step}: counted use is not measured use");
    }
}
