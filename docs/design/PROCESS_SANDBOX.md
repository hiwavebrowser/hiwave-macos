# PROCESS-SANDBOX: page content in a sandboxed process (macOS)

Status: **plan for approval. No implementation.** To be measured with a small spike on branch `spike/process-sandbox` (`crates/rustkit-engine/examples/process_spike.rs`), which is not for develop.

## Why

Today every page runs in the browser's own process, on a thread. The parser, the JavaScript engine, the image and font code and the network code all run with the user's full rights: their files, their Keychain access, every other tab's memory. Rust removes most memory bugs from our own code, but not from `unsafe` blocks, from the C and Objective-C libraries we call (CoreText, AVFoundation), or from a JIT later. And any abort, stack overflow or out-of-memory in one page ends the whole browser: page recovery (PAGE-RECOVERY) covers panics and hangs, and nothing in one process can cover the rest.

The goal: code that has read a page's bytes cannot open a file, a socket or another process, and cannot take the browser down.

**Not a goal here:** defending one site from another inside one tab (cross-site iframes stay together until slice 7), side channels (Spectre), or a kernel exploit.

## Process model

**Recommendation: one page process per tab, replaced when the tab goes to another site.**

| Model | For | Against |
|---|---|---|
| One process for all pages | cheapest; closes files and sockets | a crash takes every tab; every site's data in one memory |
| **Per tab, swapped on a change of site** | a crash is one tab; memory goes back when a tab closes; follows view per tab (one engine per tab already) | cross-site iframes share the process |
| Per site, iframes included (Chrome's site isolation) | the strongest | needs iframes in other processes: input, layout, hit testing and painting across a boundary. RustKit's frames are extra views in one engine on one thread |

Rules:

- "Site" is the scheme plus registrable domain, as in site storage's partition (`rustkit-storage`).
- The browser process decides which site a process is for, before the load is committed, and remembers it. It never asks the page process.
- A tab opened with `window.open` that keeps its opener and is same-site shares the opener's process, because the two may script each other synchronously. Otherwise it gets its own.
- `hiwave:` pages and the chrome, shelf, Inspector and settings views stay in the browser process. A process that has shown web content never shows one of them.
- The live-tab limit of the view-per-tab plan (active + 7) is also the limit on page processes.
- One spare process is started ahead of time, so a new tab does not wait for one.

## What crosses the boundary

The content thread's protocol (`PageCmd` in, `PageEvent` out, `FrameCommit` for frames) is the right seam: the window already never waits for a page. But it was made for one process. It carries `Arc`s to live objects, channel ends for replies, and shared state read from both sides.

| What | Today | With a process |
|---|---|---|
| **Input, IME, resize, visibility** | `PageCmd` | the same, as bytes. Replies carry a request number instead of a channel |
| **Frames** | `Arc<DisplayList>`, plus the shared `ImageManager` and `@font-face` set | see "Frames" below |
| **Network** | each engine has its own `ResourceLoader`, with the shared cookie jar and the shield | the browser process owns the loader, cookies, cache and shield. The page process sends a request and reads the body from a pipe or shared memory. `HttpOnly` cookies never reach the page process |
| **Storage** | process-wide stores | the browser process owns the files. The page process gets its own partition only. `localStorage` is synchronous, so its area is sent with the document and changes are sent back |
| **Fonts** | CoreText in the page thread, and again on the window thread for drawing | system fonts through the font server. See "Frames" for web fonts |
| **Images** | decoded on a pool shared by the process | decoded in the page process; pixels go over in shared memory |
| **Media** | AVFoundation in the process (off by default) | needs a decision: AVFoundation talks to system daemons a tight sandbox forbids. Proposal: a separate media process with its own profile. Until then media stays off for sandboxed pages |
| **Downloads** | not wired in the app | the browser process does them. The page process may only ask, and the browser decides the name and folder and marks the file as downloaded (quarantine) |
| **Clipboard** | `NSPasteboard` from the engine | browser process. Reading needs a recent user action that the browser process saw itself |
| **File uploads** | not checked in this plan | the open panel runs in the browser process, which passes an open file, never a path |
| **Dialogs, accessibility, title, URL, navigation** | already events | the same, as bytes, with limits |
| **Inspector** | `Arc<Inspector>` read from the window | questions and answers over the protocol; a crashed page's console is kept by the browser side |
| **BroadcastChannel, `storage` events, workers** | statics in the process | the browser process relays the first two, same partition only. Workers stay in the page process |

### Frames: display lists or GPU surfaces

- **A. Display lists.** The page process sends the display list, and the browser process draws it. The page process needs no GPU access at all: no graphics driver in its sandbox, which is the largest piece of kernel code a page could otherwise reach. Scrolling on the window thread keeps working as it does now. The cost is a large structure to encode and to check, and the browser process handles page data (glyph runs, image pixels) while drawing.
- **B. Shared surfaces.** The page process draws with Metal into an `IOSurface` and passes a handle. The browser process handles almost no page data. But every page process then needs the GPU driver and a wgpu device of its own, and scrolling waits for the page unless layers cross too.

**Recommendation: A**, with a separate GPU process as a later option that hides the driver from the browser process too. Two conditions:

1. **Web fonts must not be parsed in the browser process.** Today the window thread installs a page's `@font-face` bytes to draw text. The page process has to rasterise web-font glyphs and send masks; only system fonts may be drawn by name. Without this, A leaves a font parser exposed on the wrong side.
2. Frames send what changed, not the whole list. **Not measured yet:** the spike is written and its build is queued; the numbers go here (FRAMES).

## The sandbox profile

`sandbox_init` with a custom profile, called by the page process before it reads anything from the page. It has been marked deprecated for years, and other browsers on macOS still rely on it. The App Sandbox with XPC services is the supported route, but its rules are coarser and fixed at signing. The profile the spike uses (not yet run):

- **Denied by default.** So: no files outside the list, no network, no new processes, no camera, microphone, screen or Keychain, no other app.
- **Allowed:** reading `/System/Library`, `/usr/lib` and `/Library/Fonts`; `sysctl` reads; the font server and the system log.

**Not measured yet:** the spike is written and its build is queued; the numbers go here (SANDBOX).

Each denial gets a test that fails when the profile is loosened: open a file in the home folder, write to `/tmp`, connect a socket, start a process, look up a service outside the list. If the sandbox cannot be entered, the page process exits and the tab shows an error. It never runs a page without it.

Before the profile is final: fonts the user installed (`~/Library/Fonts`), input methods, and the oldest macOS we support.

## Messages from an untrusted process

The browser process treats every byte from a page process as written by an attacker.

- One socket pair per page process, made before it starts. No named service that another program could connect to.
- Frames have a length first, with a limit per message type. Every string, list and depth has a limit, checked while decoding and before allocating. A bad message ends that page process, and the tab shows the error page.
- Ids (navigation, request, image) are ones the browser process issued to that process.
- The page process never says who it is. Origin, partition, "app-owned" and "the user clicked" come from the browser process's own records.
- Shared memory is copied before it is checked, because the other side can change it in between. Sizes are checked against the real size of the memory.
- The page process cannot make the browser wait. The few synchronous questions go the other way and have a time limit.
- The decoder gets a fuzz target, and a test that sends each message type truncated, oversized and with foreign ids.

The encoding needs a choice: a small hand-written one, or a `serde` format (a new dependency, to be asked for separately). `serde_json`, which we have, is too slow for frames.

## Cost

**Not measured yet:** the spike is written and its build is queued; the numbers go here (COST).

## JIT, later

Under the hardened runtime a JIT needs the `com.apple.security.cs.allow-jit` entitlement. Entitlements belong to an executable, so the page process should be **a separate helper executable in the bundle** with that entitlement, and the browser's own executable stays without it. That is a reason to use a helper from slice 3 on, not the same binary started with a flag. The helper is signed and notarized with the app. Whether the profile needs a rule of its own for a JIT has to be tested when there is one.

## Slices

Each one lands on its own and leaves the browser working.

| # | Slice | What the user gets | Done when |
|---|---|---|---|
| 0 | Crash reports, page recovery (open PRs) | a panicked or hung page is one tab's problem | in review |
| 1 | **The protocol is data.** No `Arc`, channel or shared state in `PageCmd`, `PageEvent`, `FrameCommit`; an encoder and a limited decoder | nothing visible | the app runs with every message encoded and decoded in process, and frame times have not moved |
| 2 | **The browser owns the network.** Page engines ask a loader outside themselves; cookies, cache and shield move with it | one connection pool and cache for all tabs | no engine holds a cookie jar; the network suites pass through the proxy |
| 3 | **Page process, no sandbox,** behind a flag, then on by default | a crash or out-of-memory ends one tab, and closing a tab returns its memory | a page that aborts, overflows its stack or is killed shows the error page while other tabs run |
| 4 | **The sandbox** without files, network or new processes; storage and clipboard through the browser | pages cannot reach the user's files | the denial tests pass, and the profile is on by default |
| 5 | **Swap the process on a change of site** | sites in different tabs, and one after another in a tab, share no memory | process ids differ across sites, and back/forward works |
| 6 | Media process; then a GPU process if wanted | video in sandboxed pages | |
| 7 | Cross-site iframes in their own process | site isolation | its own plan |

Slices 1 and 2 are most of the work. Slice 3 is where the user first gains, and it can ship before the sandbox. View per tab should be on by default before slice 3.

## What it breaks

- **`HIWAVE_CONTENT_THREAD=0` and headless tests** keep running the engine in process. That is a second path to maintain; the tests keep it honest.
- **Memory** goes up by the cost below for each live tab.
- **Tools that read the page's state directly** (the Inspector's shared object, the flight recorder, the frame log, console files) go through the protocol or a passed file.
- **The real-window driver, smoke and stress scripts** look at one process: CPU, memory and "is it alive" need the children too.
- **Crash reports** need the child to write its own, to a folder it is given an open handle to.
- **Media** is off in sandboxed pages until slice 6. WebGL needs the GPU, so it is off too, until a GPU process.
- **`window.open`** across sites loses synchronous access to the opener, as it does in Chrome. `postMessage` goes through the browser process.
- **`file:` pages** need the browser to read files for them.
- **Packaging:** a second executable to build, sign, notarize and check.
- **Windows and Linux** need their own sandbox. The protocol and slices 1 to 3 carry over.

## Decisions wanted

1. Per tab with a swap on a change of site, and no iframe isolation yet?
2. Display lists rather than GPU surfaces, with web-font glyphs rasterised in the page process?
3. Slice 3 on by default before the sandbox (slice 4), for the crash isolation?
4. Media and WebGL off in sandboxed pages until slice 6?
5. A hand-written encoding, or a `serde` format as a new dependency?
