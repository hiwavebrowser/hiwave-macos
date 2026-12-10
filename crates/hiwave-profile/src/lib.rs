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
//! - Logs carry counts only: never a name, value, domain or path.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use rusqlite::{params, Connection};
use rustkit_http::{CookieChange, CookieJar, CookieKey, PersistentCookie};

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
    Flush(Sender<()>),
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
        // The key first: without it nothing is created on disk.
        let key = match key.key() {
            Ok(key) => key,
            Err(e) => {
                tracing::warn!(reason = %e, "profile: no key, cookies are not kept this run");
                return None;
            }
        };
        let mut store = match Store::open(dir, &key) {
            Ok(store) => store,
            Err(e) => {
                tracing::warn!(error = %e, "profile: cookies.sqlite unavailable, cookies are not kept this run");
                return None;
            }
        };
        let (cookies, dropped) = store.load();
        tracing::info!(restored = cookies.len(), dropped, "profile: cookies restored");
        jar.restore(cookies);
        let (tx, rx) = mpsc::channel();
        let writer = std::thread::Builder::new()
            .name("hiwave-profile-cookies".into())
            .spawn(move || store.run(rx))
            .ok()?;
        let sink = tx.clone();
        jar.set_observer(Box::new(move |change| {
            let _ = sink.send(Msg::Change(change));
        }));
        Some(CookieProfile { tx, writer: Some(writer) })
    }

    /// Commit every change reported so far; false if that took longer than
    /// `within` (the quit path's bound) or the writer is gone.
    pub fn flush(&self, within: Duration) -> bool {
        let (done, wait) = mpsc::channel();
        self.tx.send(Msg::Flush(done)).is_ok() && wait.recv_timeout(within).is_ok()
    }
}

impl Drop for CookieProfile {
    fn drop(&mut self) {
        // The jar's observer keeps a sender, so the writer would outlive
        // this: flush, then let it go (it ends with the process).
        let _ = self.flush(Duration::from_secs(2));
        drop(self.writer.take());
    }
}

struct Store {
    conn: Connection,
    cipher: Aes256Gcm,
}

fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn now_ms() -> i64 {
    unix_ms(SystemTime::now())
}

fn aad(name: &str, domain: &str, path: &str) -> Vec<u8> {
    [name, domain, path].join("\u{0}").into_bytes()
}

impl Store {
    fn open(dir: &Path, key: &[u8; 32]) -> Result<Store, String> {
        make_private_dir(dir)?;
        let path = dir.join(FILE);
        let conn = match Self::connect(&path) {
            Ok(conn) => conn,
            Err(e) => {
                // Corrupt: kept aside, as settings.json is, and a fresh file.
                tracing::warn!(error = %e, "profile: cookies.sqlite unreadable, moved aside");
                move_aside(dir, &path)?;
                Self::connect(&path)?
            }
        };
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
        Ok(Store { conn, cipher })
    }

    fn connect(path: &Path) -> Result<Connection, String> {
        let fresh = !path.exists();
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        if fresh {
            set_private_file(path)?;
        }
        let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if check != "ok" {
            return Err("integrity check failed".into());
        }
        conn.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS cookies (
                 name TEXT NOT NULL, domain TEXT NOT NULL, path TEXT NOT NULL,
                 value BLOB NOT NULL, host_only INTEGER NOT NULL, expires_ms INTEGER NOT NULL,
                 secure INTEGER NOT NULL, http_only INTEGER NOT NULL, created INTEGER NOT NULL,
                 same_site TEXT,
                 PRIMARY KEY (name, domain, path));",
        )
        .map_err(|e| e.to_string())?;
        let version: Option<i64> =
            conn.query_row("SELECT max(version) FROM schema_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        match version {
            None => {
                conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [SCHEMA_VERSION])
                    .map_err(|e| e.to_string())?;
            }
            Some(v) if v > SCHEMA_VERSION => return Err(format!("schema {v} is newer than this HiWave's")),
            Some(_) => {}
        }
        // The WAL and shared-memory files take the database's mode.
        for side in ["-wal", "-shm"] {
            let mut p = path.as_os_str().to_owned();
            p.push(side);
            let p = PathBuf::from(p);
            if p.exists() {
                set_private_file(&p)?;
            }
        }
        Ok(conn)
    }

    /// The live rows as cookies, and how many were dropped (expired, or not
    /// readable under this key): those rows are deleted.
    fn load(&mut self) -> (Vec<PersistentCookie>, usize) {
        let now = now_ms();
        let mut cookies = Vec::new();
        let mut dead: Vec<(String, String, String)> = Vec::new();
        {
            let Ok(mut stmt) = self.conn.prepare(
                "SELECT name, domain, path, value, host_only, expires_ms, secure, http_only, created FROM cookies",
            ) else {
                return (cookies, 0);
            };
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, bool>(6)?,
                    r.get::<_, bool>(7)?,
                    r.get::<_, i64>(8)?,
                ))
            });
            let Ok(rows) = rows else { return (cookies, 0) };
            for (name, domain, path, sealed, host_only, expires_ms, secure, http_only, created) in rows.flatten() {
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
                        created: created.max(0) as u64,
                    }),
                    None => dead.push((name, domain, path)),
                }
            }
        }
        let dropped = dead.len();
        if let Ok(tx) = self.conn.transaction() {
            for (name, domain, path) in dead {
                let _ = tx.execute("DELETE FROM cookies WHERE name = ?1 AND domain = ?2 AND path = ?3", params![name, domain, path]);
            }
            let _ = tx.commit();
        }
        (cookies, dropped)
    }

    fn seal(&self, value: &str, name: &str, domain: &str, path: &str) -> Option<Vec<u8>> {
        let mut nonce = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let aad = aad(name, domain, path);
        let sealed = self.cipher.encrypt(Nonce::from_slice(&nonce), Payload { msg: value.as_bytes(), aad: &aad }).ok()?;
        Some([nonce.as_slice(), &sealed].concat())
    }

    fn open_value(&self, sealed: &[u8], name: &str, domain: &str, path: &str) -> Option<String> {
        if sealed.len() < 12 {
            return None;
        }
        let (nonce, body) = sealed.split_at(12);
        let aad = aad(name, domain, path);
        let plain = self.cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: &aad }).ok()?;
        String::from_utf8(plain).ok()
    }

    /// The writer: batches of changes, one transaction each.
    fn run(mut self, rx: Receiver<Msg>) {
        let mut next_sweep = Instant::now() + SWEEP_EVERY;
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
            let mut changes = Vec::new();
            let mut acks = Vec::new();
            let take = |msg: Msg, changes: &mut Vec<CookieChange>, acks: &mut Vec<Sender<()>>| match msg {
                Msg::Change(c) => changes.push(c),
                Msg::Flush(ack) => acks.push(ack),
            };
            take(first, &mut changes, &mut acks);
            let deadline = Instant::now() + BATCH_WINDOW;
            // A flush commits at once; otherwise gather until the window ends.
            while acks.is_empty() {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(msg) => take(msg, &mut changes, &mut acks),
                    Err(_) => break,
                }
            }
            while let Ok(msg) = rx.try_recv() {
                take(msg, &mut changes, &mut acks);
            }
            if let Err(e) = self.apply(&changes) {
                tracing::warn!(error = %e, changes = changes.len(), "profile: cookie write failed");
            }
            for ack in acks {
                let _ = ack.send(());
            }
        }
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
                         (name, domain, path, value, host_only, expires_ms, secure, http_only, created)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            k.name,
                            k.domain,
                            k.path,
                            sealed,
                            k.host_only,
                            unix_ms(k.expires),
                            k.secure,
                            k.http_only,
                            k.created as i64
                        ],
                    )
                    .map_err(|e| e.to_string())?;
                }
                CookieChange::Remove(CookieKey { name, domain, path }) => {
                    tx.execute("DELETE FROM cookies WHERE name = ?1 AND domain = ?2 AND path = ?3", params![name, domain, path])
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

fn make_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(())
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

#[cfg(test)]
mod cookie_tests;
