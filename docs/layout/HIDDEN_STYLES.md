# The styles of elements in hidden parts of the page

An element under a `display: none` element, or in `<head>`, generates no box, and no build styles it by
itself. Script can still read its computed style, and Chrome answers with the element's own cascaded
values. This note says how a read gets them.

## A read styles the way to its element

A computed read of such an element with no style yet names the element and the top of its hidden part
(`HiddenStyles::wanted`: the `display: none` element with a style of its own, or `<head>`). The engine
styles the elements from there down to the one read, and nothing beside them (`hidden_styles.rs`):

- While nothing is written since the last build, the styles are added to the ones there are
  (`style_hidden_reads`): a restyle build that goes from `<body>` to the top of the hidden part. The page
  is neither built nor laid out.
- Otherwise the build that the read needs anyway styles them.

The styles stay with the view's other styles of elements without a box (`ViewLayout::boxless_styles`,
marked `hidden`). A later read on the same way starts from them. A build of the page drops them all. A
partial one drops every style under an element it finds without a box, shadow trees included
(`ViewLayout::forget_hidden_notes`): what reads left there, and what builds left while it was shown. A
`display: none` element inside it has such a style, and it must not count as the top of a hidden part once
the part around it is hidden: no build comes to it. A build that no read asked anything of styles no hidden
element.

Siblings before an element on the way are looked at, not styled: selectors such as `:nth-child()` and `~`
need their tags, classes and attributes.

## Many reads

After `READS_ONE_BY_ONE` reads with no build between them, the next one has every hidden element styled in
one build. A page that reads the style of thousands of elements one after the other pays for one walk.

Such a page often does the same after its next write. So while it reads `READS_ONE_BY_ONE` or more of them
between two builds that a read asked for, each such build styles every hidden element (`HiddenReads`): one
build a write, not one for the write and one for the reads. Which read asks for the build does not matter:
it may be one of `<html>`, or geometry, with the hidden elements read after it. Once such a build was
followed by fewer reads, reads are answered one by one again. If the page then reads many again after all,
the next time takes two such builds in a row, then four, at most eight: a page that writes and reads both
ways in turn pays for a walk of the hidden elements, not for more builds. A build that no read asked for
styles none of them, and does not count: the build at a task's end comes between a write's reads and the next
write.

## What it replaced

Until 2026-12-31 the first read had every hidden element styled in a build of the page, and the builds after
it went on doing so until eight in a row had seen no read. On a page that keeps large parts hidden, a few
reads kept every build styling them.

## Limits

- Content of a shadow tree whose host is hidden has no style, and reads as if it had none.
- `<head>` reads `display: none` whatever a sheet declares for it.
