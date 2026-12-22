# CROSS_ORIGIN_FRAMES: other origins' documents in frames

Status: proposal, for review before any code. Same-origin frames (`HIWAVE_NESTED_CONTEXTS`) come first and are separate PRs.

A login button, a payment form, a captcha, an embedded video and most consent boxes are iframes of another origin. Today such an iframe is an empty box that fires `load`: its document is never requested (`engine_live.rs`, `drive_frames`, "the cross-origin floor").

What is marked "measured" here is from Chrome for Testing 148.0.7778.216. The rest of what is said about Chrome is from the specifications and release notes, and gets a receipt in the slice that builds it.

## Decision asked for

1. **One JS runtime per origin in a page.** A cross-origin frame runs in its own `JsRuntime`, not in a new realm of the page's. The two share the thread's garbage collector, so the boundary is a rule we keep and test, not a property of the engine. (Section 2.)
2. **Third-party cookies are partitioned by top-level site.** This is the proposal; the owner has been asked and has not answered yet. It is one setting in one place, so either answer is a one-line change. (Section 6.)
3. **No cross-origin frame ships on by default before slices 1 to 4 below**, which include the response checks and `SameSite`.

## 1. What must hold

A document of one origin cannot, through any API, read or change a document of another origin, or run script in it. It can:

- load it in a frame, size and move the frame, navigate it, and hear `load`;
- send it a message, with the sender's origin attached by the engine and the receiver's origin checked by the engine;
- use the short list of cross-origin `Window` and `Location` properties (section 3).

## 2. Isolation: separate runtimes, not checks

Two ways to do it in one process:

| | A. a realm per frame, access checks | B. a runtime per origin (**proposed**) |
|---|---|---|
| How a leak happens | one binding, one helper on the shared host object (`__rk.shared`), or one exception object that skips the check | a host function passes a JS value from one runtime to another |
| Objects of the two origins | joined by the shared host object and prototype chains; each reachable from any reference that escapes | no reference between them to start with: no shared global, host object or prototype chain |
| Work | every property read on a foreign object is checked, in every binding, for ever | a remote `Window` object with a fixed list of members |
| Cost | the realm's environment (about 134 ms and 13 MB in the 11-23 measurement) | the same environment, plus a `Context` (to be measured in slice 1) |

A is what the same-origin code does today without checks: the frame tree shares trust sets, event state, focus and timers through `__rk.shared`. Adding checks to all of it is the kind of work where one miss is a hole, so B: the child's bindings are built with `DomBindings::new(JsRuntime)` instead of `new_child`.

**The rule that makes B a boundary.** Two runtimes on one thread are not two heaps. `boa_gc` keeps one collector per thread (`third_party/boa_gc/src/lib.rs`), and nothing in the type of a `JsValue` ties it to a `Context`: a host function could store an object of one runtime in another, and it would work. So:

- **Only plain data crosses the edge:** strings, numbers, booleans and frame ids. No `JsValue`, `JsObject`, promise, function or exception object. A message crosses as its serialized string.
- **A check enforces it.** Slice 1 adds one that fails when a binding built for one runtime is called with an object of another. The cross-origin lane proposes its form in that PR.

**State outside the runtime.** Two runtimes on a thread also share its `thread_local!` state: 87 sites in `rustkit-engine`, 7 in `rustkit-js` and 5 in `rustkit-bindings` (develop `b377178b9`). Many are counters and caches. Some hold what a turn depends on (`LOCATION_ARMED`, `REENTRY_ORIGIN`, `NATIVE_STACK_BUDGET`). Slice 1 carries a table that marks each one "per thread is right", "must be per runtime" or "must be per document". `Symbol.for` uses a process-wide registry, so two origins get the same symbol for the same key. It carries no data.

**Which documents share a runtime.** Within one page, documents of the same origin (scheme, host, port) share one, wherever they are in the tree: two `b.test` frames in an `a.test` page can reach each other through `parent.frames[1]`, and an `a.test` frame inside a `b.test` frame can reach the page. Nothing is shared between pages. Documents with an opaque origin (sandboxed without `allow-same-origin`, `data:`) get a runtime each. `document.domain` never merges two origins (Chrome's default since 115).

**What the engine owns instead of script.** Everything the frame tree shares in script today needs an engine-side path when a frame edge crosses origins:

- **Focus:** the engine records which document has it. `iframe.focus()` across the edge is a queued request, handled at the end of the turn. Chrome with site isolation is also asynchronous here.
- **Timers and animation frames:** a cross-origin child is the top of its own timer queue. The page's turn gives it a slice of the frame budget; its order against the page's timers is not defined, as in Chrome.
- **Microtasks:** each runtime has its own job queue, and the engine's turn runs each one's checkpoint after that runtime's tasks.
- **The script budget and the stop:** they apply to the runtime that is running, not to the page's. A stop of the page stops every runtime in it.
- **Clock origin:** its own.
- **Dialogs:** `alert`, `confirm` and `prompt` from a cross-origin frame do nothing (Chrome since 92).

## 3. What each side sees

`iframe.contentDocument` and `frameElement` are `null` across origins. `contentWindow`, `parent`, `top`, `opener`, `frames[i]` and a message's `source` are a **remote window**: an object made in the holder's own runtime that carries only a frame id.

- **Members** (HTML §7.2.1.3.1): `window`, `self`, `location` (setter, and a remote `Location` with `href` setter and `replace`), `close`, `closed`, `focus`, `blur`, `frames`, `length`, `top`, `opener`, `parent`, `postMessage`, and indexed child frames.
- **Also** `then`, `Symbol.toStringTag`, `Symbol.hasInstance` and `Symbol.isConcatSpreadable` read as `undefined`. Named child frames resolve by name.
- **Anything else** throws a `SecurityError` `DOMException` of the **caller's** realm: get, set, delete, define, own keys beyond the list, `getOwnPropertyDescriptor`, prototype changes.
- **Identity:** one remote window per frame per runtime, so `event.source === iframe.contentWindow`.

**The same object after a navigation.** In Chrome `w = iframe.contentWindow` is still `iframe.contentWindow` after the frame navigates (measured, 148). Ours is not: each document is a new global object. A frame's window must become a stable proxy whose target changes, for same-origin frames too, because a frame often starts as a same-origin `about:blank` and becomes cross-origin. Boa keeps a realm's `globalThis` apart from its global object (`HostHooks::create_global_this`), so `window`, `self` and `contentWindow` can all be that proxy. The lazy web API traps are installed on the global object and are read both as bare names and through `window.`, so the proxy forwards to the same traps without a second install; a test covers it. This is slice 0; it touches every global lookup through `window`, so its cost is measured before it lands.

## 4. Messages

`target.postMessage(message, targetOrigin, transfer)` across runtimes:

1. The sender's runtime serializes the message (`structured_clone.js` already produces a string). Transferred `MessagePort`s need an engine-side port table; until then a transfer across origins throws `DataCloneError` and says so in the console. It is never dropped silently.
2. The engine attaches the sender's origin from **its own** record of the sending document. Script never supplies it. An opaque origin is `"null"`.
3. At delivery, not at sending, the engine compares `targetOrigin` with the origin of the document the frame shows **then**. A mismatch drops the message, with a console warning in the sender.
4. The receiver's runtime builds a trusted `MessageEvent` with `data`, `origin` and `source`.

The sender is the calling document, not the owner of the function: `parent.postMessage(x, '*')` in a child has `source` = the child. Same-origin frames get this wrong today, because the parent's own function runs (`web_messaging.js`: "same window only"). The remote window solves it across origins by construction; same-origin needs the caller's realm from the VM.

Bounds: a message size limit and a queue limit per frame, so one frame cannot grow another's heap without end.

## 5. Before a response becomes a document

In this order. A refused document is replaced by an error document with an opaque origin, and `load` still fires, so the page cannot tell the reasons apart.

1. **Request:** `Sec-Fetch-Dest: iframe`, `Sec-Fetch-Mode: navigate` and `Sec-Fetch-Site` (all built, `fetch_metadata.rs`); `Referer` by the iframe's `referrerpolicy`, else the page's policy; only `http:` and `https:`, plus `about:`, `data:`, `blob:` and `srcdoc` handled without a request. Mixed content (`http:` in an `https:` page) is blocked.
2. **The page's own CSP:** `frame-src`, then `child-src`, then `default-src`, for the first URL and every redirect. The engine does not enforce a page's CSP today (`FetchPolicy::for_page(url, None)`), so this slice wires the header for these directives, and the others follow as their own row.
3. **`Content-Security-Policy: frame-ancestors`** on the response: every ancestor must match, not only the parent. When present, `X-Frame-Options` is ignored.
4. **`X-Frame-Options`:** `DENY`; `SAMEORIGIN` against every ancestor; conflicting values refuse; an unknown value or `ALLOW-FROM` is ignored, as in Chrome.
5. **`Cross-Origin-Opener-Policy`** does not apply to frames. **`Cross-Origin-Embedder-Policy`** and `Cross-Origin-Resource-Policy` matter only for `crossOriginIsolated`, which we never report as true.
6. The checks run on **redirect targets** and on **later navigations** of the frame, by the page or by the frame itself.

**`sandbox`.** Flags are taken when the navigation starts and inherited by child frames and by tabs they open.

- Enforced from the first slice: scripts, same-origin (opaque origin when absent), forms, popups, top navigation (and by user activation), modals.
- A token we do not enforce keeps its restriction. Pointer lock, orientation lock and downloads stay refused either way.
- A `sandbox` frame without `allow-scripts` runs no script at all: no inline handlers and no `javascript:` URLs.

**Top navigation.** A cross-origin frame may navigate the page only with a user activation in that frame (Chrome's framebusting rule).

## 6. Cookies and storage

- **Storage** is already keyed by (top-level site, origin) (`SITE_STORAGE.md`): the frame's partition is `Partition::new(top, frame)`. `BroadcastChannel` and workers take the same key. The HTTP cache is a timing channel between sites and needs the same key; it is a separate row.
- **`SameSite`** is not enforced today (stated in `cookies.rs`). Frames make it matter: a cross-site frame's request must not carry `Strict` or `Lax` cookies, or any site can load a logged-in page in a hidden frame. The jar gets a "site for cookies": the top-level site when every document in the chain is same-site with it, else none. A cookie with no attribute is `Lax`. `SameSite=None` needs `Secure`. The same rule covers cross-site subresources and form posts, and `document.cookie` in the frame.
- **Third-party cookies: partition them.** A `SameSite=None` cookie set in a cross-site context is stored under the top-level site and sent back only there.
  - For: an embed keeps its own session and preferences on a site, which payments, captchas, video and chat need, but cannot follow a person between sites. It matches how storage is keyed.
  - Against: Chrome 148 still sends unpartitioned ones by default. Single sign-on that reads the identity provider's cookie inside a frame ("Continue as …") sees a signed-out user. The pop-up and redirect sign-in flows are not affected.
  - **One switch.** The jar asks one function what to do with a cookie in a cross-site context, `third_party_cookies() -> ThirdPartyCookies { Partitioned, Unpartitioned, Blocked }` in `rustkit-http/src/cookies.rs`. Request headers, `Set-Cookie` and `document.cookie` all go through it, and nothing else in the engine or the app reads the policy. The proposal is `Partitioned`; another decision changes the value it returns. The receipts in slice 4 cover all three values, so changing it later needs no new code.
  - Same-origin frames do not depend on this: their cookies are the page's own.
  - `document.requestStorageAccess()` is not defined until we can grant it.

## 7. Permissions policy and the shield

- **Permissions policy:** a feature is available in a cross-origin frame only when the iframe's `allow` (or `allowfullscreen`) names it and the page has it. Of what we implement, this gates autoplay with sound, fullscreen, clipboard read and write, and WebAuthn or payment APIs if they ever exist. Defaults are the specification's (`self`).
- **Shield:** a frame's own request goes to the filter as a subdocument, with the page as its source. Today `RequestDestination::Iframe` maps to `Other` (`hiwave-shield-intercept`), so `$subdocument` rules never match. Requests **from** the frame carry the frame's URL as their source and the page's site for third-party checks. Cosmetic rules are chosen by the frame's host. A per-site exception is the top-level site's and covers its frames.
- A blocked frame is not requested. Whether its box collapses is the ad-slot row's decision.

## 8. What this does not protect against

All documents still run in one process, on one thread, with the browser's own rights. Until there is a process sandbox:

- **A memory-safety bug anywhere in the engine gives a hostile frame everything:** every origin's data in the page, saved cookies, and the user's files. That includes the JS engine, image and font decoders, media and GPU paths. Separate runtimes are a boundary for correct code only. Rust makes such bugs rarer; `unsafe` code, C libraries and system decoders are still there.
- **Side channels (Spectre):** a frame that can time memory accesses can, in principle, read the whole process. `crossOriginIsolated` is always false. `SharedArrayBuffer` comes with Boa's built-ins, so slice 1 checks that pages do not have it (Chrome hides it from a page that is not isolated) and removes it if they do. Clamping `performance.now()` in cross-origin frames raises the cost of an attack and does not stop it.
- **One collector for all runtimes on the thread:** there is no memory limit or accounting per origin. A frame that allocates heavily causes collections the page pays for, and script can see when a collection happens through `WeakRef` and `FinalizationRegistry`, in every runtime. That is a small side channel too.
- **Denial of service:** an endless loop or a memory blow-up in an ad frame stops or crashes the tab. The script budget ends a loop, but the page waits for it.
- **Clickjacking** of a site that sends neither `frame-ancestors` nor `X-Frame-Options`, as in every browser.

So the in-app wording must not claim site isolation. The next step after this design is a content process without file or network rights. The remote window and serialized messages here are the interface such a split needs: with B, a frame's runtime can move to another process without changing what pages see.

## 9. Slices

Each is its own PR with a red test first and Chrome 148 receipts. Everything stays behind `HIWAVE_CROSS_ORIGIN_FRAMES=1` until the last one.

| | Slice | Done when |
|---|---|---|
| 0 | A frame's window is a stable proxy (same-origin too) | identity holds across a navigation; the stress suites do not trend down |
| 1 | Load and paint, in this order: the response checks as pure functions (`frame_policy.rs`), the shield type, then the runtime per origin and the load, with `sandbox` flags | an embed is drawn; refused pages show the error document; the check on values crossing the edge and the `thread_local!` table are in; an escape suite finds no way across |
| 2 | Input, focus and scroll across the edge (reuses the same-origin routing) | the input receipts pass with the child on another origin |
| 3 | `postMessage` and the remote window | message receipts pass; every member outside the list throws |
| 4 | `SameSite` and partitioned third-party cookies; storage partitions | cookie matrix receipts for page, same-site frame, cross-site frame and nested frame |
| 5 | Permissions policy, `allow`, user activation across the edge, top navigation, dialogs | receipts pass |
| 6 | `MessagePort` transfer | a port works across the edge |
| 7 | On by default | recorded sites and the real-window set are green; real embeds load (video, captcha, payment demo, sign-in button), with no login or purchase made |

**The escape suite** (slices 1 and 3) is one list of attempts run from both sides on every change: every `Window` and `Location` member, prototype and constructor walks from the remote window, exceptions, `Error.stack`, `event.source`, `MessageEvent` contents, `frames[i]` through a third origin, navigation races (hold a reference, navigate to another origin, use it), and `about:blank`, `srcdoc`, `blob:` and `data:` inheritance.

**Compatibility risks to watch:** a cross-origin embed runs a lot of new script on pages that have none of it today. Page load and memory are compared on the recorded sites at slices 1 and 7. The number of frames per page is capped, and `loading=lazy` is honoured.

## 10. Who touches what

Two lanes work at the same time: **same-origin** (frames on by default) and **cross-origin** (this design). Each file below has one owner until the same-origin default has landed; the other asks before editing it.

| Area | Same-origin lane | Cross-origin lane |
|---|---|---|
| Loading | `engine_live.rs` (`drive_frames`, `pump_frames`), new `frame_load.rs`: fetch off the turn, scripts, sheets, `load`, cookies and site data of same-origin frames | new `frame_remote.rs`: the runtime for each origin, and what replaces the blank floor |
| Response checks | none | new `frame_policy.rs`: CSP `frame-src` and `frame-ancestors`, `X-Frame-Options`, `sandbox` flags, permissions policy; `rustkit-net/src/security.rs` |
| Input, focus, scroll | `engine_input.rs`, `text_input.rs`, `tab_focus.rs`, `focus_pseudo.rs`, `window_scroll.rs`, new `frame_input.rs` | the focus request across an origin edge, in `frame_remote.rs` |
| Size and paint | `box_build.rs`, `engine_anim_frame.rs`, `engine_render.rs`, `style_share.rs` | none: a cross-origin frame is the same offscreen view |
| Page script | `web_frames.js`, `web_named_access.js`, the focus code in `node_apis.js` | new `web_remote_window.js`; `web_messaging.js`; the stable window proxy (slice 0), after the same-origin default |
| Cookies, storage, shield | `web_storage.rs` (a frame's partition and events) | `rustkit-http/src/cookies.rs` (`SameSite`, partitions); `hiwave-shield-intercept` (subdocument type) |

**The seams.** The cross-origin lane plugs in at three places and does not rework what is around them:

1. **The floor.** One function decides that an iframe shows no document of ours: `leave_frame_blank` in `frame_load.rs`. Every refused case goes through it: another origin's URL, a redirect that leaves the origin, `sandbox`. The cross-origin lane replaces the call for the cases it can load.
2. **The frame's view.** Whoever makes the document puts an offscreen view in `ViewState::frames`. Size, paint and pointer routing follow from that and do not ask about the origin.
3. **The focus.** Within one runtime the focus is shared in script (`__rk.shared.focusHost`). Across runtimes it cannot be, so `Engine::focused_view` is the one question the key path asks, and the cross-origin lane extends its answer.

`leave_frame_blank`, `frame_load.rs` and `frame_input.rs` are on the branches `frames-environment` and `frames-input`, not on develop yet, and untested as of 2026-12-21. Work that needs them starts when they land. `frame_policy.rs`, `cookies.rs`, the shield type, `web_remote_window.js` and the escape suite depend on none of it and can start once this design is agreed.

## 11. Rejected or later

- **Realms with checks (A):** section 2.
- **A process per site now:** right in the end, but it needs a sandbox profile, IPC for display lists, input and network, and crash handling. It should not hold up embeds.
- **Loading the frame in a system web view:** a second engine in the page, with its own cookies and identity, and no way to paint or hit test it correctly.
- **Showing a "click to open" card instead of the embed:** honest, and still useful as the fallback for a refused frame, but it does not make a payment form or a captcha work.
