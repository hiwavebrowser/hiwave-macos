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

## File handles

- A database that no page has open, and that has no transaction running, is closed.
- A process-wide cap of 32 open database files applies. Past it, the least recently used idle file is closed, to be reopened on next use.
- When every open file has a running transaction, a transaction on another database waits until one finishes. It never opens a 33rd file.
- A file uses at most two descriptors (the file and `-wal`). So all of IndexedDB uses at most about 66 descriptors, counting the catalog, however many databases an origin opens.
- Quota (the per-origin limit) applies to total bytes, not to the number of databases.

## Keys

Arrays in a key nest at most 2000 deep, Chrome's limit; a deeper key is a DataError. Encoding and comparing keys recurse, so this cap bounds the stack.
