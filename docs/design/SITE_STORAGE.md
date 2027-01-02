# SITE-STORAGE: site data on disk

Status: PR 1 (localStorage). IndexedDB follows in later PRs on the same backend.

## Problem

`localStorage` lived only in memory (`rustkit-engine/src/web_storage.rs`: "Nothing is written to disk"). So a site that keeps a login, settings or a cart there lost it every time the app restarted. IndexedDB does not exist yet: `indexedDB` is undefined, and the 12-07 census scored 0.3% on WPT IndexedDB.

## Design

- **Crate `rustkit-storage`** holds site data on disk for every storage API. It uses SQLite through the workspace's `rusqlite`. Its only new dependency is `psl`, which `rustkit-http` already uses.
- **Partition.** Every area is keyed by (top-level site, origin), the way Chrome partitions storage. The top-level site is the scheme plus the registrable domain, for example `https://example.com` for `https://www.example.com:8443/`. A frame of one origin under two sites gets two stores. A document with an opaque origin (`data:`, a top-level `about:blank`, sandboxed) gets no stored data. A top-level document's partition is (its own site, its own origin); a frame's is (the page's site, its own origin), and an `about:` frame has that of the document it is in (`frame_site_data.rs`).
- **localStorage.**
  - The in-memory area in `web_storage.rs` is still what script reads and writes.
  - The first time a document of a partition asks for its area, it is read from `local_storage.sqlite`, in the order the items were first set (`key(n)`).
  - Every change (set, remove, clear) goes to one writer thread, which batches it into a transaction. A key that waits for it and is written again waits once, with its last value; a clear takes what waits for its area with it. Reads go through the same thread, so a read never sees data that a queued clear has removed.
  - The read runs with the process-wide storage lock released, so a slow disk holds up only the document that asked, not every tab.
  - Keys and values are JS strings. A lone surrogate crosses into Rust escaped (U+10FFFF and four hex digits; U+10FFFF itself is doubled) and is restored on the way back, so it round-trips in memory, on disk and in `storage` events. An escaped lone surrogate counts 3 code units toward the quota instead of 1.
  - The 10 MiB per-area quota is unchanged.
- **sessionStorage** stays in memory, per tab.
- **Where the data lives.** The file is `<data dir>/profile/site-storage/local_storage.sqlite`, in WAL mode. The directory is 0700 and the file is 0600, created with that mode before SQLite opens it; SQLite gives `-wal` the same mode.
- **One instance per profile.** HiWave has no single-instance guard, so the store holds SQLite's exclusive lock while it is open. A second instance on the same profile cannot open the file.
  - **Quick restart:** a run that is quitting lets go of the file a moment later, so opening the file waits up to 1 s for it. A quit and an immediate reopen therefore keep site data on disk.
  - **Past the wait:** the new run logs the error and keeps `localStorage` in memory. When the other HiWave lets go of the saved cookies, it opens the site data too, and tries again every second while a third one has it (`profile_wait.rs`). Turning the setting on there says in Settings that site data stays in memory until a restart.
  - **Late takeover:** opening the file later (`set_dir` again) merges it with what pages wrote meanwhile. Areas pages already use get the file's items they lack, and a key a page wrote or removed wins: what pages removed or cleared while the file was out of reach is taken out of it first. Then everything in memory is written to the file. After one read that fails no other area is read: they stay in memory. IndexedDB is not merged: while pages have databases in memory, it stays there for the run, unless a clear waits for the files.
- **Startup cost.** Opening reads only the header and schema, so it does not grow with the file. Damage deeper in the file shows up as a failed read or write, handled below.
- **App.**
  - Site data follows the existing "Keep cookies and site data across restarts" setting. Turning it off closes the file, then deletes it, at the user's request, as it does for cookies. The files are not deleted while anything has them open: not when this instance's writer does not stop within 2 s, and not when another instance holds them (checked by trying the lock). The delete is then put off, Settings says "Saved site data will be deleted the next time HiWave starts" with the reason, and every start with the setting off tries again.
  - "Clear browsing data" > "Cookies and site data" also clears every `localStorage` area, in memory and on disk, and waits for the result. A failed clear is shown as "Could not clear: site data (reason)", never as cleared. That includes an instance that never opened the file (another window holds it, or it is damaged) and one whose put-off delete has not happened: the saved data is still on disk, so the clear reports it. If that instance gets the files later, it clears them before it uses anything of them, IndexedDB's too, and while it waits for them Settings says so. A clear, and opening, closing and deleting the file, happen one after the other.
  - A disk read that was already running when site data was cleared is thrown away, so cleared values cannot come back into memory (a clear generation counter).
- **What the UI reports.** Every "Cleared" and every delete in Settings is true:
  - History, downloads and shelf are reported cleared only once their files are saved.
  - The same rule for cookies and site data: a clear is reported only once the store on disk confirms it. For cookies, the writer deletes every row (with `secure_delete`), empties its log and removes damaged copies moved aside, then answers. If the cookie store never attached this run (no Keychain key, a file that would not open) or an earlier delete was put off, the clear reports why instead. With keeping cookies off and files left by a failed delete, the clear deletes them now, or reports that it could not.
  - Turning cookies off stops the cookie writer and waits for it to close the file before deleting. If it has not finished, the files stay, Settings says they will be deleted at the next start, and a clear reports them until then.
  - **The cookie file has one owner at a time**, under the same exclusive lock as site data.
    - On exit the app writes what is pending and closes the file, so a copy started right away can open it.
    - A copy that finds it taken tries again every 100 ms, for as long as it runs. The window opens at once; the restored page waits up to 3 s, so that it does not load signed out.
    - Still taken after 3 s: the page loads with cookies in memory, and a bar under the toolbar says so. When the file is free later, the saved cookies are merged in and the bar says they are back. Settings shows the same reason, and a clear reports it.
    - The merge: a cookie this run set or deleted wins over the saved one, except that a script does not replace an `HttpOnly` one nor plain http a `Secure` one. A clear in the meantime clears the saved ones too.
    - Opening, moving a damaged file aside and deleting take turns, under an advisory lock on the profile directory, so no copy opens a file that is being deleted. The locks go with the process, so a crash leaves none behind.
  - Site data as above. Turning the setting off reports a put-off or failed delete of site data or cookies.
- **Clearing removes the bytes.** `secure_delete` is on, so deleted rows are overwritten in the file. After a clear, a `wal_checkpoint(TRUNCATE)` moves the result into the main file and empties the log, so no old copy of a value stays in `-wal`. A checkpoint that cannot finish counts as a failed clear.
  - Exit waits for pending writes, with a bounded flush.
  - Unattended harnesses (`HIWAVE_TEST_HOOKS`, `HIWAVE_TEST_SIDEBAR`) keep storage in memory only.
- **Failures.** A damaged, unwritable or newer-schema file is never deleted, moved or rewritten, and never panics or hangs:
  - Opening it fails with a clear error, which the app logs. `localStorage` then works in memory for that run.
  - A failed write is logged once, and that change stays in memory. The writes around it are still made, and from then on every removal, clear and value is written, also when the area in memory has nothing to change.
  - A read that fails or cannot finish within 5 s gives an empty area rather than a hang. From then on, no more reads are made for that run. That partition, and any partition first used after it, is memory-only: nothing it does reaches the disk, `clear()` included. So a page that never saw its saved data cannot overwrite or delete it. Only what pages removed by name or cleared before a late takeover is taken out, also when the file's area cannot be read then.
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
  - The directory is 0700, and the file and its `-wal` are 0600.
  - After a clear of one area and of all areas, the cleared keys and values appear nowhere in the raw bytes of the files, open or closed. A clear that cannot run reports an error.
  - A second store on an open profile cannot open it, and can once the first closes. Deleting the files while another store has them open is refused and leaves them; it works once the first closes.
  - A damaged file gives an error and is left byte-for-byte untouched.
  - An unwritable directory or a newer schema gives an error.
  - Site and partition rules: the registrable domain, IP and localhost, scheme, opaque origins.
- `rustkit-engine`:
  - One origin under two top-level sites has two areas.
  - A disk read stuck for one partition does not hold up storage calls for others.
  - A partition whose read failed never writes to or clears the disk, and neither does one first used after the failure.
  - A failed clear of all site data is reported.
  - An instance that could not open the file (another holds it) reports its clear as failed, with "another HiWave window" as the reason. It does not delete the files, and still reports clears as failed until the delete has happened.
  - A disk read in flight when site data is cleared does not bring the old values back.
  - The clear of all site data is queued while the store is still locked, so no read can slip in ahead of it.
- `hiwave-profile`: a clear reports the saved cookies when the key was refused, when the file would not open, and after a failed delete (deleting them now when it can). A clear of the attached store leaves no row, no cookie name in any byte of the files, and no damaged copy. Turning cookies off keeps the files while the writer is still writing. `tests/second_instance.rs` runs the first instance as another process: the second cannot open, clear or delete its cookie file, takes it over with both runs' cookies when the first quits, and can open it once the first is killed. The real-window check `cookie_relaunch` quits the app and opens it again at once.
  - Lone surrogates round-trip in keys, values, `key()`, `Object.keys` and `storage` events.
  - `tests/site_storage_restart.rs` restarts for real by running each phase as a new process against one throwaway profile: write, read back after the restart, clear site data, read empty. A damaged file leaves the page with working in-memory storage and the file untouched.
