# document.write while the page is parsed

What a script of the page writes goes into the parser at the place of that script (HTML §8.4.3). It is there for the
script's next statement, and it is parsed as if the page's text had contained it: a tag cut in the middle goes on with the next
call, an element left open holds what the page has behind the script, a comment left open swallows it.

The recording of Chrome for Testing 148.0.7778.216 is `docs/diagnostics/2026-12-31/document_write` (`record.mjs`; its pages are in `cases.mjs`);
`document_write_tests.rs` in rustkit-engine loads each of them but the XHTML one, compares the log, the tree and the requests, and names those that differ (`GAPS`, `PARTS`) or whose requests are a matter of time (`GIVEN_UP`).

## The problem

HiWave parses a page as a whole and runs its scripts on the finished tree. So when a script writes, the parser is long past it.

## How it works

1. **The state.** The first write reads the page's text again as far as the running script (`rustkit_dom::writing::Page`).
   That gives the tokenizer and the tree builder as they were there. The parser (`rustkit_html::Parser`) can stop at every
   script's end tag and take text in pieces.
2. **The live tree.** The builder's open elements are then matched to the page's nodes (`writing::live::Live`). Node ids of one
   parse run in the order in which the nodes were made, so the match needs no list: node *n* of the second reading is node *n* of
   the page. A node that a script has freed gets a stand-in that is never put into the page.
3. **Reading.** What is written is read by that parser in the live tree, in front of what the parse had put behind the script.
4. **The rest of the page.** When the script is done and the parser's state is the one it was in, everything behind the script is
   already right: nothing more is done. This is the usual case. If the state differs, the rest of the text is read
   again. Where it makes the node that is already there, that node stays, with the text, attributes, listeners and the
   requests that it has; it only moves when its parent is another. What the second reading does not come across is taken out.

Scripts of the page run when the parser comes to them, if they are in the document then. When the rest is read again, one that is
then in a template, or in an open element that a script took out, does not run, and neither does it later: not with `defer`, not with
`async`. It runs when a script puts it into the document (`HOOKS.scripts.created`), as in Chrome.

A `<template shadowrootmode>` of the page is gone after the parse: for the second reading its place is the shadow root it became
(`of_page` in `writing/live.rs`): the first one in its parent that asks for an `open` or a `closed` root, and only until `attachShadow` takes the root over. Where a parent is gone for another reason, a script took the node from it, and the node stays.

A page that writes nothing keeps its text until its last parser script has run, and pays for nothing else.
The bindings get the text when the page's scripts begin, and let it go at `end_parser`: behind the last parser script, and when the
load is cancelled or stopped.

## Who runs a written script

| Script | Run by | Parser |
| --- | --- | --- |
| inline, classic | the bindings, inside `write` | goes on behind it |
| inline, behind a stylesheet that was written | the engine, once the sheet is there | waits |
| external, classic | the engine, in the load's script loop | waits: what is written behind it is not read |
| `defer`, `async`, module | the engine, in its place among those of the page | goes on |
| `nomodule`, data block, unknown type | nobody | goes on |

The engine's loop (`script_written.rs`) asks before each script of the page whether the parser is still behind something that
was written. Written external scripts go through the page's own script fetch (`script_fetch.rs`): the same loader, shield,
referrer, CORS and integrity checks. While the parser waits, the text that is not read is looked through for more scripts, and
they are fetched at the same time, but for those in a template.

A custom element's callbacks run before the script that stands behind it. What one of them writes goes behind all that is there
already, and is read at once: a script that stands before it runs first.

## Limits

They count work, not time, for one document: `MAX_WRITTEN_BYTES`, `MAX_WRITTEN_SCRIPTS` (`rustkit-bindings/src/dom/written.rs`),
and 21 writes inside each other as in Chrome (`MAX_DEPTH`, `rustkit-dom/src/writing.rs`). A page that reaches the first two gets one
error on its console and an `unsupported` event, `write (too much written)`. The bytes are 24 MiB because one script may have as many
(`script_sizes.rs`): what is written is then never over that limit. A written `<script>` without its end tag also takes in the
page's own text behind it, and can so be longer than one script may be. A script that is stopped at its budget, or a panic, in the middle of a
write ends the parser: what was read and the rest of the page stay.

A text node that is written ends at 65,536 UTF-16 units and the next one begins, as in Chrome (not in a `<style>`): so the work
of many small writes grows with their number. The page's own text is one node however long.

What the engine needs of a script is copied when the parser comes to it (`WrittenScript`): what the page does to its `src`, `type`
or text after that, or taking it out, changes nothing. A script the parser waits for and that the engine does not have is
passed.

## What is ignored, and what is missing

- From an `async` or `defer` script, from a module and from an external script that a script inserted: nothing is written, and the
  console gets Chrome's warning.
- **After the document was parsed** (a timer, a listener, `load`), Chrome opens a new document. Here nothing happens, and the page
  reports `unsupported`: `write (no parser script runs)` or `open (no parser script runs)`.
- A write to the document of another window, `load_html` pages: `unsupported` too. Frames have their own `write`.
- A node that a script appended to an element that was still open stands behind the page's rest, not in front of it.
- Async scripts run after the others here, so one never runs while the parser waits.
- Chrome calls a custom element's constructor and `connectedCallback` at its start tag; here they come when the text is read up to the
  next script, so a constructor can write, which throws in Chrome.
- Chrome's parser stops at a stylesheet that is written in the body; here it goes on to the next script, which waits.
- A written `<iframe>` has no `contentWindow` before the script is over, and `srcdoc` is not loaded.
- `<template shadowrootmode>` in written text makes a plain template. One of the page behind a host that was written does not become
  that host's root: it was given to the element that is its parent without the write.
- XHTML pages are read by the HTML parser here, so `write` does not throw in them.
- The error of a written script with a syntax error lacks Chrome's "Failed to execute 'write' on 'Document':".
