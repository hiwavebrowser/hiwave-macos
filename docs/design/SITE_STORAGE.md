# SITE-STORAGE: site data on disk

Status: PR 1 (localStorage). IndexedDB follows in later PRs on the same backend.

## Problem

`localStorage` lived only in memory (`rustkit-engine/src/web_storage.rs`: "Nothing is written to disk"). So a site that keeps a login, settings or a cart there lost it every time the app restarted. IndexedDB does not exist yet: `indexedDB` is undefined, and the 12-07 census scored 0.3% on WPT IndexedDB.

## Design

- **Crate `rustkit-storage`** holds site data on disk for every storage API. It uses SQLite through the workspace's `rusqlite`. Its only new dependency is `psl`, which `rustkit-http` already uses.
- **Partition.** Every area is keyed by (top-level site, origin), the way Chrome partitions storage. The top-level site is the scheme plus the registrable domain, for example `https://example.com` for `https://www.example.com:8443/`. A frame of one origin under two sites gets two stores. A document with an opaque origin (`data:`, `about:blank`, sandboxed) gets no stored data. Today only top-level documents use web storage, so their partition is (their own site, their own origin). Frames will pass their top-level site once iframes get storage.
- **localStorage.**
  - The in-memory area in `web_storage.rs` is still what script reads and writes.
  - The first time a document of a partition asks for its area, it is read from `local_storage.sqlite`, in the order the items were first set (`key(n)`).
  - Every change (set, remove, clear) goes to one writer thread, which batches it into a transaction. Reads go through the same thread, so a read never sees data that a queued clear has removed.
  - The 10 MiB per-area quota is unchanged.
- **sessionStorage** stays in memory, per tab.
- **Where the data lives.** The file is `<data dir>/profile/site-storage/local_storage.sqlite`, in WAL mode. The directory is 0700 and the file is 0600, created with that mode before SQLite opens it.
- **App.**
  - Site data follows the existing "Keep cookies and site data across restarts" setting. Turning it off deletes the saved file, at the user's request, as it does for cookies.
  - "Clear browsing data" > "Cookies and site data" also clears every `localStorage` area, in memory and on disk.
  - Exit waits for pending writes, with a bounded flush.
  - Unattended harnesses (`HIWAVE_TEST_HOOKS`, `HIWAVE_TEST_SIDEBAR`) keep storage in memory only.
- **Failures.** A damaged, unwritable or newer-schema file is never deleted, moved or rewritten, and never panics or hangs:
  - Opening it fails with a clear error, which the app logs. `localStorage` then works in memory for that run.
  - A failed write is logged once, and the changes stay in memory.
  - A read that cannot finish within 5 s gives an empty area rather than a hang.
  - `localStorage` is synchronous and has no error to report besides `QuotaExceededError`, so the page sees working storage that will not persist. IndexedDB will report such failures to the page as `UnknownError` on the request.
- **Privacy.**
  - Values are **not encrypted at rest**. Cookies are encrypted, but site data, like Chrome's, relies on the user-only file mode.
  - HiWave has no private mode today. When one exists, its storage must stay in memory (`set_site_storage_dir(None)` for its engines).
  - Tests use throwaway directories only.

## IndexedDB (next PRs, approved plan)

- A rewrite of `rustkit-idb` on this backend: one SQLite file per (partition, database).
- Keys use an order-preserving binary encoding in the order number < date < string (UTF-16 code units, lone surrogates kept) < binary < array.
- Values are stored as `structured_clone.js` strings.
- One IndexedDB thread per process.
  - Read-write transactions on a database run one at a time, in creation order.
  - Readers see a stable snapshot.
  - An aborted `versionchange` restores the old version and schema.
- Events are delivered in request order through the live-turn task queue.

## Tests

- `rustkit-storage`:
  - Items and their order survive a reopen.
  - Partitions are separate, and clearing works per partition and for all.
  - The directory is 0700 and the file 0600.
  - A damaged file gives an error and is left byte-for-byte untouched.
  - An unwritable directory or a newer schema gives an error.
  - Site and partition rules: the registrable domain, IP and localhost, scheme, opaque origins.
- `rustkit-engine`:
  - One origin under two top-level sites has two areas.
  - `tests/site_storage_restart.rs` restarts for real by running each phase as a new process against one throwaway profile: write, read back after the restart, clear site data, read empty. A damaged file leaves the page with working in-memory storage and the file untouched.
