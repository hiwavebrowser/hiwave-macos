//! The browsing profile on disk (PROFILE-PERSISTENCE, design
//! docs/design/PROFILE_PERSISTENCE.md). Phase 1: the persistent cookies of
//! the app's one content cookie jar.
//!
//! - `cookies.sqlite` in the profile directory (0700; the file 0600), WAL
//!   mode, one row per persistent cookie. A session cookie is never written:
//!   the jar reports persistent cookies only, and a session cookie that
//!   replaces one is a removal ([`rustkit_http::CookieChange`]).
//! - Each value is AES-256-GCM encrypted under a key from a [`KeySource`]
//!   (the login Keychain in the app), with the cookie's key as associated
//!   data. With no key nothing is written at all: no plaintext fallback.
//! - A writer thread commits the jar's changes in one transaction within
//!   [`BATCH_WINDOW`], sweeps expired rows hourly, and [`CookieProfile::flush`]
//!   waits for it (the app's quit path, bounded).
//! - One process per profile: the file is held under SQLite's exclusive lock while it is open. A
//!   second HiWave keeps its cookies in memory, and neither clears nor deletes the first's.
//! - Logs carry counts only: never a name, value, domain or path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use rusqlite::types::{ToSql, ToSqlOutput, ValueRef};
use rusqlite::{params, Connection, OpenFlags};
use rustkit_http::{CookieChange, CookieJar, CookieKey, PersistentCookie, SameSite};

/// The file's schema; a newer one (from a later HiWave) is left alone.
const SCHEMA_VERSION: i64 = 1;
/// Changes are committed at most this long after they happen.
const BATCH_WINDOW: Duration = Duration::from_millis(500);
/// Expired rows are swept this often.
const SWEEP_EVERY: Duration = Duration::from_secs(3600);
const FILE: &str = "cookies.sqlite";

/// Where the key that encrypts the profile comes from.
pub trait KeySource {
    fn key(&self) -> Result<[u8; 32], String>;
}

/// A fixed key (tests and tools).
pub struct FixedKey(pub [u8; 32]);

impl KeySource for FixedKey {
    fn key(&self) -> Result<[u8; 32], String> {
        Ok(self.0)
    }
}

/// The key kept in the login Keychain as a generic password (service
/// "HiWave Safe Storage"), made on first use: 32 random bytes.
#[cfg(target_os = "macos")]
pub struct KeychainKey;

#[cfg(target_os = "macos")]
impl KeySource for KeychainKey {
    fn key(&self) -> Result<[u8; 32], String> {
        use security_framework::passwords::{get_generic_password, set_generic_password};
        const SERVICE: &str = "HiWave Safe Storage";
        const ACCOUNT: &str = "profile";
        // errSecItemNotFound: no key yet.
        const NOT_FOUND: i32 = -25300;
        match get_generic_password(SERVICE, ACCOUNT) {
            Ok(bytes) => bytes.try_into().map_err(|_| "the Keychain key is not 32 bytes".to_string()),
            Err(e) if e.code() == NOT_FOUND => {
                let mut key = [0u8; 32];
                rand::rngs::OsRng.fill_bytes(&mut key);
                set_generic_password(SERVICE, ACCOUNT, &key).map_err(|e| format!("Keychain store failed ({})", e.code()))?;
                Ok(key)
            }
            Err(e) => Err(format!("Keychain read failed ({})", e.code())),
        }
    }
}

enum Msg {
    Change(CookieChange),
    /// Answered with whether every batch since the last flush was written.
    Flush(Sender<bool>),
    /// Delete every saved cookie; answered once the file (and any copy moved aside) no longer has
    /// them.
    ClearAll(Sender<Result<(), String>>),
    /// Write what is queued, close the file, and stop; answered after the close.
    Stop(Sender<bool>),
}

/// Why the profile's cookie file is not used this run.
#[derive(Debug)]
pub enum OpenError {
    /// Not a database, or it fails its integrity check: moved aside.
    Corrupt(String),
    /// Anything else (a newer schema, an I/O error): left as it is, and
    /// cookies stay in memory for this run.
    Unavailable(String),
    /// Another HiWave process has it open: left to that one.
    Locked,
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Corrupt(e) => write!(f, "corrupt: {e}"),
            OpenError::Unavailable(e) => write!(f, "unavailable: {e}"),
            OpenError::Locked => write!(f, "in use, probably by another HiWave window"),
        }
    }
}

/// A SQLite error that means the file itself is damaged.
fn classify(e: rusqlite::Error) -> OpenError {
    use rusqlite::ErrorCode::{DatabaseBusy, DatabaseCorrupt, DatabaseLocked, NotADatabase};
    match e.sqlite_error_code() {
        Some(DatabaseBusy | DatabaseLocked) => OpenError::Locked,
        Some(DatabaseCorrupt | NotADatabase) => OpenError::Corrupt(e.to_string()),
        _ => OpenError::Unavailable(e.to_string()),
    }
}

/// Why [`CookieProfile::open`] gave no profile.
pub enum OpenFailure {
    /// Another HiWave has the file, perhaps for a moment only: it is closing.
    InUse(Waiting),
    /// No key, or a file this run cannot use.
    Other(String),
}

impl std::fmt::Display for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenFailure::InUse(_) => write!(f, "the saved cookies file is {}", OpenError::Locked),
            OpenFailure::Other(why) => f.write_str(why),
        }
    }
}

impl std::fmt::Debug for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

/// The saved cookies of a file another process has. It holds the key, so that trying again does
/// not ask the Keychain again.
pub struct Waiting {
    dir: PathBuf,
    key: [u8; 32],
}

impl Waiting {
    /// Take the file over if it is free now, and merge its cookies into `jar`, which pages may
    /// already have used ([`CookieJar::restore_late`]).
    pub fn take_over(&self, jar: &Arc<CookieJar>) -> Result<CookieProfile, OpenError> {
        let mut store = Store::open(&self.dir, &self.key)?;
        let (cookies, dropped) = store.load();
        tracing::info!(restored = cookies.len(), dropped, "profile: cookies restored late, the file is free");
        let (tx, writer) = store.start().map_err(OpenError::Unavailable)?;
        let sink = tx.clone();
        jar.restore_late(cookies, Box::new(move |change| {
            let _ = sink.send(Msg::Change(change));
        }));
        Ok(CookieProfile { tx, writer: Some(writer) })
    }

    /// Try every `pause` on a thread of its own until the file is taken over or `stop` is set, then
    /// call `done`. `done` gets the error when the file is free but cannot be used.
    pub fn take_over_when_free(
        self,
        jar: Arc<CookieJar>,
        pause: Duration,
        stop: Arc<AtomicBool>,
        done: impl FnOnce(Result<CookieProfile, String>) + Send + 'static,
    ) {
        jar.await_saved();
        let spawned = std::thread::Builder::new().name("hiwave-profile-wait".into()).spawn(move || {
            while !stop.load(Ordering::Acquire) {
                match self.take_over(&jar) {
                    Err(OpenError::Locked) => std::thread::sleep(pause),
                    Ok(profile) => return done(Ok(profile)),
                    Err(e) => return done(Err(format!("the saved cookies file could not be opened ({e})"))),
                }
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "profile: could not wait for the cookie file");
        }
    }
}

/// The persistent cookies of one jar, kept in `cookies.sqlite` under the
/// profile directory. Dropping it flushes and stops the writer.
pub struct CookieProfile {
    tx: Sender<Msg>,
    writer: Option<JoinHandle<()>>,
}

impl CookieProfile {
    /// Open (or make) the profile in `dir`, put its live cookies back into
    /// `jar`, and keep the jar's persistent cookies from here on. `None`,
    /// with one warning, when the key or the file is unavailable: the jar
    /// then stays memory-only for this run. Call before any page uses the jar.
    pub fn attach(jar: &Arc<CookieJar>, dir: &Path, key: &dyn KeySource) -> Option<CookieProfile> {
        Self::open(jar, dir, key).ok()
    }

    /// [`Self::attach`], with why it failed: the saved cookies (if any) cannot be reached this
    /// run, so a clear here cannot remove them.
    pub fn open(jar: &Arc<CookieJar>, dir: &Path, key: &dyn KeySource) -> Result<CookieProfile, OpenFailure> {
        // The key first: without it nothing is created on disk.
        let key = match key.key() {
            Ok(key) => key,
            Err(e) => {
                tracing::warn!(reason = %e, "profile: no key, cookies are not kept this run");
                return Err(OpenFailure::Other(format!("the key for saved cookies is unavailable ({e})")));
            }
        };
        let mut store = match Store::open(dir, &key) {
            Ok(store) => store,
            Err(OpenError::Locked) => {
                tracing::warn!("profile: cookies.sqlite is in use by another HiWave");
                return Err(OpenFailure::InUse(Waiting { dir: dir.to_path_buf(), key }));
            }
            Err(e) => {
                tracing::warn!(error = %e, "profile: cookies.sqlite unavailable, cookies are not kept this run");
                return Err(OpenFailure::Other(format!("the saved cookies file could not be opened ({e})")));
            }
        };
        let (cookies, dropped) = store.load();
        let restored = cookies.len();
        // What the jar left out (its cap, a name that breaks its own rule) goes from the file too.
        // Logged as a count: never a name or a site.
        let capped = jar.restore(cookies);
        tracing::info!(restored = restored - capped.len(), dropped = dropped + capped.len(), "profile: cookies restored");
        let capped: Vec<CookieChange> = capped.into_iter().map(CookieChange::Remove).collect();
        if let Err(e) = store.apply(&capped) {
            tracing::warn!(error = %e, "profile: could not drop the cookies left out");
        }
        let (tx, writer) = store.start().map_err(OpenFailure::Other)?;
        let sink = tx.clone();
        jar.set_observer(Box::new(move |change| {
            let _ = sink.send(Msg::Change(change));
        }));
        Ok(CookieProfile { tx, writer: Some(writer) })
    }

    /// Delete every saved cookie and wait up to `within` for the file to confirm it. Empty the
    /// jar first: its removals are written before this. `Err` when they may still be on disk.
    pub fn clear_all(&self, within: Duration) -> Result<(), String> {
        let (done, wait) = mpsc::channel();
        if self.tx.send(Msg::ClearAll(done)).is_err() {
            return Err("the cookie writer is gone".into());
        }
        wait.recv_timeout(within).unwrap_or_else(|_| Err("deleting saved cookies timed out".into()))
    }

    /// Write what is queued, close the file and stop the writer, waiting up to `within`. True
    /// only when every write landed and the file is closed: only then may it be deleted.
    pub fn close(mut self, within: Duration) -> bool {
        let (done, wait) = mpsc::channel();
        let closed = self.tx.send(Msg::Stop(done)).is_ok() && wait.recv_timeout(within) == Ok(true);
        // Taken either way: `Drop` must not wait for this writer a second time.
        let writer = self.writer.take();
        if closed {
            if let Some(writer) = writer {
                let _ = writer.join();
            }
        }
        closed
    }

    /// Commit every change reported so far; false if a write since the last
    /// flush failed, if that took longer than `within` (the quit path's
    /// bound), or if the writer is gone. The app calls this on quit itself:
    /// `Drop` does not run at process exit.
    pub fn flush(&self, within: Duration) -> bool {
        let (done, wait) = mpsc::channel();
        self.tx.send(Msg::Flush(done)).is_ok() && wait.recv_timeout(within) == Ok(true)
    }
}

impl Drop for CookieProfile {
    fn drop(&mut self) {
        // Close the file, not only flush: the jar's observer keeps a sender, so the writer
        // would live on and hold the file's lock.
        if self.writer.take().is_some() {
            let (done, wait) = mpsc::channel();
            if self.tx.send(Msg::Stop(done)).is_ok() {
                let _ = wait.recv_timeout(Duration::from_secs(2));
            }
        }
    }
}

struct Store {
    conn: Connection,
    cipher: Aes256Gcm,
    /// The profile directory (for copies moved aside).
    dir: PathBuf,
}

/// What one turn of the writer collected.
#[derive(Default)]
struct Batch {
    changes: Vec<CookieChange>,
    acks: Vec<Sender<bool>>,
    clears: Vec<Sender<Result<(), String>>>,
    stop: Option<Sender<bool>>,
}

impl Batch {
    fn take(&mut self, msg: Msg) {
        match msg {
            Msg::Change(c) => self.changes.push(c),
            Msg::Flush(ack) => self.acks.push(ack),
            Msg::ClearAll(ack) => self.clears.push(ack),
            Msg::Stop(ack) => self.stop = Some(ack),
        }
    }

    fn urgent(&self) -> bool {
        !self.acks.is_empty() || !self.clears.is_empty() || self.stop.is_some()
    }
}

fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn now_ms() -> i64 {
    unix_ms(SystemTime::now())
}

fn aad(name: &[u8], domain: &str, path: &str) -> Vec<u8> {
    [name, domain.as_bytes(), path.as_bytes()].join(&0)
}

/// A cookie's name in its column, which is TEXT: SQLite keeps and compares the bytes as they are, UTF-8 or not.
struct Name<'a>(&'a [u8]);

impl ToSql for Name<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(ValueRef::Text(self.0)))
    }
}

impl Store {
    fn open(dir: &Path, key: &[u8; 32]) -> Result<Store, OpenError> {
        make_private_dir(dir).map_err(OpenError::Unavailable)?;
        // No other copy opens, moves aside or deletes the file meanwhile.
        let _turn = turn(dir)?;
        let path = dir.join(FILE);
        let conn = match Self::connect(&path) {
            Ok(conn) => conn,
            // Only real corruption is kept aside (as settings.json is) for a
            // fresh file. A newer schema or an I/O error leaves the file as it
            // is: an older build or a bad moment must not wipe saved logins.
            Err(OpenError::Corrupt(e)) => {
                tracing::warn!(error = %e, "profile: cookies.sqlite is corrupt, moved aside");
                move_aside(dir, &path).map_err(OpenError::Unavailable)?;
                Self::connect(&path)?
            }
            Err(e) => return Err(e),
        };
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| OpenError::Unavailable(e.to_string()))?;
        Ok(Store { conn, cipher, dir: dir.to_path_buf() })
    }

    fn connect(path: &Path) -> Result<Connection, OpenError> {
        if !path.exists() {
            // Made 0600 before SQLite opens it, so it is never readable by others.
            create_private_file(path).map_err(OpenError::Unavailable)?;
        }
        let conn = lock(path, OpenFlags::default())?;
        let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(classify)?;
        if check != "ok" {
            return Err(OpenError::Corrupt("integrity check failed".into()));
        }
        // A newer HiWave's file is read before anything is written to it.
        let has_version: bool = conn
            .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_version'", [], |r| r.get(0))
            .map_err(classify)?;
        if has_version {
            let version: Option<i64> =
                conn.query_row("SELECT max(version) FROM schema_version", [], |r| r.get(0)).map_err(classify)?;
            if let Some(v) = version.filter(|v| *v > SCHEMA_VERSION) {
                return Err(OpenError::Unavailable(format!("schema {v} is newer than this build's {SCHEMA_VERSION}")));
            }
        }
        conn.pragma_update(None, "journal_mode", "WAL").map_err(classify)?;
        // Deleted rows (a clear, a removed cookie) are overwritten, not left in free pages.
        conn.pragma_update(None, "secure_delete", "ON").map_err(classify)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS cookies (
                 name TEXT NOT NULL, domain TEXT NOT NULL, path TEXT NOT NULL,
                 value BLOB NOT NULL, host_only INTEGER NOT NULL, expires_ms INTEGER NOT NULL,
                 secure INTEGER NOT NULL, http_only INTEGER NOT NULL, created INTEGER NOT NULL,
                 same_site TEXT,
                 PRIMARY KEY (name, domain, path));",
        )
        .map_err(classify)?;
        if !has_version {
            conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [SCHEMA_VERSION]).map_err(classify)?;
        }
        // SQLite gives the WAL file the database's mode; set it too, in case one was left by
        // another process (as is a shared-memory file: under the exclusive lock there is none).
        for side in ["-wal", "-shm"] {
            let mut p = path.as_os_str().to_owned();
            p.push(side);
            let p = PathBuf::from(p);
            if p.exists() {
                set_private_file(&p).map_err(OpenError::Unavailable)?;
            }
        }
        Ok(conn)
    }

    /// The live rows as cookies, and how many were dropped (expired, or not
    /// readable under this key): those rows are deleted.
    fn load(&mut self) -> (Vec<PersistentCookie>, usize) {
        let now = now_ms();
        let mut cookies = Vec::new();
        let mut dead: Vec<(Vec<u8>, String, String)> = Vec::new();
        {
            let Ok(mut stmt) = self.conn.prepare(
                "SELECT name, domain, path, value, host_only, expires_ms, secure, http_only, created, same_site FROM cookies",
            ) else {
                return (cookies, 0);
            };
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get_ref(0)?.as_bytes()?.to_vec(),
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, bool>(6)?,
                    r.get::<_, bool>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            });
            let Ok(rows) = rows else { return (cookies, 0) };
            for (name, domain, path, sealed, host_only, expires_ms, secure, http_only, created, same_site) in rows.flatten() {
                let value = (expires_ms > now).then(|| self.open_value(&sealed, &name, &domain, &path)).flatten();
                match value {
                    Some(value) => cookies.push(PersistentCookie {
                        name,
                        value,
                        domain,
                        host_only,
                        path,
                        expires: UNIX_EPOCH + Duration::from_millis(expires_ms as u64),
                        secure,
                        http_only,
                        // NULL in a row from before this was kept: not given.
                        same_site: same_site.as_deref().and_then(SameSite::parse),
                        created: created.max(0) as u64,
                    }),
                    None => dead.push((name, domain, path)),
                }
            }
        }
        let dropped = dead.len();
        if let Ok(tx) = self.conn.transaction() {
            for (name, domain, path) in dead {
                let _ = tx.execute("DELETE FROM cookies WHERE name = ?1 AND domain = ?2 AND path = ?3", params![Name(&name), domain, path]);
            }
            let _ = tx.commit();
        }
        (cookies, dropped)
    }

    fn seal(&self, value: &[u8], name: &[u8], domain: &str, path: &str) -> Option<Vec<u8>> {
        let mut nonce = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let aad = aad(name, domain, path);
        let sealed = self.cipher.encrypt(Nonce::from_slice(&nonce), Payload { msg: value, aad: &aad }).ok()?;
        Some([nonce.as_slice(), &sealed].concat())
    }

    fn open_value(&self, sealed: &[u8], name: &[u8], domain: &str, path: &str) -> Option<Vec<u8>> {
        if sealed.len() < 12 {
            return None;
        }
        let (nonce, body) = sealed.split_at(12);
        let aad = aad(name, domain, path);
        self.cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: &aad }).ok()
    }

    /// The writer on its thread, and the way to it.
    fn start(self) -> Result<(Sender<Msg>, JoinHandle<()>), String> {
        let (tx, rx) = mpsc::channel();
        let writer = std::thread::Builder::new()
            .name("hiwave-profile-cookies".into())
            .spawn(move || self.run(rx))
            .map_err(|e| e.to_string())?;
        Ok((tx, writer))
    }

    /// The writer: batches of changes, one transaction each.
    fn run(mut self, rx: Receiver<Msg>) {
        let mut next_sweep = Instant::now() + SWEEP_EVERY;
        // A batch since the last flush failed to write.
        let mut failed = false;
        loop {
            let first = match rx.recv_timeout(next_sweep.saturating_duration_since(Instant::now())) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    self.sweep();
                    next_sweep = Instant::now() + SWEEP_EVERY;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mut batch = Batch::default();
            batch.take(first);
            let deadline = Instant::now() + BATCH_WINDOW;
            // A flush, a clear or a stop commits at once; otherwise gather until the window ends.
            while !batch.urgent() {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(msg) => batch.take(msg),
                    Err(_) => break,
                }
            }
            while let Ok(msg) = rx.try_recv() {
                batch.take(msg);
            }
            if let Err(e) = self.apply(&batch.changes) {
                tracing::warn!(error = %e, changes = batch.changes.len(), "profile: cookie write failed");
                failed = true;
            }
            if !batch.clears.is_empty() {
                let cleared = self.clear_all();
                if let Err(e) = &cleared {
                    tracing::warn!(error = %e, "profile: deleting saved cookies failed");
                }
                for ack in batch.clears {
                    let _ = ack.send(cleared.clone());
                }
            }
            if !batch.acks.is_empty() || batch.stop.is_some() {
                for ack in batch.acks {
                    let _ = ack.send(!failed);
                }
                if let Some(ack) = batch.stop {
                    let closed = self.conn.close().is_ok();
                    let _ = ack.send(!failed && closed);
                    return;
                }
                failed = false;
            }
        }
    }

    /// Every saved cookie gone from the file, its log, and any damaged copy moved aside.
    fn clear_all(&mut self) -> Result<(), String> {
        self.conn.execute("DELETE FROM cookies", []).map_err(|e| e.to_string())?;
        let busy: i64 = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if busy != 0 {
            return Err("the cookie log could not be emptied".into());
        }
        delete_moved_aside(&self.dir)
    }

    fn apply(&mut self, changes: &[CookieChange]) -> Result<(), String> {
        if changes.is_empty() {
            return Ok(());
        }
        let sealed: Vec<Option<Vec<u8>>> = changes
            .iter()
            .map(|c| match c {
                CookieChange::Upsert(k) => self.seal(&k.value, &k.name, &k.domain, &k.path),
                CookieChange::Remove(_) => None,
            })
            .collect();
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        for (change, sealed) in changes.iter().zip(sealed) {
            match change {
                CookieChange::Upsert(k) => {
                    // A value that could not be sealed is not written.
                    let Some(sealed) = sealed else { continue };
                    tx.execute(
                        "INSERT OR REPLACE INTO cookies
                         (name, domain, path, value, host_only, expires_ms, secure, http_only, created, same_site)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                        params![
                            Name(&k.name),
                            k.domain,
                            k.path,
                            sealed,
                            k.host_only,
                            unix_ms(k.expires),
                            k.secure,
                            k.http_only,
                            k.created as i64,
                            k.same_site.map(SameSite::as_str)
                        ],
                    )
                    .map_err(|e| e.to_string())?;
                }
                CookieChange::Remove(CookieKey { name, domain, path }) => {
                    tx.execute("DELETE FROM cookies WHERE name = ?1 AND domain = ?2 AND path = ?3", params![Name(&name), domain, path])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    fn sweep(&mut self) {
        let _ = self.conn.execute("DELETE FROM cookies WHERE expires_ms <= ?1", [now_ms()]);
    }
}

/// Open the file and take SQLite's exclusive lock at the first read, held until the connection
/// closes: a second HiWave on the profile gets [`OpenError::Locked`] at once and never waits.
fn lock(path: &Path, flags: OpenFlags) -> Result<Connection, OpenError> {
    let conn = Connection::open_with_flags(path, flags).map_err(classify)?;
    conn.busy_timeout(Duration::ZERO).map_err(classify)?;
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE").map_err(classify)?;
    Ok(conn)
}

/// This process's turn to open or delete the cookie file, until dropped: an advisory lock on the
/// profile directory. Held for one open or delete, so a second is long enough to wait.
fn turn(dir: &Path) -> Result<Option<std::fs::File>, OpenError> {
    // Where a directory cannot be opened as a file (Windows) there is no such lock.
    let Ok(handle) = std::fs::File::open(dir) else { return Ok(None) };
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match handle.try_lock() {
            Ok(()) => return Ok(Some(handle)),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Err(std::fs::TryLockError::WouldBlock) => return Err(OpenError::Locked),
            // A disk that has no locks: go on without.
            Err(std::fs::TryLockError::Error(_)) => return Ok(None),
        }
    }
}

/// Whether another process has the cookie file open. Creates nothing.
fn in_use(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let tried = lock(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .and_then(|conn| conn.execute_batch("BEGIN EXCLUSIVE; ROLLBACK;").map_err(classify));
    // A damaged or unreadable file is not in use: nothing could be using it.
    matches!(tried, Err(OpenError::Locked))
}

fn make_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn create_private_file(path: &Path) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map(drop).map_err(|e| e.to_string())?;
    // The mode is masked by the umask on create; set it exactly.
    set_private_file(path)
}

fn set_private_file(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// `cookies.sqlite` (and its WAL and shared memory) become
/// `cookies.corrupt-<unix time>.sqlite`.
fn move_aside(dir: &Path, path: &Path) -> Result<(), String> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let aside = dir.join(format!("cookies.corrupt-{stamp}.sqlite"));
    std::fs::rename(path, &aside).map_err(|e| e.to_string())?;
    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.join(format!("{FILE}{side}")));
    }
    Ok(())
}

/// The profile's saved-cookie files: the database, its log and shared memory, and damaged copies
/// moved aside (they hold cookies too).
fn saved_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = ["", "-wal", "-shm"].iter().map(|side| dir.join(format!("{FILE}{side}"))).collect();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("cookies.corrupt-") && name.ends_with(".sqlite") {
                files.push(entry.path());
            }
        }
    }
    files
}

fn delete_moved_aside(dir: &Path) -> Result<(), String> {
    for path in saved_files(dir).into_iter().skip(3) {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Delete every saved-cookie file in `dir` (keeping cookies was turned off). Call only once
/// nothing in this process has them open ([`CookieProfile::close`] returned true). `Err` when
/// one stays, as they all do while another HiWave process has them open.
pub fn delete_files(dir: &Path) -> Result<(), String> {
    // Until the files are gone, no copy that starts now can open them.
    let Ok(_turn) = turn(dir) else {
        return Err(format!("the saved cookies file is {}", OpenError::Locked));
    };
    if in_use(&dir.join(FILE)) {
        return Err(format!("the saved cookies file is {}", OpenError::Locked));
    }
    for path in saved_files(dir) {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("a saved cookies file could not be deleted ({e})")),
        }
    }
    Ok(())
}

/// "Clear browsing data" for saved cookies, under the rule every clear follows: success only once
/// the store on disk confirms it. `profile`: the attached store, if any. `unreachable`: why saved
/// cookies exist that this run cannot reach (the store would not open, or a delete was put off).
/// With neither, any files left (an earlier delete that failed) are deleted now.
pub fn clear_saved(profile: Option<&CookieProfile>, unreachable: Option<&str>, dir: &Path, within: Duration) -> Result<(), String> {
    match (profile, unreachable) {
        (Some(profile), _) => profile.clear_all(within),
        (None, Some(why)) => Err(why.to_string()),
        (None, None) => delete_files(dir),
    }
}

/// Keeping cookies was turned off: stop the writer, then delete the files, under the same rule
/// as a clear. `Err` when the writer did not finish in `within` (the files stay, for the next
/// start to delete) or a file could not be deleted. Detach the jar's observer first.
pub fn turn_off(profile: Option<CookieProfile>, dir: &Path, within: Duration) -> Result<(), String> {
    if let Some(profile) = profile {
        if !profile.close(within) {
            return Err("saved cookies were still being written".into());
        }
    }
    delete_files(dir)
}

#[cfg(test)]
mod cookie_tests;
