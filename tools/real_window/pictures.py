"""What a person would say is wrong between two pictures of the same page: ours and Chrome 148's.

compare() takes two pictures of the page area (same size) and the words read in each (ocr.swift) and measures, in per cent:
  missing   words Chrome shows that ours does not show within 60 px of the same place
  moved     words that are there, more than 8 px off (what a constant shift of the whole page also gives)
  resized   lines of text whose width differs by more than 8 % (another font, or letters on top of each other)
  faint     words with less than 60 % of Chrome's contrast
  empty     40 px squares with something drawn in Chrome and nothing in ours (a picture, an icon, a cut-off side)
  colour    squares whose average colour is more than 40 levels off
and says each one in a sentence with the place. A page of another size than Chrome's fails whatever else it shows. The numbers are held against the page's own accepted numbers (worse()),
not against zero: we are not Chrome yet, but no change may make a page worse unseen.
"""
from __future__ import annotations

import re

TILE = 40
MARGIN = {"missing": 6.0, "moved": 8.0, "resized": 8.0, "faint": 6.0, "empty": 3.0, "colour": 3.0}


def tokens(words: list, area=(0, 0, 1e9, 1e9)) -> list:
    """[(token, x, y, w, h)] in page coordinates: OCR lines cut into words, their x shared out by letters."""
    out = []
    ax, ay, aw, ah = area
    for l in words:
        n = max(1, len(l["t"]))
        for m in re.finditer(r"\S+", l["t"]):
            t = re.sub(r"[^a-z0-9]", "", m.group(0).lower())
            x, w = l["x"] + l["w"] * m.start() / n, l["w"] * len(m.group(0)) / n
            if len(t) >= 3 and ax <= x + w / 2 < ax + aw and ay <= l["y"] + l["h"] / 2 < ay + ah:
                out.append((t, x - ax, l["y"] - ay, w, l["h"]))
    return out


def place(x, y, w, h) -> str:
    row = "top" if y < h / 3 else "bottom" if y > 2 * h / 3 else "middle"
    col = "left" if x < w / 3 else "right" if x > 2 * w / 3 else "centre"
    return "%s %s" % (row, col)


def tiles(img):
    """{(col, row): (mean rgb, spread)} over 40 px squares; spread is the widest channel's standard deviation."""
    import numpy as np
    a = np.asarray(img.convert("RGB"), dtype="float32")
    h, w = a.shape[0] // TILE * TILE, a.shape[1] // TILE * TILE
    b = a[:h, :w].reshape(h // TILE, TILE, w // TILE, TILE, 3)
    return b.mean(axis=(1, 3)), b.std(axis=(1, 3)).max(axis=2)


def contrast(img, box) -> float:
    import numpy as np
    x, y, w, h = (int(v) for v in box)
    a = np.asarray(img.convert("L").crop((max(0, x), max(0, y), x + max(2, w), y + max(2, h))), dtype="float32")
    return float(np.percentile(a, 98) - np.percentile(a, 2)) if a.size else 0.0


def biggest_group(mask) -> tuple:
    """(squares, x, y of its middle in px) of the largest connected group in a boolean grid."""
    seen, best = set(), (0, 0, 0)
    rows, cols = mask.shape
    for r in range(rows):
        for c in range(cols):
            if not mask[r, c] or (r, c) in seen:
                continue
            todo, group = [(r, c)], []
            seen.add((r, c))
            while todo:
                q = todo.pop()
                group.append(q)
                for n in ((q[0] + 1, q[1]), (q[0] - 1, q[1]), (q[0], q[1] + 1), (q[0], q[1] - 1)):
                    if 0 <= n[0] < rows and 0 <= n[1] < cols and mask[n] and n not in seen:
                        seen.add(n)
                        todo.append(n)
            if len(group) > best[0]:
                best = (len(group), sum(g[1] for g in group) / len(group) * TILE, sum(g[0] for g in group) / len(group) * TILE)
    return best


def compare(ours, chrome, our_words: list, chrome_words: list) -> dict:
    """{measure: per cent}, "says": [sentences], "marks": boxes for the diff picture. Pictures: PIL, page area only."""
    import numpy as np
    from PIL import Image
    W, H = chrome.size
    size = ""
    if ours.size != chrome.size:        # never the same page, whatever the rest says; what is not there counts as not drawn
        size = "the page is %dx%d here and %dx%d in Chrome" % (*ours.size, W, H)
        page = Image.new("RGB", (W, H), (255, 255, 255))
        page.paste(ours.convert("RGB"), (0, 0))
        ours = page
    # A line cut by the page's edge is read differently from one pixel to the next: not a word to miss.
    whole = lambda ws: [w for w in ws if w[2] > 4 and w[2] + w[4] < H - 6]  # noqa: E731
    mine, theirs = whole(tokens(our_words)), whole(tokens(chrome_words))
    left, missing, moved, faint, pairs = list(mine), [], [], [], 0
    for t in theirs:
        near = [m for m in left if m[0] == t[0] and abs(m[1] - t[1]) <= 60 and abs(m[2] - t[2]) <= 60]
        if not near:
            missing.append(t)
            continue
        m = min(near, key=lambda m: abs(m[1] - t[1]) + abs(m[2] - t[2]))
        left.remove(m)
        pairs += 1
        if abs(m[1] - t[1]) > 8 or abs(m[2] - t[2]) > 8:
            moved.append((t, m))
        if contrast(ours, m[1:]) < 0.6 * contrast(chrome, t[1:]):
            faint.append(t)
    norm = lambda s: re.sub(r"[^a-z0-9]", "", s.lower())  # noqa: E731
    lines, resized, same = [(norm(l["t"]), l) for l in our_words if len(norm(l["t"])) >= 6], [], 0
    for l in chrome_words:
        m = next((o for k, o in lines if k == norm(l["t"]) and abs(o["x"] - l["x"]) < 60 and abs(o["y"] - l["y"]) < 60), None)
        if m:
            same += 1
            if abs(m["w"] / max(1, l["w"]) - 1) > 0.08:
                resized.append((l, m))
    mean_o, dev_o = tiles(ours)
    mean_c, dev_c = tiles(chrome)
    empty = (dev_c > 12) & (dev_o < 3)
    colour = (np.abs(mean_o - mean_c).max(axis=2) > 40) & ~empty
    pct = lambda n, d: round(100.0 * n / d, 1) if d else 0.0  # noqa: E731
    out = {"missing": pct(len(missing), len(theirs)), "moved": pct(len(moved), pairs), "resized": pct(len(resized), same),
           "faint": pct(len(faint), pairs), "empty": pct(int(empty.sum()), empty.size), "colour": pct(int(colour.sum()), colour.size),
           "words": len(theirs), "says": {}, "marks": []}
    s = out["says"]
    if size:
        s["size"] = size
    if missing:
        mx, my = sorted(t[1] for t in missing)[len(missing) // 2], sorted(t[2] for t in missing)[len(missing) // 2]
        s["missing"] = "%d of the %d words Chrome shows are not there, most at the %s (%s)" % (
            len(missing), len(theirs), place(mx, my, W, H), ", ".join(t[0] for t in missing[:6]))
    if moved:
        dx = sorted(m[1] - t[1] for t, m in moved)[len(moved) // 2]
        dy = sorted(m[2] - t[2] for t, m in moved)[len(moved) // 2]
        s["moved"] = "%d words are in the wrong place, typically %d px %s and %d px %s" % (
            len(moved), abs(dx), "right" if dx > 0 else "left", abs(dy), "down" if dy > 0 else "up")
    if resized:
        r = sorted(m["w"] / max(1, l["w"]) for l, m in resized)[len(resized) // 2]
        s["resized"] = "%d lines of text are %d %% %s than Chrome's (another font or spacing), e.g. \"%s\"" % (
            len(resized), abs(r - 1) * 100, "wider" if r > 1 else "narrower", resized[0][0]["t"][:40])
    if faint:
        s["faint"] = "%d words are hard to read: much less contrast than in Chrome (%s)" % (
            len(faint), ", ".join(t[0] for t in faint[:6]))
    for k, mask, text in (("empty", empty, "nothing is drawn where Chrome draws something: %d squares of 40 px, the largest patch at the %s"),
                          ("colour", colour, "wrong colour in %d squares of 40 px, the largest patch at the %s")):
        if mask.any():
            n, x, y = biggest_group(mask)
            s[k] = text % (int(mask.sum()), place(x, y, W, H))
            out["marks"] += [(k, int(c) * TILE, int(r) * TILE, TILE, TILE) for r, c in zip(*np.nonzero(mask))]
    out["marks"] += [("missing",) + tuple(int(v) for v in t[1:]) for t in missing]
    out["marks"] += [("moved",) + tuple(int(v) for v in m[1:]) for _, m in moved]
    return out


def worse(now: dict, accepted: dict | None, margin: dict = MARGIN) -> list:
    """The sentences for every measure that is worse than the accepted one by more than its margin."""
    base = accepted or {}
    return [now["says"][k] for k in ("size",) if k in now["says"]] + [
        "%s (%.1f %%, accepted %.1f %%)" % (now["says"].get(k, k), now[k], base.get(k, 0.0))
        for k in margin if now[k] > base.get(k, 0.0) + margin[k]]


def diff_picture(ours, chrome, marks: list, path):
    """Ours | Chrome | ours greyed with the marks: red missing, orange moved, magenta empty, blue colour."""
    from PIL import Image, ImageDraw
    ink = {"missing": (220, 0, 0), "moved": (240, 140, 0), "empty": (220, 0, 220), "colour": (0, 80, 255)}
    W, H = chrome.size
    out = Image.new("RGB", (W * 3 + 20, H), (255, 255, 255))
    grey = Image.blend(ours.convert("L").convert("RGB"), Image.new("RGB", ours.size, (255, 255, 255)), 0.5)
    d = ImageDraw.Draw(grey)
    for k, x, y, w, h in marks:
        d.rectangle((x, y, x + w, y + h), outline=ink[k], width=2)
    for i, im in enumerate((ours, chrome, grey)):
        out.paste(im.convert("RGB"), (i * (W + 10), 0))
    out.save(path)


def same(a, b, share=0.004) -> bool:
    """The page stands still: all but a sliver (a blinking caret, a hover) of the two pictures is equal."""
    import numpy as np
    x, y = (np.asarray(i.convert("RGB")).astype(int) for i in (a, b))
    return x.shape == y.shape and float((np.abs(x - y).max(axis=2) > 12).mean()) <= share


def flat_share(img) -> float:
    """The share of the page's 40 px squares with nothing drawn: near 1 is a blank page."""
    _, dev = tiles(img)
    return float((dev < 3).mean())


def flashes(shares: list, jump=0.35, blank=0.98) -> list:
    """Indexes of pictures with next to nothing drawn between two that were not: a blank flash in a scroll.

    A section that is really empty still shows its borders (github.com's in ours: 0.93), so it is not one. A flash of
    PART of the page is not told apart from such a section and is not reported here.
    """
    out = []
    for i in range(1, len(shares) - 1):
        before = min(shares[max(0, i - 3):i])
        after = min(shares[i + 1:i + 4])
        if shares[i] >= blank and shares[i] - max(before, after) > jump:
            out.append(i)
    return out
