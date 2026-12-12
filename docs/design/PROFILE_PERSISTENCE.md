# PROFILE-PERSISTENCE: cookies and localStorage survive a restart

Status: design for review. No code yet. Row: PROFILE-PERSISTENCE (widened from WEB-STORAGE-DISK; navigation-grade).

## Why

Every quit logs Pete out of every site.

The cookie jar (`rustkit-http/src/cookies.rs`) is in memory only ("gone with the process"). After #1839, `localStorage` is shared per origin but also lasts only as long as the app.

A browser people use keeps persistent cookies and site storage across restarts. HiWave's privacy goals set the limit: **a session cookie never touches disk, and neither does `sessionStorage`.**

## Where it lives

The app already keeps its data in `AppConfig::data_dir`, which is `dirs::data_local_dir()/hiwave` (`~/Library/Application Support/hiwave` on macOS). It holds `settings.json`, `vault.db`, `visit_history.json` and others.

The profile is a new directory under it:

```
~/Library/Application Support/hiwave/profile/        (0700)
    cookies.sqlite        persistent cookies              (0600)
    local_storage.sqlite  localStorage, one row per item  (0600)
```

- **SQLite, through `rusqlite`.** It is already a workspace dependency (bundled; the vault uses it).
  - A write is one row upsert, not a rewrite of the whole jar or a 10 MiB origin.
  - It runs in WAL mode, so a crash leaves the last committed state.
  - A `schema_version` table covers migrations.
- **Ownership stays with the app.** The engine crates (`rustkit-http`, `rustkit-engine`) do no disk I/O. They gain a restore entry point and a change observer. A new app-side crate, `hiwave-profile` (like `hiwave-vault`), owns the files and a writer thread.
- **Tools never persist.** `parity-capture`, the gate, the boards and every test build engines without a profile, so they stay deterministic and leave nothing behind.

## Cookies

### What is written

- **Persistent cookies only:** those with `Expires` or `Max-Age`.
  - `Cookie` gains an explicit `persistent: bool`. Today "no `expires`" stands in for "session"; the flag makes the rule something a test can name.
  - The persisted columns are those `Cookie` already keeps: name, value, domain, `host_only`, path, expiry, secure, `http_only`, and `created` (for header order and eviction). There is also an empty `same_site` column, for when the jar enforces SameSite (it doesn't yet).
- **Session cookies are never written. This is enforced in one place:** the observer sees a `CookieChange` and acts on it like this:

  | Change | Disk action |
  |---|---|
  | `Upsert(PersistentCookie)` | upsert the row |
  | `Remove(key)` | delete the row |
  | Session cookie set (new, or replacing anything) | **delete** any row with its key |

  The last line matters. A persistent cookie replaced by a session cookie of the same name, domain and path must lose its row. Otherwise the old persistent value would come back after a restart.
- **Expiry:**
  - expired rows are skipped and deleted on restore;
  - a write never stores an expired cookie;
  - the writer sweeps expired rows once an hour and at startup;
  - `Max-Age=0` and a past `Expires` are removals.
- **Eviction:** the jar's 3,000 cap evicts the oldest; each evicted persistent cookie is a `Remove`.

### Encryption at rest (proposed for phase 1)

Cookie values are bearer tokens. Chrome on macOS encrypts them with a key it keeps in the login Keychain ("Chrome Safe Storage").

The proposal does the same:
- **Value column:** AES-256-GCM (`aes-gcm` is already in the workspace), with a fresh nonce per row.
- **Key:** 32 random bytes, kept in the Keychain as a generic password, service "HiWave Safe Storage".
- **What it protects:** a copied profile directory, a backup or a careless sync yields no usable sessions. A process running as the user still can't read the key without a Keychain prompt.
- **Cost:** a new dependency, `security-framework` (the Keychain API), with a `THIRD_PARTY_NOTICES` entry.
- **No Keychain:** if the Keychain refuses (locked, denied), cookies are not persisted that run. They stay memory-only, and one warning is logged. **Nothing is written in plaintext as a fallback.**

`localStorage` values are encrypted the same way, with the same key.

### #1828's shared jar

VT1 (#1828) makes one process-wide `Arc<CookieJar>` (`content_cookie_jar()`, a `OnceLock` in the app), which every content engine's loader uses. Persistence attaches to that one jar, so there is one writer and nothing to merge between engines:

1. At startup, before the first content engine is built, the app opens the profile and calls `CookieJar::restore(rows)` on the shared jar.
2. It installs the observer with `CookieJar::set_observer(Box<dyn Fn(CookieChange) + Send + Sync>)`. The observer only queues; it never does I/O under the jar's lock.
3. The writer thread drains the queue: one transaction per batch, committed within about a second of the change, and flushed on quit.

App-owned views (the chrome, settings, the Inspector) do not use the content jar, so they neither read nor write the profile.

Order: phase 1 builds on VT1's `content_cookie_jar()`. If VT1 has not landed by then, phase 1 adds that `OnceLock` itself, exactly as #1828 describes it, so the two converge on one jar either way.

## localStorage (after #1839)

#1839's process-wide store (`rustkit-engine/src/web_storage.rs`) gains:

- **`set_backing(load, observer)`:**
  - `load(origin)` returns that origin's items. It is called the first time an origin is touched in a run, so origins are loaded lazily and a large profile is never read whole.
  - The observer sees `Set { origin, key, value }`, `Remove { origin, key }` and `Clear { origin }`. Like the cookie observer, it only queues.
- **Unchanged:** the quota (10 MiB per origin, counted as UTF-16) and the events.
- **`sessionStorage` is never written.** Its areas have no observer.
- **Opaque origins** (`data:`, `about:blank`, `load_html`) are never stored. They aren't in the store today either.

## Clearing browsing data

Settings → Clear Browsing Data gains a **"Cookies and site data"** checkbox next to history, downloads and shelf. Checked, it:

1. **Empties the jar in memory, session cookies included.** Open tabs send no cookie from the next request on.
2. **Empties `localStorage` and `sessionStorage` in memory** for every origin. Pages already open keep whatever their script holds in variables; no `storage` events fire (Chrome fires none when clearing data).
3. **Empties disk:** `DELETE` from both tables, then `VACUUM`, so freed pages don't keep old values in the file, then a WAL checkpoint and truncate.
4. **Reports** what it cleared, as the other checkboxes do.

Clearing visit history does not touch cookies; that is a separate box.

Also proposed is a setting, **"Clear cookies and site data when HiWave quits"**, default off. With it on, the profile is never written at all (no observer is installed), which is stronger than deleting at quit. Per-site clearing is a later row.

## Lifecycle and failure

- **Startup:**
  - open with `PRAGMA integrity_check`;
  - a corrupt file is moved aside (`cookies.corrupt-<unix time>.sqlite`) and the run starts empty, the same policy as `settings.json` (`load_json_keep_aside`);
  - an I/O error means no persistence this run, and the file is left alone.
- **Quit:** the window-close path flushes the writer, bounded at 2 s. A crash loses at most the last second of changes.
- **Permissions:** the directory is 0700 and the files 0600, set on create and checked at open.
- **Logs:** counts only (`profile: restored 412 cookies, 37 origins`). Never names, values, domains or origins.

## Tests (red first)

Each phase's tests, all in `hiwave-profile`'s suite unless noted.

**Phase 1, cookies**
- A session cookie set and flushed is not in the file. The test scans the raw bytes of the db, WAL included, for its value. A persistent one is there, and encrypted (its plaintext value is not in the file either).
- Round trip: a jar restored from the profile sends the persistent cookie and not the session one.
- An expired row is not restored and is deleted. `Max-Age=0` deletes the row.
- A persistent cookie replaced by a session cookie of the same key: no row is left, and after a restart nothing is sent.
- Eviction past 3,000 deletes the evicted rows.
- With the Keychain unavailable (an injected failing key source), nothing is written.
- A corrupt file is moved aside and the jar starts empty.
- An engine built with no profile writes nothing. This lives in the engine suite: the jar has no observer, and the test checks for a temp directory that stays empty.

**Phase 2, localStorage**
- Round trip per origin, loaded lazily on first touch.
- `sessionStorage` never reaches the file.
- Quota is unchanged after a restore.
- `clear()` deletes the origin's rows.

**Phase 3, clearing**
- "Cookies and site data" empties memory (session cookies included) and both files. After the VACUUM, the file has no trace of the old values (raw byte scan).
- "Clear on quit" installs no observer and leaves the file empty.

**Real window** (`tools/real_window/`): log in to a local fixture that sets one persistent and one session cookie, quit HiWave, relaunch. The fixture sees the persistent cookie and not the session cookie.

## Phases (each its own PR off develop)

1. **Cookies:** the `persistent` flag, `restore`, the observer, `hiwave-profile` with its writer thread and encryption, startup and quit wiring. This fixes the logout pain.
2. **localStorage:** after #1839 lands.
3. **Clearing:** the clear-data checkbox and the clear-on-quit setting.

## Decisions for the lead and Pete (the default goes ahead if no answer)

1. **Persist cookies and `localStorage` by default.** Default: yes, with "clear on quit" off. It is a product goal, so it is Pete's call.
2. **Encrypt at rest with a Keychain key.** Default: yes, in phase 1, adding the `security-framework` dependency. The alternative is plaintext files at 0600, which I don't recommend for bearer tokens.
3. **Session cookies on "reopen last session".** Chrome restores them when it continues where you left off. Default: never; a session cookie dies with the process, always.
