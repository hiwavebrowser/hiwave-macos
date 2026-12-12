# WEB-STORAGE-ORIGIN: localStorage and sessionStorage per origin

Status: implemented on `fix/web-storage-origin`. Row: WEB-STORAGE-ORIGIN.

## Problem

`localStorage` and `sessionStorage` were a `Map` inside each document's bindings (`rustkit-bindings/src/lib.rs`, the global's object literal). A navigation, reload or second tab started empty. So a site that keeps login or cart state in `localStorage` lost it on every click.

## What Chrome 148 does

Measured with Chrome for Testing 148.0.7778.216 (`tools/parity_oracle/web_storage_log.mjs`, receipt `docs/diagnostics/2026-12-10/web_storage/web_storage_cft148.json`):

- **Navigation and reload.** Both storages survive same-origin navigation, reload and back.
- **New tab.** A new same-origin tab shares `localStorage` but starts with an empty `sessionStorage`.
- **`window.open`.** A tab opened by `window.open` starts with a copy of the opener's `sessionStorage`. The two then diverge.
- **Other origins** see neither storage.
- **`storage` events.** A `localStorage` write that changes the area fires `storage` at every other same-origin tab. The event carries key, old and new value, the writer's URL and the `localStorage` area. Details:
  - the writer and other origins get none;
  - `clear()` sends a null key;
  - an unchanged `setItem` fires nothing;
  - `sessionStorage` writes reach no other tab.
- **Items as properties.** Items are the Storage object's own enumerable properties, so `localStorage.foo`, `Object.keys` and `JSON.stringify` all see them. Assigning to a name the prototype already has (`localStorage.getItem = ..`) makes an own expando, not an item.
- **Quota.** Each area holds 10 MiB counted as UTF-16. A write that would go over throws a `QuotaExceededError` DOMException and stores nothing.

## Design

- **One process-wide store** (`rustkit-engine/src/web_storage.rs`, a `Mutex` behind a `OnceLock`). The app runs one `Engine` per content view, some on their own content thread, so a per-engine store would not be shared between tabs.
  - `localStorage` is keyed by origin.
  - `sessionStorage` is keyed by (tab, origin).
- **The tab.** Each `ViewState` owns a `web_storage::Tab`, which outlives navigations. Dropping it drops the tab's session areas and its event queue.
- **The app's tab (#1839 R2).** The app shows every tab in one content view, so the view is not the tab. Before it loads a tab's page, `navigate_content` names the active tab (`PageCmd::SetStorageTab`, `Engine::set_storage_tab`). From then on the view's session key is that app tab's id, not the view's own. Closing a tab (`AppState::close_tab`, and a workspace delete) calls `rustkit_engine::close_storage_tab`, which drops the tab's session areas and its event queue. With a view per tab (#1828 VT1) the view's own key would serve already; the app's call still names the same tab, so it stays correct.
- **Per document.** When a document with a tuple origin is bound (`load_url`'s bindings step), the engine installs `DomBindings::set_web_storage`: one host function, `__rustkit_storage(area, op, key, value)`, removed from the global once captured.
  - `Storage.prototype` gets Chrome's methods, which work out their area from `this`.
  - `localStorage` and `sessionStorage` become Proxies whose own properties are the items.
  - Documents with an opaque origin (`load_html`, `about:blank`, `data:`) keep the old per-document Maps.
- **Events.**
  - A change to `localStorage` queues a `StorageEvent` for every other tab whose current document has the same origin (`web_storage::show` records the origin at each bind).
  - Each engine delivers its views' queued events at the start of each live turn (`pump_live_on`), and to its other views right after any script turn (`script_turn`). They go through `__rk.storageEvent`, which builds a `StorageEvent` and dispatches it at the window.
  - The DOM writes the listeners make are flushed as for any task.

## Left out (rows)

- **Disk persistence.** `localStorage` lasts for the app's lifetime. No profile directory is plumbed into the engine today (the cookie jar is memory-only too), so persistence is its own row.
- **`window.open` copying `sessionStorage`.** The opener's session area is not yet copied into the new tab.
- **Iframes.** Same-origin frames' realms (`nested_contexts`) still have their own Maps.
- **Delivery timing across engines.** An idle content view of another engine hears an event at its next live turn, not at once. Same-engine views hear it right after the writing script.
