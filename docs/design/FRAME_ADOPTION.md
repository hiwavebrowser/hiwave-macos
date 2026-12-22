# FRAME_ADOPTION: a node moves between a frame and its page

Status: design; no code. Slices 1 and 2 are required before same-origin frames are on by default (#2178). Slices 3 and 4 may follow, if what they cover fails cleanly until then (see Slices). Same-origin documents only: a node never crosses an origin.

## Problem

`home.appendChild(frame.contentDocument.getElementById('n'))` throws a `TypeError`. A node's wrapper is marked with a symbol its own window made, so to another window it is not a node at all. `adoptNode`, `importNode`, `append`, `insertBefore` and `replaceChild` meet the same wall, in both directions.

## What Chrome 148 does

26 cases, measured: `tools/parity_oracle/frame_adopt_cases.json`, replayed with `frame_page_log.mjs` (#2174). The ones that decide the design:

- **The wrapper is the same object and keeps its class.** After the move `n instanceof frameWindow.HTMLElement` is true and `n instanceof HTMLElement` is false. Its own properties stay. A child nobody had touched before the move gets the page's class when it is first read.
- **`ownerDocument` is the new document** for the whole subtree. It has changed before `disconnectedCallback` runs. The order is disconnected, adopted(old, new), connected.
- **Listeners stay** and events go up the new tree only. An inline handler not run before the move runs in the new page.
- **Live lists of both documents are right at once.** A static list keeps the node. A range that had an end inside the moved subtree ends at the old parent.
- **Form state, canvas content and shadow trees go along.** Focus is lost.
- **A script that has run does not run again.** One that has not, runs in the new page.
- **When the frame is removed, the moved node goes on working.**

## Where the engine is

- A `NodeId` is a counter of one `Document`. The two documents use the same numbers for different nodes.
- Each window has its own `SLOT` symbol, wrapper cache and generation. Its functions compare the slot with their own generation (43 places), and its native functions hold one `DomHost`.
- Engine state is by node id in one view: edit states, checked states, scroll positions, loaded images, canvases.
- `adoptTo` handles inert documents of the same window only.

## Design

1. **One symbol, and a home.** `SLOT` is made once for the frame tree (`__rk.shared`). A slot record names the window its node is in now (`home`, that window's host object). A window's nodes start with their own.
2. **The move, in Rust.** `Document::take_subtree(from, node)` gives each node of the subtree a new id in the target and returns the old-to-new pairs. The nodes themselves move (`Rc<Node>`), shadow trees and template contents included. The old document forgets the ids, which are never reused.
3. **The move, in script.** For each pair that has a wrapper, the record gets the new id, generation and home, and the wrapper goes from one cache to the other. What is kept by object (listeners, expandos, `WeakMap` entries) needs nothing. What is kept by id or by wrapper in one window's own tables is listed and moved, each with a test.
4. **An old window's methods on a node that has left.** The node keeps its class, so `n.appendChild` is still the frame's function. On a window's **first** move of a node out, its DOM prototypes get a forwarding layer: a method or accessor called on a slot whose `home` is another window calls that window's counterpart with the same `this`. A page that never moves a node between documents pays nothing. Stated limit: a function taken off a prototype before that first move does not forward.
5. **The frame can go.** Forwarding reads the slot's home, not the old document, so a moved node outlives its frame. The old window's realm lives as long as a wrapper of it does; `drop_child` must allow for that.
6. **Engine state** for the moved ids goes from one view to the other: edit and checked states, element scroll, canvas bitmaps, the image each `<img>` shows. Both views are marked dirty.
7. **Steps in order**, inside the one call: validity checks (nothing changes on a failure), remove from the old parent (ranges, mutation records, live lists), adopt, `disconnectedCallback`, `adoptedCallback`, insert, `connectedCallback`.

Rejected: changing a moved wrapper's prototype to the new window's. It would avoid point 4, but `instanceof` would answer differently from Chrome, and a custom element's class cannot be changed that way. Also rejected: a guard in every DOM function, because every page would pay for it on every call.

## Slices

| | Slice | Cases |
|---|---|---|
| 1 | The shared symbol and home, `take_subtree`, the wrapper move, forwarding; `appendChild`, `insertBefore`, `replaceChild`, `append`, `adoptNode`, `importNode`; errors | append both ways, there and back, class, fragments, errors, contains |
| 2 | Lists, ranges, mutation observers, listeners and inline handlers, focus | live lists, both range cases, observers, listeners, focus |
| 3 | Custom elements, shadow trees, scripts, styles | those cases |
| 4 | Form state, canvas, images, the frame going away | those cases; a leak test for the old realm |

**Failing cleanly, until slices 3 and 4 are in.** A move that needs one of them is refused before anything changes: the call throws, both trees and all listeners are as they were, and the console says what could not be moved. It is never done in part, and never drops state in silence. This holds for a subtree with a custom element, a shadow root, a `<script>` that has not run, a `<style>` or stylesheet link, a `<canvas>` with content, or a form control the user or script has changed. Each has a test. A slice removes its refusals as it lands.

Cost is checked by count (`dom_insert_cost_tests`): an insert within one document must not take more bytecode ops than now.
