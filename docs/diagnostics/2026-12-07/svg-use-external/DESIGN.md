# SVG-USE-EXTERNAL design note

`<use href="file.svg#id">` painted nothing: rustkit-svg resolved only `#id`,
and nothing fetched the sprite file. chatgpt's sidebar has 22 such uses of one
sprite, plus one use of a second sprite.

## What Chrome 148 does

The cases and their values are in `chrome-148.txt`.

- **Fetching.** Chrome sends one `same-origin` request per sprite file per
  document, whatever spelling the href uses (`sprite.svg#a` and
  `/sprite.svg#b` share it).
- **Blocked references.** A cross-origin sprite (with or without
  `Access-Control-Allow-Origin`) and a `data:` one are never requested and
  paint nothing.
- **Fragments.** A missing id paints nothing, and so does an href with no
  fragment.
- **Inside the sprite.** A `#id` reference in the sprite resolves inside the
  sprite.

## Shape

1. **Discovery and fetch (engine, `plan_image_loads`).**
   - `plan_svg_sprites` walks the view's `<use>` elements (shadow-including).
   - Each new (document, path) is resolved against the view URL and recorded
     in `LayoutCtx::svg_sprites`. The documents are keyed by root node, held
     weakly and pruned.
   - A same-origin http(s) URL not yet requested by that document is fetched
     by `fetch_sprite`. It rides the image pass: same slots, budget and
     loader, `RequestDestination::Image`.
   - A response whose final URL is cross-origin counts as failed, like
     same-origin mode.
2. **Markup (pre-pass).**
   - `inline_svg_markup_with_sprites` appends, after the svg's own markup,
     one `<defs>` per loaded sprite. It holds the elements the uses name,
     followed through the sprite's own `#id` references
     (`rustkit_svg::sprite_defs`).
   - Every sprite id is renamed to `external_use_id(path#id)` =
     `hw-ext-<fnv(path)>-<id>`, and rustkit-svg resolves an external href
     under that id. The sprite cannot collide with the document's ids.
   - The key is hashed from this markup, so a sprite's arrival gives a new
     key.
3. **Arrival (`keep_fetched_images`).** A loaded sprite counts as an image
   loaded, which triggers the existing `ImageLoaded` relayout. It also:
   - clears the pre-pass memo (`forget_keys`);
   - moves the image generation (the forced-read stamp);
   - drops the kept box tree that the images relayout would otherwise reuse
     with the icons' old keys.

## Not done

- **No fragment.** An external href with no fragment (the whole document)
  is not fetched; Chrome paints nothing for it either.
- **No cache across documents.** A sprite is cached per document only. A
  navigation fetches it again, as Chrome does with `no-store`.

## chatgpt measured on replay

The board HAR plus the two sprite entries from Chrome's HAR, 1280x800, the
develop seed build vs this branch.

| | Icons in the sidebar icon column | Ink there (px < 160) | Frame diff vs Chrome |
|---|---|---|---|
| develop | 0 | 0 | 3.30% |
| branch | 8 | 697 | 3.36% |
| Chrome | 8 | 842 | |

- **Both sprites load** (72 KB sidebar, 3 KB ds-button). All eight sidebar
  icons and both external-link icons now paint with Chrome's shapes.
- **Why the diff does not drop.** Our rows sit 8 px above Chrome's, a
  separate header-height gap, so the new ink lands off Chrome's.
- **Ink still to match.** The external-link icons carry 106 px of ink to
  Chrome's 34: Chrome paints them lighter (their colour token).
