//! FORCED-READ-PAINT-ONLY: card-promo's overlay update (microsoft, IDLE-RELAYOUT trigger map
//! #2908): custom properties that only feed a slotted element's shadow `background-image` are
//! written on its inline style, then a geometry read (`Range.getClientRects`,
//! `getBoundingClientRect`) follows. No box moved, so the read answers from the published layout
//! with no forced build. Chrome 148 values: docs/diagnostics/2026-12-07/forced-read-paint-only/.

use super::*;

const PAGE: &str = r#"<!doctype html><html><head><style>body{margin:0;font:16px/20px sans-serif} #h{width:300px;margin:0}</style></head><body>
<card-x id="host"><ds-media id="media" slot="media"></ds-media><h3 id="h" slot="heading"><span data-headline-text>A headline long enough to wrap onto a second line here</span></h3></card-x>
<script>
var host = document.getElementById('host');
host.attachShadow({mode: 'open'}).innerHTML = '<style>::slotted([slot=media]){display:block;position:relative;height:40px}</style><slot name="media"></slot><slot name="heading"></slot>';
var media = document.getElementById('media');
media.attachShadow({mode: 'open'}).innerHTML = '<style>.ov{position:absolute;inset:0;background-image:linear-gradient(to top, var(--ds-media-card-promo-default-overlay-background, black) var(--ds-media-default-overlay-start-stop, 0%), transparent)}</style><div class="ov"></div>';
</script></body></html>"#;

/// card-promo's `_updateMediaOverlayStartStop`, cut to its writes and reads.
const OVERLAY_UPDATE: &str = r#"var e = document.getElementById('media'); var w = [];
e.style.setProperty('--ds-media-card-promo-default-overlay-background', 'var(--ds-media-default-overlay-background, var(--ds-media-overlay-background, initial))');
e.style.setProperty('--ds-media-card-promo-hover-overlay-background', 'var(--ds-media-hover-overlay-background, initial)');
var rg = document.createRange(); rg.selectNodeContents(document.querySelector('[data-headline-text]'));
w.push(Array.from(rg.getClientRects()).filter(function (r) { return r.height > 0; }).length);
w.push(document.getElementById('h').getBoundingClientRect().height);
e.style.setProperty('--ds-media-default-overlay-start-stop', '20%');
e.style.setProperty('--ds-media-hover-overlay-start-stop', '40%');
w.push(document.getElementById('h').getBoundingClientRect().top);
w.push(getComputedStyle(e).getPropertyValue('--ds-media-default-overlay-start-stop').trim());
window.__w = w.join();"#;

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

#[test]
fn card_promo_overlay_writes_then_geometry_reads_build_nothing() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 200 }).expect("view");
    engine.load_html(view, PAGE).expect("load_html");
    let before = engine.relayout_stats(view).unwrap().forced_layouts;
    engine.execute_script(view, OVERLAY_UPDATE).unwrap();
    assert_eq!(read(&mut engine, view, "window.__w"), "2,40,40,20%", "Chrome 148");
    assert_eq!(
        engine.relayout_stats(view).unwrap().forced_layouts - before,
        0,
        "the custom properties feed only a background: every geometry read answers from the published layout"
    );
}
