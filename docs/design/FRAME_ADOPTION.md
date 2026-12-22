# FRAME_ADOPTION: a node moves between a frame and its page

Status: slice 1 is being built. Points 1 to 5 were changed in review; what is below is what is built. Slices 1 and 2 are required before same-origin frames are on by default (#2178). Slices 3 and 4 may follow, if what they cover fails cleanly until then (see Slices). Same-origin documents only: a node never crosses an origin.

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

1. **One symbol, which no page can see.** The slot symbol is one for the frame tree (`__rk.shared`), so a node is a node in every window. It is a private symbol of the script engine: no list of keys has it and no proxy trap hears of it. The record under it holds an id and a generation, and nothing that leads to a window.
2. **Ids and generations are the tree's.** The documents of a frame tree take their ids in blocks from one counter (`NodeIds`), and the windows their generations from another (`FrameTree`). Neither is ever given twice, also after a frame has gone. A node that moves keeps its id and its `Rc<Node>`, so what is kept by id moves under the same key. A page without frames gets the ids it always got. A document parsed without the tree's ids refuses every move.
3. **The move, in Rust.** `Document::take_from` moves the entries of a tree that has no parent, shadow trees included, from one document's tables to another's; the bindings do the same for template contents. It checks everything first.
4. **The move, in script.** The wrapper goes from one window's cache to the other's, and its record gets the new generation. What is kept by object (expandos, a page's `WeakMap`s) needs nothing.
5. **A window's functions on another window's node.** The node keeps its class, so `n.appendChild` is still the function of the window it came from. The DOM functions already compare the slot's generation with their own; where it differs, they ask `away(slot)` for the node's own window and run that window's function there. Host functions that take a generation do the same with it. Prototypes do not change, so functions taken before the move work, and so does a page's own patch around one. A test goes through every member of the DOM's interfaces, by the names on the prototypes.

   Windows are found weakly. A moved node keeps the window it lives in, through a `WeakMap`, and no window keeps a node.
6. **Engine state** for the moved ids goes from one view to the other: edit and checked states, element scroll, canvas bitmaps, the image each `<img>` shows. Both views are marked dirty.
7. **Steps in order**, inside the one call: validity checks (nothing changes on a failure), remove from the old parent (ranges, mutation records, live lists), adopt, `disconnectedCallback`, `adoptedCallback`, insert, `connectedCallback`.

**Where a document can still be reached.** Only same-origin documents share a runtime, so no other one is in the tables. When a frame navigates anywhere, its old document leaves them, and nodes in it read as nodes of a gone document do. When the page removes a frame, the document stays, and a page's node that was put in it can be taken back. Limit: Chrome also keeps the old document after a same-origin navigation.

Rejected in review: a forwarding layer put on a window's prototypes at its first loss of a node. The window that loses one is often the page (it appends its own element to a frame), whose every DOM call would then pay for good; functions taken before would not forward. Also rejected: new ids for moved nodes. A node's id cannot change, and every table keyed by it would have to follow.

Rejected: changing a moved wrapper's prototype to the new window's. It would avoid point 5, but `instanceof` would answer differently from Chrome, and a custom element's class cannot be changed that way. Also rejected: a guard in every DOM function, because every page would pay for it on every call.

## Slices

| | Slice | Cases |
|---|---|---|
| 1 | The shared symbol, ids and generations of the tree, `take_from`, the wrapper move, `away`; `appendChild`, `insertBefore`, `replaceChild`, `append`, `adoptNode`, `importNode`; errors | append both ways, there and back, class, fragments, errors, contains |
| 2 | Lists, ranges, mutation observers, listeners and inline handlers, focus | live lists, both range cases, observers, listeners, focus |
| 3 | Custom elements, shadow trees, scripts, styles | those cases |
| 4 | Form state, canvas, images, the frame going away | those cases; a leak test for the old realm |

**Failing cleanly, until slices 3 and 4 are in.** A move that needs one of them is refused before anything changes: the call throws, both trees and all listeners are as they were, and the console says what could not be moved. It is never done in part, and never drops state in silence. This holds for a subtree with a custom element, a shadow root, a `<script>` that has not run, a `<style>` or stylesheet link, a `<canvas>`, or a form control the user or script has changed. Each has a test. A slice removes its refusals as it lands.

Cost is checked by count (`dom_insert_cost_tests`): an insert within one document must not take more bytecode ops than now.
