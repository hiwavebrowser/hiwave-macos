//! Chrome 148 UA stylesheet defaults for form controls and HTML §15.4.2 replaced-element
//! `aspect-ratio` presentational hints.

/// HTML §15.4.2 "map to the aspect-ratio property": `img`, `video`, `canvas`, and `input[type=image]`
/// carrying valid positive non-percentage `width` and `height` attributes contribute a presentational
/// hint `aspect-ratio: auto <width> / <height>` (above UA defaults, below author CSS).
pub(crate) fn replaced_aspect_ratio_hints(
    tag: &str,
    attributes: &rustkit_dom::AttrMap,
    out: &mut Vec<(&'static str, String)>,
) {
    let eligible = matches!(tag, "img" | "video" | "canvas")
        || (tag == "input"
            && attributes
                .get("type")
                .is_some_and(|t| t.eq_ignore_ascii_case("image")));
    if !eligible {
        return;
    }
    let parse_dim = |raw: &str| -> Option<f32> {
        let s = raw.trim();
        if s.is_empty() || s.ends_with('%') {
            return None;
        }
        let n: f32 = s.parse().ok()?;
        (n.is_finite() && n > 0.0).then_some(n)
    };
    if let (Some(w), Some(h)) = (
        attributes.get("width").and_then(|v| parse_dim(v)),
        attributes.get("height").and_then(|v| parse_dim(v)),
    ) {
        out.push(("aspect-ratio", format!("auto {w} / {h}")));
    }
}

/// Chrome 148 UA background, text-align, box-sizing, and overflow defaults for form controls.
pub(crate) fn apply_ua_control_defaults(
    tag_name: &str,
    attributes: &rustkit_dom::AttrMap,
    style: &mut rustkit_css::ComputedStyle,
) {
    let button_like = tag_name == "button"
        || (tag_name == "input"
            && attributes.get("type").is_some_and(|t| {
                matches!(t.to_ascii_lowercase().as_str(), "button" | "submit" | "reset")
            }));
    let check_or_radio = tag_name == "input"
        && attributes.get("type").is_some_and(|t| {
            matches!(t.to_ascii_lowercase().as_str(), "checkbox" | "radio")
        });
    style.background_color = if button_like {
        rustkit_css::Color::new(239, 239, 239, 1.0)
    } else if check_or_radio {
        rustkit_css::Color::TRANSPARENT
    } else {
        rustkit_css::Color::WHITE
    };
    if button_like {
        style.text_align = rustkit_css::TextAlign::Center;
        style.box_sizing = rustkit_css::BoxSizing::BorderBox;
        if tag_name == "input" {
            style.overflow_x = rustkit_css::Overflow::Clip;
            style.overflow_y = rustkit_css::Overflow::Clip;
        }
    } else if check_or_radio {
        style.box_sizing = rustkit_css::BoxSizing::BorderBox;
    } else if tag_name == "input" {
        let non_clip = attributes.get("type").is_some_and(|t| {
            matches!(
                t.to_ascii_lowercase().as_str(),
                "range" | "file" | "hidden" | "color" | "image"
            )
        });
        if !non_clip {
            style.overflow_x = rustkit_css::Overflow::Clip;
            style.overflow_y = rustkit_css::Overflow::Clip;
        }
    }
}
