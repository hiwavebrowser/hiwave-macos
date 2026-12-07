"""Unit tests for element_diff: matcher, scoring and summary. Synthetic JSON only."""

import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import element_diff as ed  # noqa: E402


def box(selector, x, y, w, h, tag=None, children=None, **extra):
    node = {
        "type": "block",
        "selector": selector,
        "tag": tag or ed.describe_selector(selector)["tag"],
        "border_box": {"x": x, "y": y, "width": w, "height": h},
    }
    node.update(extra)
    if children:
        node["children"] = children
    return node


def ours_doc(*children, font_derived=True):
    return {
        "version": 1,
        "viewport": {"width": 400, "height": 300},
        "text_backend": "coretext" if font_derived else "stub-0.5em",
        "text_metrics_font_derived": font_derived,
        "root": {"type": "block", "children": list(children)},
    }


def chrome_el(selector, x, y, w, h, **extra):
    el = {
        "selector": selector,
        "tag": ed.describe_selector(selector)["tag"] or "div",
        "rect": {"x": x, "y": y, "width": w, "height": h},
    }
    el.update(extra)
    return el


def chrome_doc(*els):
    return {"viewport": {"width": 400, "height": 300}, "elements": list(els)}


# --- selector parsing -------------------------------------------------------


def test_parse_segment_keeps_colons_and_spaces_in_classes():
    assert ed.parse_segment("div.md:flex:nth-of-type(3)") == ("div", "md:flex", 3)
    assert ed.parse_segment("div.card featured:nth-of-type(2)") == ("div", "card featured", 2)
    assert ed.parse_segment("p") == ("p", None, None)


def test_describe_selector():
    assert ed.describe_selector("#main") == {"tag": None, "id": "main", "class": None}
    d = ed.describe_selector("body > div.a.b:nth-of-type(2) > span.x")
    assert d == {"tag": "span", "id": None, "class": "x"}
    assert ed.describe_selector("body > div.a.b:nth-of-type(2)")["class"] == "a b"


def test_strip_classes():
    assert (
        ed.strip_classes("body > div.card featured:nth-of-type(2) > p.lead")
        == "body > div:nth-of-type(2) > p"
    )
    assert ed.strip_classes("#x") == "#x"


# --- loading ----------------------------------------------------------------


def test_load_ours_skips_anonymous_text_skipped_tags_and_zero_size():
    doc = ours_doc(
        box("html > body", 0, 0, 400, 300, children=[
            {"type": "anonymous_block", "border_box": {"x": 0, "y": 0, "width": 9, "height": 9}},
            {"type": "text", "text": "hi", "rect": {"x": 0, "y": 0, "width": 9, "height": 9}},
            box("body > style", 0, 0, 5, 5, tag="style"),
            box("body > div.empty", 0, 0, 0, 0),
            box("body > div.keep", 1, 2, 3, 4),
        ]),
    )
    ours, skipped = ed.load_ours(doc)
    assert [o["selector"] for o in ours] == ["html > body", "body > div.keep"]
    assert skipped == 2


def test_load_ours_prefers_visual_then_fragment_union_rect():
    node = box("body > span", 0, 0, 10, 10,
               visual_border_box={"x": 5, "y": 5, "width": 10, "height": 10},
               fragment_union_border_box={"x": 1, "y": 1, "width": 1, "height": 1})
    ours, _ = ed.load_ours(ours_doc(node))
    assert ours[0]["rect"] == {"x": 5.0, "y": 5.0, "w": 10.0, "h": 10.0}


def test_load_chrome_uses_id_and_classname_when_present():
    doc = chrome_doc(
        chrome_el("body > div.a", 0, 0, 1, 1, id=None, className="a extra"),
        chrome_el("body > p", 0, 0, 1, 1),
    )
    c = ed.load_chrome(doc)
    assert c[0]["class"] == "a extra"
    assert c[1]["class"] is None and c[1]["tag"] == "p"


# --- matching ---------------------------------------------------------------


def test_match_prefers_id_then_path_then_classless_path():
    ours = ours_doc(
        box("#hero", 0, 0, 10, 10, tag="section"),
        box("body > div.a:nth-of-type(1)", 0, 0, 10, 10),
        # class differs on our side (script added "js-ready" only in Chrome)
        box("body > div.nav:nth-of-type(2)", 0, 0, 10, 10),
    )
    chrome = chrome_doc(
        chrome_el("#hero", 0, 0, 10, 10, tag="section", id="hero"),
        chrome_el("body > div.a:nth-of-type(1)", 0, 0, 10, 10),
        chrome_el("body > div.nav js-ready:nth-of-type(2)", 0, 0, 10, 10),
    )
    pairs, c_only, o_only, amb = ed.match(ed.load_ours(ours)[0], ed.load_chrome(chrome))
    assert [k for k, _, _ in pairs] == ["id", "path", "path_noclass"]
    assert not c_only and not o_only and not amb


def test_match_reports_unmatched_both_ways():
    ours = ours_doc(box("body > div.only-ours", 0, 0, 5, 5), box("body > p", 0, 0, 5, 5))
    chrome = chrome_doc(chrome_el("body > p", 0, 0, 5, 5), chrome_el("body > ul", 0, 0, 5, 5))
    pairs, c_only, o_only, _ = ed.match(ed.load_ours(ours)[0], ed.load_chrome(chrome))
    assert len(pairs) == 1
    assert [e["selector"] for e in c_only] == ["body > ul"]
    assert [e["selector"] for e in o_only] == ["body > div.only-ours"]


def test_duplicate_selector_is_ambiguous_not_first_matched():
    ours = ours_doc(box("body > span", 0, 0, 5, 5), box("body > span", 50, 0, 5, 5))
    chrome = chrome_doc(chrome_el("body > span", 0, 0, 5, 5))
    pairs, c_only, o_only, amb = ed.match(ed.load_ours(ours)[0], ed.load_chrome(chrome))
    assert pairs == [] and c_only == [] and o_only == []
    assert amb == [{"key": "body > span", "ours_count": 2, "chrome_count": 1}]


def test_classless_fallback_refuses_non_unique_key():
    # Both sides strip to "body > div"; ours has two, so no pairing.
    ours = ours_doc(box("body > div.x", 0, 0, 5, 5), box("body > div.y", 0, 0, 5, 5))
    chrome = chrome_doc(chrome_el("body > div.z", 0, 0, 5, 5))
    pairs, c_only, o_only, _ = ed.match(ed.load_ours(ours)[0], ed.load_chrome(chrome))
    assert pairs == [] and len(c_only) == 1 and len(o_only) == 2


def test_pairs_follow_chrome_document_order():
    ours = ours_doc(box("body > p.b", 0, 0, 5, 5), box("body > p.a", 0, 0, 5, 5))
    chrome = chrome_doc(chrome_el("body > p.a", 0, 0, 5, 5), chrome_el("body > p.b", 0, 0, 5, 5))
    pairs, *_ = ed.match(ed.load_ours(ours)[0], ed.load_chrome(chrome))
    assert [c["selector"] for _, _, c in pairs] == ["body > p.a", "body > p.b"]


# --- scoring and summary ----------------------------------------------------


def test_mismatch_area():
    a = {"x": 0, "y": 0, "w": 10, "h": 10}
    assert ed.mismatch_area(a, a) == 0
    assert ed.mismatch_area(a, {"x": 1, "y": 0, "w": 10, "h": 10}) == 20
    assert ed.mismatch_area(a, {"x": 50, "y": 50, "w": 10, "h": 10}) == 200


def test_element_record_deltas_are_ours_minus_chrome():
    rec = ed.element_record(
        "path",
        {"selector": "body > p", "tag": "p", "rect": {"x": 3, "y": 0, "w": 10, "h": 8}},
        {"selector": "body > p", "tag": "p", "id": None, "class": "c",
         "rect": {"x": 0, "y": 1, "w": 12, "h": 8}},
    )
    assert (rec["dx"], rec["dy"], rec["dw"], rec["dh"]) == (3, -1, -2, 0)
    assert rec["max_error"] == 3
    assert rec["ours"] == {"x": 3, "y": 0, "w": 10, "h": 8}
    assert rec["class"] == "c"


def build_page():
    """body > header (clean) > h1 (6px tall wrong) ; body > main (shifted 10px)."""
    ours = ours_doc(
        box("html > body", 0, 0, 400, 236, children=[
            box("body > header", 0, 0, 400, 40, children=[box("body > header > h1", 0, 0, 400, 34)]),
            box("body > main", 0, 50, 400, 100),
            box("body > footer", 0, 200, 400, 21.5),
        ]),
    )
    chrome = chrome_doc(
        chrome_el("html > body", 0, 0, 400, 240),
        chrome_el("body > header", 0, 0, 400, 40),
        chrome_el("body > header > h1", 0, 0, 400, 40),
        chrome_el("body > main", 0, 40, 400, 100),
        chrome_el("body > footer", 0, 200, 400, 20),
        chrome_el("body > aside", 0, 0, 50, 50),
    )
    return ours, chrome


def test_summary_counts_share_and_first_divergence():
    ours, chrome = build_page()
    s = ed.compare(ours, chrome)["summary"]
    assert s["chrome_elements"] == 6 and s["ours_elements"] == 5
    assert s["matched"] == 5 and s["chrome_only"] == 1 and s["ours_only"] == 0
    # within 2px: header (0) and footer (1.5)
    assert s["within_tolerance"] == 2
    assert s["within_tolerance_share"] == pytest.approx(0.4)
    # over 4px: body (dh -4 is NOT over), h1 (dh -6), main (dy +10)
    assert s["over_threshold"] == 2
    assert s["first_over_threshold"]["path"] == "body > header > h1"
    assert s["first_over_threshold_non_ancestor"]["path"] == "body > header > h1"


def test_first_non_ancestor_skips_wrappers_with_bad_descendants():
    ours = ours_doc(box("html > body", 0, 0, 400, 100, children=[
        box("body > div", 0, 0, 400, 100, children=[box("body > div > p", 0, 0, 400, 100)]),
    ]))
    chrome = chrome_doc(
        chrome_el("html > body", 0, 0, 400, 120),
        chrome_el("body > div", 0, 0, 400, 120),
        chrome_el("body > div > p", 0, 0, 400, 120),
    )
    s = ed.compare(ours, chrome)["summary"]
    assert s["first_over_threshold"]["path"] == "html > body"
    assert s["first_over_threshold_non_ancestor"]["path"] == "body > div > p"


def test_first_non_ancestor_sees_through_id_wrapper():
    # #wrapper is over threshold only because the p inside it is.
    ours = ours_doc(box("html > body", 0, 0, 400, 100, children=[
        box("#wrapper", 0, 0, 400, 100, tag="div", children=[
            box("body > div:nth-of-type(1) > p", 0, 0, 400, 100),
        ]),
    ]))
    chrome = chrome_doc(
        chrome_el("html > body", 0, 0, 400, 120),
        chrome_el("#wrapper", 0, 0, 400, 120, tag="div", id="wrapper"),
        chrome_el("body > div:nth-of-type(1) > p", 0, 0, 400, 120),
    )
    s = ed.compare(ours, chrome)["summary"]
    assert s["first_over_threshold_non_ancestor"]["path"] == "body > div:nth-of-type(1) > p"


def test_first_non_ancestor_counts_id_descendant():
    # #leaf is the culprit; its plain-path parent must not be reported.
    ours = ours_doc(box("html > body", 0, 0, 400, 100, children=[
        box("body > div.card", 0, 0, 400, 100, children=[box("#leaf", 0, 0, 400, 100, tag="p")]),
    ]))
    chrome = chrome_doc(
        chrome_el("html > body", 0, 0, 400, 120),
        chrome_el("body > div.card", 0, 0, 400, 120),
        chrome_el("#leaf", 0, 0, 400, 120, tag="p", id="leaf"),
    )
    s = ed.compare(ours, chrome)["summary"]
    assert s["first_over_threshold_non_ancestor"]["path"] == "#leaf"


def test_first_non_ancestor_ignores_unrelated_later_elements():
    # main is wrong with a clean subtree; a later unrelated aside is also wrong.
    ours = ours_doc(box("html > body", 0, 0, 400, 300, children=[
        box("body > main", 0, 10, 400, 100, children=[box("body > main > p", 0, 10, 400, 20)]),
        box("body > aside", 0, 200, 400, 50),
    ]))
    chrome = chrome_doc(
        chrome_el("html > body", 0, 0, 400, 300),
        chrome_el("body > main", 0, 0, 400, 110),
        chrome_el("body > main > p", 0, 10, 400, 20),
        chrome_el("body > aside", 0, 210, 400, 50),
    )
    s = ed.compare(ours, chrome)["summary"]
    assert s["first_over_threshold_non_ancestor"]["path"] == "body > main"


def test_svg_shapes_are_not_joined():
    svg = box("#icon", 0, 0, 24, 24, tag="svg", type="image", children=[
        {"type": "svg_shape", "tag": "rect", "selector": "#icon > rect",
         "border_box": {"x": 0, "y": 0, "width": 24, "height": 24}},
    ])
    ours, skipped = ed.load_ours(ours_doc(svg))
    assert [o["selector"] for o in ours] == ["#icon"] and skipped == 1
    assert ed._id_key({"selector": "#icon > rect"}) is None


def test_worst_is_ranked_by_area_and_capped():
    ours_children, chrome_els = [], []
    for i in range(25):
        sel = f"body > div:nth-of-type({i + 1})"
        ours_children.append(box(sel, 0, i * 10, 10 + i, 10))
        chrome_els.append(chrome_el(sel, 0, i * 10, 10, 10))
    s = ed.compare(ours_doc(*ours_children), chrome_doc(*chrome_els))["summary"]
    worst = s["worst"]
    assert len(worst) == 20  # element 0 is exact and excluded; capped at 20
    areas = [w["area_error"] for w in worst]
    assert areas == sorted(areas, reverse=True)
    assert worst[0]["path"] == "body > div:nth-of-type(25)"


def test_empty_match_has_null_share():
    s = ed.compare(ours_doc(), chrome_doc())["summary"]
    assert s["matched"] == 0 and s["within_tolerance_share"] is None
    assert s["first_over_threshold"] is None


def test_stub_text_backend_warns():
    ours, chrome = build_page()
    ours["text_metrics_font_derived"] = False
    assert "warning" in ed.compare(ours, chrome)["summary"]
    ours["text_metrics_font_derived"] = True
    assert "warning" not in ed.compare(ours, chrome)["summary"]


# --- CLI and overlay --------------------------------------------------------


def test_cli_writes_json_and_overlay(tmp_path):
    pytest.importorskip("PIL")
    from PIL import Image

    ours, chrome = build_page()
    o, c = tmp_path / "ours.json", tmp_path / "chrome.json"
    o.write_text(json.dumps(ours))
    c.write_text(json.dumps(chrome))
    frame = tmp_path / "frame.ppm"
    Image.new("RGB", (400, 300), (255, 255, 255)).save(frame)
    out, overlay = tmp_path / "diff.json", tmp_path / "overlay.png"
    rc = ed.main([str(o), str(c), "--frame", str(frame), "--overlay", str(overlay),
                  "--out", str(out), "--only-worst", "1"])
    assert rc == 0
    result = json.loads(out.read_text())
    assert result["summary"]["matched"] == 5
    assert result["unmatched"]["chrome_only"][0]["path"] == "body > aside"
    img = Image.open(overlay)
    assert img.size == (400, 300)
    # main is the worst; its Chrome box (blue) top edge is at y=40.
    assert img.getpixel((200, 40))[2] > 150 and img.getpixel((200, 40))[0] < 100


def test_overlay_without_frame_uses_viewport(tmp_path):
    pytest.importorskip("PIL")
    from PIL import Image

    ours, chrome = build_page()
    result = ed.compare(ours, chrome)
    out = tmp_path / "o.png"
    drawn = ed.draw_overlay(result, str(out), None, (400, 300), only_worst=None)
    assert drawn == 2
    assert Image.open(out).size == (400, 300)


# --- broken images ----------------------------------------------------------


def har(*entries):
    return {"log": {"entries": list(entries)}}


def har_entry(url, status=200, text=None, skipped=False, location=None):
    content = {"mimeType": "image/webp", "size": 10}
    if text is not None:
        content["text"] = text
    if skipped:
        content["_skipped"] = "media"
    headers = [{"name": "Location", "value": location}] if location else []
    return {
        "request": {"method": "GET", "url": url},
        "response": {"status": status, "headers": headers, "content": content},
    }


def test_har_data_predicate():
    has_data = ed.har_urls_with_data(
        har(
            har_entry("https://a.test/kept.png", text="AAAA"),
            har_entry("https://a.test/skipped.webp", skipped=True),
            har_entry("https://a.test/empty.png"),
            har_entry("https://a.test/hop", status=302, location="/kept.png"),
            har_entry("https://a.test/hop2", status=301, location="https://a.test/skipped.webp"),
            har_entry("https://a.test/loop", status=302, location="/loop"),
        )
    )
    assert has_data("https://a.test/kept.png")
    assert has_data("https://a.test/kept.png#frag")
    assert not has_data("https://a.test/skipped.webp")
    assert not has_data("https://a.test/empty.png")
    assert not has_data("https://a.test/not-recorded.png")
    assert has_data("https://a.test/hop")
    assert not has_data("https://a.test/hop2")
    assert not has_data("https://a.test/loop")


def broken_page(img_extra):
    """body > [section.a > (p, img), div.b, div.c > div.d]; the img may be broken."""
    chrome = chrome_doc(
        chrome_el("body", 0, 0, 400, 300, parent=None),
        chrome_el("body > section.a", 0, 0, 400, 100, parent=0),
        chrome_el("body > section.a > p", 0, 0, 200, 20, parent=1),
        chrome_el("body > section.a > img", 0, 20, 300, 80, parent=1, **img_extra),
        chrome_el("body > div.b", 0, 100, 400, 50, parent=0),
        chrome_el("body > div.c", 0, 150, 400, 50, parent=0),
        chrome_el("body > div.c > div.d", 0, 150, 400, 50, parent=5),
    )
    ours = ours_doc(
        box("body", 0, 0, 400, 260, children=[
            box("body > section.a", 0, 0, 400, 60, children=[
                box("body > section.a > p", 0, 0, 200, 20),
                box("body > section.a > img", 0, 20, 100, 40, tag="img"),
            ]),
            box("body > div.b", 0, 60, 400, 50),
            box("body > div.c", 0, 110, 400, 50, children=[box("body > div.c > div.d", 0, 110, 400, 50)]),
        ])
    )
    return ours, chrome


def test_broken_image_flags_subtree_ancestors_and_nearest_siblings():
    _, chrome = broken_page({"src": "https://a.test/x.webp", "broken": True})
    flagged, count = ed.broken_image_flags(ed.load_chrome(chrome))
    assert count == 1
    # img, its previous sibling p, section.a (holds it), section.a's next
    # sibling div.b, and body. div.c is two siblings away; div.d is inside it.
    assert flagged == {0, 1, 2, 3, 4}


def test_broken_image_from_har_and_summary_counts():
    ours, chrome = broken_page({"src": "https://a.test/x.webp", "broken": False})
    h = har(har_entry("https://a.test/x.webp", skipped=True))
    result = ed.compare(ours, chrome, har_doc=h)
    b = result["summary"]["broken_image"]
    assert b == {
        "capture_has_image_fields": True,
        "har": True,
        "images": 1,
        "flagged": 5,
        # over 4px: body, section.a, img, div.b, div.c, div.d; flagged among
        # them: body, section.a, img, div.b.
        "flagged_over_threshold": 4,
        # div.c and div.d only moved up with the 40px-short section (div.b's
        # bottom edge): displaced.
        "displaced": 2,
        "displaced_over_threshold": 2,
        "other_over_threshold": 0,
    }
    assert result["summary"]["over_threshold"] == 6
    by_path = {e["path"]: e for e in result["elements"]}
    assert by_path["body > div.b"].get("broken_image") is True
    assert "broken_image" not in by_path["body > div.c"]
    text = ed.format_summary(result["summary"])
    assert "broken images: 1; over 4px: 6 = flagged 4 + displaced 2 + other 0" in text
    assert "[broken-image]" in text


def test_image_with_data_is_not_flagged():
    ours, chrome = broken_page({"src": "https://a.test/x.webp", "broken": False})
    h = har(har_entry("https://a.test/x.webp", text="AAAA"))
    b = ed.compare(ours, chrome, har_doc=h)["summary"]["broken_image"]
    assert b["images"] == 0 and b["flagged"] == 0


def test_old_capture_without_image_fields_says_so():
    ours, chrome = broken_page({})
    for el in chrome["elements"]:
        el.pop("parent")
    result = ed.compare(ours, chrome, har_doc=har())
    b = result["summary"]["broken_image"]
    assert b["capture_has_image_fields"] is False and b["images"] == 0
    assert "capture has no img src/broken fields" in ed.format_summary(result["summary"])


def test_cli_reads_gzipped_har(tmp_path):
    import gzip

    ours, chrome = broken_page({"src": "https://a.test/x.webp", "broken": False})
    (tmp_path / "o.json").write_text(json.dumps(ours))
    (tmp_path / "c.json").write_text(json.dumps(chrome))
    (tmp_path / "s.har.gz").write_bytes(
        gzip.compress(json.dumps(har(har_entry("https://a.test/x.webp", skipped=True))).encode())
    )
    out = tmp_path / "d.json"
    rc = ed.main([str(tmp_path / "o.json"), str(tmp_path / "c.json"),
                  "--har", str(tmp_path / "s.har.gz"), "--out", str(out)])
    assert rc == 0
    assert json.loads(out.read_text())["summary"]["broken_image"]["flagged_over_threshold"] == 4


def section_above_list_page(item_error=None):
    """body > [section.s > img (broken), ul > li x3, footer]: the section is
    100px short on our side, so the list and the footer sit 100px higher.
    ``item_error`` gives the second item an error of its own."""
    chrome = chrome_doc(
        chrome_el("body", 0, 0, 400, 600, parent=None),
        chrome_el("body > section.s", 0, 0, 400, 300, parent=0),
        chrome_el("body > section.s > img", 0, 0, 400, 300, parent=1, src="https://a.test/hero.webp", broken=True),
        chrome_el("body > ul", 0, 300, 400, 150, parent=0),
        chrome_el("body > ul > li:nth-of-type(1)", 0, 300, 400, 50, parent=3),
        chrome_el("body > ul > li:nth-of-type(2)", 0, 350, 400, 50, parent=3),
        chrome_el("body > ul > li:nth-of-type(3)", 0, 400, 400, 50, parent=3),
        chrome_el("body > footer", 0, 450, 400, 150, parent=0),
    )
    w2 = 400 if item_error is None else 400 + item_error
    ours = ours_doc(
        box("body", 0, 0, 400, 500, children=[
            box("body > section.s", 0, 0, 400, 200, children=[
                box("body > section.s > img", 0, 0, 400, 200, tag="img"),
            ]),
            box("body > ul", 0, 200, 400, 150, children=[
                box("body > ul > li:nth-of-type(1)", 0, 200, 400, 50),
                box("body > ul > li:nth-of-type(2)", 0, 250, w2, 50),
                box("body > ul > li:nth-of-type(3)", 0, 300, 400, 50),
            ]),
            # The footer moved with the section AND is 30px too tall.
            box("body > footer", 0, 350, 400, 180),
        ])
    )
    return ours, chrome


def test_list_below_a_short_section_is_displaced_not_a_mover():
    ours, chrome = section_above_list_page()
    result = ed.compare(ours, chrome)
    b = result["summary"]["broken_image"]
    by_path = {e["path"]: e for e in result["elements"]}
    # The section holds the broken image; ul is its next sibling: flagged.
    for p in ("body", "body > section.s", "body > section.s > img", "body > ul"):
        assert by_path[p].get("broken_image") is True, p
    # The items are not flagged (ul's children are no image's neighbours) but
    # moved by exactly the section's bottom-edge delta (-100): displaced.
    for n in (1, 2, 3):
        e = by_path[f"body > ul > li:nth-of-type({n})"]
        assert "broken_image" not in e and e.get("displaced") is True, n
    # The footer moved the same way but is also 30px too tall: a real mover.
    assert "displaced" not in by_path["body > footer"]
    assert result["summary"]["over_threshold"] == 8
    assert (b["flagged_over_threshold"], b["displaced_over_threshold"], b["other_over_threshold"]) == (4, 3, 1)
    text = ed.format_summary(result["summary"])
    assert "over 4px: 8 = flagged 4 + displaced 3 + other 1 (only other counts as a real mover)" in text


def test_a_displaced_element_with_an_error_of_its_own_is_a_mover():
    ours, chrome = section_above_list_page(item_error=20)
    result = ed.compare(ours, chrome)
    by_path = {e["path"]: e for e in result["elements"]}
    assert "displaced" not in by_path["body > ul > li:nth-of-type(2)"]
    assert by_path["body > ul > li:nth-of-type(3)"].get("displaced") is True
    assert result["summary"]["broken_image"]["other_over_threshold"] == 2


def test_a_shift_the_short_block_does_not_explain_is_a_mover():
    ours, chrome = section_above_list_page()
    # Item 3 sits 10px further up than the section's delta explains.
    for b in ours["root"]["children"][0]["children"][1]["children"]:
        if b["selector"].endswith("(3)"):
            b["border_box"]["y"] -= 10
    result = ed.compare(ours, chrome)
    by_path = {e["path"]: e for e in result["elements"]}
    assert "displaced" not in by_path["body > ul > li:nth-of-type(3)"]
    assert by_path["body > ul > li:nth-of-type(1)"].get("displaced") is True
