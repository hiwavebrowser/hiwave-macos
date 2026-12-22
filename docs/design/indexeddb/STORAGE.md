# IndexedDB storage (slice 1)

This builds on SITE-STORAGE (`docs/design/SITE_STORAGE.md`, #2124) and keeps every guarantee it gives `localStorage`. The code is `rustkit-idb`: `key.rs`, `backend.rs`, `schedule.rs` and `service.rs` (the host the page bindings will call). The bindings come in the next PR.

## Files

- Each database is one SQLite file, `<data dir>/profile/site-storage/indexeddb/<n>.sqlite`. `catalog.sqlite` maps (partition, database name) to `n`, so no file name says which site it belongs to.
- Directories are 0700 and files 0600, created with that mode before SQLite opens them (`rustkit-storage`'s helpers). SQLite gives `-wal` the same mode.
- `secure_delete` is on, so a deleted row is overwritten rather than left in a free page. `locking_mode=EXCLUSIVE` is also set: an open database holds its file's lock, and WAL needs no `-shm`.
- A damaged file, or one written by a newer build, is left as it is. That database lives in memory for the run, with a log line.
- Values are stored as text in the bindings' structured-clone format, with binary data written as hex.

## Transactions

- A read-write or versionchange transaction is one SQLite transaction on the database's one connection.
- A read-only transaction opens none, because a reader's COMMIT on the shared connection would commit a writer's half-done work.
- The scheduler keeps a reader off every store a running writer has in scope, so the reader still sees a stable snapshot. A writer on other stores never touches what the reader reads.

## One instance per profile

- The profile's single lock is the one `localStorage` already holds: the exclusive SQLite lock on `local_storage.sqlite`. IndexedDB uses disk only while this instance holds it (`set_site_storage_dir`).
- A second instance on the profile runs IndexedDB in memory for that run, as it does `localStorage`. The two never share a database file.

## Clearing and deleting

- `deleteDatabase` waits for every connection to close, then deletes the file and its side files. It reports success only once they are gone.
- Deleting refuses a file that any connection still holds, because unlinking an open file would report it gone while the data lived on through the open descriptor.
- An aborted upgrade of a new database (one at version 0) deletes it, as the spec says.
- "Clear browsing data" closes every IndexedDB connection and deletes every database file. Success is reported only once every file is gone, under the same rule as cookies and site data.
- A commit that deleted data gets a truncating WAL checkpoint, so old values do not stay in `-wal`. A database gets one too when it is closed.

## The host trusts no caller

The page's bindings run beside page script, so `service.rs` checks every request itself:

- A write (`put`, `delete`, `clear`, a key from the generator) in a read-only transaction is a ReadOnlyError.
- A schema change outside a versionchange transaction is an InvalidStateError.
- A store or index outside the transaction's scope is a NotFoundError. Ids are mapped to store names from the database itself.
- If a writer's `BEGIN` fails, the transaction fails: it never runs on auto-commit.

## File handles

- A database that no page has open, and that has no transaction running, is closed.
- One top-level site may hold at most 8 files open. Past that, its own least recently used idle file closes; if none is idle, its transaction waits. Other sites are unaffected.
- The whole process holds at most 32 files. Past that, the least recently used idle file closes. The databases waiting for a file are served first come, first served, so a busy site cannot overtake an earlier waiter.
- Nothing pushes a wake-up to a waiter. The host answers `{"wait": true}` or `running: false`, and the bindings ask again from a timer. They never block the page's thread.
- A transaction or open that has waited 30 seconds fails with UnknownError rather than waiting forever.
- A file uses at most two descriptors (the file and `-wal`). So all of IndexedDB uses at most about 66 descriptors, counting the catalog, however many databases an origin opens.
- Every page in the process goes through one lock on the host, across SQLite I/O. That is acceptable for slice 1; a thread per database can come later.

## Quota

These are this PR's limits; Chrome's are to be measured before IndexedDB is on by default.

- **Bytes per top-level site:** 1 GiB, counting open databases' pages and closed files. A `put` past it is a QuotaExceededError. The plan's "10% of free disk" needs a free-space query, which comes with the default-on PR.
- **One value:** at most 128 MiB.
- **One request:** at most 129 MiB.
- **Databases per partition:** at most 256. Opening one more is a QuotaExceededError.

## Keys

Arrays in a key nest at most 2000 deep, Chrome's limit; a deeper key is a DataError. Encoding and comparing keys recurse, so this cap bounds the stack. In this slice the request's JSON stops at 128 levels, so a key nested more than about 126 arrays deep is a DataError before it reaches the cap. That is stricter than Chrome, and safe.
