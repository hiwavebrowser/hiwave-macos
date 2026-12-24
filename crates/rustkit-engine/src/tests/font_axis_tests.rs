use super::*;

/// `(outer style, inner style, text, width, [variation settings, stretch, optical sizing])`: what
/// Chrome 148 draws and `getComputedStyle` reads for 20px text in `VarProbe.ttf`, whose glyphs each
/// follow one axis (`w` wght, `d` wdth, `s` slnt, `i` ital, `o` opsz, `g` GRAD).
#[cfg(target_os = "macos")]
#[rustfmt::skip]
const CHROME: &[(&str, &str, &str, f32, [&str; 3])] = &[
    ("font-family:RS", "", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:RS", "font-stretch:75%", "wdsiogx", 136.20, ["normal", "75%", "auto"]),
    ("font-family:RS", "font-stretch:50%", "wdsiogx", 136.20, ["normal", "50%", "auto"]),
    ("font-family:RS", "font-stretch:200%", "wdsiogx", 146.20, ["normal", "200%", "auto"]),
    ("font-family:RS", "font-width:75%", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:RS", "font-stretch:semi-condensed", "wdsiogx", 138.70, ["normal", "87.5%", "auto"]),
    ("font-family:RS", "font-variation-settings:'wdth' 75", "wdsiogx", 136.20, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:RS", "font-variation-settings:'wdth' 50", "wdsiogx", 131.20, [r#""wdth" 50"#, "100%", "auto"]),
    ("font-family:RS", "font-variation-settings:'wdth' 200", "wdsiogx", 161.20, [r#""wdth" 200"#, "100%", "auto"]),
    ("font-family:RS", "font-variation-settings:'wdth' 400", "wdsiogx", 161.20, [r#""wdth" 400"#, "100%", "auto"]),
    ("font-family:RS", "font-variation-settings:'wdth' 10", "wdsiogx", 131.20, [r#""wdth" 10"#, "100%", "auto"]),
    ("font-family:RS", "font-stretch:75%;font-variation-settings:'wdth' 150", "wdsiogx", 151.20, [r#""wdth" 150"#, "75%", "auto"]),
    ("font-family:RS", "font-variation-settings:'wdth' 150;font-stretch:75%", "wdsiogx", 151.20, [r#""wdth" 150"#, "75%", "auto"]),
    ("font-family:RS", "font-stretch:75%;font-variation-settings:'wght' 700", "wdsiogx", 142.20, [r#""wght" 700"#, "75%", "auto"]),
    ("font-family:RS", "font-weight:700;font-variation-settings:'wdth' 75", "wdsiogx", 142.20, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:RS", "font-weight:700;font-variation-settings:'wght' 300", "wdsiogx", 139.20, [r#""wght" 300"#, "100%", "auto"]),
    ("font-family:RS", "font-weight:300;font-variation-settings:'wght' 900", "wdsiogx", 151.20, [r#""wght" 900"#, "100%", "auto"]),
    ("font-family:RS", "font-variation-settings:'wght' 900,'wdth' 75", "wdsiogx", 146.20, [r#""wdth" 75, "wght" 900"#, "100%", "auto"]),
    ("font-family:W4", "font-variation-settings:'wght' 900", "wdsiogx", 151.20, [r#""wght" 900"#, "100%", "auto"]),
    ("font-family:W4", "font-weight:700;font-variation-settings:'wdth' 200", "wdsiogx", 161.20, [r#""wdth" 200"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'opsz' 100", "wdsiogx", 157.20, [r#""opsz" 100"#, "100%", "auto"]),
    ("font-family:N", "font-optical-sizing:none;font-variation-settings:'opsz' 100", "wdsiogx", 157.20, [r#""opsz" 100"#, "100%", "none"]),
    ("font-family:N", "font-optical-sizing:none;font-variation-settings:'wght' 700", "wdsiogx", 146.00, [r#""wght" 700"#, "100%", "none"]),
    ("font-family:N", "font-size:40px;font-variation-settings:'wdth' 75", "wdsiogx", 280.41, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:N", "font-style:italic;font-variation-settings:'slnt' -5", "wdsiogx", 143.20, [r#""slnt" -5"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'ital' 1", "wdsiogx", 147.20, [r#""ital" 1"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'ABCD' 5", "wdsiogx", 141.20, [r#""ABCD" 5"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'ABCD' 5,'wdth' 75", "wdsiogx", 136.20, [r#""ABCD" 5, "wdth" 75"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'ROND' 0,'wdth' 75", "wdsiogx", 136.20, [r#""ROND" 0, "wdth" 75"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'WGHT' 900", "wdsiogx", 141.20, [r#""WGHT" 900"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 300,'wght' 900", "wdsiogx", 151.20, [r#""wght" 900"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 900,'wght' 300", "wdsiogx", 139.20, [r#""wght" 300"#, "100%", "auto"]),
    ("font-family:N", r#"font-variation-settings:"wdth" 75"#, "wdsiogx", 136.20, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:wght 900", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wgh' 900", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wghtx' 900", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght'", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 900px", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' calc(400 + 500)", "wdsiogx", 151.20, [r#""wght" 900"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 9e2", "wdsiogx", 151.20, [r#""wght" 900"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 650.5", "wdsiogx", 146.20, [r#""wght" 650.5"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 900,", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 900,normal", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 900;font-variation-settings:rubbish", "wdsiogx", 151.20, [r#""wght" 900"#, "100%", "auto"]),
    ("font-family:N", "font-variation-settings:'wght' 900;font-variation-settings:normal", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N", "--a:'wdth' 75;font-variation-settings:var(--a)", "wdsiogx", 136.20, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:N;font-variation-settings:'wdth' 75", "", "wdsiogx", 136.20, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:N;font-variation-settings:'wdth' 75", "font-variation-settings:'wght' 900", "wdsiogx", 151.20, [r#""wght" 900"#, "100%", "auto"]),
    ("font-family:N;font-variation-settings:'wdth' 75", "font-variation-settings:normal", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N;font-variation-settings:'wdth' 75", "font-variation-settings:initial", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:N;font-variation-settings:'wdth' 75", "font:700 20px N", "wdsiogx", 147.20, ["normal", "100%", "auto"]),
    ("font-family:N;font-variation-settings:'wdth' 75;font-stretch:150%", "font:20px N", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:RS;font-stretch:75%", "", "wdsiogx", 136.20, ["normal", "75%", "auto"]),
    ("font-family:Vs", "", "wdsiogx", 151.20, ["normal", "100%", "auto"]),
    ("font-family:Vs", "font-weight:300", "wdsiogx", 151.20, ["normal", "100%", "auto"]),
    ("font-family:Vs", "font-variation-settings:'wdth' 200", "wdsiogx", 171.20, [r#""wdth" 200"#, "100%", "auto"]),
    ("font-family:Vs", "font-variation-settings:'wght' 300", "wdsiogx", 139.20, [r#""wght" 300"#, "100%", "auto"]),
    ("font-family:Vd", "", "wdsiogx", 161.20, ["normal", "100%", "auto"]),
    ("font-family:Vd", "font-stretch:75%", "wdsiogx", 161.20, ["normal", "75%", "auto"]),
    ("font-family:Vd", "font-variation-settings:'wdth' 75", "wdsiogx", 136.20, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:Bad", "", "wdsiogx", 141.20, ["normal", "100%", "auto"]),
    ("font-family:Pair", "font-stretch:75%", "wdsiogx", 140.00, ["normal", "75%", "auto"]),
    ("font-family:Pair", "font-stretch:95%", "wdsiogx", 140.00, ["normal", "95%", "auto"]),
    ("font-family:Pair", "font-stretch:120%", "wdsiogx", 145.20, ["normal", "120%", "auto"]),
    ("font-family:Pair", "font-variation-settings:'wdth' 60", "wdsiogx", 133.20, [r#""wdth" 60"#, "100%", "auto"]),
    ("font-family:Ahem", "font-variation-settings:'wght' 900,'wdth' 200", "wdsiogx", 140.00, [r#""wdth" 200, "wght" 900"#, "100%", "auto"]),
    ("font-family:system-ui", "font-stretch:75%", "Variable text", 94.97, ["normal", "75%", "auto"]),
    ("font-family:system-ui", "font-variation-settings:'wdth' 75", "Variable text", 94.97, [r#""wdth" 75"#, "100%", "auto"]),
    ("font-family:system-ui", "font-weight:300;font-variation-settings:'wght' 800", "Variable text", 121.31, [r#""wght" 800"#, "100%", "auto"]),
    ("font-family:Helvetica", "font-variation-settings:'wght' 900,'wdth' 50", "Variable text", 109.70, [r#""wdth" 50, "wght" 900"#, "100%", "auto"]),
];

/// The faces the cases name. `Pair` is a condensed Ahem (every glyph 1em) and a wide VarProbe.
#[cfg(target_os = "macos")]
const FACES: &str = r#"
    @font-face { font-family: Ahem; src: url(AHEM) }
    @font-face { font-family: N; src: url(VAR) }
    @font-face { font-family: RS; src: url(VAR); font-weight: 200 800; font-stretch: 75% 125% }
    @font-face { font-family: W4; src: url(VAR); font-weight: 400; font-stretch: 100% }
    @font-face { font-family: Vs; src: url(VAR); font-variation-settings: 'wght' 900 }
    @font-face { font-family: Vd; src: url(VAR); font-stretch: 50% 200%; font-variation-settings: 'wdth' 200 }
    @font-face { font-family: Bad; src: url(VAR); font-variation-settings: wght 900 }
    @font-face { font-family: Pair; src: url(AHEM); font-stretch: 50% 90% }
    @font-face { font-family: Pair; src: url(VAR); font-stretch: 100% 200% }"#;

/// `font-variation-settings`, `font-stretch` and `font-optical-sizing` move a variable font's axes,
/// and read back, as in Chrome 148.
#[test]
#[cfg(target_os = "macos")]
fn font_axes_stand_where_chrome_puts_them() {
    use base64::Engine as _;
    let uri = |font: &[u8]| format!("data:font/ttf;base64,{}", base64::engine::general_purpose::STANDARD.encode(font));
    let faces = FACES
        .replace("AHEM", &uri(include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf")))
        .replace("VAR", &uri(include_bytes!("../../../rustkit-text/tests/fixtures/VarProbe.ttf")));
    let Some(engine) = test_engine() else { return };
    let lines: String = CHROME
        .iter()
        .map(|(outer, inner, text, ..)| {
            let attr = |css: &str| css.replace('"', "&quot;");
            format!(r#"<div style="{}"><span style="{}">{text}</span></div>"#, attr(outer), attr(inner))
        })
        .collect();
    let html = format!("<!DOCTYPE html><html><head><style>{faces} div {{ font-size: 20px }}</style></head><body>{lines}</body></html>");
    let document = Rc::new(Document::parse_html(&html).expect("parse"));
    let rules: Vec<rustkit_css::FontFaceRule> =
        engine.extract_stylesheets(&document).iter().flat_map(|s| s.font_face_rules()).collect();
    assert_eq!(rules.len(), 9);
    engine.load_local_web_fonts_from(None, &rules);
    engine.lctx.install_web_fonts_for(&rustkit_layout::TopLevelSite::opaque());
    let mut layout = engine.build_layout_from_document(&document, &[]);
    layout.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 600.0), ..Default::default() });

    fn texts<'a>(b: &'a LayoutBox, out: &mut Vec<&'a LayoutBox>) {
        if matches!(&b.box_type, BoxType::Text(t) if !t.trim().is_empty()) {
            out.push(b);
        }
        b.children.iter().for_each(|c| texts(c, out));
    }
    let mut boxes = Vec::new();
    texts(&layout, &mut boxes);
    assert_eq!(boxes.len(), CHROME.len());
    let mut wrong = Vec::new();
    for (b, (outer, inner, _, width, computed)) in boxes.iter().zip(CHROME) {
        let got = b.dimensions.content.width;
        // Chrome's widths are rounded up to 1/64px at each axis change.
        if (got - width).abs() > 0.2 {
            wrong.push(format!("{outer} | {inner}: {got}, Chrome {width}"));
        }
        let lines = computed_style_lines(b);
        for ((name, initial), chrome) in
            [("font-variation-settings", "normal"), ("font-stretch", "100%"), ("font-optical-sizing", "auto")].iter().zip(computed)
        {
            let read = lines.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('\t')).unwrap_or(initial);
            if read != *chrome {
                wrong.push(format!("{outer} | {inner}: {name} reads {read}, Chrome {chrome}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Paint draws the axes layout measured: two widths of one file and size are two glyphs.
#[test]
#[cfg(target_os = "macos")]
fn an_axis_setting_reaches_the_drawn_glyph() {
    use rustkit_text::webfonts::{install, WebFontFace};
    let face = WebFontFace {
        family: "AxisDraw".into(),
        weight: 400,
        weights: None,
        stretches: None,
        variations: Vec::new(),
        italic: false,
        data: std::sync::Arc::new(include_bytes!("../../../rustkit-text/tests/fixtures/VarProbe.ttf").to_vec()),
        unicode_range: Vec::new(),
    };
    assert_eq!(install("axis-draw", &[face]), 1);
    let drawn = |settings: &str| {
        let mut style = ComputedStyle::new();
        style.set_font_families("AxisDraw");
        let variations = rustkit_css::font_options::parse_font_variation_settings(settings).expect("valid");
        style.update_font_options(|o| o.variations = variations);
        let glyph = rustkit_text::macos::GlyphRasterizer::with_style(&style.font_family, 100.0, 400, false)
            .rasterize_char('d', 0.0)
            .expect("draws");
        glyph.1 as i64
    };
    let (plain, narrow, wide) = (drawn("normal"), drawn("'wdth' 50"), drawn("'wdth' 200"));
    assert!(((plain - narrow) - 50).abs() <= 1 && ((wide - plain) - 100).abs() <= 1, "{narrow} {plain} {wide}");
}
