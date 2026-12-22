# IndexedDB storage (slice 1)

This builds on SITE-STORAGE (`docs/design/SITE_STORAGE.md`, #2124) and keeps every guarantee it gives `localStorage`.

**Status:** the storage layer (`rustkit-idb`: `key.rs`, `backend.rs`, `schedule.rs`) is in. Most of this page is the plan for the bindings PR, which adds the IndexedDB thread, the catalog, the connection cap and the profile wiring. The parts already in the storage layer are `secure_delete`, an abort restoring everything, key order, and transaction scheduling.

## Files

- Each database is one SQLite file under `<data dir>/profile/site-storage/indexeddb/<partition>/`. `<partition>` is a hash of (top-level site, origin). The page's database name is not used as a file name: a small catalog file per partition maps each name to a file number.
- Directories are 0700 and files 0600, created with that mode before SQLite opens them (`rustkit-storage`'s helpers). SQLite gives `-wal` the same mode.
- `secure_delete` is on. A deleted row is overwritten, not left in a free page.

## One instance per profile

- The profile's single lock is the one `localStorage` already holds: the exclusive SQLite lock on `local_storage.sqlite`. IndexedDB uses disk only in the instance that holds it.
- A second instance on the profile runs IndexedDB in memory for that run, as it does `localStorage`. The two never share a database file. A second lock scheme per database would let the instances split one origin's databases between them.

## Clearing and deleting

- `deleteDatabase` closes the database's connection and deletes its file and side files. It reports success only once every file is gone.
- "Clear browsing data" closes every IndexedDB connection and deletes the whole `indexeddb/` tree. Success is reported only once every file is gone, under the same rule as cookies and site data. A file that stays (the instance does not hold the profile lock, or a delete fails) is a failed clear, with the reason.
- After a transaction that deleted records commits, the WAL gets a truncating checkpoint, so the old values do not stay in `-wal`. The same applies when a database is closed.

## File handles

- One IndexedDB thread per process owns every connection. A database that no page has open, and that has no transaction running, is closed.
- A process-wide cap of 32 open SQLite connections applies. Past it, the least recently used idle connection is closed, to be reopened on next use.
- If every open connection has a running transaction, a request to open another database waits until one finishes. It does not open more files.
- A connection uses at most two descriptors (the file and `-wal`; exclusive locking needs no `-shm`). So all IndexedDB together uses at most about 64 descriptors, however many databases an origin opens.
- Quota (the per-origin limit) applies to total bytes, not to the number of databases.
