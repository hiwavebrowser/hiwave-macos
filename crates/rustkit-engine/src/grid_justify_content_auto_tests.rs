//! GRID-JUSTIFY-AUTO-STRETCH: auto tracks stretch to fill a grid's free space only under
//! `justify-content` / `align-content` `normal` or `stretch` (CSS Grid 1 §12.8 "Stretch auto
//! Tracks"). Under `start`, `center`, `end` or a distribution value they keep their content
//! size. Chrome 148.0.7778.216 on these pages (800 x 600): see each case.

use super::*;

fn lefts_widths(css: &str, items: &str) -> String {
    let html = format!("<style>body{{margin:0}}#g{{display:grid;column-gap:10px;width:500px;{css}}}#g>div{{height:5px}}</style><div id=g>{items}</div>");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, &html).expect("load_html");
    let value = engine
        .execute_script(
            id,
            "Array.prototype.map.call(document.querySelectorAll('#g>div'), function (d) { var r = d.getBoundingClientRect(); return Math.round(r.left) + ':' + Math.round(r.width); }).join(' ')",
        )
        .expect("script");
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

const ITEMS: &str = "<div><div style=\"width:100px\"></div></div><div><div style=\"width:140px\"></div></div><div><div style=\"width:40px\"></div></div>";

#[test]
fn auto_tracks_stretch_under_normal_and_stretch() {
    assert_eq!(lefts_widths("grid-template-columns:100px auto auto", ITEMS), "0:100 110:240 360:140");
    assert_eq!(lefts_widths("grid-template-columns:100px auto auto;justify-content:stretch", ITEMS), "0:100 110:240 360:140");
}

#[test]
fn auto_tracks_keep_their_content_size_under_start_center_end_and_distribution() {
    for (value, chrome) in [
        ("start", "0:100 110:140 260:40"),
        ("center", "100:100 210:140 360:40"),
        ("end", "200:100 310:140 460:40"),
        ("space-between", "0:100 210:140 460:40"),
    ] {
        assert_eq!(
            lefts_widths(&format!("grid-template-columns:100px auto auto;justify-content:{value}"), ITEMS),
            chrome,
            "justify-content: {value}"
        );
    }
}
