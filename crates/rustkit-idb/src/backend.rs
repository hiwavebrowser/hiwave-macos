//! One IndexedDB database on disk: a SQLite file holding its version, object stores, indexes,
//! records and index entries. Keys are stored as [`crate::key::Key::encode`] bytes, so SQLite's
//! BLOB order is key order; values are structured-clone strings, opaque here.
//!
//! A read-write or versionchange IndexedDB transaction is one SQLite transaction
//! ([`Database::begin`] .. [`Database::commit`] or [`Database::rollback`]), so an abort restores
//! records, key generators, the schema and the version together. A read-only one opens none: the
//! connection is shared, so a reader's COMMIT would commit a writer's half-done work. The
//! scheduler keeps readers off any store a running writer has in scope, so they still read a
//! stable snapshot. Values are text: the bindings' structured-clone format (binary as hex). Evaluating key paths needs the value, so the caller (the bindings) computes
//! index keys and passes them in; this layer checks uniqueness and keeps entries in step with
//! records.

use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use std::path::Path;

/// What the page sees as a `DOMException` name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdbError {
    /// A unique index or `add()` found the key taken.
    Constraint(String),
    /// The key generator ran past 2^53.
    GeneratorExhausted,
    /// The file could not be read or written: `UnknownError` on the request.
    Storage(String),
    /// The file is not a database, is corrupt, or comes from a newer build.
    Damaged(String),
}

impl std::fmt::Display for IdbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IdbError::Constraint(why) => write!(f, "ConstraintError: {why}"),
            IdbError::GeneratorExhausted => write!(f, "ConstraintError: the key generator is exhausted"),
            IdbError::Storage(why) => write!(f, "UnknownError: {why}"),
            IdbError::Damaged(why) => write!(f, "UnknownError: damaged: {why}"),
        }
    }
}

impl std::error::Error for IdbError {}

impl From<rusqlite::Error> for IdbError {
    fn from(error: rusqlite::Error) -> IdbError {
        match &error {
            rusqlite::Error::SqliteFailure(e, _)
                if matches!(e.code, rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt) =>
            {
                IdbError::Damaged(error.to_string())
            }
            _ => IdbError::Storage(error.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, IdbError>;

const SCHEMA_VERSION: i64 = 1;
/// The WAL is cut back to this after a checkpoint.
const WAL_LIMIT: i64 = 1 << 20;
/// The largest key a generator makes (2^53).
const GENERATOR_MAX: f64 = 9_007_199_254_740_992.0;

/// A key path, as JSON text: a string, or an array of strings. Opaque here.
pub type KeyPathJson = String;

#[derive(Debug, Clone, PartialEq)]
pub struct StoreInfo {
    pub id: i64,
    pub name: String,
    pub key_path: Option<KeyPathJson>,
    pub auto_increment: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IndexInfo {
    pub id: i64,
    pub store_id: i64,
    pub name: String,
    pub key_path: KeyPathJson,
    pub unique: bool,
    pub multi_entry: bool,
}

/// Encoded key bounds; `None` is unbounded. `bool`: open (the bound itself excluded).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Range {
    pub lower: Option<(Vec<u8>, bool)>,
    pub upper: Option<(Vec<u8>, bool)>,
}

impl Range {
    /// Just `key`.
    pub fn only(key: Vec<u8>) -> Range {
        Range { lower: Some((key.clone(), false)), upper: Some((key, false)) }
    }

    /// SQL conditions on `column`, and their parameters.
    fn sql(&self, column: &str, args: &mut Vec<Vec<u8>>) -> String {
        let mut parts = Vec::new();
        if let Some((key, open)) = &self.lower {
            parts.push(format!("{column} {} ?", if *open { ">" } else { ">=" }));
            args.push(key.clone());
        }
        if let Some((key, open)) = &self.upper {
            parts.push(format!("{column} {} ?", if *open { "<" } else { "<=" }));
            args.push(key.clone());
        }
        if parts.is_empty() {
            "1".into()
        } else {
            parts.join(" AND ")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Next,
    NextUnique,
    Prev,
    PrevUnique,
}

impl Direction {
    fn forward(self) -> bool {
        matches!(self, Direction::Next | Direction::NextUnique)
    }
}

/// A record found through an index: (index key, primary key, value).
pub type IndexRecord = (Vec<u8>, Vec<u8>, String);

pub struct Database {
    conn: Connection,
    /// A delete ran since the last commit: checkpoint after it, so the freed pages leave the WAL.
    deleted: std::cell::Cell<bool>,
}

impl Database {
    /// Open (or create) the database file, readable only by the user. The exclusive lock is
    /// held while it is open: a second open (another instance) fails, and WAL needs no `-shm`.
    pub fn open(path: &Path) -> Result<Database> {
        let io = |e: std::io::Error| IdbError::Storage(e.to_string());
        if let Some(dir) = path.parent() {
            rustkit_storage::private_dir(dir).map_err(io)?;
        }
        rustkit_storage::private_file(path).map_err(io)?;
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        Self::init(conn, true)
    }

    /// A database that lives only as long as this value (a private window, or another instance
    /// holds the profile).
    pub fn open_in_memory() -> Result<Database> {
        Self::init(Connection::open_in_memory()?, false)
    }

    fn init(conn: Connection, wal: bool) -> Result<Database> {
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        let schema: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if schema > SCHEMA_VERSION {
            return Err(IdbError::Damaged(format!("schema {schema} is newer than this build's {SCHEMA_VERSION}")));
        }
        if schema == 0 {
            // Free pages go back to the disk (quota counts pages in use); set before any table.
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        }
        if wal {
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "journal_size_limit", WAL_LIMIT)?;
        }
        if schema == 0 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE IF NOT EXISTS meta (name TEXT PRIMARY KEY, value INTEGER NOT NULL);
                 INSERT OR IGNORE INTO meta (name, value) VALUES ('version', 0);
                 CREATE TABLE IF NOT EXISTS stores (
                     id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, key_path TEXT,
                     auto_increment INTEGER NOT NULL, current_number REAL NOT NULL DEFAULT 1);
                 CREATE TABLE IF NOT EXISTS indexes (
                     id INTEGER PRIMARY KEY, store_id INTEGER NOT NULL, name TEXT NOT NULL,
                     key_path TEXT NOT NULL, is_unique INTEGER NOT NULL, multi_entry INTEGER NOT NULL,
                     UNIQUE (store_id, name));
                 CREATE TABLE IF NOT EXISTS records (
                     store_id INTEGER NOT NULL, key BLOB NOT NULL, value TEXT NOT NULL,
                     PRIMARY KEY (store_id, key)) WITHOUT ROWID;
                 CREATE TABLE IF NOT EXISTS index_records (
                     index_id INTEGER NOT NULL, key BLOB NOT NULL, primary_key BLOB NOT NULL,
                     PRIMARY KEY (index_id, key, primary_key)) WITHOUT ROWID;
                 CREATE INDEX IF NOT EXISTS index_records_by_primary ON index_records (index_id, primary_key);
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        let vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
        if vacuum != 2 {
            // A file made without it: rebuild once with it on.
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
            conn.execute_batch("VACUUM")?;
        }
        Ok(Database { conn, deleted: std::cell::Cell::new(false) })
    }

    /// Bytes in use (pages holding data, not free pages), for quota. Inside a transaction this
    /// includes its uncommitted work.
    pub fn in_use_bytes(&self) -> u64 {
        let pragma = |name: &str| self.conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0)).unwrap_or(0).max(0) as u64;
        pragma("page_count").saturating_sub(pragma("freelist_count")) * pragma("page_size")
    }

    /// Whether a read-write transaction is still open. SQLite ends one by itself after some
    /// errors (a full disk, an I/O error); later statements would then commit on their own.
    pub fn in_transaction(&self) -> bool {
        !self.conn.is_autocommit()
    }

    /// One request's changes, undone together (a refused or failed request changes nothing).
    pub fn savepoint(&self) -> Result<()> {
        self.conn.execute_batch("SAVEPOINT request")?;
        Ok(())
    }

    pub fn release(&self) -> Result<()> {
        self.conn.execute_batch("RELEASE request")?;
        Ok(())
    }

    pub fn undo(&self) -> Result<()> {
        self.conn.execute_batch("ROLLBACK TO request; RELEASE request")?;
        Ok(())
    }

    /// Give every free page back to the disk (each step of the pragma frees one).
    fn vacuum(&self) -> Result<()> {
        let free: i64 = self.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        if free > 0 {
            let mut stmt = self.conn.prepare("PRAGMA incremental_vacuum")?;
            let mut rows = stmt.query([])?;
            while rows.next()?.is_some() {}
            self.deleted.set(true);
        }
        Ok(())
    }

    /// Fold the WAL into the file and empty it, so deleted data leaves the log too (after a delete
    /// commits, and on close). Best effort: a failure leaves the data in the WAL, still private.
    pub fn checkpoint(&self) {
        let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0));
    }

    /// Start a read-write or versionchange transaction (read-only ones open none).
    pub fn begin(&self) -> Result<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        self.deleted.set(false);
        Ok(())
    }

    /// Commit, first giving free pages back, so the file holds only data in use.
    pub fn commit(&self) -> Result<()> {
        self.vacuum()?;
        self.conn.execute_batch("COMMIT")?;
        if self.deleted.replace(false) {
            self.checkpoint();
        }
        Ok(())
    }

    /// Abort: data, key generators, schema and version all go back, and the WAL drops the
    /// aborted pages. Also ends a transaction SQLite already ended by itself.
    pub fn rollback(&self) -> Result<()> {
        self.deleted.set(false);
        let done = if self.in_transaction() { self.conn.execute_batch("ROLLBACK") } else { Ok(()) };
        self.checkpoint();
        Ok(done?)
    }

    pub fn version(&self) -> Result<u64> {
        let v: i64 = self.conn.query_row("SELECT value FROM meta WHERE name = 'version'", [], |r| r.get(0))?;
        Ok(v as u64)
    }

    pub fn set_version(&self, version: u64) -> Result<()> {
        self.conn.execute("UPDATE meta SET value = ?1 WHERE name = 'version'", [version as i64])?;
        Ok(())
    }

    pub fn stores(&self) -> Result<Vec<StoreInfo>> {
        let mut stmt = self.conn.prepare_cached("SELECT id, name, key_path, auto_increment FROM stores ORDER BY name")?;
        let rows = stmt.query_map([], |r| {
            Ok(StoreInfo { id: r.get(0)?, name: r.get(1)?, key_path: r.get(2)?, auto_increment: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn indexes(&self, store_id: i64) -> Result<Vec<IndexInfo>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, store_id, name, key_path, is_unique, multi_entry FROM indexes WHERE store_id = ?1 ORDER BY name",
        )?;
        let rows = stmt.query_map([store_id], |r| {
            Ok(IndexInfo {
                id: r.get(0)?,
                store_id: r.get(1)?,
                name: r.get(2)?,
                key_path: r.get(3)?,
                unique: r.get(4)?,
                multi_entry: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_store(&self, name: &str, key_path: Option<&str>, auto_increment: bool) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO stores (name, key_path, auto_increment) VALUES (?1, ?2, ?3)",
            params![name, key_path, auto_increment],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_store(&self, store_id: i64) -> Result<()> {
        self.deleted.set(true);
        self.conn.execute(
            "DELETE FROM index_records WHERE index_id IN (SELECT id FROM indexes WHERE store_id = ?1)",
            [store_id],
        )?;
        self.conn.execute("DELETE FROM indexes WHERE store_id = ?1", [store_id])?;
        self.conn.execute("DELETE FROM records WHERE store_id = ?1", [store_id])?;
        self.conn.execute("DELETE FROM stores WHERE id = ?1", [store_id])?;
        Ok(())
    }

    pub fn rename_store(&self, store_id: i64, name: &str) -> Result<()> {
        self.conn.execute("UPDATE stores SET name = ?1 WHERE id = ?2", params![name, store_id])?;
        Ok(())
    }

    /// A new index, empty: fill it with [`Self::add_index_entries`] from the store's records.
    pub fn create_index(&self, store_id: i64, name: &str, key_path: &str, unique: bool, multi_entry: bool) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO indexes (store_id, name, key_path, is_unique, multi_entry) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![store_id, name, key_path, unique, multi_entry],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_index(&self, index_id: i64) -> Result<()> {
        self.deleted.set(true);
        self.conn.execute("DELETE FROM index_records WHERE index_id = ?1", [index_id])?;
        self.conn.execute("DELETE FROM indexes WHERE id = ?1", [index_id])?;
        Ok(())
    }

    pub fn rename_index(&self, index_id: i64, name: &str) -> Result<()> {
        self.conn.execute("UPDATE indexes SET name = ?1 WHERE id = ?2", params![name, index_id])?;
        Ok(())
    }

    fn unique(&self, index_id: i64) -> Result<bool> {
        Ok(self.conn.query_row("SELECT is_unique FROM indexes WHERE id = ?1", [index_id], |r| r.get(0))?)
    }

    /// Entries for an index being created: (index key, primary key). A unique index that finds a
    /// key twice is a ConstraintError (the caller aborts the upgrade).
    pub fn add_index_entries(&self, index_id: i64, entries: &[(Vec<u8>, Vec<u8>)]) -> Result<()> {
        let unique = self.unique(index_id)?;
        for (key, primary) in entries {
            self.insert_index_entry(index_id, unique, key, primary)?;
        }
        Ok(())
    }

    fn insert_index_entry(&self, index_id: i64, unique: bool, key: &[u8], primary: &[u8]) -> Result<()> {
        if unique {
            let taken: Option<Vec<u8>> = self
                .conn
                .query_row(
                    "SELECT primary_key FROM index_records WHERE index_id = ?1 AND key = ?2 AND primary_key != ?3 LIMIT 1",
                    params![index_id, key, primary],
                    |r| r.get(0),
                )
                .optional()?;
            if taken.is_some() {
                return Err(IdbError::Constraint("the index is unique and has this key".into()));
            }
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO index_records (index_id, key, primary_key) VALUES (?1, ?2, ?3)",
            params![index_id, key, primary],
        )?;
        Ok(())
    }

    /// Store `value` under `key`, with its keys for each index of the store (none for an index
    /// whose key path gave no valid key). All or nothing: a ConstraintError changes nothing.
    pub fn put(&self, store_id: i64, key: &[u8], value: &str, index_keys: &[(i64, Vec<Vec<u8>>)], no_overwrite: bool) -> Result<()> {
        self.conn.execute_batch("SAVEPOINT put")?;
        let done = self.put_inner(store_id, key, value, index_keys, no_overwrite);
        match done {
            Ok(()) => self.conn.execute_batch("RELEASE put")?,
            Err(_) => self.conn.execute_batch("ROLLBACK TO put; RELEASE put")?,
        }
        done
    }

    fn put_inner(&self, store_id: i64, key: &[u8], value: &str, index_keys: &[(i64, Vec<Vec<u8>>)], no_overwrite: bool) -> Result<()> {
        let exists: bool = self.conn.query_row(
            "SELECT count(*) FROM records WHERE store_id = ?1 AND key = ?2",
            params![store_id, key],
            |r| r.get(0),
        )?;
        if exists && no_overwrite {
            return Err(IdbError::Constraint("the object store has this key".into()));
        }
        if exists {
            self.deleted.set(true);
        }
        self.delete_index_entries_of(store_id, key)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO records (store_id, key, value) VALUES (?1, ?2, ?3)",
            params![store_id, key, value],
        )?;
        for (index_id, keys) in index_keys {
            let unique = self.unique(*index_id)?;
            for index_key in keys {
                self.insert_index_entry(*index_id, unique, index_key, key)?;
            }
        }
        Ok(())
    }

    fn delete_index_entries_of(&self, store_id: i64, primary: &[u8]) -> Result<()> {
        self.conn.execute(
            "DELETE FROM index_records WHERE primary_key = ?2 AND index_id IN (SELECT id FROM indexes WHERE store_id = ?1)",
            params![store_id, primary],
        )?;
        Ok(())
    }

    /// Records of a store in `range`, in `direction` (unique directions are plain ones for a store),
    /// at most `count`.
    pub fn get_all(&self, store_id: i64, range: &Range, count: Option<u32>, direction: Direction) -> Result<Vec<(Vec<u8>, String)>> {
        let mut args = Vec::new();
        let condition = range.sql("key", &mut args);
        let order = if direction.forward() { "ASC" } else { "DESC" };
        let limit = count.filter(|c| *c > 0).map_or(-1, i64::from);
        let sql = format!("SELECT key, value FROM records WHERE store_id = {store_id} AND {condition} ORDER BY key {order} LIMIT {limit}");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The first record in `range` (`get`, `getKey`).
    pub fn get(&self, store_id: i64, range: &Range) -> Result<Option<(Vec<u8>, String)>> {
        Ok(self.get_all(store_id, range, Some(1), Direction::Next)?.into_iter().next())
    }

    pub fn count(&self, store_id: i64, range: &Range) -> Result<u64> {
        let mut args = Vec::new();
        let condition = range.sql("key", &mut args);
        let sql = format!("SELECT count(*) FROM records WHERE store_id = {store_id} AND {condition}");
        let n: i64 = self.conn.query_row(&sql, params_from_iter(args.iter()), |r| r.get(0))?;
        Ok(n as u64)
    }

    /// Delete the records in `range`, and their index entries.
    pub fn delete(&self, store_id: i64, range: &Range) -> Result<()> {
        self.deleted.set(true);
        let mut args = Vec::new();
        let condition = range.sql("key", &mut args);
        let entries = format!(
            "DELETE FROM index_records WHERE index_id IN (SELECT id FROM indexes WHERE store_id = {store_id}) \
             AND primary_key IN (SELECT key FROM records WHERE store_id = {store_id} AND {condition})"
        );
        self.conn.execute(&entries, params_from_iter(args.iter()))?;
        let records = format!("DELETE FROM records WHERE store_id = {store_id} AND {condition}");
        self.conn.execute(&records, params_from_iter(args.iter()))?;
        Ok(())
    }

    pub fn clear(&self, store_id: i64) -> Result<()> {
        self.delete(store_id, &Range::default())
    }

    /// Records through an index: index keys in `range`, ordered by (index key, primary key) in
    /// `direction`; a unique direction keeps the first record of each index key (the lowest
    /// primary key, in both directions).
    pub fn index_get_all(&self, index_id: i64, range: &Range, count: Option<u32>, direction: Direction) -> Result<Vec<IndexRecord>> {
        if matches!(direction, Direction::Next | Direction::Prev) {
            let mut args = Vec::new();
            let condition = range.sql("i.key", &mut args);
            let order = if direction.forward() { "ASC" } else { "DESC" };
            let limit = count.filter(|c| *c > 0).map_or(-1, i64::from);
            let sql = format!(
                "SELECT i.key, i.primary_key, r.value FROM index_records i \
                 JOIN indexes x ON x.id = i.index_id \
                 JOIN records r ON r.store_id = x.store_id AND r.key = i.primary_key \
                 WHERE i.index_id = {index_id} AND {condition} ORDER BY i.key {order}, i.primary_key {order} LIMIT {limit}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            return Ok(rows.collect::<rusqlite::Result<_>>()?);
        }
        let mut out: Vec<IndexRecord> = Vec::new();
        let limit = count.filter(|c| *c > 0).map(|c| c as usize);
        let mut position: Option<(Vec<u8>, Vec<u8>)> = None;
        while limit.map_or(true, |l| out.len() < l) {
            let step = self.index_step(index_id, range, direction, position.as_ref().map(|(k, p)| (k.as_slice(), p.as_slice())))?;
            let Some(record) = step else { break };
            position = Some((record.0.clone(), record.1.clone()));
            out.push(record);
        }
        Ok(out)
    }

    pub fn index_count(&self, index_id: i64, range: &Range) -> Result<u64> {
        let mut args = Vec::new();
        let condition = range.sql("key", &mut args);
        let sql = format!("SELECT count(*) FROM index_records WHERE index_id = {index_id} AND {condition}");
        let n: i64 = self.conn.query_row(&sql, params_from_iter(args.iter()), |r| r.get(0))?;
        Ok(n as u64)
    }

    /// A store cursor's next record: the first in `range` past `after` (the cursor's current key)
    /// in `direction`.
    pub fn store_step(&self, store_id: i64, range: &Range, direction: Direction, after: Option<&[u8]>) -> Result<Option<(Vec<u8>, String)>> {
        let mut bounded = range.clone();
        if let Some(after) = after {
            if direction.forward() {
                bounded.lower = Some(tighter_lower(&range.lower, after));
            } else {
                bounded.upper = Some(tighter_upper(&range.upper, after));
            }
        }
        Ok(self.get_all(store_id, &bounded, Some(1), direction)?.into_iter().next())
    }

    /// An index cursor's next record past `after` (its current index key and primary key).
    pub fn index_step(&self, index_id: i64, range: &Range, direction: Direction, after: Option<(&[u8], &[u8])>) -> Result<Option<IndexRecord>> {
        let mut args = Vec::new();
        let condition = range.sql("i.key", &mut args);
        let (position, order) = match (direction, after) {
            (_, None) => (String::new(), if direction.forward() { "ASC" } else { "DESC" }),
            (Direction::Next, Some((k, p))) => {
                args.push(k.to_vec());
                args.push(k.to_vec());
                args.push(p.to_vec());
                (" AND (i.key > ? OR (i.key = ? AND i.primary_key > ?))".to_string(), "ASC")
            }
            (Direction::Prev, Some((k, p))) => {
                args.push(k.to_vec());
                args.push(k.to_vec());
                args.push(p.to_vec());
                (" AND (i.key < ? OR (i.key = ? AND i.primary_key < ?))".to_string(), "DESC")
            }
            (Direction::NextUnique, Some((k, _))) => {
                args.push(k.to_vec());
                (" AND i.key > ?".to_string(), "ASC")
            }
            (Direction::PrevUnique, Some((k, _))) => {
                args.push(k.to_vec());
                (" AND i.key < ?".to_string(), "DESC")
            }
        };
        let base = format!(
            "SELECT i.key, i.primary_key, r.value FROM index_records i \
             JOIN indexes x ON x.id = i.index_id \
             JOIN records r ON r.store_id = x.store_id AND r.key = i.primary_key \
             WHERE i.index_id = {index_id} AND {condition}{position}"
        );
        let sql = match direction {
            // The first record of the highest index key below the position: its lowest primary key.
            Direction::PrevUnique => format!(
                "SELECT key, primary_key, value FROM ({base}) WHERE key = (SELECT max(key) FROM ({base})) ORDER BY primary_key ASC LIMIT 1"
            ),
            _ => format!("{base} ORDER BY i.key {order}, i.primary_key {order} LIMIT 1"),
        };
        if direction == Direction::PrevUnique {
            let twice: Vec<Vec<u8>> = args.iter().chain(args.iter()).cloned().collect();
            args = twice;
        }
        let row = self
            .conn
            .query_row(&sql, params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        Ok(row)
    }

    /// The store's key generator's next key, which it then passes (`autoIncrement`).
    pub fn generate_key(&self, store_id: i64) -> Result<f64> {
        let current: f64 = self.conn.query_row("SELECT current_number FROM stores WHERE id = ?1", [store_id], |r| r.get(0))?;
        if current > GENERATOR_MAX {
            return Err(IdbError::GeneratorExhausted);
        }
        self.conn.execute("UPDATE stores SET current_number = ?1 WHERE id = ?2", params![current + 1.0, store_id])?;
        Ok(current)
    }

    /// A record was stored under an explicit numeric key `n`: the generator moves past it.
    pub fn note_explicit_key(&self, store_id: i64, n: f64) -> Result<()> {
        // Not capped: 2^53 + 1 is not an f64, so a cap there would hand out 2^53 again.
        let next = n.floor() + 1.0;
        self.conn.execute(
            "UPDATE stores SET current_number = ?1 WHERE id = ?2 AND current_number < ?1",
            params![next, store_id],
        )?;
        Ok(())
    }
}

impl Database {
    /// Tests: the raw connection, to inject storage failures.
    #[cfg(test)]
    pub(crate) fn raw(&self) -> &Connection {
        &self.conn
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        self.checkpoint();
    }
}

fn tighter_lower(lower: &Option<(Vec<u8>, bool)>, after: &[u8]) -> (Vec<u8>, bool) {
    match lower {
        Some((bound, open)) if bound.as_slice() > after => (bound.clone(), *open),
        _ => (after.to_vec(), true),
    }
}

fn tighter_upper(upper: &Option<(Vec<u8>, bool)>, after: &[u8]) -> (Vec<u8>, bool) {
    match upper {
        Some((bound, open)) if bound.as_slice() < after => (bound.clone(), *open),
        _ => (after.to_vec(), true),
    }
}

/// Delete a database's file and its side files (`deleteDatabase`, clearing site data). Refused
/// while any connection has it open, in this process or another: unlinking an open file would
/// report it gone while the data lives on through that descriptor. Drop the [`Database`] first.
pub fn delete_database(path: &Path) -> Result<()> {
    if path.exists() {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.busy_timeout(std::time::Duration::ZERO)?;
        conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        // Takes the file's exclusive lock, which an open Database holds.
        // A damaged file can still go; only a held lock refuses.
        if let Err(rusqlite::Error::SqliteFailure(e, _)) = conn.execute_batch("BEGIN EXCLUSIVE; COMMIT;") {
            if matches!(e.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) {
                return Err(IdbError::Storage("the database is still open".into()));
            }
        }
    }
    for side in ["", "-wal", "-shm", "-journal"] {
        let mut p = path.as_os_str().to_owned();
        p.push(side);
        match std::fs::remove_file(std::path::PathBuf::from(p)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(IdbError::Storage(e.to_string())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Key;

    fn n(x: f64) -> Vec<u8> {
        Key::number(x).unwrap().encode()
    }

    fn s(x: &str) -> Vec<u8> {
        Key::string(x).encode()
    }

    fn open() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("db.sqlite")).unwrap();
        (dir, db)
    }

    #[test]
    fn an_aborted_upgrade_restores_version_schema_records_and_generator() {
        let (_dir, db) = open();
        db.begin().unwrap();
        db.set_version(1).unwrap();
        let kept = db.create_store("kept", None, true).unwrap();
        db.put(kept, &n(db.generate_key(kept).unwrap()), "\"a\"", &[], true).unwrap();
        db.commit().unwrap();

        db.begin().unwrap();
        db.set_version(2).unwrap();
        db.create_store("added", None, false).unwrap();
        db.delete_store(kept).unwrap();
        db.rollback().unwrap();

        assert_eq!(db.version().unwrap(), 1);
        let names: Vec<String> = db.stores().unwrap().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["kept"]);
        assert_eq!(db.count(kept, &Range::default()).unwrap(), 1);

        db.begin().unwrap();
        assert_eq!(db.generate_key(kept).unwrap(), 2.0);
        db.rollback().unwrap();
        db.begin().unwrap();
        assert_eq!(db.generate_key(kept).unwrap(), 2.0, "an aborted transaction gives its generated keys back");
        db.commit().unwrap();
    }

    #[test]
    fn records_come_back_in_key_order_and_ranges_bound_them() {
        let (_dir, db) = open();
        db.begin().unwrap();
        let store = db.create_store("s", None, false).unwrap();
        for (key, value) in [(s("b"), "1"), (n(10.0), "2"), (n(-1.0), "3"), (s("a"), "4"), (n(2.0), "5")] {
            db.put(store, &key, value, &[], false).unwrap();
        }
        let values = |range: &Range, dir: Direction| -> Vec<String> {
            db.get_all(store, range, None, dir).unwrap().into_iter().map(|(_, v)| v).collect()
        };
        assert_eq!(values(&Range::default(), Direction::Next), ["3", "5", "2", "4", "1"]);
        assert_eq!(values(&Range::default(), Direction::Prev), ["1", "4", "2", "5", "3"]);
        let numbers = Range { lower: Some((n(-1.0), true)), upper: Some((n(10.0), false)) };
        assert_eq!(values(&numbers, Direction::Next), ["5", "2"]);
        assert_eq!(db.count(store, &numbers).unwrap(), 2);
        db.delete(store, &numbers).unwrap();
        assert_eq!(values(&Range::default(), Direction::Next), ["3", "4", "1"]);
        db.commit().unwrap();
    }

    #[test]
    fn add_refuses_a_taken_key_and_a_unique_index_refuses_a_taken_index_key_atomically() {
        let (_dir, db) = open();
        db.begin().unwrap();
        let store = db.create_store("people", Some("\"id\""), false).unwrap();
        let by_email = db.create_index(store, "email", "\"email\"", true, false).unwrap();
        db.put(store, &n(1.0), "{1}", &[(by_email, vec![s("x@a")])], true).unwrap();
        assert!(matches!(db.put(store, &n(1.0), "{dup}", &[], true), Err(IdbError::Constraint(_))));
        assert!(matches!(db.put(store, &n(2.0), "{2}", &[(by_email, vec![s("x@a")])], false), Err(IdbError::Constraint(_))));
        assert_eq!(db.count(store, &Range::default()).unwrap(), 1, "the refused put stored nothing");
        // Overwriting record 1 with a new email frees the old one.
        db.put(store, &n(1.0), "{1b}", &[(by_email, vec![s("y@a")])], false).unwrap();
        db.put(store, &n(2.0), "{2}", &[(by_email, vec![s("x@a")])], false).unwrap();
        assert_eq!(db.index_count(by_email, &Range::default()).unwrap(), 2);
        db.commit().unwrap();
    }

    #[test]
    fn index_cursors_walk_index_key_then_primary_key_and_unique_directions_keep_the_lowest_primary_key() {
        let (_dir, db) = open();
        db.begin().unwrap();
        let store = db.create_store("s", None, false).unwrap();
        let tag = db.create_index(store, "tag", "\"tag\"", false, true).unwrap();
        db.put(store, &n(1.0), "one", &[(tag, vec![s("x"), s("y")])], false).unwrap();
        db.put(store, &n(2.0), "two", &[(tag, vec![s("x")])], false).unwrap();
        db.put(store, &n(3.0), "three", &[(tag, vec![s("y")])], false).unwrap();
        let walk = |dir: Direction| -> Vec<String> {
            db.index_get_all(tag, &Range::default(), None, dir).unwrap().into_iter().map(|(_, _, v)| v).collect()
        };
        assert_eq!(walk(Direction::Next), ["one", "two", "one", "three"]);
        assert_eq!(walk(Direction::Prev), ["three", "one", "two", "one"]);
        assert_eq!(walk(Direction::NextUnique), ["one", "one"]);
        assert_eq!(walk(Direction::PrevUnique), ["one", "one"]);
        let only_y = Range::only(s("y"));
        let ys: Vec<String> = db.index_get_all(tag, &only_y, None, Direction::Next).unwrap().into_iter().map(|(_, _, v)| v).collect();
        assert_eq!(ys, ["one", "three"]);
        db.delete(store, &Range::only(n(1.0))).unwrap();
        assert_eq!(walk(Direction::Next), ["two", "three"], "a deleted record leaves its index");
        db.commit().unwrap();
    }

    #[test]
    fn store_cursors_step_past_their_position_within_the_range() {
        let (_dir, db) = open();
        db.begin().unwrap();
        let store = db.create_store("s", None, false).unwrap();
        for k in 1..=5 {
            db.put(store, &n(k as f64), &k.to_string(), &[], false).unwrap();
        }
        let range = Range { lower: Some((n(2.0), false)), upper: Some((n(4.0), false)) };
        let mut seen = Vec::new();
        let mut at: Option<Vec<u8>> = None;
        while let Some((key, value)) = db.store_step(store, &range, Direction::Prev, at.as_deref()).unwrap() {
            seen.push(value);
            at = Some(key);
        }
        assert_eq!(seen, ["4", "3", "2"]);
        db.commit().unwrap();
    }

    #[test]
    fn an_explicit_numeric_key_moves_the_generator_past_it() {
        let (_dir, db) = open();
        db.begin().unwrap();
        let store = db.create_store("s", None, true).unwrap();
        assert_eq!(db.generate_key(store).unwrap(), 1.0);
        db.note_explicit_key(store, 10.5).unwrap();
        assert_eq!(db.generate_key(store).unwrap(), 11.0);
        db.note_explicit_key(store, 3.0).unwrap();
        assert_eq!(db.generate_key(store).unwrap(), 12.0, "a lower key does not move it back");
        db.note_explicit_key(store, 1e300).unwrap();
        assert_eq!(db.generate_key(store), Err(IdbError::GeneratorExhausted));
        db.commit().unwrap();
    }

    #[test]
    fn a_reader_beside_a_disjoint_writer_that_aborts_sees_neither_its_work_nor_a_commit_of_it() {
        let (_dir, db) = open();
        db.begin().unwrap();
        let a = db.create_store("a", None, false).unwrap();
        let b = db.create_store("b", None, false).unwrap();
        db.put(b, &n(1.0), "\"old\"", &[], false).unwrap();
        db.commit().unwrap();
        // Writer on "a" runs; a reader of "b" runs beside it, opening no SQLite transaction.
        db.begin().unwrap();
        db.put(a, &n(1.0), "\"half\"", &[], false).unwrap();
        assert_eq!(db.get(b, &Range::only(n(1.0))).unwrap().map(|r| r.1).as_deref(), Some("\"old\""));
        // The writer aborts: its record is gone, so nothing the reader did committed it.
        db.rollback().unwrap();
        assert_eq!(db.count(a, &Range::default()).unwrap(), 0);
    }

    #[test]
    fn the_file_is_private_locked_and_has_no_shm() {
        let (dir, db) = open();
        db.begin().unwrap();
        db.create_store("s", None, false).unwrap();
        db.commit().unwrap();
        let path = dir.path().join("db.sqlite");
        let mut shm = path.as_os_str().to_owned();
        shm.push("-shm");
        assert!(!std::path::PathBuf::from(shm).exists(), "exclusive locking keeps the WAL index in memory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(Database::open(&path).is_err(), "a second open fails while the first holds the lock");
        assert!(delete_database(&path).is_err(), "an open database is not deleted");
        assert!(path.exists());
        drop(db);
        delete_database(&path).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_commit_that_deleted_empties_the_wal() {
        let (dir, db) = open();
        db.begin().unwrap();
        let s = db.create_store("s", None, false).unwrap();
        db.put(s, &n(1.0), &"x".repeat(100_000), &[], false).unwrap();
        db.commit().unwrap();
        db.begin().unwrap();
        db.delete(s, &Range::default()).unwrap();
        db.commit().unwrap();
        let wal = std::fs::metadata(dir.path().join("db.sqlite-wal")).map(|m| m.len()).unwrap_or(0);
        assert_eq!(wal, 0);
    }

    #[test]
    fn index_get_all_in_one_query_keeps_key_then_primary_order() {
        let (_dir, db) = open();
        db.begin().unwrap();
        let s = db.create_store("s", None, false).unwrap();
        let i = db.create_index(s, "i", "\"x\"", false, false).unwrap();
        for (k, ik) in [(1.0, 2.0), (2.0, 1.0), (3.0, 2.0)] {
            db.put(s, &n(k), &k.to_string(), &[(i, vec![n(ik)])], false).unwrap();
        }
        let next: Vec<String> = db.index_get_all(i, &Range::default(), None, Direction::Next).unwrap().into_iter().map(|r| r.2).collect();
        assert_eq!(next, ["2", "1", "3"]);
        let prev: Vec<String> = db.index_get_all(i, &Range::default(), Some(2), Direction::Prev).unwrap().into_iter().map(|r| r.2).collect();
        assert_eq!(prev, ["3", "1"]);
        db.commit().unwrap();
    }
}
