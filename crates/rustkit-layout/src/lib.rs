//! # RustKit Layout
//!
//! Layout engine for the RustKit browser engine.
//! Implements block and inline layout algorithms.
//!
//! ## Design Goals
//!
//! 1. **Block layout**: Stack boxes vertically with margin collapse
//! 2. **Inline layout**: Flow text and inline elements horizontally with wrapping
//! 3. **Text shaping**: Use DirectWrite for accurate text measurement
//! 4. **Display list**: Generate paint commands with correct z-order
//! 5. **Positioned elements**: Support relative, absolute, fixed, sticky
//! 6. **Float layout**: Basic float behavior and clearance
//! 7. **Stacking contexts**: Z-index based paint ordering
//! 8. **Text rendering**: Font fallback, decorations, line height

pub mod flex;
pub mod forms;
pub mod selection;
pub mod fragment;
pub mod grid;
pub mod incremental;
pub mod images;
pub mod hashers;
pub mod intrinsic_cache;
pub mod layout_memo;
pub mod margin_collapse;
pub mod multicol;
pub mod path_data;
pub mod scroll;
pub mod table;
mod pass_memo;
mod retained_text;
mod panel;
pub use panel::PaintCommands;
pub mod text;
mod text_memo;

mod filter;
pub use filter::{filter_color_matrix, filter_steps, ColorMatrix as FilterColorMatrix, FilterStep};
#[cfg(test)]
mod box_opacity_tests;

#[cfg(test)]
mod flex_container_height_unit_tests;

#[cfg(test)]
mod flex_item_relayout_tests;

#[cfg(test)]
mod flex_resolve_tests;

#[cfg(test)]
mod float_line_wrap_tests;
#[cfg(test)]
mod text_memo_step_tests;
#[cfg(test)]
mod text_relayout_memo_tests;
#[cfg(test)]
mod float_in_items_unit_tests;

#[cfg(test)]
mod flex_auto_margin_relayout_tests;

#[cfg(test)]
mod flex_item_min_height_tests;

#[cfg(test)]
mod fit_content_width_tests;

#[cfg(test)]
mod emoji_cluster_tests;

#[cfg(test)]
mod zero_width_column_stretch_tests;
#[cfg(test)]
mod flex_item_specified_width_min_tests;
#[cfg(test)]
mod flex_item_cross_guess_tests;
#[cfg(test)]
mod primary_emoji_font_tests;

#[cfg(test)]
mod element_scroll_extent_tests;
#[cfg(test)]
mod element_scroll_helper_tests;
#[cfg(test)]
mod relative_offset_unit_tests;
#[cfg(test)]
mod min_max_height_unit_tests;
#[cfg(test)]
mod abspos_image_reanchor_tests;
#[cfg(test)]
mod abspos_percent_child_tests;

#[cfg(test)]
mod percent_height_definite_tests;
#[cfg(test)]
mod form_control_content_box_tests;
#[cfg(test)]
mod form_control_appearance_tests;

#[cfg(test)]
mod replaced_size_unit_tests;

#[cfg(test)]
mod replaced_transferred_width_tests;

#[cfg(test)]
mod shaped_run_tests;

#[cfg(test)]
mod sizing_equivalence_tests;

#[cfg(test)]
mod table_layout_tests;

#[cfg(test)]
mod grid_item_collapse_tests;
#[cfg(test)]
mod own_context_collapse_tests;

#[cfg(test)]
mod clip_rect_unit_tests;

#[cfg(test)]
mod word_shape_cache_tests;
#[cfg(test)]
mod wrapped_inline_align_unit_tests;

pub use flex::{layout_flex_container, Axis, FlexItem, FlexLine};
pub use forms::{
    calculate_caret_position, calculate_selection_rects, render_button, render_checkbox,
    render_input, render_radio, CaretInfo, InputLayout, InputState, SelectionInfo,
};
pub use grid::{layout_grid_container, GridItem, GridLayout, GridTrack};
pub use images::{
    calculate_intrinsic_size, calculate_placeholder_size, render_background_image,
    render_broken_image, render_image, ImageLayoutInfo,
};
pub use incremental::layout_visits;
pub use intrinsic_cache::IntrinsicSizingMode;
pub use margin_collapse::{
    collapse_margins, establishes_bfc, is_margin_collapsible_through,
    should_collapse_with_first_child, should_collapse_with_last_child, CollapsibleMargin,
};
/// The document-scoped web-font registry (`@font-face` faces the engine
/// installs per view). Re-exported so the engine reaches it through the
/// crate that owns the loader rather than depending on rustkit-text directly.
pub use rustkit_text::webfonts;
pub use scroll::{
    calculate_scroll_into_view, handle_wheel_event, is_scroll_container, render_scrollbars,
    ScrollAlignment, ScrollMomentum, ScrollState, Scrollbar, ScrollbarOrientation, StickyOffsets,
    StickyState, WheelDeltaMode,
};
pub use text::{
    apply_text_transform, collapse_whitespace, FontCache, FontCacheKey, FontDisplay, FontFaceRule,
    FontFamilyChain, FontLoader, LineHeight, PositionedGlyph, ShapedRun, TextDecoration, TextError,
    TextMetrics, TextShaper, TopLevelSite, TARGET_FONT_BACKEND, TEXT_METRICS_ARE_FONT_DERIVED,
    TEXT_SHAPER_BACKEND,
};
pub use text::{FaceIdentity, FaceSynthesis, GlyphRun, RunGlyph};

use rustkit_css::{BorderStyle, BoxSizing, Color, ComputedStyle, Length, TextAlign};
use std::collections::HashMap;

/// The `word-break` the line breaker should run with.
///
/// css-text-3 §5.3: `line-break: anywhere` puts a soft wrap opportunity
/// around every typographic character unit, "disregarding any prohibition
/// against line breaks" — including `word-break: keep-all` on the same
/// element. The breaker models exactly that set of opportunities for
/// `break-all` (every grapheme boundary is a REAL opportunity, used in normal
/// line filling), so `anywhere` maps onto it here rather than onto
/// `overflow-wrap: anywhere`, whose emergency breaks only fire for a word
/// that overflows a line on its own.
pub fn effective_word_break(style: &ComputedStyle) -> rustkit_css::WordBreak {
    if style.line_break == rustkit_css::LineBreak::Anywhere {
        rustkit_css::WordBreak::BreakAll
    } else {
        style.word_break
    }
}
use thiserror::Error;

/// Errors that can occur in layout.
#[derive(Error, Debug)]
pub enum LayoutError {
    #[error("Layout failed: {0}")]
    LayoutFailed(String),

    #[error("Text shaping error: {0}")]
    TextShapingError(String),
}

thread_local! {
    /// Memo for [`normal_line_height`]: shaping a probe glyph per box per layout
    /// pass showed up as real time, and the answer only depends on the font.
    /// HASHER-SWAP: keyed by a font family string, so seeded.
    static NORMAL_LINE_HEIGHT_CACHE: std::cell::RefCell<
        crate::hashers::SeededMap<(String, u32, u16, u8), f32>,
    > = std::cell::RefCell::new(crate::hashers::SeededMap::default());
}

/// The font's own `line-height: normal`, in px, matching Blink's model:
/// `round(ascent) + round(descent) + line_gap`.
///
/// Two things matter here, and only the pair of them gets Chrome's answer:
///
/// 1. `normal` is derived from the FONT (ascent + descent + line-gap), not from
///    a flat ratio. RustKit hardcoded `font_size * 1.2`, drifting up to ~1.2px
///    per line at 16px system-ui and compounding down the page.
/// 2. Blink rounds ascent and descent to whole pixels INDEPENDENTLY before
///    summing (SimpleFontData). So `normal` is always an integer, and line
///    boxes land on whole pixels. Summing the raw floats instead is *closer on
///    average* yet scores WORSE on the pixel meter: fractional line boxes push
///    every baseline onto a sub-pixel offset and antialiasing diverges
///    everywhere. Measured: 24/26 -> 23/26 with raw floats. Rounding is not a
///    cosmetic detail, it is the mechanism.
///
/// Verified against Chrome 148 on 20 font/size pairs drawn from the committed
/// baselines (`crates/rustkit-layout/tests/normal_line_height_probe.rs` and
/// `scripts/probe_normal_lineheight.py`): exact on 19/20.
///
/// Falls back to the flat ratio only when shaping yields no usable metrics
/// (missing font) -- same behaviour as before this existed.
pub fn normal_line_height(style: &ComputedStyle, font_size: f32) -> f32 {
    // `font-size: 0` (the usual way to remove the spaces between
    // inline-blocks): a face has no extents at size 0, so the line is as
    // tall as its inline-blocks and no more. The shaper is not asked: it
    // answers for a default size, and the line was 18px tall around a 10px
    // inline-block where Chromium 143 has 10.
    if font_size <= 0.0 {
        return 0.0;
    }
    let key = (
        style.font_family.clone(),
        font_size.to_bits(),
        style.font_weight.0,
        style.font_style as u8,
    );
    if let Some(px) = NORMAL_LINE_HEIGHT_CACHE.with(|c| c.borrow().get(&key).copied()) {
        return px;
    }

    let m = measure_text_advanced(
        "x",
        &style.font_family,
        font_size,
        style.font_weight,
        style.font_style,
    );
    let px = if m.ascent > 0.0 {
        used_font_line_height(&m)
    } else {
        font_size * rustkit_css::NORMAL_LINE_HEIGHT_FALLBACK_RATIO
    };

    NORMAL_LINE_HEIGHT_CACHE.with(|c| c.borrow_mut().insert(key, px));
    px
}

/// Blink's `normal` line height for one face's extents:
/// `round(ascent) + round(descent) + round(line_gap)` (SimpleFontData rounds
/// all three; Arial at 16px is 14.48 + 3.39 + 0.52 = 18 in Chrome, and
/// 17.52 when the gap rides unrounded).
fn used_font_line_height(m: &TextMetrics) -> f32 {
    m.ascent.round() + m.descent.round() + m.leading.round()
}

/// The CONTENT height a non-`auto` `aspect-ratio` implies for a box whose
/// block size is `auto`, given its resolved content width. `None` when the box
/// has no usable ratio or no inline size to derive from.
///
/// css-sizing-4 §4: the ratio applies to the box named by `box-sizing`, not
/// always to the content box. Measured against Chrome 141, a 400px-wide box
/// with `padding: 20px` and `aspect-ratio: 2 / 1`:
///
/// | box-sizing | Chrome border box | via content box |
/// |---|---|---|
/// | `border-box`  | **200** (= 400/2)          | 220 — wrong by the padding |
/// | `content-box` | **220** (= 360/2 + 40)     | 220 — same |
///
/// So a content-box derivation is right only under `content-box`, and every
/// corpus page opens with `* { box-sizing: border-box }`.
pub(crate) fn aspect_ratio_content_height(
    style: &ComputedStyle,
    content_width: f32,
    padding_border_w: f32,
    padding_border_h: f32,
) -> Option<f32> {
    let ratio = style.aspect_ratio?;
    if !(ratio > 0.0) || !ratio.is_finite() || !(content_width > 0.0) {
        return None;
    }
    Some(if style.box_sizing == BoxSizing::BorderBox {
        (((content_width + padding_border_w) / ratio) - padding_border_h).max(0.0)
    } else {
        content_width / ratio
    })
}

/// What a `<button>` has on each side (top, right, bottom, left) when the author declared none:
/// 1 px of padding above and below and 6 px left and right, and a 2 px (outset) border. Chrome for
/// Testing 148.0.7778.216 on Linux and macOS (CB3b, CB3c): a bare 16 px Arial button is 24 x 24
/// for the label `x` (8 + 6 + 6 + 2 + 2 wide, 18 + 1 + 1 + 2 + 2 tall).
/// The key prefix of a replaced box with natural sizes and no natural ratio (CSS Images
/// 3 §4.1: a `<video>` before its metadata is 300x150 with no ratio). A missing axis takes
/// its natural size, not the other axis across a ratio: Chrome 148 lays out `<video
/// width=100>` as 100x150 (MEDIA-AVF, `docs/diagnostics/2026-11-18/media_box_cft148.json`).
pub const NO_RATIO_KEY_PREFIX: &str = "rustkit-noratio:";

/// Whether an image box's key names a replaced box with no natural ratio.
pub fn key_has_no_ratio(url: &str) -> bool {
    url.starts_with(NO_RATIO_KEY_PREFIX)
}

pub const UA_BUTTON_PADDING: [f32; 4] = [1.0, 6.0, 1.0, 6.0];
pub const UA_BUTTON_BORDER: f32 = 2.0;
/// The same, summed over both sides of an axis.
pub const UA_BUTTON_PADDING_V: f32 = 2.0;
pub const UA_BUTTON_BORDER_V: f32 = 4.0;
pub const UA_BUTTON_PADDING_H: f32 = 12.0;
pub const UA_BUTTON_BORDER_H: f32 = 4.0;

/// A button's padding and border per side (top, right, bottom, left): the author's on a side the
/// cascade flagged ([`ComputedStyle::padding_declared`], [`ComputedStyle::border_declared`], zero
/// and `none` included) and the UA's on a side nobody declared, so `padding-left: 0` alone leaves
/// the right at 6 px (CB3c).
pub(crate) fn button_box_sides(style: &ComputedStyle, font_size: f32) -> ([f32; 4], [f32; 4]) {
    let px = |l: &Length| match l {
        Length::Percent(_) | Length::Auto => 0.0,
        other => other.to_px(font_size, rustkit_css::root_font_px(), 0.0),
    };
    let author_pad = [&style.padding_top, &style.padding_right, &style.padding_bottom, &style.padding_left];
    let author_border =
        [&style.border_top_width, &style.border_right_width, &style.border_bottom_width, &style.border_left_width];
    let mut pad = UA_BUTTON_PADDING;
    let mut border = [UA_BUTTON_BORDER; 4];
    for i in 0..4 {
        if style.padding_declared[i] {
            pad[i] = px(author_pad[i]);
        }
        if style.border_declared[i] {
            border[i] = px(author_border[i]);
        }
    }
    (pad, border)
}

/// Compose a button's BORDER-box width from an advance measured out of its label: the label plus
/// the horizontal padding plus the horizontal border, each side the author's when declared and the
/// UA's otherwise ([`button_box_sides`]; CB3c, measured on Chrome for Testing 148: `x` is 24 bare,
/// 12 with `padding: 0`, 20 with `border: none`, 8 with both, 44 with `padding: 8px 16px`).
///
/// This exists as one function because a button has TWO intrinsic widths and
/// they differ only in which advance goes in — the whole label for
/// max-content, the widest word for min-content (`grid::form_control_min_content_width`).
/// Written as two copies of the composition, a later change to the padding
/// rule would land on one of them; `settings` is on the board tonight because
/// a flex container and `own_max_content_width` held two copies of one rule
/// and only one of them had been fixed.
pub(crate) fn button_border_box_width(
    style: &ComputedStyle,
    font_size: f32,
    label_advance: f32,
) -> f32 {
    let (pad, border) = button_box_sides(style, font_size);
    label_advance + pad[1] + pad[3] + border[1] + border[3]
}

/// Intrinsic BORDER-box size of a form control: the bare-control calibration,
/// or the control's content line composed with author padding/border. Block
/// flow (`layout_form_control`) and flex items (`flex::get_intrinsic_*`) both
/// size from here — the flex path carried its own older blobs (button =
/// label + 24 wide, 1.5em + 12 tall, author padding ignored), so
/// flex-positioning's `.btn { padding: 8px 16px }` row built 55.9x33 for
/// Chrome's 63.9x34 and everything below it sat a pixel high.
///
/// A `<button>`'s height is three independent parts (CB3b): the line (`line-height` when the
/// button itself declared one, else `normal`), the vertical padding and the vertical border, each
/// side the author's when declared and the UA's ([`UA_BUTTON_PADDING`], [`UA_BUTTON_BORDER`])
/// otherwise; its width is the label plus the horizontal parts ([`button_border_box_width`]).
/// Chrome for Testing 148.0.7778.216 at 16px Arial (Linux, macOS and Windows agree): bare 24 tall,
/// line-height:1 only 22, padding:0 only 22, border:none only 20, padding:0 + border:none 18, all
/// three 16, lh1 + padding:0 20, lh1 + border:none 18, padding 4px 8px 30, padding 8px 16px 38.
/// Families whose average character width Chrome does not trust: a field
/// in one is `size` advances of "0" wide, with nothing added. Matched as
/// written, against the first family of `font-family`. The list is the one
/// in Chromium's `HasValidAvgCharWidth` (core/layout/forms/
/// layout_text_control.cc), read there, not copied.
const NO_AVERAGE_WIDTH: &[&str] = &[
    "American Typewriter", "Arial Hebrew", "Chalkboard", "Cochin", "Corsiva Hebrew", "Courier", "Euphemia UCAS",
    "Geneva", "Gill Sans", "Hei", "Helvetica", "Hoefler Text", "InaiMathi", "Kai", "Lucida Grande", "Marker Felt",
    "Monaco", "Mshtakan", "New Peninim MT", "Osaka", "Raanana", "STHeiti", "Symbol", "Times", "Apple Braille",
    "Apple LiGothic", "Apple LiSung", "Apple Symbols", "AppleGothic", "AppleMyungjo", "#GungSeo", "#HeadLineA",
    "#PCMyungjo", "#PilGi",
];

/// The content width of a single-line text field `size` characters wide
/// (SET5; Chrome for Testing 148 on macOS, 15 families at 13 sizes in
/// docs/diagnostics/2026-11-12/set5_input_content_width*).
///
/// A character is as wide as the font's "x" advances (which is what the
/// font's average character width is on macOS), taken up to the next whole
/// pixel from a half. The field is `size` of them, plus the room the
/// widest character needs over an average one, where the widest is taken
/// to be as wide as the font's rounded ascent; the sum is rounded up.
///
/// When the average is not to be trusted (no family, one of
/// `NO_AVERAGE_WIDTH`, or an average over 1.7 advances of "0", as a CJK
/// font's full-width average is), a character is the advance of "0" and
/// nothing is added.
///
/// The structure (size characters plus the widest's excess, the list, the
/// 1.7 test) is Chromium's. Two details are fitted to the measurements, not
/// read: the "x" advance taken up from a half, and the font size taken
/// down to 1/64 px before measuring.
fn text_input_content_width(style: &ComputedStyle, font_size: f32, size: u32) -> f32 {
    // The font size on the 1/64 px grid Chrome keeps lengths in, rounded
    // down: at 13.3333px (the UA's size for a field) Courier New's "x" is
    // 8.0013 wide by the font's numbers and under 8 in Chrome, which is the
    // difference between a field of 163 and one of 164.
    let size_px = (font_size * 64.0).floor() / 64.0;
    let measure =
        |text: &str| measure_text_advanced(text, &style.font_family, size_px, style.font_weight, style.font_style);
    let family = style.font_family.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
    let advance = |text: &str| measure(text).width;
    let (x, zero) = (advance("x"), advance("0"));
    let trusted =
        !family.is_empty() && !NO_AVERAGE_WIDTH.contains(&family) && x > 0.0 && !(zero > 0.0 && x > zero * 1.7);
    let size = if size == 0 { 20.0 } else { size as f32 };
    let width = if trusted {
        let character = x.max(x.round());
        let widest = measure("x").ascent.round();
        character * size + (widest - character).max(0.0)
    } else {
        zero * size
    };
    // Up to the next whole pixel; a sum a float's width over one stays.
    (width - 0.001).ceil()
}

pub(crate) fn form_control_intrinsic_size(
    style: &ComputedStyle,
    control: &FormControlType,
) -> (f32, f32) {
    let font_size = match style.font_size {
        Length::Px(px) => px,
        _ => 16.0,
    };

    // Author padding + border COMPOSE with the control's content height
    // (DIG-1, css-selectors heatmap 2026-07-11): the old blob formula
    // font_size*1.5+8 pretended to be the whole border-box, so
    // input{padding:8px; border:2px} measured 29px where Chrome builds
    // 35 (content line 15, plus 16 padding, plus 4 border) — and
    // every section below slid up by the deficit. When the author sets
    // vertical padding/border, the content line composes with them; the
    // blob stays for bare controls (UA-default look, form-controls case
    // depends on it).
    //
    // n51: the unit closure resolved px and em only, so `padding: 1rem
    // 1.5rem` — the idiom on every styled search box — read as NO author
    // padding and the control fell to the bare 19px blob (new_tab's
    // `#searchInput`: 19 for Chrome's 52, and everything below it 33px
    // high). Resolve every absolute unit the way the rest of layout does.
    let (author_pad_v, author_border_v) = {
        let px = |l: &Length| match l {
            Length::Percent(_) | Length::Auto => 0.0,
            other => other.to_px(font_size, rustkit_css::root_font_px(), 0.0),
        };
        (
            px(&style.padding_top) + px(&style.padding_bottom),
            px(&style.border_top_width) + px(&style.border_bottom_width),
        )
    };
    let author_pb_v = author_pad_v + author_border_v;
    // The content line is the control font's `normal` line (n58): Arial is
    // 15 at the UA 13.333px and 16 at 14px in Chrome; the old `font_size + 1`
    // read 14.33 / 15, so every styled control was 0.7–1px short.
    // CB3: an author who declared BOTH a vertical padding and a vertical border (zero and `none`
    // included) fully specified the box, so the CSS box model applies as written: the content
    // line (`line-height` when the author set one, else `normal`) plus the author's padding and
    // border. `button{font-size:16px;line-height:1;padding:0 4px;border:none}` is 16 px tall in
    // Chrome; with no author size to compose, the calibrated UA blob (22.8 at 16px) was used.
    let fully_declared = style.padding_v_declared && style.border_v_declared;
    let content_line = |font_size: f32| match style.line_height {
        rustkit_css::LineHeight::Number(n) => n * font_size,
        rustkit_css::LineHeight::Px(px) => px,
        rustkit_css::LineHeight::Normal => normal_line_height(style, font_size),
    };
    // CB3b: a BUTTON's height is three independent parts (Chrome for Testing 148: line-height:1 only
    // 22, padding:0 only 22, border:none only 20, all three declared 16 at 16px Arial): the line
    // (`line-height` when the author set one, else `normal`), the vertical padding and the vertical
    // border, each the author's when declared (zero and `none` included) and the UA's
    // (`UA_BUTTON_PADDING_V`, `UA_BUTTON_BORDER_V`) when not, so a bare button is the model too (the
    // old 19 px blob was RustKit's own number). Inputs and selects keep their own rule: they ignore `line-height`
    // here, and compose only a declared box.
    let single_line_box = |blob: f32, is_button: bool, button_line: Option<f32>| {
        if is_button {
            let (pad_sides, border_sides) = button_box_sides(style, font_size);
            let pad = pad_sides[0] + pad_sides[2];
            let border = border_sides[0] + border_sides[2];
            // A button's line-height is `normal` unless declared on the button itself (see
            // `ComputedStyle::line_height_declared`): the inherited one is reset by the UA font.
            let line = button_line.unwrap_or_else(|| {
                if style.line_height_declared {
                    content_line(font_size)
                } else {
                    normal_line_height(style, font_size)
                }
            });
            line + pad + border
        } else if fully_declared {
            normal_line_height(style, font_size) + author_pb_v
        } else if author_pb_v > 0.0 {
            normal_line_height(style, font_size) + author_pb_v
        } else {
            blob
        }
    };

    // Bare-control border-box sizes are calibrated to Chrome CfT-148 at
    // the UA control font (13.333px system-ui, PR #42): single-line
    // input/button/select build a 19px border-box (UA border included),
    // checkbox/radio 13x13, textarea 15px per row + 2px border, range
    // 16x129, color 27x50 (form-controls t8 dig, 2026-07-17: the old
    // blobs fs*1.5+8 / fs*1.5+12 / fs*1.2 measured 28/32/16 — +9/+13/+3
    // on every bare control, cascading +63px of drift down the page).
    // Scaled by font_size so author-sized controls keep proportion; at
    // the UA font the scale is 1.0 and the match to Chrome is exact.
    let ua_scale = font_size / (40.0 / 3.0);

    // Calculate intrinsic dimensions based on control type
    match control {
        FormControlType::TextInput { input_type, size, .. } => match input_type.as_str() {
            "range" => (129.0 * ua_scale, 16.0 * ua_scale),
            "color" => (50.0 * ua_scale, 27.0 * ua_scale),
            // Default text input: size=20 at the UA control font builds
            // a 149px border-box in Chrome CfT-148 (n53 form-controls
            // y-table: 149 on every bare text/email/password/number
            // input; the old 12em blob said 160).
            _ => {
                // SET3, Chrome for Testing 148 over 107 inputs
                // (docs/diagnostics/2026-11-11/set3_input_heights*): the
                // content line is the larger of the font's `normal` line and
                // a `line-height` declared on the input, then the vertical
                // padding (the author's, else the UA's 1px each side) and
                // border (the author's, else the UA's 2px each side). Before,
                // the UA border was dropped once the author set a padding
                // (31 for 35 at 13.6px with `padding: 8px 12px`),
                // `line-height` was ignored and a bare input at another font
                // size was a scaled blob.
                let normal = normal_line_height(style, font_size);
                let line = if style.line_height_declared {
                    content_line(font_size).max(normal)
                } else {
                    normal
                };
                // SET4: the width composes the same way. Chrome for Testing
                // 148 at the UA font: content 145, the UA's 2px padding and
                // 2px border each side, 153 (docs/diagnostics/2026-11-11/
                // set4_input_widths*). The 149 built here before was Chrome's
                // `padding: 0` width. The content width is built from the
                // font and `size` (SET5, `text_input_content_width`).
                // A percentage padding counts as 0 here: it resolves against
                // the containing block's width, which this intrinsic size
                // does not have (a border width cannot be a percentage).
                let px_h = |l: &Length| match l {
                    Length::Percent(_) | Length::Auto => 0.0,
                    other => other.to_px(font_size, rustkit_css::root_font_px(), 0.0),
                };
                // Sides are [top, right, bottom, left]; a side nobody
                // declared keeps the UA's value, each on its own: with
                // `padding-top: 4px` alone the bottom is still the UA's 1px
                // (Chrome for Testing 148: 24 tall, and 24 with
                // `border-top-width: 5px` alone).
                let side = |declared: bool, value: f32, ua: f32| if declared || value > 0.0 { value } else { ua };
                let pad = side(style.padding_declared[0], px_h(&style.padding_top), 1.0)
                    + side(style.padding_declared[2], px_h(&style.padding_bottom), 1.0);
                let border = side(style.border_declared[0], px_h(&style.border_top_width), 2.0)
                    + side(style.border_declared[2], px_h(&style.border_bottom_width), 2.0);
                let pad_h = side(style.padding_declared[3], px_h(&style.padding_left), 2.0)
                    + side(style.padding_declared[1], px_h(&style.padding_right), 2.0);
                let border_h = side(style.border_declared[3], px_h(&style.border_left_width), 2.0)
                    + side(style.border_declared[1], px_h(&style.border_right_width), 2.0);
                (text_input_content_width(style, font_size, *size) + pad_h + border_h, line + pad + border)
            }
        },
        FormControlType::TextArea { rows, cols, .. } => {
            // Textarea: cols × the monospace advance (0.6em) plus 18px
            // of border + vertical scrollbar gutter — Chrome builds 178
            // for cols=20 and 338 for cols=40 (n53).
            let rows = (*rows).max(2) as f32;
            let cols = (*cols).max(20) as f32;
            (
                font_size * 0.6 * cols + 18.0 * ua_scale,
                (15.0 * rows + 2.0) * ua_scale,
            )
        }
        FormControlType::Button { label, .. } => {
            // Button: measured label width plus padding (was a
            // chars-times-0.6em guess that oversized real labels ~40%).
            // Height composes author padding/border like TextInput/Select
            // (DIG-2): the css-selectors buttons (padding 8px 16px) build
            // (fs+1)+16 = 31 in Chrome; the blob said 33. Width also
            // composes when the author sets horizontal padding.
            let label_metrics = measure_text_advanced(
                label,
                &style.font_family,
                font_size,
                style.font_weight,
                style.font_style,
            );
            // The label's line is `normal` united with every fallback face
            // its text used (an emoji lifts Arial 14px from 16 to 23 in
            // Chrome 148: report's "📱 Share to Social" is 39 tall where
            // "Export as JSON" is 32). ASCII never reaches a fallback face.
            // CB3b (Prometheus nit 1): the same three-part sum as an ASCII label; only the LINE
            // differs. A declared `line-height` wins over the fallback face, as for any line.
            let fallback_line = (!label.is_ascii()
                && label_metrics.ascent > 0.0
                && matches!(style.line_height, rustkit_css::LineHeight::Normal))
            .then(|| normal_line_height(style, font_size).max(used_font_line_height(&label_metrics)));
            let height = single_line_box(19.0 * ua_scale, true, fallback_line);
            (button_border_box_width(style, font_size, label_metrics.width), height)
        }
        FormControlType::Checkbox { .. } | FormControlType::Radio { .. } => {
            // Fixed size for checkboxes and radios
            (13.0 * ua_scale, 13.0 * ua_scale)
        }
        FormControlType::Select { size, options, .. } => {
            // Chrome sizes a select to its WIDEST option (n53
            // form-controls: listbox 39 = "Item 4" 37 + 2px border;
            // dropdown 137 = ceil("A longer option text") + 20px arrow well
            // + 2px border, 60 = ceil("Select") + 22). The old 10em blob
            // built 133 for both.
            let widest = options
                .iter()
                .map(|o| {
                    measure_text_advanced(
                        o,
                        &style.font_family,
                        font_size,
                        style.font_weight,
                        style.font_style,
                    )
                    .width
                })
                .fold(0.0_f32, f32::max);
            if *size > 1 {
                // Inline listbox: 16px per visible row + 2px border.
                (
                    widest + 2.0 * ua_scale,
                    list_box_row_height(font_size) * *size as f32 + 2.0 * ua_scale,
                )
            } else {
                // Dropdown (menulist), measured in Chrome for Testing 148:
                // ceil(widest option) + a 20px arrow well (font-size does not
                // move it: 66 at 13.6px, 87 at 20px with no padding/border) +
                // the horizontal padding and border — the UA 1px border each
                // side when the style carries none. settings' #theme
                // ("System", padding .5rem .75rem, 1px border, 13.6px) is 92
                // wide; widest + 24 built 69.8. (An `appearance: none` select
                // has no arrow well in Chrome; RustKit does not carry
                // `appearance`, and the old +24 assumed the well too.)
                let px = |l: &Length| match l {
                    Length::Percent(_) | Length::Auto => 0.0,
                    other => other.to_px(font_size, rustkit_css::root_font_px(), 0.0),
                };
                let pb_h = px(&style.padding_left)
                    + px(&style.padding_right)
                    + px(&style.border_left_width)
                    + px(&style.border_right_width);
                let pb_h = if pb_h > 0.0 { pb_h } else { 2.0 };
                // Height stays the text line + padding/border: Chrome's
                // menulist adds 2px inside (#theme 35, not 33), but an
                // `appearance: none` select does not (chrome's
                // #modeSelector is 31), and RustKit does not carry
                // `appearance` yet — taking the +2 moved chrome's whole
                // sidebar 2px down on 12 board rows.
                // `appearance: none` drops the arrow well (Chrome 148: 79
                // wide for 99 with it, form_control_decoration_tests).
                let well = if style.appearance == rustkit_css::Appearance::None {
                    0.0
                } else {
                    20.0
                };
                // SET1, Chrome for Testing 148 over 69 selects
                // (docs/diagnostics/2026-11-11/set1_select_heights*): the
                // menulist's content line is round(ascent) + round(descent)
                // of its font (the line gap left out) plus 2px it keeps
                // inside, then the vertical padding (the UA's is 0) and
                // border (the UA's 1px each side when the author sets
                // none). `line-height` does not apply. 13.6px Arial with
                // padding .5rem: 12 + 3 + 2 + 16 + 2 = 35 (settings'
                // #theme). An `appearance: none` select is a plain box
                // around the text line (chrome's #modeSelector, 31).
                let height = if style.appearance == rustkit_css::Appearance::None {
                    single_line_box(19.0 * ua_scale, false, None)
                } else {
                    let m = measure_text_advanced(
                        "x",
                        &style.font_family,
                        font_size,
                        style.font_weight,
                        style.font_style,
                    );
                    let content = m.ascent.round() + m.descent.round() + 2.0;
                    // Each side on its own, as for a text input: one the
                    // author did not declare keeps the UA's 1px (Chrome for
                    // Testing 148: 23 with `border-top-width: 5px` alone).
                    let px = |l: &Length| match l {
                        Length::Percent(_) | Length::Auto => 0.0,
                        other => other.to_px(font_size, rustkit_css::root_font_px(), 0.0),
                    };
                    let side = |declared: bool, value: f32| if declared || value > 0.0 { value } else { 1.0 };
                    let border_v = side(style.border_declared[0], px(&style.border_top_width))
                        + side(style.border_declared[2], px(&style.border_bottom_width));
                    content + author_pad_v + border_v
                };
                (widest.ceil() + well + pb_h, height)
            }
        }
    }
}

/// Resolve a box's `line-height` to px, consulting font metrics for `normal`.
pub fn resolve_line_height(style: &ComputedStyle, font_size: f32) -> f32 {
    match style.line_height {
        // Only `normal` needs the font; skip shaping entirely otherwise.
        rustkit_css::LineHeight::Normal => normal_line_height(style, font_size),
        other => other.to_px(font_size),
    }
}

/// An absolutely positioned box that was inline-level before it was
/// blockified: its static position is on the line, so the line's alignment
/// and float shifts move it (CH2.B25b).
fn is_inline_level_oof(b: &LayoutBox) -> bool {
    b.style.abspos_was_inline_level && matches!(b.position, Position::Absolute | Position::Fixed)
}

/// What closing the open line would advance the cursor by: the line box's
/// height when a line is open (anything placed on it), else nothing.
fn open_line_advance(
    cursor_x: f32,
    tallest: f32,
    bottom_edge: f32,
    extents: (f32, f32),
    strut: (f32, f32),
) -> f32 {
    if cursor_x > 0.0 || tallest > 0.0 {
        line_advance(tallest, bottom_edge, extents, strut)
    } else {
        0.0
    }
}

/// Height of a closing line box (CSS2 §10.8.1): the members sit on one
/// baseline, so the box spans the largest extent above it plus the largest
/// below it, and the container's strut floors both. `tallest` / `bottom_edge`
/// are the block-children loops' older accounting — the tallest member, and
/// bottom-edge members plus the strut descent — kept as floors for the
/// members the align pass leaves at the line top.
fn line_advance(tallest: f32, bottom_edge: f32, extents: (f32, f32), strut: (f32, f32)) -> f32 {
    tallest
        .max(bottom_edge)
        .max(extents.0.max(strut.0) + extents.1.max(strut.1))
}

/// Line height of ONE shaped text run: the box's `line-height`, except that
/// under `normal` the run's own extents win when they are taller. A run's
/// metrics are the union of every face it used (`TextShaper::shape` folds
/// in the fallback faces), and Blink sizes a `normal` line box from the
/// used faces, not the primary alone (NGInlineBoxState::AccumulateUsedFonts):
/// "☕ coffee" at 16px system-ui is a 26px line in Chrome (emoji face 20 + 6),
/// not the primary face's 18. An explicit `line-height` ignores the used
/// faces, as in Chrome (the 24px control on the repro stays 24).
///
/// Layout (`layout_text*`) and paint (`render_text`) MUST both go through
/// here — the half-leading that seats the baseline is derived from it.
pub fn run_line_height(style: &ComputedStyle, font_size: f32, metrics: &TextMetrics) -> f32 {
    let base = resolve_line_height(style, font_size);
    if !matches!(style.line_height, rustkit_css::LineHeight::Normal) || metrics.ascent <= 0.0 {
        return base;
    }
    base.max(used_font_line_height(metrics))
}

/// Distance from a line's top to the baseline of a text run, as Blink seats it:
/// ascent and descent are whole pixels (SkScalarRoundToScalar) and the leading
/// above the text is FLOORED (`CalculateLeadingSpace`), the remainder going
/// below. A 16px run with ascent 15.47 / descent 3.38 on a 27.2px line sits at
/// floor((27.2 - 18) / 2) + 15 = 19, not 4.18 + 15.47 = 19.65: seated on the
/// fractional sum, every line whose top lands below .35 painted one row low.
/// The leading is SIGNED (see `half_leading`): a `line-height: 1` heading with
/// a taller content area seats its baseline above where a zero floor put it.
pub(crate) fn blink_baseline_offset(line_height: f32, ascent: f32, descent: f32) -> f32 {
    let (ascent, descent) = (ascent.round(), descent.round());
    half_leading(line_height, ascent, descent).floor() + ascent
}

/// Half-leading of a line: half of `line-height` minus the content area
/// (ascent + descent), SIGNED. CSS2 §10.8.1 puts no floor on it — when the
/// line-height is smaller than the content area the leading is negative and
/// the glyphs overflow the line box equally above and below, which is what
/// every `line-height: 1` heading and `line-height: 0.9` display line on a
/// real page relies on (a 40px system-ui heading has a 47px content area).
/// Until n57 six sites clamped this at zero, so such a line seated its
/// baseline a whole |half-leading| low (4px at 40px, 2px on a 14px emoji in
/// a 20px line — the chrome strip's url icon); Chrome floors it (Blink
/// `FontHeight::AddLeading`) but never clamps it.
pub fn half_leading(line_height: f32, ascent: f32, descent: f32) -> f32 {
    (line_height - (ascent + descent)) / 2.0
}

/// The metrics a run's baseline is SEATED on. Under `line-height: normal`
/// the run's united metrics (primary face + every fallback face it used,
/// see `TextShaper::shape`): Blink unites the used fonts into the line box
/// and the baseline sits at their max ascent ("☕ coffee" at 16px: 20 above).
/// Under an EXPLICIT line-height Blink skips that accumulation
/// (`NGInlineBoxState::AccumulateUsedFonts` runs only for `normal`) and
/// seats the run on the PRIMARY face alone: "🔒 secure" at 16px in a 20px
/// line has its baseline at top + 1 + 15 = 16 in Chrome, not top + 20.
/// Seating it on the emoji face put every icon-plus-label line 2–4px low.
///
/// ASCII text never reaches a fallback face, so its united metrics ARE the
/// primary's and no second probe is shaped.
fn seat_metrics(style: &ComputedStyle, font_size: f32, text: &str, united: &TextMetrics) -> (f32, f32) {
    if matches!(style.line_height, rustkit_css::LineHeight::Normal) || text.is_ascii() {
        return (united.ascent, united.descent);
    }
    let primary = measure_text_advanced(
        "x",
        &style.font_family,
        font_size,
        style.font_weight,
        style.font_style,
    );
    if primary.ascent > 0.0 {
        (primary.ascent, primary.descent)
    } else {
        (united.ascent, united.descent)
    }
}

/// Convert a specified size on a replaced element to a CONTENT size.
///
/// css-sizing-3 §3.1: under `box-sizing: border-box` a specified `width`,
/// `height`, `max-width` or `max-height` names the BORDER box, so the
/// element's own border and padding come out of it; under `content-box` (the
/// initial value) it names the content box already. `None` — an `auto` size —
/// stays `None`: the intrinsic size is a content size in both modes, and the
/// decoration adds OUTSIDE it. That asymmetry is the whole defect this
/// function exists for; a border-box image at its natural size is 102px wide
/// where a border-box image at `width: 102px` has a 100px content box.
///
/// A free function rather than a method so the arithmetic is testable without
/// a `LayoutBox`, and so that `layout_image` calling it is the only wiring a
/// mutation has to break.
pub fn replaced_content_size(
    specified: Option<f32>,
    decoration: f32,
    border_box_sizing: bool,
) -> Option<f32> {
    specified.map(|size| {
        if border_box_sizing {
            (size - decoration).max(0.0)
        } else {
            size
        }
    })
}

/// Cross a known CONTENT size to the other axis through a preferred aspect
/// ratio, honouring the box the ratio spans.
///
/// css-sizing-4 §4: `aspect-ratio` applies to the box named by `box-sizing`,
/// so under `border-box` the ratio spans the element's own decoration and the
/// derived axis has to give its decoration back. MEASURED against Chrome 148
/// on a 1px-bordered 100x100 image with `aspect-ratio: 16/9`:
///
/// ```text
/// box-sizing: border-box ; width: 160px  ->  border box 160.0000 x 90.0000
/// box-sizing: content-box; width: 160px  ->  border box 162.0000 x 92.0000
/// ```
///
/// If the ratio spanned the content box in both modes the border-box case
/// would build 90.875 tall, which is what makes this branch load-bearing
/// rather than cosmetic.
pub fn ratio_cross_content_size(
    known_content: f32,
    known_decoration: f32,
    derived_decoration: f32,
    ratio: f32,
    known_is_width: bool,
    border_box_sizing: bool,
) -> f32 {
    let known_ratio_box = if border_box_sizing {
        known_content + known_decoration
    } else {
        known_content
    };
    let derived_ratio_box = if known_is_width {
        known_ratio_box / ratio
    } else {
        known_ratio_box * ratio
    };
    if border_box_sizing {
        (derived_ratio_box - derived_decoration).max(0.0)
    } else {
        derived_ratio_box.max(0.0)
    }
}

/// Resolve a replaced element's specified sizes against a preferred aspect
/// ratio, returning CONTENT sizes.
///
/// css-sizing-4 §4/§5.1: a specified `aspect-ratio` REPLACES the element's
/// natural ratio. Until 2026-08-23 `style.aspect_ratio` was consulted only on
/// the block-height path, so it never reached a replaced element at all and
/// images-intrinsic test11 (`width: 160px; aspect-ratio: 16/9`) built 160x160
/// where Chrome builds 160x90.
///
/// The four cases, each MEASURED against Chrome 148 rather than derived
/// (100x100 natural image, `border: 1px solid red`, `aspect-ratio: 16/9`):
///
/// ```text
/// width and height both set   border-box   160x200   ratio ignored
/// width set, height auto      border-box   160x90    height from the ratio
/// height set, width auto      border-box   160x90    width from the ratio
/// both auto                   border-box   102x57.375
///                             content-box  102x58.25 natural width, then ratio
/// ```
///
/// A free function for the same reason as `replaced_content_size`: the case
/// analysis is the part that can be wrong, and `layout_image` calling it is
/// the only wiring a mutation has to break.
pub fn preferred_ratio_sizes(
    explicit_width: Option<f32>,
    explicit_height: Option<f32>,
    natural_width: Option<f32>,
    ratio: Option<f32>,
    horizontal_decoration: f32,
    vertical_decoration: f32,
    border_box_sizing: bool,
) -> (Option<f32>, Option<f32>) {
    let ratio = match ratio {
        Some(r) if r > 0.0 && r.is_finite() => r,
        _ => return (explicit_width, explicit_height),
    };
    match (explicit_width, explicit_height) {
        // Both specified: the ratio does not get a vote.
        (Some(_), Some(_)) => (explicit_width, explicit_height),
        (Some(w), None) => (
            Some(w),
            Some(ratio_cross_content_size(
                w,
                horizontal_decoration,
                vertical_decoration,
                ratio,
                true,
                border_box_sizing,
            )),
        ),
        (None, Some(h)) => (
            Some(ratio_cross_content_size(
                h,
                vertical_decoration,
                horizontal_decoration,
                ratio,
                false,
                border_box_sizing,
            )),
            Some(h),
        ),
        // Both auto: the natural width is the used width and the ratio names
        // the height. The natural HEIGHT is discarded — that is what "replaces
        // the natural ratio" means.
        (None, None) => match natural_width {
            Some(nw) if nw > 0.0 => (
                Some(nw),
                Some(ratio_cross_content_size(
                    nw,
                    horizontal_decoration,
                    vertical_decoration,
                    ratio,
                    true,
                    border_box_sizing,
                )),
            ),
            _ => (None, None),
        },
    }
}

/// CSS position property values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

/// CSS `float` / `clear` values live on `ComputedStyle`; re-exported so
/// existing `rustkit_layout::{Float, Clear}` paths keep working.
pub use rustkit_css::{Clear, Float};

/// Offset values for positioned elements.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PositionOffsets {
    pub top: Option<f32>,
    pub right: Option<f32>,
    pub bottom: Option<f32>,
    pub left: Option<f32>,
}

/// Float exclusion area.
#[derive(Debug, Clone, Copy)]
pub struct FloatExclusion {
    pub rect: Rect,
    pub float_type: Float,
}

/// INLINE-MID-LINE: the line a non-atomic inline starts on, handed down by
/// the block's inline loop (CSS2 §9.4.2: an inline box is split across line
/// boxes). `left` and `width` are the line box's absolute left edge and
/// width, `line_top` its absolute top, and `pen` how far along it the inline
/// starts. Lines after the first start at `left`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct InlineFlow {
    pub left: f32,
    pub width: f32,
    pub line_top: f32,
    pub pen: f32,
}

/// Float context for tracking float exclusions.
#[derive(Debug, Clone, Default)]
pub struct FloatContext {
    pub left_floats: Vec<FloatExclusion>,
    pub right_floats: Vec<FloatExclusion>,
}

impl FloatContext {
    /// Create a new empty float context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a left float.
    pub fn add_left(&mut self, rect: Rect) {
        self.left_floats.push(FloatExclusion {
            rect,
            float_type: Float::Left,
        });
    }

    /// Add a right float.
    pub fn add_right(&mut self, rect: Rect) {
        self.right_floats.push(FloatExclusion {
            rect,
            float_type: Float::Right,
        });
    }

    /// Get available width at a given y position.
    pub fn available_width(&self, y: f32, container_width: f32) -> (f32, f32) {
        let mut left_edge: f32 = 0.0;
        let mut right_edge: f32 = container_width;

        for float in &self.left_floats {
            if y >= float.rect.y && y < float.rect.bottom() {
                left_edge = left_edge.max(float.rect.right());
            }
        }

        for float in &self.right_floats {
            if y >= float.rect.y && y < float.rect.bottom() {
                right_edge = right_edge.min(float.rect.x);
            }
        }

        (left_edge, right_edge)
    }

    /// Clear floats up to a given y position.
    pub fn clear(&mut self, clear: Clear) -> f32 {
        let mut clear_y: f32 = 0.0;

        match clear {
            Clear::Left => {
                for float in &self.left_floats {
                    clear_y = clear_y.max(float.rect.bottom());
                }
            }
            Clear::Right => {
                for float in &self.right_floats {
                    clear_y = clear_y.max(float.rect.bottom());
                }
            }
            Clear::Both => {
                for float in &self.left_floats {
                    clear_y = clear_y.max(float.rect.bottom());
                }
                for float in &self.right_floats {
                    clear_y = clear_y.max(float.rect.bottom());
                }
            }
            Clear::None => {}
        }

        clear_y
    }

    /// Get the clear position for all floats (bottom of lowest float).
    pub fn clear_all(&self) -> f32 {
        let mut clear_y: f32 = 0.0;
        for float in &self.left_floats {
            clear_y = clear_y.max(float.rect.bottom());
        }
        for float in &self.right_floats {
            clear_y = clear_y.max(float.rect.bottom());
        }
        clear_y
    }

    /// Find the best y position for a new float of the given size.
    ///
    /// This finds the highest position where the float can fit without
    /// overlapping existing floats.
    pub fn find_float_position(
        &self,
        float_type: Float,
        width: f32,
        height: f32,
        start_y: f32,
        container_width: f32,
    ) -> (f32, f32) {
        match float_type {
            Float::Left => self.find_left_float_position(width, height, start_y, container_width),
            Float::Right => self.find_right_float_position(width, height, start_y, container_width),
            Float::None => (0.0, start_y),
        }
    }

    /// Find position for a left float.
    fn find_left_float_position(
        &self,
        width: f32,
        height: f32,
        start_y: f32,
        container_width: f32,
    ) -> (f32, f32) {
        let mut y = start_y;
        let mut iterations = 0;
        const MAX_ITERATIONS: usize = 1000; // Prevent infinite loops

        loop {
            if iterations >= MAX_ITERATIONS {
                break;
            }
            iterations += 1;

            let (left_edge, right_edge) = self.available_width(y, container_width);
            let available = right_edge - left_edge;

            if available >= width {
                // Check if this position works for the entire height of the float
                let mut fits = true;
                let mut check_y = y;
                while check_y < y + height {
                    let (l, r) = self.available_width(check_y, container_width);
                    if r - l < width {
                        fits = false;
                        // Move y past this obstruction
                        y = self.next_clear_y_after(check_y);
                        break;
                    }
                    check_y += 1.0; // Check in 1px increments
                }

                if fits {
                    return (left_edge, y);
                }
            } else {
                // Not enough space, move down
                y = self.next_clear_y_after(y);
            }

            // If we've moved past all floats, we're done
            if y >= self.clear_all() {
                let (left_edge, _) = self.available_width(y, container_width);
                return (left_edge, y);
            }
        }

        // Fallback: place at clear position
        let (left_edge, _) = self.available_width(self.clear_all(), container_width);
        (left_edge, self.clear_all())
    }

    /// Find position for a right float.
    fn find_right_float_position(
        &self,
        width: f32,
        height: f32,
        start_y: f32,
        container_width: f32,
    ) -> (f32, f32) {
        let mut y = start_y;
        let mut iterations = 0;
        const MAX_ITERATIONS: usize = 1000;

        loop {
            if iterations >= MAX_ITERATIONS {
                break;
            }
            iterations += 1;

            let (left_edge, right_edge) = self.available_width(y, container_width);
            let available = right_edge - left_edge;

            if available >= width {
                let mut fits = true;
                let mut check_y = y;
                while check_y < y + height {
                    let (l, r) = self.available_width(check_y, container_width);
                    if r - l < width {
                        fits = false;
                        y = self.next_clear_y_after(check_y);
                        break;
                    }
                    check_y += 1.0;
                }

                if fits {
                    return (right_edge - width, y);
                }
            } else {
                y = self.next_clear_y_after(y);
            }

            if y >= self.clear_all() {
                let (_, right_edge) = self.available_width(y, container_width);
                return (right_edge - width, y);
            }
        }

        let (_, right_edge) = self.available_width(self.clear_all(), container_width);
        (right_edge - width, self.clear_all())
    }

    /// Find the next y position where a float ends.
    fn next_clear_y_after(&self, y: f32) -> f32 {
        let mut next_y = f32::MAX;

        for float in &self.left_floats {
            if float.rect.bottom() > y {
                next_y = next_y.min(float.rect.bottom());
            }
        }

        for float in &self.right_floats {
            if float.rect.bottom() > y {
                next_y = next_y.min(float.rect.bottom());
            }
        }

        if next_y == f32::MAX {
            y
        } else {
            next_y
        }
    }

    /// Get the available rectangle at a given y position for content.
    ///
    /// Returns (x, width) of the available space.
    pub fn available_rect(&self, y: f32, height: f32, container_width: f32) -> (f32, f32) {
        let mut min_left: f32 = 0.0;
        let mut max_right: f32 = container_width;

        // Check the entire height range
        let mut check_y = y;
        while check_y < y + height {
            let (left, right) = self.available_width(check_y, container_width);
            min_left = min_left.max(left);
            max_right = max_right.min(right);
            check_y += 1.0;
        }

        (min_left, (max_right - min_left).max(0.0))
    }

    /// Check if there are any active floats at the given y position.
    pub fn has_floats_at(&self, y: f32) -> bool {
        for float in &self.left_floats {
            if y >= float.rect.y && y < float.rect.bottom() {
                return true;
            }
        }
        for float in &self.right_floats {
            if y >= float.rect.y && y < float.rect.bottom() {
                return true;
            }
        }
        false
    }

    /// Check if a float of the given size fits at the specified position.
    pub fn float_fits(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        container_width: f32,
    ) -> bool {
        // Check bounds
        if x < 0.0 || x + width > container_width {
            return false;
        }

        // Check against existing floats
        let float_rect = Rect {
            x,
            y,
            width,
            height,
        };

        for float in &self.left_floats {
            if rects_overlap(&float_rect, &float.rect) {
                return false;
            }
        }

        for float in &self.right_floats {
            if rects_overlap(&float_rect, &float.rect) {
                return false;
            }
        }

        true
    }

    /// Get all floats that overlap with the given y range.
    pub fn floats_in_range(&self, y_start: f32, y_end: f32) -> Vec<&FloatExclusion> {
        let mut result = Vec::new();

        for float in &self.left_floats {
            if float.rect.y < y_end && float.rect.bottom() > y_start {
                result.push(float);
            }
        }

        for float in &self.right_floats {
            if float.rect.y < y_end && float.rect.bottom() > y_start {
                result.push(float);
            }
        }

        result
    }

    /// Remove floats that are completely above the given y position.
    /// This can be used to clean up floats that are no longer relevant.
    pub fn remove_floats_above(&mut self, y: f32) {
        self.left_floats.retain(|f| f.rect.bottom() > y);
        self.right_floats.retain(|f| f.rect.bottom() > y);
    }

    /// Check if the context has any floats.
    pub fn is_empty(&self) -> bool {
        self.left_floats.is_empty() && self.right_floats.is_empty()
    }

    /// Get the total number of floats.
    pub fn float_count(&self) -> usize {
        self.left_floats.len() + self.right_floats.len()
    }

    /// The same floats with every rect moved by `(dx, dy)`: how a context
    /// changes coordinate space between a block and a descendant block
    /// that shares its formatting context.
    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        let mv = |v: &Vec<FloatExclusion>| {
            v.iter()
                .map(|f| FloatExclusion {
                    rect: Rect::new(f.rect.x + dx, f.rect.y + dy, f.rect.width, f.rect.height),
                    float_type: f.float_type,
                })
                .collect()
        };
        Self {
            left_floats: mv(&self.left_floats),
            right_floats: mv(&self.right_floats),
        }
    }

    /// CSS 2.1 §9.5: the band `(left, width)` a line box of height `height`
    /// whose top is at `y` gets beside these floats, in the coordinates of
    /// a container `container_width` wide. The whole container when there
    /// are no floats.
    pub fn line_band(&self, y: f32, height: f32, container_width: f32) -> (f32, f32) {
        if self.is_empty() || y >= self.clear_all() {
            return (0.0, container_width);
        }
        self.available_rect(y, height.max(1.0), container_width)
    }
}

/// Check if two rectangles overlap.
fn rects_overlap(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
}

/// CSS 2.1 §10.3.7: with `width: auto`, does an out-of-flow box shrink to fit?
///
/// **Precondition: the caller has already established `width` computes to
/// `auto`.** The width test is the caller's `match` arm and is deliberately
/// not restated here, so this predicate has no branch its call site makes
/// unreachable.
///
/// The rule reads as six sub-cases in the spec, but on the auto-width side it
/// collapses to one question: are BOTH `left` and `right` specified? If they
/// are, the equation is solved for width and the box stretches between them
/// (`inset: 0` overlays). In every other combination — both auto, or exactly
/// one of them given — width is shrink-to-fit and the remaining offset is
/// solved afterwards.
///
/// In-flow block boxes are untouched: `width: auto` there fills the
/// containing block (§10.3.3), which is a different rule with the same
/// keyword.
pub(crate) fn auto_width_shrinks_to_fit(position: Position, offsets: &PositionOffsets) -> bool {
    matches!(position, Position::Absolute | Position::Fixed)
        && !(offsets.left.is_some() && offsets.right.is_some())
}

/// CSS 2.1 §10.3.5 shrink-to-fit: `min(max(preferred minimum, available),
/// preferred)`, in CONTENT-box px.
///
/// `available` is the space left for content after the box's own margins,
/// borders and padding — i.e. exactly what the `width: auto` fill path would
/// have used. The intrinsic estimators answer border-box widths, so the same
/// padding+border they added is subtracted back off; taking it from
/// `horizontal_padding_border` rather than from the caller's separately
/// resolved values keeps the two halves of that subtraction from drifting
/// apart on a relative unit.
pub(crate) fn shrink_to_fit_content_width(layout_box: &LayoutBox, available: f32) -> f32 {
    let padding_border = crate::grid::horizontal_padding_border(&layout_box.style);
    // No `.max(0.0)` on the floor, deliberately: `available` is non-negative
    // at every call site, so `.max(available)` already dominates a negative
    // preferred minimum and a clamp here could never change an answer. It was
    // written, measured to survive its own mutation probe, and removed —
    // a guard nothing can hold is decoration.
    let preferred_minimum = crate::grid::own_min_content_width(layout_box) - padding_border;
    // The clamp on the CEILING is load-bearing and is not the same case:
    // `own_max_content_width` answers 0 without adding padding+border back for
    // a `display: none` box, and `.min(preferred)` would then hand back that
    // negative number as the used width.
    let preferred = (crate::grid::own_max_content_width(layout_box) - padding_border).max(0.0);
    preferred_minimum.max(available).min(preferred)
}

/// Margin collapse context.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarginCollapseContext {
    /// Pending positive margin.
    pub positive_margin: f32,
    /// Pending negative margin.
    pub negative_margin: f32,
    /// The boxes laid out against this context are formatting roots (flex /
    /// grid items, the root element): their own margins never collapse
    /// through them with their children's (CSS 2.1 §8.3.1, css-flexbox-1
    /// §4). The container that owns the context sets this.
    pub children_are_formatting_roots: bool,
    /// The owner already adjoined its first in-flow block child's top-margin
    /// chain into ITS OWN context (parent/first-child through-collapse). The
    /// first in-flow block child takes this flag and contributes no top
    /// margin of its own — that margin sits above the parent's border box.
    pub first_child_top_adjoined: bool,
    /// The owner's bottom edge is open (no border/padding-bottom, auto
    /// height, no BFC): the last in-flow child's bottom margin stays pending
    /// in the context on return so the owner can adjoin it to its own bottom
    /// margin, instead of being materialized into the content height.
    pub last_child_collapses_through: bool,
    /// The box just laid out against this context has no height and nothing
    /// between its margins, so they stay pending here with the ones before it
    /// and the flow does not advance past it (CSS 2.1 §8.3.1).
    pub child_collapsed_through: bool,
}

impl MarginCollapseContext {
    /// Create a new margin collapse context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adjoin another context's pending margins into this one (positive and
    /// negative parts kept separate, as §8.3.1's max-positive + min-negative
    /// rule requires).
    pub fn absorb(&mut self, other: &MarginCollapseContext) {
        self.add_margin(other.positive_margin);
        self.add_margin(other.negative_margin);
    }

    /// Add a margin to the collapse context.
    pub fn add_margin(&mut self, margin: f32) {
        if margin >= 0.0 {
            self.positive_margin = self.positive_margin.max(margin);
        } else {
            self.negative_margin = self.negative_margin.min(margin);
        }
    }

    /// Resolve the collapsed margin.
    pub fn resolve(&self) -> f32 {
        self.positive_margin + self.negative_margin
    }

    /// Reset the context.
    pub fn reset(&mut self) {
        self.positive_margin = 0.0;
        self.negative_margin = 0.0;
    }
}

/// A 2D rectangle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn zero() -> Self {
        Self::default()
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

/// Edge sizes (margin, padding, border).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EdgeSizes {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl EdgeSizes {
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

/// Box dimensions including content, padding, border, and margin.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dimensions {
    /// Content area.
    pub content: Rect,
    /// Padding.
    pub padding: EdgeSizes,
    /// Border.
    pub border: EdgeSizes,
    /// Margin.
    pub margin: EdgeSizes,
    /// CH2.E7: the space a classic (styled) scrollbar takes, between the
    /// padding and the border: `right` for the vertical bar, `bottom` for
    /// the horizontal one (`left`/`top` stay 0 until RTL bars). It is not
    /// border: `getComputedStyle().borderRightWidth`, `clientLeft` and the
    /// border painter read `border` alone, and `clientWidth` (the padding
    /// box) excludes it, as in Chrome. The border box includes it.
    pub scrollbar: EdgeSizes,
}

impl Dimensions {
    /// The border plus the scrollbar gutter on each side: what lies
    /// between the padding box and the border box. Layout sums that size
    /// a box from its border box read this, not `border`.
    pub fn border_with_gutter(&self) -> EdgeSizes {
        EdgeSizes {
            top: self.border.top + self.scrollbar.top,
            right: self.border.right + self.scrollbar.right,
            bottom: self.border.bottom + self.scrollbar.bottom,
            left: self.border.left + self.scrollbar.left,
        }
    }

    /// Get the padding box (content + padding).
    pub fn padding_box(&self) -> Rect {
        Rect {
            x: self.content.x - self.padding.left,
            y: self.content.y - self.padding.top,
            width: self.content.width + self.padding.horizontal(),
            height: self.content.height + self.padding.vertical(),
        }
    }

    /// Get the border box (content + padding + border).
    pub fn border_box(&self) -> Rect {
        let pb = self.padding_box();
        let frame = self.border_with_gutter();
        Rect {
            x: pb.x - frame.left,
            y: pb.y - frame.top,
            width: pb.width + frame.horizontal(),
            height: pb.height + frame.vertical(),
        }
    }

    /// Get the margin box (content + padding + border + margin).
    pub fn margin_box(&self) -> Rect {
        let bb = self.border_box();
        Rect {
            x: bb.x - self.margin.left,
            y: bb.y - self.margin.top,
            width: bb.width + self.margin.horizontal(),
            height: bb.height + self.margin.vertical(),
        }
    }
}

/// Type of layout box.
#[derive(Debug, Clone, PartialEq)]
pub enum BoxType {
    /// Block-level box.
    Block,
    /// Inline-level box.
    Inline,
    /// Anonymous block (for grouping inline content).
    AnonymousBlock,
    /// Text run.
    Text(String),
    /// Replaced element (image).
    /// Contains: (url, natural_width, natural_height)
    Image {
        url: String,
        natural_width: f32,
        natural_height: f32,
    },
    /// Form control (input, button, textarea, select).
    FormControl(FormControlType),
    /// A forced line break (`<br>`, CSS 2.1 §9.4.2): closes the current
    /// line box in its parent's inline flow, occupies no space, paints
    /// nothing. Before this variant existed `<br>` was an empty inline that
    /// the tree builder filtered out, so "a<br>b" rendered on one line on
    /// every page.
    LineBreak,
}

/// Which sides a float has been placed on so far in a formatting context
/// (`collapses_through`): a `clear` can only take clearance from a float on
/// a side it clears.
/// What one walk decided about whether boxes collapse through (`LayoutBox::collapses_through_in`): by
/// box address and the floats before it. Lives for one walk over a tree it does not change.
type CollapseMemo = HashMap<(usize, FloatSides), bool>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
struct FloatSides {
    left: bool,
    right: bool,
}

impl FloatSides {
    fn of_context(floats: Option<&FloatContext>) -> Self {
        floats.map_or(Self::default(), |f| Self {
            left: !f.left_floats.is_empty(),
            right: !f.right_floats.is_empty(),
        })
    }

    fn add(&mut self, float: Float) {
        match float {
            Float::Left => self.left = true,
            Float::Right => self.right = true,
            Float::None => {}
        }
    }

    /// Whether `clear` may move a box past one of these floats.
    fn cleared_by(self, clear: rustkit_css::Clear) -> bool {
        match clear {
            rustkit_css::Clear::None => false,
            rustkit_css::Clear::Left => self.left,
            rustkit_css::Clear::Right => self.right,
            rustkit_css::Clear::Both => self.left || self.right,
        }
    }
}

/// Type of form control for layout/rendering.
#[derive(Debug, Clone, PartialEq)]
pub enum FormControlType {
    /// Text input field.
    TextInput {
        value: String,
        placeholder: String,
        input_type: String, // "text", "password", "email", etc.
        /// The `size` attribute: how many characters wide the field is
        /// built (HTML §4.10.5.3.2); 20 when absent or not a positive
        /// number.
        size: u32,
    },
    /// Multi-line text area.
    TextArea {
        value: String,
        placeholder: String,
        rows: u32,
        cols: u32,
    },
    /// Button element.
    Button {
        label: String,
        button_type: String, // "submit", "button", "reset"
    },
    /// Checkbox input.
    Checkbox { checked: bool },
    /// Radio button input.
    Radio { checked: bool, name: String },
    /// Select dropdown (placeholder for future).
    Select {
        options: Vec<String>,
        selected_index: Option<usize>,
        /// The `size` attribute (visible rows); 0 when unspecified.
        /// size > 1 (or `multiple`) renders as an inline listbox, not a
        /// dropdown — Chrome CfT-148 builds 16px per visible row + 2px.
        size: u32,
        /// Every selected option, ascending. A list box paints each one:
        /// `multiple` can carry several, and a list box whose options have
        /// no `selected` carries none (HTML §4.10.7 — only a drop-down
        /// falls back to its first option).
        selected: Vec<usize>,
    },
}

/// What a `DisplayCommand::TextInput` is, beyond a line of text in a frame.
/// The control's type used to stop at layout: every text-like control
/// reached paint as the same command, so a password painted its value and a
/// `<select>` painted as an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextControlKind {
    /// `<input>` of a text-like type.
    #[default]
    Text,
    /// `<input type=password>`. `value` holds one bullet per character;
    /// the characters themselves never enter the display list.
    Password,
    /// `<textarea>`.
    TextArea,
    /// A drop-down `<select>`: `value` is the selected option's label and
    /// the painter adds the arrow.
    MenuList,
}

/// The glyph a password field paints for each character of its value
/// (Chrome's `-webkit-text-security: disc`).
pub const PASSWORD_MASK: char = '\u{2022}';

/// Height of one option row in a list box at `font_size` (Chrome CfT-148:
/// 16px at the 13.333px UA control font).
fn list_box_row_height(font_size: f32) -> f32 {
    16.0 * font_size / (40.0 / 3.0)
}

/// Stacking context for z-index ordering.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StackingContext {
    /// Z-index value (0 for auto).
    pub z_index: i32,
    /// Whether this creates a new stacking context.
    pub creates_context: bool,
    /// Positioned children in this stacking context.
    pub positioned_children: Vec<usize>,
}

/// Where some characters of a text run came from: the DOM text node
/// `node`, whose white-space-collapsed text (see [`collapse_map`]) supplies
/// `len` characters from its character `skip` on, at the run's character
/// `at`. Runs join adjacent text nodes and strip collapsed spaces at their
/// edges, so a run can have several sources and a source can start part
/// way into its node's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSource {
    pub node: usize,
    pub at: usize,
    pub skip: usize,
    pub len: usize,
    /// Whether the node's white space collapses (it does not under the pre
    /// family): the same rule the run was built with.
    pub collapsible: bool,
}

/// For each character of a DOM text node, the index of the character it
/// becomes in the white-space-collapsed text (css-text §4.1, as the
/// engine's box builder collapses it: document white space runs become one
/// space, at the index of that space), plus one final entry for the end of
/// the text. Under `collapsible == false` the map is the identity.
pub fn collapse_map(text: &str, collapsible: bool) -> Vec<usize> {
    let mut map = Vec::with_capacity(text.len() + 1);
    if !collapsible {
        let n = text.chars().count();
        map.extend(0..=n);
        return map;
    }
    let mut out = 0usize;
    let mut in_ws = false;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
            if !in_ws {
                in_ws = true;
            }
            map.push(out);
        } else {
            if in_ws {
                out += 1;
                in_ws = false;
            }
            map.push(out);
            out += 1;
        }
    }
    if in_ws {
        out += 1;
    }
    map.push(out);
    map
}

/// The selection colour Chrome paints behind selected text and behind the
/// selected part of a text control's value (macOS light appearance).
pub const SELECTION_COLOR: Color = Color { r: 180, g: 215, b: 255, a: 1.0 };

/// One line of a wrapped text box.
///
/// Populated by `layout_text` when a `BoxType::Text` box wraps onto multiple
/// lines; `None`/absent means the box is a single run (the pre-wrap layout
/// model) and renders exactly as before.
#[derive(Debug, Clone)]
pub struct TextLine {
    /// The line's text content (whitespace at the break point removed).
    pub text: String,
    /// Measured width of this line in px.
    pub width: f32,
    /// X offset from the box's content origin (per-line text-align).
    pub x_offset: f32,
    /// `text-align: justify` (css-text-3 §7.3): extra advance added to each
    /// word separator on this line so the line fills the container. 0 on
    /// every line that is not justified — the last line of a run (the block's
    /// last line, or a line that continues into a sibling) keeps its natural
    /// spacing, as does a line with no justification opportunity.
    pub justify_space: f32,
}

impl TextLine {
    /// Justification opportunities on this line: the word separators
    /// css-text-3 §7.3 lists that this engine can expand (U+0020 and
    /// U+00A0 — both shape as one glyph with its own advance).
    pub fn justification_opportunities(text: &str) -> usize {
        text.chars().filter(|c| Self::is_word_separator(*c)).count()
    }

    /// Whether `c` is a word separator that justification expands.
    pub fn is_word_separator(c: char) -> bool {
        matches!(c, ' ' | '\u{a0}')
    }

    /// The width a justified line's INK spans before expansion: the
    /// trimmed text shaped by the same advance path paint uses
    /// (`shape_line_advances`, letter/word-spacing applied). `TextLine::width`
    /// is not that number — the wrap keeps the collapsible space at the
    /// break point in both `text` and `width` (Georgia 17.6px: 4.4px), and
    /// slack measured against it left every justified line 4px short of the
    /// container. `None` when the shaper cannot give per-char advances
    /// (ligature clusters): paint cannot expand such a line either.
    pub fn natural_ink_width(
        text: &str,
        style: &rustkit_css::ComputedStyle,
        font_size: f32,
    ) -> Option<f32> {
        let trimmed = text.trim_end();
        if trimmed.is_empty() {
            return None;
        }
        shape_line_advances(trimmed, style, font_size).map(|adv| adv.iter().sum())
    }

    /// The page-space rect of visual line `index` of a wrapped text box.
    ///
    /// ONE definition of where a line fragment sits, so paint and the layout
    /// export cannot drift apart about it. `render_text` seats its per-line
    /// commands at `x + l.x_offset` and `content_y + i * line_height`; this is
    /// that rule, and `render_text` calls it rather than restating it.
    ///
    /// `justify_space` is folded into the width the way paint folds it: a
    /// justified line's ink reaches past `TextLine::width` by one expansion
    /// per word separator, and a rect that ignored it would be short of the
    /// glyphs it is supposed to bound.
    pub fn fragment_rect(
        &self,
        index: usize,
        content_x: f32,
        content_y: f32,
        line_height: f32,
        pitch: f32,
    ) -> Rect {
        let expansion =
            self.justify_space * Self::justification_opportunities(self.text.trim_end()) as f32;
        Rect {
            x: content_x + self.x_offset,
            y: content_y + index as f32 * pitch,
            width: self.width + expansion,
            height: line_height,
        }
    }
}

/// Identity of the DOM element a layout box was generated from.
///
/// This exists so the geometry oracle can JOIN RustKit's exported layout tree
/// against Chrome's `layout-rects.json`, which is keyed by selector. Positional
/// matching is not an option: the two trees do not agree box-for-box (Chrome
/// skips zero-size and non-rendered elements; RustKit synthesizes anonymous
/// boxes), so pairing by index produces a confident WRONG answer rather than a
/// missing one.
///
/// `LayoutBox::identity` is `Option` on purpose and the `Option` is load-bearing:
/// anonymous boxes and text boxes have NO originating element, so they carry
/// `None` and must be EXCLUDED from comparison. Giving them a synthesized
/// identity would silently pair them with real Chrome elements and report
/// geometry failures that do not exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementIdentity {
    /// Document-order index of the originating element, assigned during layout
    /// tree construction. Stable within a single build; not stable across
    /// builds of different documents.
    pub element_id: usize,
    /// Lowercased tag name, e.g. `div`.
    pub tag: String,
    /// Chrome-compatible selector, the join key against `layout-rects.json`.
    /// Produced by mirroring `getSelector()` from the baseline capture script.
    pub selector: String,
}

/// One side of an inline seam: the edge character of a text run and the
/// font it is shaped in (`LayoutBox::seam_edge`).
#[derive(Debug, Clone)]
struct SeamEdge {
    ch: char,
    family: String,
    size: f32,
    weight: rustkit_css::FontWeight,
    style: rustkit_css::FontStyle,
    stretch: rustkit_css::FontStretch,
}

impl SeamEdge {
    fn new(ch: char, s: &ComputedStyle) -> Self {
        Self {
            ch,
            family: s.font_family.clone(),
            size: match s.font_size {
                Length::Px(px) => px,
                _ => 16.0,
            },
            weight: s.font_weight,
            style: s.font_style,
            stretch: s.font_stretch,
        }
    }

    fn same_font(&self, other: &SeamEdge) -> bool {
        self.family == other.family
            && self.size == other.size
            && self.weight == other.weight
            && self.style == other.style
            && self.stretch == other.stretch
    }
}

/// A length that resolves to zero whatever its base (`auto` margins on a
/// non-replaced inline are zero too).
fn is_zero_length(l: &Length) -> bool {
    match l {
        Length::Zero | Length::Auto => true,
        Length::Px(v) | Length::Em(v) | Length::Rem(v) | Length::Percent(v) => *v == 0.0,
        _ => false,
    }
}

/// Layout snapshots share the large computed style until a pass actually
/// changes it. The saved pre-layout tree must never observe those writes.
#[derive(Clone, PartialEq)]
pub struct LayoutStyle(std::sync::Arc<ComputedStyle>);

impl From<ComputedStyle> for LayoutStyle {
    fn from(style: ComputedStyle) -> Self {
        Self(std::sync::Arc::new(style))
    }
}

impl From<Box<ComputedStyle>> for LayoutStyle {
    fn from(style: Box<ComputedStyle>) -> Self {
        Self(style.into())
    }
}

impl std::ops::Deref for LayoutStyle {
    type Target = ComputedStyle;

    fn deref(&self) -> &ComputedStyle {
        &self.0
    }
}

impl std::ops::DerefMut for LayoutStyle {
    fn deref_mut(&mut self) -> &mut ComputedStyle {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

impl std::fmt::Debug for LayoutStyle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

/// A layout box in the layout tree.
#[derive(Debug, Clone)]
pub struct LayoutBox {
    /// Box type.
    pub box_type: BoxType,
    /// Computed dimensions.
    pub dimensions: Dimensions,
    /// Shared across snapshots, copied on the first write.
    pub style: LayoutStyle,
    /// Child boxes.
    pub children: Vec<LayoutBox>,
    /// CSS position property.
    pub position: Position,
    /// Position offsets (top, right, bottom, left).
    pub offsets: PositionOffsets,
    /// Float property.
    pub float: Float,
    /// Clear property.
    pub clear: Clear,
    /// Z-index for stacking.
    pub z_index: i32,
    /// Whether this box creates a stacking context.
    pub stacking_context: Option<StackingContext>,
    /// Reference to containing block (for positioned elements).
    #[allow(dead_code)]
    pub containing_block_index: Option<usize>,
    /// Viewport dimensions for resolving vh/vw units.
    pub viewport: (f32, f32),
    /// Sticky positioning state (for position: sticky elements).
    pub sticky_state: Option<StickyState>,
    /// Optional element ID for intrinsic sizing cache.
    /// When set, enables caching of min-content/max-content calculations.
    pub element_id: Option<usize>,
    /// Identity of the originating DOM element, or `None` for anonymous and
    /// text boxes (which have no element and are excluded from oracle joins).
    /// Kept in lockstep with `element_id`; see `ElementIdentity`.
    /// Tree snapshots share the selector path and tag until a rename or renumber.
    pub identity: Option<std::sync::Arc<ElementIdentity>>,
    /// Resolved `href` when this box came from an `<a href>`. Hit testing
    /// reports the nearest such ancestor so a click on a link's text (or on
    /// an image inside it) navigates, without the hit path needing DOM
    /// access.
    pub link_href: Option<String>,
    /// Caret offset when this box is the FOCUSED text control, else `None`.
    /// Set by the engine at layout-build time from live edit state; the
    /// painter uses it to draw the caret and the focus ring. This was
    /// previously impossible ("focus tracking requires DOM node ID in
    /// LayoutBox") and is unblocked by `node_id` below.
    pub focused_caret: Option<usize>,
    /// The selected characters `[start, end)` of the FOCUSED text control's
    /// value, when its selection is not collapsed. Set with `focused_caret`;
    /// the painter fills them with the selection colour behind the text.
    pub focused_selection: Option<(usize, usize)>,
    /// For a text run: which DOM text nodes its characters came from (see
    /// [`TextSource`]). Empty for every other box. Mouse selection maps a
    /// point in the run back to a node and offset through it, and painting
    /// maps a document selection forward onto the run's characters.
    pub text_sources: Vec<TextSource>,
    /// Raw `NodeId` of the originating DOM node, when there is one.
    ///
    /// Carried as a plain `usize` so `rustkit-layout` keeps no dependency on
    /// `rustkit-dom`; the engine converts back at the boundary. This is the
    /// long-standing "requires node_id tracking in LayoutBox" TODO that
    /// blocked click-to-focus and keyboard dispatch — without it a hit test
    /// can locate a box but not the element it came from.
    pub node_id: Option<usize>,
    /// Wrapped lines for text boxes (`None` = single-run text, no wrap).
    pub text_lines: Option<Vec<TextLine>>,
    /// FLOW offset of visual line 0 when this text box was laid out
    /// MID-LINE by `layout_text_in_flow` (phase-5 split): line 0 starts at
    /// the inline cursor, not the container origin. `None` = block-path
    /// text (lone run or pure wrap). IFC Slice B2 uses this to tell "align
    /// every visual line" apart from "this line record owns only the LAST
    /// visual line" — a mid-line first fragment must never be re-aligned
    /// as if it owned its whole line.
    pub text_flow_first_offset: Option<f32>,
    /// INLINE-MID-LINE: set by a block's inline loop just before it lays out
    /// a non-atomic inline, so the inline's text can start at the current
    /// pen position and wrap at the line box's width (`layout_inline`).
    /// Taken (cleared) by the layout that reads it.
    pub(crate) inline_flow: Option<InlineFlow>,
    /// INLINE-MID-LINE: what an inline laid out with `inline_flow` left
    /// behind when its content wrapped: `(line boxes it spans, absolute x
    /// where its last line ends, the last wrapped run's line height)`.
    /// `None` when it stayed on one line (or was not laid out in flow).
    pub(crate) inline_flow_end: Option<(usize, f32, f32)>,
    /// Set by the parent before it lays this box out: the parent's height
    /// depends on its content, so a percentage `height` here computes to
    /// `auto` (CSS 2.1 §10.5) instead of taking the viewport fallback. Only
    /// an auto-height out-of-flow parent (and the auto-height in-flow chain
    /// under it) sets it today; see `mark_percent_height_bases`.
    pub(crate) percent_height_is_auto: bool,
    /// LAY1: the content width and the percentage base this box's in-flow
    /// children were last laid out against on the block path (`None`: no
    /// base, or not known). A re-anchor that finds the same used width AND
    /// height leaves them as they are; one that stretches the box wider at
    /// the same height lays them out again (#1043 R1, review 5860844422).
    pub(crate) children_laid_at: Option<(f32, f32)>,
    /// LAY1: an absolutely positioned box whose parent is its containing
    /// block and knows its own height: that padding box, set by the parent
    /// before the flow pass lays the box out, so the box's children are
    /// laid out against its used height at once instead of again at the
    /// re-anchor (nested `inset: 0` layers would cost 2.5x per level).
    pub(crate) abspos_cb_hint: Option<Rect>,
    /// Set on the engine's layout root, an anonymous stand-in for `<html>`
    /// whose own style is the default (html's computed style only feeds
    /// inheritance): html's specified `height`. The root's children resolve
    /// percentage heights against it, taken against the initial containing
    /// block (the viewport), so `html, body { height: 100% }` keeps body at
    /// the viewport's height while an `auto` html makes body's `100%` auto.
    pub root_element_height: Option<Length>,
    /// `colspan` / `rowspan` of a table cell (and `span` of a column or
    /// column group), from the HTML attributes. 1×1 for every other box.
    pub table_span: table::TableSpan,
    /// On a table box: the caption height table.rs moved the border box
    /// down by, and the top margin it wrote, so a pass that re-lays out the
    /// contents without recomputing the box (flex relayout) does not shift
    /// it twice.
    pub(crate) table_caption_shift: Option<(f32, f32)>,
    /// CSS 2.1 §9.5: the floats of the block formatting context this box's
    /// content shares with its parent, in PAGE coordinates. Set by the
    /// parent's child loop before it lays out an in-flow block that does
    /// not establish a formatting context (`None` for every other box);
    /// this box's own child loop takes them so its line boxes are shortened
    /// beside them, and hands back the context — its own descendant floats
    /// added — for the parent to carry on to the following siblings.
    pub(crate) context_floats: Option<FloatContext>,
    /// Recorded results of this box's child layout for the current root layout (LAT21,
    /// `layout_memo`). Never an input to layout.
    pub(crate) layout_memo: Option<Box<layout_memo::BoxMemo>>,
    /// How far this box's content is scrolled (`scrollLeft`, `scrollTop`),
    /// when it is an element scroller. Set through a shared tree by the
    /// engine, from its per-view table, when script scrolls. Layout never
    /// reads it: the boxes under a scroller stay where layout put them, and
    /// the painter, the hit test and the geometry snapshot apply the offset.
    pub element_scroll: std::cell::Cell<(f32, f32)>,
    /// `position: sticky`: where the rule puts this box (`stamp_sticky`).
    /// Like `element_scroll`, layout never reads it: the box stays where the
    /// flow put it, and the painter, hit test and snapshot apply the shift.
    pub sticky_rule: std::cell::Cell<Option<rustkit_css::StickyRule>>,
    /// What `sticky_rule` gives at the current scroll (`stamp_sticky_shifts`).
    pub sticky_shift: std::cell::Cell<(f32, f32)>,
    /// On the root box: the path to each sticky box, outermost first.
    pub sticky_paths: std::cell::RefCell<Vec<Vec<usize>>>,
    /// CH2.E7: whether the overflow pass found this `overflow: auto`
    /// scroller overflowing (vertically, horizontally), so its styled
    /// scrollbar takes space (`scroll::LayoutBox::scrollbar_reserve`).
    pub scrollbar_overflows: std::cell::Cell<(bool, bool)>,
    /// Whether the pointer is over this scroller's thumb
    /// (`::-webkit-scrollbar-thumb:hover`). Set by the engine.
    pub scrollbar_thumb_hovered: std::cell::Cell<bool>,
    /// The engine's animation key of the `::before`/`::after` this box (or
    /// the text run under it) was generated for, `None` for every other
    /// box. A pseudo-element has no node of its own (`node_id` is `None`),
    /// so a paint-only animation frame finds its boxes by this.
    pub pseudo_animation_key: Option<usize>,
    /// The box is a flex or grid item: it establishes an independent
    /// formatting context whatever its own style says (css-flexbox-1 §3,
    /// css-grid-1 §6), so its auto height encloses its floats. Set by the
    /// flex and grid containers on their in-flow children.
    pub formatting_root: bool,
    /// SET2: the step between the lines of a WRAPPED text run when it is
    /// larger than the run's own line-height: every line box is the union of
    /// the block's strut and the run's box on the baseline (CSS2 §10.8), so a
    /// 12.8px `line-height: 1.5` run (19.2) in a 16px system-ui block steps
    /// 20.19 per line (Chrome for Testing 148). `None` steps by the run's
    /// line-height. Set by the block that places the run; the run's content
    /// height is then `line_height + (lines - 1) * pitch`.
    pub text_line_pitch: Option<f32>,
    /// Whether anything under this box can be hit outside its border box,
    /// as `mark_hit_overflow` found it for this layout: 0 not known (the
    /// hit test looks), 1 nothing (the hit test stops here), 2 something.
    pub hit_overflow: HitOverflowMark,
    /// This box's paint order (`LayoutBox::stack_entries`) as the hit test last read it, for this
    /// layout: every pointer move is a hit test. Emptied by `mark_hit_overflow`, which runs after the
    /// boxes change, before the next hit test.
    pub stack_order: StackOrderCache,
    /// On a layout's root: the generation its kept paint orders were made in (`forget_hit_overflow` starts
    /// a new one). 0 until first asked.
    pub stack_gen: StackGen,
}

thread_local! {
    /// How many `position: fixed` boxes this thread's layouts have placed.
    /// A root layout reads it before and after: a tree that placed none
    /// has none to re-anchor, and skips that walk (`reanchor_fixed_boxes`).
    static FIXED_BOXES_PLACED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `LayoutBox::hit_overflow`. A note the hit test keeps beside the layout,
/// not part of it: two trees that lay out the same are the same tree
/// whether or not a point was ever asked of them, so it prints as nothing.
#[derive(Default)]
pub struct HitOverflowMark(std::cell::Cell<u8>);

/// A box's kept paint order (`LayoutBox::stack_order`), with the generation of its layout's root it was
/// made in (`StackGen`). A copy starts empty, as `HitOverflowMark` does. Printed as `_`, as
/// `HitOverflowMark` is: a layout's dump does not depend on whether a hit test or a paint ran.
#[derive(Default)]
pub struct StackOrderCache(std::cell::RefCell<Option<(u64, std::sync::Arc<StackOrder>)>>);

/// A layout root's generation for kept paint orders (`LayoutBox::stack_gen`). Generations are unique in
/// the process, so an order kept under another tree's or an older generation is never taken. A copy
/// starts at 0 (a new generation when first asked).
#[derive(Default)]
pub struct StackGen(std::cell::Cell<u64>);

impl Clone for StackGen {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for StackGen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

static NEXT_STACK_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

std::thread_local! {
    /// The generation of the layout the hit test running on this thread reads (`HitGen`); 0 outside one.
    static HIT_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// While held, the hit test on this thread reads and keeps paint orders of generation `.0`.
struct HitGen(u64);

impl HitGen {
    fn enter(generation: u64) -> Self {
        HitGen(HIT_GEN.with(|g| g.replace(generation)))
    }
}

impl Drop for HitGen {
    fn drop(&mut self) {
        let previous = self.0;
        HIT_GEN.with(|g| g.set(previous));
    }
}

impl std::fmt::Debug for StackOrderCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

impl Clone for StackOrderCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// A copy starts with no mark: the engine copies a laid-out tree to move
/// boxes on it (an animation frame answered to a forced read), and a mark
/// made before the move would stop the hit test at a box something now
/// reaches out of.
impl Clone for HitOverflowMark {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl HitOverflowMark {
    fn get(&self) -> u8 {
        self.0.get()
    }

    fn set(&self, mark: u8) {
        self.0.set(mark);
    }
}

impl std::fmt::Debug for HitOverflowMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

/// What a box and the boxes under it reach, for `mark_hit_overflow`: one
/// rectangle each for the boxes its ancestors' clips apply to, the absolute
/// boxes still looking for their containing block, and the fixed ones.
struct HitReach {
    flow: Option<Rect>,
    absolute: Option<Rect>,
    fixed: Option<Rect>,
    /// Something here moves without a layout (a transform, a sticky box):
    /// where it reaches is not known from the layout alone.
    moves: bool,
}

fn union_reach(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            Some(Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y))
        }
        (a, b) => a.or(b),
    }
}

/// The scrollport each kind of box under a box answers to: an absolute box
/// is in the scrolling box of its containing block, and a fixed box in none,
/// unless a transform holds it.
#[derive(Clone, Copy)]
struct StickyPorts {
    flow: StickyScrollport,
    absolute: StickyScrollport,
    fixed: StickyScrollport,
}

#[derive(Clone, Copy)]
struct StickyScrollport {
    port: rustkit_css::StickyPort,
    rect: Rect,
}

/// The result of an inline box's last-line baseline search.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LineBaseline {
    /// A baseline at this absolute y.
    At(f32),
    /// The search reached a block-flow scroll container: the box has no
    /// line baseline and stops looking in earlier content.
    Stop,
    /// Nothing in this subtree carries a baseline.
    None,
}

impl LayoutBox {
    /// Create a new layout box.
    pub fn new(box_type: BoxType, style: impl Into<LayoutStyle>) -> Self {
        Self {
            box_type,
            dimensions: Dimensions::default(),
            style: style.into(),
            children: Vec::new(),
            position: Position::Static,
            offsets: PositionOffsets::default(),
            float: Float::None,
            clear: Clear::None,
            z_index: 0,
            stacking_context: None,
            containing_block_index: None,
            viewport: (0.0, 0.0),
            sticky_state: None,
            element_id: None,
            identity: None,
            link_href: None,
            focused_caret: None,
            focused_selection: None,
            text_sources: Vec::new(),
            node_id: None,
            text_lines: None,
            text_flow_first_offset: None,
            inline_flow: None,
            inline_flow_end: None,
            percent_height_is_auto: false,
            children_laid_at: None,
            abspos_cb_hint: None,
            root_element_height: None,
            table_span: table::TableSpan::default(),
            table_caption_shift: None,
            context_floats: None,
            layout_memo: None,
            element_scroll: std::cell::Cell::new((0.0, 0.0)),
            sticky_rule: std::cell::Cell::new(None),
            sticky_shift: std::cell::Cell::new((0.0, 0.0)),
            sticky_paths: std::cell::RefCell::new(Vec::new()),
            scrollbar_overflows: std::cell::Cell::new((false, false)),
            scrollbar_thumb_hovered: std::cell::Cell::new(false),
            pseudo_animation_key: None,
            formatting_root: false,
            text_line_pitch: None,
            hit_overflow: HitOverflowMark::default(),
            stack_order: StackOrderCache::default(),
            stack_gen: StackGen::default(),
        }
    }

    /// Give every `position: sticky` box of a finished layout its rule, on
    /// the root box. `viewport` is the window's size.
    pub fn stamp_sticky(&self, viewport: (f32, f32)) {
        let window = Rect::new(0.0, 0.0, viewport.0, viewport.1);
        let scrollport = |port| StickyScrollport { port, rect: window };
        let ports = StickyPorts {
            flow: scrollport(rustkit_css::StickyPort::Window),
            absolute: scrollport(rustkit_css::StickyPort::Window),
            fixed: scrollport(rustkit_css::StickyPort::Still),
        };
        let mut paths = Vec::new();
        self.find_sticky(ports, &self.dimensions, &mut Vec::new(), &mut paths);
        *self.sticky_paths.borrow_mut() = paths;
    }

    fn find_sticky(
        &self,
        ports: StickyPorts,
        containing_block: &Dimensions,
        path: &mut Vec<usize>,
        paths: &mut Vec<Vec<usize>>,
    ) {
        let own = match self.position {
            Position::Absolute => ports.absolute,
            Position::Fixed => ports.fixed,
            _ => ports.flow,
        };
        if self.style.position == rustkit_css::Position::Sticky
            && self.node_id.is_some()
            && !matches!(self.box_type, BoxType::Text(_) | BoxType::AnonymousBlock | BoxType::LineBreak)
        {
            self.sticky_rule.set(Some(self.sticky_rule_in(own, containing_block)));
            paths.push(path.clone());
        }
        let inner = match self.node_id {
            Some(node) if self.is_element_scroller() => StickyScrollport {
                port: rustkit_css::StickyPort::Element(node),
                rect: self.dimensions.content,
            },
            _ => own,
        };
        let positioned = self.position != Position::Static || self.style.position != rustkit_css::Position::Static;
        let under = StickyPorts {
            flow: inner,
            absolute: if positioned { inner } else { ports.absolute },
            fixed: if self.style.effective_transform().is_identity() { ports.fixed } else { inner },
        };
        // A scroller holds its children across all it can scroll to.
        let scrolled_extent = self.is_element_scroller().then(|| {
            let (x, y) = self.element_scroll_max();
            let mut extent = self.dimensions.clone();
            extent.content.width += x;
            extent.content.height += y;
            extent
        });
        let held = match &scrolled_extent {
            Some(extent) => extent,
            None if matches!(self.box_type, BoxType::Inline | BoxType::Text(_) | BoxType::LineBreak) => containing_block,
            None => &self.dimensions,
        };
        for (index, child) in self.children.iter().enumerate() {
            path.push(index);
            child.find_sticky(under, held, path, paths);
            path.pop();
        }
    }

    fn sticky_rule_in(&self, port: StickyScrollport, containing_block: &Dimensions) -> rustkit_css::StickyRule {
        let mut basis = Dimensions::default();
        basis.content = port.rect;
        let insets = self.resolved_offsets(&basis);
        let bx = self.dimensions.border_box();
        let cb = containing_block.content;
        let margin = &self.dimensions.margin;
        rustkit_css::StickyRule {
            port: port.port,
            scrollport: (port.rect.x, port.rect.y, port.rect.width, port.rect.height),
            natural: (bx.x, bx.y, bx.width, bx.height),
            top: insets.top,
            right: insets.right,
            bottom: insets.bottom,
            left: insets.left,
            room_x: (
                (cb.x + margin.left - bx.x).min(0.0),
                (cb.x + cb.width - margin.right - bx.x - bx.width).max(0.0),
            ),
            room_y: (
                (cb.y + margin.top - bx.y).min(0.0),
                (cb.y + cb.height - margin.bottom - bx.y - bx.height).max(0.0),
            ),
        }
    }

    /// Work out every sticky box's shift for the scrolls as they are, on the
    /// root box. Visits the sticky boxes only: every pointer move comes here.
    pub fn stamp_sticky_shifts(&self, window_scroll: (f32, f32)) {
        for path in self.sticky_paths.borrow().iter() {
            let (mut at, mut above, mut scroller) = (self, (0.0, 0.0), None);
            // What a fixed box starts from: only what moves its containing
            // block, a transform, moves it.
            let mut at_transform = (0.0, 0.0);
            for &index in path {
                if at.position == Position::Fixed {
                    above = at_transform;
                }
                let shift = at.sticky_shift.get();
                above = (above.0 + shift.0, above.1 + shift.1);
                if at.is_element_scroller() {
                    above = (0.0, 0.0);
                    scroller = at.node_id.map(|node| (node, at.element_scroll.get()));
                }
                if !at.style.effective_transform().is_identity() {
                    at_transform = above;
                }
                let Some(child) = at.children.get(index) else {
                    break;
                };
                at = child;
            }
            let Some(rule) = at.sticky_rule.get() else {
                continue;
            };
            let scroll = match rule.port {
                rustkit_css::StickyPort::Window => window_scroll,
                rustkit_css::StickyPort::Still => (0.0, 0.0),
                rustkit_css::StickyPort::Element(node) => match scroller {
                    Some((nearest, offset)) if nearest == node => offset,
                    _ => self.element_scroll_of(node),
                },
            };
            at.sticky_shift.set(rule.shift(scroll, above));
        }
    }

    /// The scroll of the scroller with this node, anywhere under this box.
    fn element_scroll_of(&self, node: usize) -> (f32, f32) {
        if self.node_id == Some(node) && self.is_element_scroller() {
            return self.element_scroll.get();
        }
        self.children
            .iter()
            .map(|child| child.element_scroll_of(node))
            .find(|&offset| offset != (0.0, 0.0))
            .unwrap_or((0.0, 0.0))
    }

    /// Whether script can scroll this box: an element whose `overflow` is
    /// `hidden`, `scroll` or `auto` on either axis. `clip` does not make a
    /// scroller. `body` and `html` are left out: their overflow scrolls the
    /// viewport (a `body` that scrolls on its own, under an `html` that
    /// clips, does not take an offset yet).
    pub fn is_element_scroller(&self) -> bool {
        use rustkit_css::Overflow;
        let scrolls = |o: Overflow| matches!(o, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
        (scrolls(self.style.overflow_x) || scrolls(self.style.overflow_y))
            && self.node_id.is_some()
            && !matches!(self.box_type, BoxType::Text(_) | BoxType::LineBreak)
            && !self.identity.as_ref().is_some_and(|id| id.tag == "body" || id.tag == "html")
    }

    /// Whether what this box's content reaches past it is cut off, so it is
    /// not overflow of a scroller around it: a scroller, or `clip` both ways.
    pub fn clips_its_content(&self) -> bool {
        use rustkit_css::Overflow;
        self.is_element_scroller()
            || (self.style.overflow_x == Overflow::Clip && self.style.overflow_y == Overflow::Clip)
    }

    /// Grow (`right`, `bottom`) to what this box reaches, its descendants
    /// included, as overflow of a scroller around it.
    pub fn reach_as_overflow(&self, right: &mut f32, bottom: &mut f32) {
        let border = self.dimensions.border_box();
        *right = right.max(border.x + border.width);
        *bottom = bottom.max(border.y + border.height);
        if self.clips_its_content() {
            self.escaped_reach(right, bottom);
        } else {
            for child in &self.children {
                child.reach_as_overflow(right, bottom);
            }
        }
    }

    /// The absolute boxes under this clipping box whose containing block is
    /// above it: its clip does not cut them.
    fn escaped_reach(&self, right: &mut f32, bottom: &mut f32) {
        if self.holds_absolute_boxes() {
            return;
        }
        for child in &self.children {
            if child.position == Position::Absolute {
                child.reach_as_overflow(right, bottom);
            } else {
                child.escaped_reach(right, bottom);
            }
        }
    }

    /// How far this box's content can scroll on each axis: what its
    /// descendants reach, then its padding at that end, past its padding box.
    pub fn element_scroll_max(&self) -> (f32, f32) {
        let padding = self.dimensions.padding_box();
        let (mut right, mut bottom) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for child in &self.children {
            child.reach_as_overflow(&mut right, &mut bottom);
        }
        let own = &self.dimensions.padding;
        (
            (right + own.right - padding.x - padding.width).max(0.0),
            (bottom + own.bottom - padding.y - padding.height).max(0.0),
        )
    }

    /// Whether the wheel may move this scroller, on each axis. `hidden` scrolls
    /// from script only. `visible` next to anything but `visible` or `clip`
    /// computes to `auto`.
    pub fn wheel_axes(&self) -> (bool, bool) {
        use rustkit_css::Overflow;
        let axis = |own: Overflow, other: Overflow| match own {
            Overflow::Auto | Overflow::Scroll => true,
            Overflow::Visible => !matches!(other, Overflow::Visible | Overflow::Clip),
            _ => false,
        };
        (
            axis(self.style.overflow_x, self.style.overflow_y),
            axis(self.style.overflow_y, self.style.overflow_x),
        )
    }

    /// A hit in `child` passing up through this box: name this box in the
    /// hit's scroller chain, if it is one the child scrolls with.
    fn note_scroller_of_hit(&self, child: &LayoutBox, hit: &mut HitTestResult) {
        match child.position {
            Position::Fixed => hit.scroller_gap = ScrollerGap::ToTransform,
            Position::Absolute if hit.scroller_gap == ScrollerGap::None => {
                hit.scroller_gap = ScrollerGap::ToContainingBlock;
            }
            _ => {}
        }
        match hit.scroller_gap {
            ScrollerGap::ToContainingBlock if self.holds_absolute_boxes() => {
                hit.scroller_gap = ScrollerGap::None;
            }
            ScrollerGap::ToTransform if self.carries_fixed_boxes() => {
                hit.scroller_gap = ScrollerGap::None;
            }
            _ => {}
        }
        if hit.scroller_gap == ScrollerGap::None && self.is_element_scroller() {
            hit.scrollers.extend(self.node_id);
        }
    }

    /// Whether this box is the containing block of the absolute boxes inside
    /// it, as the painter reads it: `position: relative` is laid out as
    /// static, so the computed style says too.
    fn holds_absolute_boxes(&self) -> bool {
        // A transform, filter, perspective and the rest hold the absolute boxes under them as well as the
        // fixed ones (CSS Transforms 1 §2; Filter Effects 1 §3).
        self.position != Position::Static || self.style.position != rustkit_css::Position::Static || self.holds_fixed_boxes()
    }

    /// Create a new layout box with positioning.
    pub fn with_position(box_type: BoxType, style: ComputedStyle, position: Position) -> Self {
        let mut layout_box = Self::new(box_type, style);
        layout_box.position = position;

        // Create stacking context if positioned with z-index
        if position != Position::Static {
            layout_box.stacking_context = Some(StackingContext::default());
        }

        layout_box
    }

    /// Create a new layout box with float.
    pub fn with_float(box_type: BoxType, style: ComputedStyle, float: Float) -> Self {
        let mut layout_box = Self::new(box_type, style);
        layout_box.float = float;
        layout_box
    }

    /// Set z-index and create stacking context if needed.
    pub fn set_z_index(&mut self, z_index: i32) {
        self.z_index = z_index;
        if self.position != Position::Static {
            let mut ctx = self.stacking_context.take().unwrap_or_default();
            ctx.z_index = z_index;
            ctx.creates_context = true;
            self.stacking_context = Some(ctx);
        }
    }

    /// Set the element ID for intrinsic sizing cache support.
    ///
    /// When set, enables caching of expensive min-content/max-content
    /// calculations for this element across layout passes.
    pub fn set_element_id(&mut self, id: usize) {
        self.element_id = Some(id);
    }

    /// Get the element ID if set.
    pub fn element_id(&self) -> Option<usize> {
        self.element_id
    }

    /// Attach the originating element's identity.
    ///
    /// Sets `element_id` and `identity` together so the two can never disagree:
    /// a box with an identity always has the matching id, and a box without one
    /// has neither. Callers must NOT call this for anonymous or text boxes.
    pub fn set_identity(&mut self, identity: ElementIdentity) {
        self.element_id = Some(identity.element_id);
        self.identity = Some(std::sync::Arc::new(identity));
    }

    /// Renumber one element without changing an earlier snapshot. Anonymous
    /// boxes retain their lack of an identity.
    pub fn renumber(&mut self, number: usize) {
        if let Some(identity) = &mut self.identity {
            if identity.element_id != number {
                std::sync::Arc::make_mut(identity).element_id = number;
            }
            self.element_id = Some(number);
        }
    }

    /// Get the originating element's identity, if this box came from an element.
    pub fn identity(&self) -> Option<&ElementIdentity> {
        self.identity.as_deref()
    }

    /// The page-space rects of this text box's visual lines, or `None` when
    /// this box is not a wrapped text box.
    ///
    /// A single-run text box has no `text_lines` and its content rect already
    /// IS its one fragment, so there is nothing to enumerate; returning an
    /// empty vec for it would let a caller union zero rects and call the
    /// result an answer.
    ///
    /// The line height is recovered as `content.height / line_count` rather
    /// than re-derived from the style: both wrap paths SET the height as
    /// `line_count * line_height`, so the division returns the height that
    /// was actually used, including the metrics-dependent `normal` case that
    /// `resolve_line_height` alone does not see.
    pub fn text_line_fragments(&self) -> Option<Vec<Rect>> {
        let lines = match (&self.box_type, self.text_lines.as_ref()) {
            (BoxType::Text(_), Some(lines)) if !lines.is_empty() => lines,
            _ => return None,
        };
        let content = self.dimensions.content;
        // SET2: with a pitch the height is `line_height + (n - 1) * pitch`.
        let (line_height, pitch) = match self.text_line_pitch {
            Some(pitch) => (content.height - (lines.len() as f32 - 1.0) * pitch, pitch),
            None => {
                let lh = content.height / lines.len() as f32;
                (lh, lh)
            }
        };
        Some(
            lines
                .iter()
                .enumerate()
                .map(|(i, l)| l.fragment_rect(i, content.x, content.y, line_height, pitch))
                .collect(),
        )
    }

    /// The union of this inline's border box with every line fragment of the
    /// text inside it — the quantity Chrome's `getBoundingClientRect()`
    /// reports for an inline whose text wrapped across several line boxes.
    ///
    /// RustKit has no inline fragment model: an inline box is ONE box, one
    /// line tall, and the per-line records live on its text child. Chrome's
    /// rect for such an inline is the union of its fragments, so the two are
    /// not the same quantity and the difference is not a layout defect.
    /// Measured on the 26-case set, `article-typography`'s `pre > code`
    /// exported a height of 16.32 against Chrome's 148.38 while its text was
    /// laid out over 152.06 — a 132px geometry "failure" on content that is
    /// in the right place. This is the same class of error as the
    /// post-transform rect, and it is answered the same way: emit the
    /// corresponding quantity ALONGSIDE the layout rect and let the oracle
    /// prefer it. `border_box` keeps its meaning for every other reader.
    ///
    /// `None` unless this is an inline box with a text descendant that
    /// actually occupies more than one line. That condition is STRUCTURAL,
    /// not a magnitude threshold: a single-line inline's text child is a line
    /// box and so is routinely taller than the inline's content area, and a
    /// "union is bigger than the box" test would sweep all of those in and
    /// invent a second rect for elements that have exactly one fragment.
    ///
    /// Only multi-line descendants contribute. A single-line sibling run is
    /// already inside the inline's own fragment, and adding its line box
    /// would grow the union by that run's leading rather than by anything
    /// Chrome measures.
    ///
    /// VERTICALLY the union is the inline's OWN box stepped down the line
    /// boxes, not the line boxes themselves. A non-replaced inline's fragment
    /// rect is its content area (font ascent + descent) plus its padding and
    /// border; it is NOT line-height tall, which is why `about`'s
    /// `span.highlight` measures 17.00 in Chrome under a 28.16px line box.
    /// The first cut of this function unioned the text child's line boxes and
    /// the 26-case board caught it: the union started a half-leading ABOVE
    /// the element (`article-typography` 1249.52 against the box's 1254.03),
    /// so the `y` axis of both affected elements got WORSE while their
    /// `height` got better. Anchoring at the box and stepping by the line
    /// height keeps `y` exact and leaves a residual that is line-height
    /// disagreement — a real defect, in P4's family.
    pub fn inline_fragment_union(&self) -> Option<Rect> {
        if !matches!(self.box_type, BoxType::Inline) {
            return None;
        }

        // `drop` is how far BELOW this inline's own fragment the last line
        // box starts: `(line_count - 1) * line_height`, the largest over the
        // wrapped descendants. `reach` is the bottom of the last line box.
        // `frags` collects the horizontal extents only.
        //
        // A run laid out mid-line (INLINE-MID-LINE) can start on a later line
        // than the inline's first, after a run before it wrapped, so its
        // drop is counted from the top of the inline's first run, not its own.
        //
        // `skip` is how far the first run's leading EMPTY lines reach below the inline's top: a
        // run that starts with a forced break at a line end (pre-wrap `1 2 3<span>\n4 5\n</span>`)
        // has a zero-width fragment on that line, and Chrome's union skips empty rects
        // (SPAN-UNION-SKIPS-EMPTY: 40 for the span's `4` and `5` lines, where counting the empty
        // first line gave 60). Empty fragments add nothing horizontally either.
        fn collect(
            b: &LayoutBox,
            frags: &mut Vec<Rect>,
            drop: &mut f32,
            reach: &mut f32,
            top: &mut Option<f32>,
            skip: &mut Option<f32>,
        ) {
            let first_run = matches!(b.box_type, BoxType::Text(_)) && top.is_none();
            if matches!(b.box_type, BoxType::Text(_)) {
                top.get_or_insert(b.dimensions.content.y);
            }
            if let Some(f) = b.text_line_fragments() {
                let content = b.dimensions.content;
                let first_top = top.unwrap_or(content.y);
                if f.len() > 1 {
                    // The lines step by the run's pitch where SET2 gave it one (the strut union,
                    // taller than the run's own line-height); the last line is only the run's
                    // own, so the average of the content height undercounts the drop
                    // (WRAPPED-SPAN-STRUT: 58.07 for Chrome's 59.375). A run that starts mid-line
                    // drops by its offset below the first fragment too (INLINE-MID-LINE).
                    let line_height = b.text_line_pitch.unwrap_or(content.height / f.len() as f32);
                    let below = (content.y - first_top).max(0.0);
                    *drop = drop.max(below + (f.len() as f32 - 1.0) * line_height);
                    *reach = reach.max(content.y + content.height);
                    if first_run {
                        // One `line_height` per leading empty fragment: they are forced-break
                        // lines of this run, each one pitch tall. A run whose lines differ in
                        // height (a taller inline inside one) would need the fragments' own tops.
                        let lead = f.iter().take_while(|r| r.width <= 0.0).count();
                        if lead < f.len() {
                            *skip = Some(lead as f32 * line_height);
                        }
                    }
                    frags.extend(f.into_iter().filter(|r| r.width > 0.0));
                }
            }
            // Descend through inline formatting only. A block descendant has
            // a correct border box of its own and its overflow is not part of
            // an ancestor's client rect, so unioning into it would invent a
            // too-wide rect instead of removing a too-small one.
            for c in &b.children {
                if matches!(c.box_type, BoxType::Inline | BoxType::Text(_)) {
                    collect(c, frags, drop, reach, top, skip);
                }
            }
        }

        let mut frags = Vec::new();
        let mut drop = 0.0f32;
        let mut reach = f32::NEG_INFINITY;
        let mut skip = None;
        collect(self, &mut frags, &mut drop, &mut reach, &mut None, &mut skip);
        if frags.is_empty() {
            return None;
        }

        let bb = self.dimensions.border_box();

        // RustKit does not size wrapped inlines one way. `article-typography`'s
        // `pre > code` is 16.32 tall against 152.06 of text — one fragment,
        // the case this whole function is for. But `about`'s and `new_tab`'s
        // wrapped `span`s are ALREADY as tall as their text (28.00 against
        // 28.00 of two 14px lines), i.e. their one box already spans both
        // line boxes. Stepping those down by another line is not a
        // correction, it is a second copy of a fragment the box already has,
        // and the 26-case board measured exactly that: `about` +54.00,
        // `new_tab` +10.00, `gradient-radius-only` +40.80 of geometry error
        // that nothing in the engine had got wrong.
        //
        // So the trigger is that the element's box does not REACH the text
        // inside it. When it does, there is no missing fragment and no second
        // rect to emit.
        if bb.bottom() >= reach - 0.01 {
            return None;
        }

        // An axis the fragments do not extend is copied from the border box
        // VERBATIM, not re-derived as `right - left`. Recomputing it moved
        // `pre > code`'s width by 1.5e-5px — nothing, but a second rect whose
        // unextended axes are merely almost the first one gives every reader
        // a difference to explain, and this one is avoidable.
        // An inline whose own fragment is empty (it sits at a line end, its text after a forced
        // break) is not part of Chrome's union: the rect starts at its first non-empty line and
        // spans only its fragments (SPAN-UNION-SKIPS-EMPTY).
        if bb.width <= 0.0 {
            if let Some(skip) = skip.filter(|s| *s > 0.0) {
                let left = frags.iter().map(|f| f.x).fold(f32::INFINITY, f32::min);
                let right = frags.iter().map(|f| f.right()).fold(f32::NEG_INFINITY, f32::max);
                return Some(Rect {
                    x: left,
                    y: bb.y + skip,
                    width: right - left,
                    height: bb.height + drop - skip,
                });
            }
        }

        let mut left = bb.x;
        let mut right = bb.right();
        let mut widened = false;
        for f in &frags {
            if f.x < left {
                left = f.x;
                widened = true;
            }
            if f.right() > right {
                right = f.right();
                widened = true;
            }
        }
        let (x, width) = if widened {
            (left, right - left)
        } else {
            (bb.x, bb.width)
        };
        Some(Rect {
            x,
            y: bb.y,
            width,
            height: bb.height + drop,
        })
    }

    /// Set position offsets.
    pub fn set_offsets(
        &mut self,
        top: Option<f32>,
        right: Option<f32>,
        bottom: Option<f32>,
        left: Option<f32>,
    ) {
        self.offsets = PositionOffsets {
            top,
            right,
            bottom,
            left,
        };
    }

    /// Update sticky positions based on scroll state.
    ///
    /// This should be called before building the display list when scroll has changed.
    /// It recursively updates all sticky elements in the tree based on the current
    /// scroll position relative to their containing blocks.
    pub fn update_sticky_positions(&mut self, scroll_x: f32, scroll_y: f32, container_rect: Rect) {
        // Update this element's sticky state if it's sticky
        if let Some(ref mut sticky_state) = self.sticky_state {
            sticky_state.update(scroll_y, container_rect);

            // Apply the sticky adjustment to dimensions if stuck
            if sticky_state.is_stuck {
                if let Some(stuck_rect) = sticky_state.stuck_rect {
                    // Adjust content position to the stuck position
                    // We need to account for margin/border/padding
                    let border_box = self.dimensions.border_box();
                    let dy = stuck_rect.y - border_box.y;
                    self.dimensions.content.y += dy;

                    // Handle horizontal sticky if applicable
                    if sticky_state.offsets.left.is_some() || sticky_state.offsets.right.is_some() {
                        let dx = stuck_rect.x - border_box.x;
                        self.dimensions.content.x += dx;
                    }
                }
            }
        }

        // Determine the container rect for children
        // For scroll containers, use the content rect; otherwise pass through
        let child_container = if is_scroll_container(self.style.overflow_x, self.style.overflow_y) {
            self.dimensions.content
        } else {
            container_rect
        };

        // Recursively update children
        for child in &mut self.children {
            child.update_sticky_positions(scroll_x, scroll_y, child_container);
        }
    }

    /// Reset sticky positions to their original normal flow positions.
    ///
    /// Call this before relayout or when scroll position is reset.
    pub fn reset_sticky_positions(&mut self) {
        if let Some(ref sticky_state) = self.sticky_state {
            // Restore original position
            let original = sticky_state.original_rect;
            let border_box = self.dimensions.border_box();

            // Calculate offset from current to original
            let dx = original.x - border_box.x;
            let dy = original.y - border_box.y;

            self.dimensions.content.x += dx;
            self.dimensions.content.y += dy;
        }

        // Reset sticky state
        if let Some(ref mut sticky_state) = self.sticky_state {
            sticky_state.is_stuck = false;
            sticky_state.stuck_rect = None;
        }

        // Recursively reset children
        for child in &mut self.children {
            child.reset_sticky_positions();
        }
    }

    /// Perform layout within the given containing block.
    /// Lay out this box as the root of a tree, then apply every `position:
    /// relative` offset in it (`apply_relative_offsets`). Layout's own
    /// callers lay out a child with `layout_with_definite_height`, which is
    /// the same thing without the pass, so the pass runs once per tree.
    pub fn layout(&mut self, containing_block: &Dimensions) {
        let fixed_before = FIXED_BOXES_PLACED.with(std::cell::Cell::get);
        self.layout_with_definite_height(containing_block, containing_block.content.height);
        self.apply_relative_offsets(containing_block);
        if FIXED_BOXES_PLACED.with(std::cell::Cell::get) != fixed_before {
            self.reanchor_fixed_boxes(None);
        }
    }

    /// Whether this box is the containing block of the `position: fixed`
    /// boxes inside it, which then move with it instead of staying in the
    /// viewport (css-transforms-1 §3, filter-effects-1 §5, css-contain-2
    /// §3; the list is Chrome for Testing 148's, LAY2): any transform, an
    /// identity one included (`transform`, `translate`, `rotate`, `scale`),
    /// `perspective`, `transform-style: preserve-3d`, a `filter` or
    /// `backdrop-filter`, `will-change` naming one of those, `contain:
    /// layout | paint | strict | content`, `content-visibility: auto |
    /// hidden`. Not an inline box, which no transform applies to.
    pub fn holds_fixed_boxes(&self) -> bool {
        let style = &self.style;
        !matches!(
            self.box_type,
            BoxType::Inline | BoxType::Text(_) | BoxType::LineBreak | BoxType::AnonymousBlock
        ) && (!style.transform.ops.is_empty()
            || style.translate.is_some()
            || style.rotate.is_some()
            || style.scale.is_some()
            || style.stacks
                & (rustkit_css::STACKS_PERSPECTIVE
                    | rustkit_css::STACKS_PRESERVE_3D
                    | rustkit_css::STACKS_CONTENT_VISIBILITY)
                != 0
            || !style.filter.is_empty()
            || !style.backdrop_filter.is_empty()
            || style.will_change_holds_fixed
            || style.contain_holds_fixed)
    }

    /// Put every `position: fixed` box under this one where its insets say,
    /// against its real containing block: the viewport, or the padding box
    /// of the nearest ancestor that `holds_fixed_boxes` (`holder`).
    ///
    /// A fixed box is first placed against the viewport while its parent is
    /// laid out, at the parent's position of that moment. Every later move
    /// of an ancestor (an absolute box going from its static position to
    /// its insets, a flex or grid item being placed, a relative offset)
    /// carries the whole subtree, the fixed box with it: one inside
    /// `position: absolute; left: 400px; top: 10px` whose static position
    /// was (0, 20) ended up (400, -10) away from its own `left` / `top`.
    /// So the insets are applied again once nothing above moves. An axis
    /// with no inset keeps the static position, which does move with the
    /// ancestors.
    /// A `position: fixed` box somewhere under this one.
    pub(crate) fn has_fixed_box_below(&self) -> bool {
        self.children.iter().any(|c| c.position == Position::Fixed || c.has_fixed_box_below())
    }

    fn reanchor_fixed_boxes(&mut self, holder: Option<&Dimensions>) {
        let own = self.holds_fixed_boxes().then(|| self.abspos_containing_block());
        let holder = own.as_ref().or(holder);
        for child in &mut self.children {
            if child.position == Position::Fixed {
                let containing_block = match holder {
                    Some(holder) => Some(holder.clone()),
                    None => (child.viewport.0 > 0.0 && child.viewport.1 > 0.0).then(|| Dimensions {
                        content: Rect::new(0.0, 0.0, child.viewport.0, child.viewport.1),
                        ..Default::default()
                    }),
                };
                if let Some(containing_block) = containing_block {
                    let (x, y) = (child.dimensions.content.x, child.dimensions.content.y);
                    child.apply_position_offsets_absolute(&containing_block);
                    let (dx, dy) = (child.dimensions.content.x - x, child.dimensions.content.y - y);
                    if dx != 0.0 || dy != 0.0 {
                        for below in &mut child.children {
                            Self::shift_subtree(below, dx, dy);
                        }
                    }
                }
            }
            child.reanchor_fixed_boxes(holder);
        }
    }

    /// Perform layout with an explicit definite height for percentage resolution.
    /// This is used by grid layout when re-laying out children - the containing_block
    /// is used for positioning, while definite_height is used for percentage height resolution.
    pub fn layout_with_definite_height(
        &mut self,
        containing_block: &Dimensions,
        definite_height: f32,
    ) {
        self.layout_with_percent_base(
            containing_block,
            (definite_height > 0.0).then_some(definite_height),
        );
    }

    /// `layout_with_definite_height`, keeping a DEFINITE ZERO base distinct
    /// from "no definite base" — a bare `f32` collapses the two onto 0 and
    /// sends the zero case to the viewport fallback.
    pub(crate) fn layout_with_percent_base(
        &mut self,
        containing_block: &Dimensions,
        definite_height: Option<f32>,
    ) {
        incremental::count_visit();
        count_layout_visit();
        self.children_laid_at = None;
        match &self.box_type {
            BoxType::Block | BoxType::AnonymousBlock => {
                // Check for flex or grid container
                if self.style.display.is_flex() {
                    self.layout_block_with_definite_height(containing_block, definite_height);
                    // Flex layout is applied to children. No containing
                    // block goes over: on this path `containing_block` is
                    // often the STATIC-POSITION STAND-IN (its height is the
                    // parent's flow cursor), and treating that as a real
                    // containing block sizes an `inset: 0` overlay under an
                    // auto-height parent to the cursor. `reanchor_absolute`
                    // is the one place that always holds the real box.
                    flex::layout_flex_container(self, &self.dimensions.clone());
                } else if self.style.display.is_grid() {
                    self.layout_block_with_definite_height(containing_block, definite_height);
                    // Grid layout is applied to children, at the height a
                    // percentage resolved to in the pass above (recorded as
                    // the base its children were laid out against).
                    grid::layout_grid_container_at_percent_height(
                        self,
                        self.dimensions.content.width,
                        self.dimensions.content.height,
                        self.children_laid_at.map(|(_, h)| h),
                    );
                } else {
                    self.layout_block_with_definite_height(containing_block, definite_height);
                }
            }
            BoxType::Inline => {
                // Inline boxes: position at containing block's current content area
                self.layout_inline(containing_block);
            }
            BoxType::Text(text) => {
                // Text boxes: calculate dimensions based on text content
                self.layout_text(text.clone(), containing_block);
            }
            BoxType::Image {
                natural_width,
                natural_height,
                ..
            } => {
                // Replaced element: use intrinsic dimensions or explicit sizing
                self.layout_image_in(
                    *natural_width,
                    *natural_height,
                    containing_block,
                    definite_height,
                );
            }
            BoxType::FormControl(ref control) => {
                // Form controls are replaced elements with intrinsic sizing
                self.layout_form_control(control.clone(), containing_block, definite_height);
            }
            BoxType::LineBreak => {
                // Zero-size marker; the parent's inline flow closes the line.
                self.dimensions.content = Rect::new(
                    containing_block.content.x,
                    containing_block.content.y + containing_block.content.height,
                    0.0,
                    0.0,
                );
            }
        }

        // Apply positioning offsets after normal layout
        self.apply_position_offsets(containing_block);
        // This box is final: anchor its abspos children to its padding box.
        self.reanchor_absolute_children();
    }

    /// Layout an inline box.
    fn layout_inline(&mut self, containing_block: &Dimensions) {
        // Calculate margins, padding, and borders for the inline box
        let d = &mut self.dimensions;
        let container_width = containing_block.content.width;

        d.margin.left = self.style.margin_left.to_px(16.0, rustkit_css::root_font_px(), container_width);
        d.margin.right = self.style.margin_right.to_px(16.0, rustkit_css::root_font_px(), container_width);
        // Vertical margins don't apply to inline elements
        d.margin.top = 0.0;
        d.margin.bottom = 0.0;

        d.padding.left = self.style.padding_left.to_px(16.0, rustkit_css::root_font_px(), container_width);
        d.padding.right = self.style.padding_right.to_px(16.0, rustkit_css::root_font_px(), container_width);
        d.padding.top = self.style.padding_top.to_px(16.0, rustkit_css::root_font_px(), container_width);
        d.padding.bottom = self.style.padding_bottom.to_px(16.0, rustkit_css::root_font_px(), container_width);

        d.border.left = self
            .style
            .border_left_width
            .to_px(16.0, rustkit_css::root_font_px(), container_width);
        d.border.right = self
            .style
            .border_right_width
            .to_px(16.0, rustkit_css::root_font_px(), container_width);
        d.border.top = self
            .style
            .border_top_width
            .to_px(16.0, rustkit_css::root_font_px(), container_width);
        d.border.bottom = self
            .style
            .border_bottom_width
            .to_px(16.0, rustkit_css::root_font_px(), container_width);

        // Position at containing block's content area
        d.content.x = containing_block.content.x + d.margin.left + d.border.left + d.padding.left;
        d.content.y = containing_block.content.y + containing_block.content.height;

        // `width` / `height` do not apply to a non-replaced inline (CSS 2
        // §10.3.1, §10.6.1): its box is its content, whatever they say
        // (Chrome 148; INLINE-SIZE-IGNORED). Only a box whose display IS
        // `inline` and is not replaced drops them: an atomic inline keeps
        // them, and so do the replaced elements built as inline boxes here
        // (`<iframe>` with nested contexts off, `<object>`, `<embed>`; #1444
        // R1: they kept their CSS size in Chrome and on develop).
        let replaced = self
            .identity
            .as_ref()
            .is_some_and(|i| matches!(i.tag.as_str(), "iframe" | "object" | "embed"));
        let sized = self.style.display != rustkit_css::Display::Inline || replaced;
        // Check for explicit CSS width first
        let explicit_width = if !sized {
            None
        } else {
            match self.style.width {
                Length::Px(px) if px > 0.0 => Some(px),
                Length::Percent(pct) if pct > 0.0 => Some(pct / 100.0 * container_width),
                Length::Em(em) if em > 0.0 => {
                    let font_size = match self.style.font_size {
                        Length::Px(px) => px,
                        _ => 16.0,
                    };
                    Some(em * font_size)
                }
                _ => None,
            }
        };

        // Check for explicit CSS height
        let explicit_height = if !sized {
            None
        } else {
            match self.style.height {
                Length::Px(px) if px > 0.0 => Some(px),
                Length::Percent(pct) if pct > 0.0 && containing_block.content.height > 0.0 => {
                    Some(pct / 100.0 * containing_block.content.height)
                }
                Length::Em(em) if em > 0.0 => {
                    let font_size = match self.style.font_size {
                        Length::Px(px) => px,
                        _ => 16.0,
                    };
                    Some(em * font_size)
                }
                _ => None,
            }
        };

        // Layout inline children sequentially
        // Use the containing block's width for child layout, not our own (which might be 0)
        let available_width = containing_block.content.width;
        let mut cursor_x = 0.0;
        let mut max_height = 0.0f32;
        let mut seam: Option<SeamEdge> = None;

        // INLINE-MID-LINE (CSS2 §9.4.2): laid out on a line the block's
        // inline loop described, the inline's text starts at the pen and
        // wraps at the line box's width, and what follows a wrapped run
        // starts where that run's last line ends. Without it a span that did
        // not fit the rest of the line was moved whole to the next line
        // (`<b>Lead</b> <span>long text</span>` one line taller than Chrome),
        // and a run after a wrapped child started every line at the cursor.
        let flow = self.inline_flow.take();
        self.inline_flow_end = None;
        let start_pen = flow.map_or(0.0, |f| self.dimensions.content.x - f.left);
        let mut pen = start_pen;
        let mut line_top = flow.map_or(0.0, |f| f.line_top);
        let mut spanned = 1usize;
        let mut last_lh = 0.0f32;
        let mut first_line_end: Option<f32> = None;

        for child in &mut self.children {
            // Cross-node shaping inside the inline (`seam_kern`).
            let kern = Self::seam_kern(seam.as_ref(), Self::seam_edge(child, false).as_ref());
            cursor_x += kern;
            seam = Self::seam_edge(child, true);
            if let Some(f) = flow {
                pen += kern;
                let mut cb = self.dimensions.clone();
                cb.content.x = f.left + pen;
                cb.content.y = line_top;
                cb.content.width = available_width;
                cb.content.height = 0.0;
                if Self::text_splits_inline(child, pen) && child.text_single_line_width() > f.width - pen + 0.01 {
                    let mut line_cb = cb.clone();
                    line_cb.content.x = f.left;
                    line_cb.content.width = f.width;
                    let (n, last_w) =
                        child.layout_text_in_flow(&line_cb, line_top, pen, &FloatContext::new(), (0.0, f.width));
                    if n > 1 {
                        let first = child.text_lines.as_ref().and_then(|l| l.first()).map_or(0.0, |l| l.width);
                        first_line_end.get_or_insert(pen + first);
                        let lh = child.get_line_height();
                        spanned += n - 1;
                        line_top += (n - 1) as f32 * lh;
                        last_lh = lh;
                        pen = last_w;
                    } else {
                        pen += last_w;
                    }
                    cursor_x = pen - start_pen;
                    continue;
                }
                if matches!(child.box_type, BoxType::Inline)
                    && child.style.display == rustkit_css::Display::Inline
                {
                    child.inline_flow = Some(InlineFlow { left: f.left, width: f.width, line_top, pen });
                }
                child.layout_with_definite_height(&cb, 0.0);
                if matches!(child.position, Position::Absolute | Position::Fixed) {
                    continue;
                }
                match child.inline_flow_end {
                    Some((n, end, lh)) => {
                        let d = &child.dimensions;
                        first_line_end.get_or_insert(d.content.x - f.left + d.content.width);
                        spanned += n - 1;
                        line_top += (n - 1) as f32 * lh;
                        last_lh = lh;
                        pen = end - f.left;
                    }
                    None => pen += child.dimensions.margin_box().width,
                }
                cursor_x = pen - start_pen;
                continue;
            }
            let mut cb = self.dimensions.clone();
            cb.content.x = self.dimensions.content.x + cursor_x;
            cb.content.width = available_width; // Pass parent's available width
            cb.content.height = 0.0;

            child.layout_with_definite_height(&cb, cb.content.height);

            // An out-of-flow child takes no room on the line: the inline
            // stays as wide as its in-flow content and what follows starts
            // where it would have (Chromium 148: `<a><ib 40px><abspos>`
            // gives the link width 40; CH2.B25b).
            if matches!(child.position, Position::Absolute | Position::Fixed) {
                continue;
            }
            cursor_x += child.dimensions.margin_box().width;
            max_height = max_height.max(child.dimensions.margin_box().height);
        }

        // Set content dimensions:
        // 1. Use explicit CSS width if specified
        // 2. Otherwise use computed width from children
        // 3. Ensure minimum width for padding/border contribution
        let wrapped_in_flow = flow.filter(|_| spanned > 1);
        if let Some(f) = wrapped_in_flow {
            let d = &self.dimensions;
            let right = d.padding.right + d.border.right + d.margin.right;
            self.inline_flow_end = Some((spanned, f.left + pen + right, last_lh));
        }
        let computed_width = if let Some(w) = explicit_width {
            w
        } else if let (Some(_), Some(end)) = (wrapped_in_flow, first_line_end) {
            // The box is its FIRST fragment, as the block-path text it
            // replaces was; `inline_fragment_union` adds the others.
            (end - start_pen).max(0.0)
        } else if cursor_x > 0.0 {
            cursor_x
        } else {
            // Inline box with no children and no explicit width:
            // Use horizontal padding + border as minimum (inline-block behavior)
            self.dimensions.padding.horizontal() + self.dimensions.border_with_gutter().horizontal()
        };
        self.dimensions.content.width = computed_width;

        // Height: explicit height, else the CONTENT AREA (font ascent +
        // descent, §10.6.1) — not line-height. The line box still advances
        // by line-height in the parent loops; only the reported rect
        // changes. See inline_content_area.
        let min_height = self.dimensions.padding.vertical() + self.dimensions.border_with_gutter().vertical();
        let (content_area_height, _) = self.inline_content_area();
        let line_height = content_area_height;

        // Height calculation for inline boxes:
        // Inline boxes should always have at least line-height to maintain proper vertical rhythm.
        // This is critical for flex containers where inline items need proper sizing.
        // A non-replaced inline's rect height is its CONTENT AREA even when
        // children are taller (a 50px <img> inside an <a> overflows the
        // anchor's box in Chrome; the anchor stays font-tall). Children
        // still drive WIDTH via the cursor above. `line_height` here is the
        // content-area height — see the assignment at the declaration.
        let _ = max_height; // width path consumed it; height deliberately does not
        let computed_height = if let Some(h) = explicit_height {
            h
        } else {
            line_height.max(min_height)
        };
        self.dimensions.content.height = computed_height;
    }

    /// Single-line measured width of a text box (no wrapping), used by the
    /// block child loop to decide whether a text run fits on the current
    /// line box. Uses the same measurement as layout_text's single-line path.
    fn text_single_line_width(&self) -> f32 {
        let BoxType::Text(ref text) = self.box_type else {
            return 0.0;
        };
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let letter_spacing = match self.style.letter_spacing {
            Length::Px(px) => px,
            Length::Em(em) => em * font_size,
            Length::Rem(rem) => rem * rustkit_css::root_font_px(),
            _ => 0.0,
        };
        let word_spacing = match self.style.word_spacing {
            Length::Px(px) => px,
            Length::Em(em) => em * font_size,
            Length::Rem(rem) => rem * rustkit_css::root_font_px(),
            _ => 0.0,
        };
        measure_text_with_spacing(
            text,
            &self.style.font_family,
            font_size,
            self.style.font_weight,
            self.style.font_style,
            letter_spacing,
            word_spacing,
        )
        .width
    }

    /// Layout a text box.
    fn layout_text(&mut self, text: String, containing_block: &Dimensions) {
        self.layout_text_with_zero_wrap(text, containing_block, false);
    }

    /// Block-path text layout. `container_is_definite_zero`: the containing
    /// block's used width is an AUTHOR `width: 0` (css-text-3 §5.1 — a
    /// resolved width, text wraps at every opportunity it has), as opposed
    /// to the bare `container_width == 0` this path otherwise reads as "no
    /// resolved width yet" (intrinsic sizing pass — never wrap against it).
    /// Only the container knows which zero it is, so the inline-flow loops
    /// pass it down (WPT break-boundary-2-chars-001: `abc` in a zero-wide
    /// `word-break: break-all` inline-block is `a` / `b` / `c`).
    fn layout_text_with_zero_wrap(
        &mut self,
        text: String,
        containing_block: &Dimensions,
        container_is_definite_zero: bool,
    ) {
        // Get font size
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };

        // Get letter-spacing and word-spacing in pixels
        // CSS "normal" keyword (Auto/Zero) maps to 0.0 via the wildcard
        let letter_spacing = match self.style.letter_spacing {
            Length::Px(px) => px,
            Length::Em(em) => em * font_size,
            Length::Rem(rem) => rem * rustkit_css::root_font_px(),
            _ => 0.0,
        };
        let word_spacing = match self.style.word_spacing {
            Length::Px(px) => px,
            Length::Em(em) => em * font_size,
            Length::Rem(rem) => rem * rustkit_css::root_font_px(),
            _ => 0.0,
        };

        // Use proper text measurement for width with spacing
        let metrics = measure_text_with_spacing(
            &text,
            &self.style.font_family,
            font_size,
            self.style.font_weight,
            self.style.font_style,
            letter_spacing,
            word_spacing,
        );
        let text_width = metrics.width;

        let container_width = containing_block.content.width;
        self.text_lines = None;
        self.text_line_pitch = None;
        // Block-path text never starts mid-line; a box re-laid out here
        // (e.g. after a line wrap re-layout) must shed any stale phase-5
        // flow state from an earlier pass.
        self.text_flow_first_offset = None;

        // Wrap overflowing text into line boxes (CSS2 §9.4.2, css-text-3 §5).
        // container_width == 0 means the containing block has no resolved width
        // yet (intrinsic sizing pass) — never wrap against an unresolved width
        // — UNLESS the container said its zero is an author `width: 0`.
        let can_wrap = !matches!(
            self.style.white_space,
            rustkit_css::WhiteSpace::Nowrap | rustkit_css::WhiteSpace::Pre
        );
        let width_is_resolved = container_width > 0.0 || container_is_definite_zero;
        let overflows = can_wrap && width_is_resolved && text_width > container_width;
        // css-text-3 §4.1.1 / §5.1: under the pre family a preserved segment
        // break is a FORCED line break, whatever the width. The wrapper has
        // always split at mandatory breaks (`break_into_lines`), but nothing
        // reached it: the `white-space: pre` gate above never called it, and
        // the overflow test skipped it for any pre-wrap / pre-line run that
        // fit its container — so `<pre>` laid every source line on ONE line
        // box (article-typography's six-line code block: 65px vs 195).
        let has_segment_breaks = matches!(
            self.style.white_space,
            rustkit_css::WhiteSpace::Pre
                | rustkit_css::WhiteSpace::PreWrap
                | rustkit_css::WhiteSpace::PreLine
                | rustkit_css::WhiteSpace::BreakSpaces
        ) && text.contains(['\n', '\r']);
        if overflows || has_segment_breaks {
            // Soft wrapping off (`pre`) or no resolved width: each segment
            // is one line however wide it is — only the forced breaks split.
            let wrap_width = if can_wrap && width_is_resolved {
                container_width
            } else {
                f32::INFINITY
            };
            // Lines fit with their spacing (LETTER-SPACING-BREAK).
            let shaper = TextShaper::new().with_spacing(letter_spacing, word_spacing);
            let chain = FontFamilyChain::from_css_value(&self.style.font_family);
            if let Ok(lines) = shaper.wrap_text_white_space(
                &text,
                &chain,
                self.style.font_weight,
                self.style.font_style,
                self.style.font_stretch,
                font_size,
                wrap_width,
                effective_word_break(&self.style),
                self.style.overflow_wrap,
                self.style.white_space,
            ) {
                // A single-segment run with a trailing newline ("abc\n") is
                // still line-box text: the break character must not reach
                // the single-line path's measurement.
                if lines.len() > 1 || has_segment_breaks {
                    // IFC Slice A: alignment is a property of the LINE, owned
                    // by the parent's apply_text_align_offset — leaves never
                    // self-align (x_offset stays 0 here; the parent pass sets
                    // per-line offsets). Two alignment sources meant mixed
                    // runs double-shifted or half-shifted depending on which
                    // path a child happened to take.
                    // Each line's width is its spaced width, as on the in-flow path: it is
                    // what the parent's `text-align` pass aligns (LETTER-SPACING-BREAK).
                    let text_lines: Vec<TextLine> = lines
                        .iter()
                        .map(|l| TextLine {
                            text: l.text(),
                            width: shaper.spaced_width(l),
                            x_offset: 0.0,
                            justify_space: 0.0,
                        })
                        .collect();
                    let max_line_width = text_lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
                    let line_count = text_lines.len();
                    self.text_lines = Some(text_lines);
                    self.dimensions.content.x = containing_block.content.x;
                    self.dimensions.content.y =
                        containing_block.content.y + containing_block.content.height;
                    // Same clamp as the single-line path: an unresolved
                    // (zero) container width must not zero the box.
                    self.dimensions.content.width = if container_width > 0.0 {
                        max_line_width.min(container_width)
                    } else {
                        max_line_width
                    };
                    self.dimensions.content.height =
                        line_count as f32 * run_line_height(&self.style, font_size, &metrics);
                    return;
                }
            }
        }

        // Single-line path (fits, nowrap/pre, or wrapping unavailable).
        // IFC Slice A: no leaf self-align — the flow cursor owns x here and
        // the PARENT's apply_text_align_offset shifts recorded lines as a
        // unit. (The old per-leaf offset centered each run against the full
        // block width independently, which is why mixed runs mis-centered.)
        self.dimensions.content.x = containing_block.content.x;
        self.dimensions.content.y = containing_block.content.y + containing_block.content.height;
        // Use text width, clamping to containing block only if it has a meaningful width
        // This prevents text from collapsing to 0 width in intrinsic sizing scenarios
        self.dimensions.content.width = if container_width > 0.0 {
            text_width.min(container_width)
        } else {
            text_width // Don't clamp if containing block has no width yet
        };
        self.dimensions.content.height = run_line_height(&self.style, font_size, &metrics);
    }

    /// SET2: give every wrapped text run in `b` (the run itself, or the
    /// text inside an inline) the pitch of a line box that unites the
    /// block's `strut` with the run's own box on the baseline, when that is
    /// more than the run's line-height. Returns the run's own extents above
    /// and below the baseline, its line-height and the pitch of the LAST
    /// wrapped run (the one whose last line stays open), or `None` when
    /// nothing in `b` wrapped.
    fn set_wrapped_pitch(b: &mut LayoutBox, strut: (f32, f32)) -> Option<((f32, f32), f32, f32)> {
        let mut out = None;
        if let (BoxType::Text(_), Some(n)) = (&b.box_type, b.text_lines.as_ref().map(|l| l.len())) {
            if n > 1 {
                let own = Self::text_line_box_extents(&b.style);
                // The run's own line height, from its height. This may be
                // the second visit to a run that was not laid out again
                // (a parent's inline loop over a kept child, a second
                // measure pass): its height then already holds the pitch,
                // which is taken back out, so the same answer is written
                // every time and the run does not grow on each pass.
                let lines = n as f32;
                let lh = match b.text_line_pitch {
                    Some(pitch) => b.dimensions.content.height - (lines - 1.0) * pitch,
                    None => b.dimensions.content.height / lines,
                };
                let union = own.0.max(strut.0) + own.1.max(strut.1);
                let pitch = if union > lh + 0.01 { union } else { lh };
                b.text_line_pitch = (pitch > lh).then_some(pitch);
                b.dimensions.content.height = lh + (lines - 1.0) * pitch;
                out = Some((own, lh, pitch));
            }
        }
        for c in &mut b.children {
            if let Some(found) = Self::set_wrapped_pitch(c, strut) {
                out = Some(found);
            }
        }
        out
    }

    /// A non-atomic inline child whose text wrapped onto several line boxes:
    /// `(line count, end x of the last line relative to the container's
    /// content left, that text's line height)`. `None` when every
    /// descendant sits on one line. The last wrapped text descendant wins
    /// (it is the one the flow continues after).
    fn inline_wrapped_tail(inline: &LayoutBox, container_left: f32) -> Option<(usize, f32, f32)> {
        fn walk(b: &LayoutBox, left: f32, out: &mut Option<(usize, f32, f32)>) {
            if let (BoxType::Text(_), Some(lines)) = (&b.box_type, b.text_lines.as_ref()) {
                if let Some(last) = lines.last().filter(|_| lines.len() > 1) {
                    let end = b.dimensions.content.x - left + last.x_offset + last.width;
                    *out = Some((
                        lines.len(),
                        end.max(0.0),
                        b.text_line_pitch.unwrap_or_else(|| b.get_line_height()),
                    ));
                }
            }
            for c in &b.children {
                walk(c, left, out);
            }
        }
        let mut out = None;
        walk(inline, container_left, &mut out);
        // Laid out in flow (INLINE-MID-LINE), the inline knows how many line
        // boxes it spans and where its last line ends, across ALL its wrapped
        // runs; the last run alone undercounts when two of them wrap. The
        // pitch still comes from the last run (SET2 writes it there).
        match inline.inline_flow_end {
            Some((n, end, lh)) => Some((n, (end - container_left).max(0.0), out.map_or(lh, |o| o.2))),
            None => out,
        }
    }

    /// PRE-WRAP-NEWLINE-AT-INLINE-END: whether `b`, a non-atomic inline in the flow, ends with a
    /// preserved newline (its last content is text whose `white-space` keeps newlines and which
    /// ends with one, at any depth). That newline ends the line, so the content after the inline
    /// starts the next line box, as after a `<br>` (Chrome 148:
    /// `1 2 3<span>\n4 5\n</span>6 7 8` under pre-wrap is 123 / 45 / 678). With nothing after it,
    /// it adds no line. PRE-WRAP-NEWLINE-BEFORE-INLINE: a text run in the flow that ends with one
    /// ends the line the same way (`1 2\n<span>4</span>6 7 8` under pre-wrap is 12 / 4678; the run
    /// kept the line open when it had room).
    fn inline_ends_with_preserved_newline(b: &LayoutBox) -> bool {
        fn ends(b: &LayoutBox) -> bool {
            match &b.box_type {
                BoxType::Text(text) => {
                    matches!(
                        b.style.white_space,
                        rustkit_css::WhiteSpace::Pre
                            | rustkit_css::WhiteSpace::PreWrap
                            | rustkit_css::WhiteSpace::PreLine
                            | rustkit_css::WhiteSpace::BreakSpaces
                    ) && text.ends_with('\n')
                }
                BoxType::Inline => b.children.last().is_some_and(ends),
                _ => false,
            }
        }
        let in_flow = match b.box_type {
            BoxType::Inline => b.style.display == rustkit_css::Display::Inline,
            BoxType::Text(_) => true,
            _ => false,
        };
        in_flow && !matches!(b.position, Position::Absolute | Position::Fixed) && ends(b)
    }

    /// Whether a text child that does NOT fit the remaining line space
    /// should split across line boxes (phase-5 IFC flow) rather than drop
    /// to its own block row. IFC Slice B2 opened the split to Center/Right:
    /// closed lines get per-visual-line alignment (`align_split_close`),
    /// so "a run spanning several line boxes cannot be shifted as one
    /// child" no longer forces the block path.
    ///
    /// n49: the split applies from the line START too. The old `cursor_x >
    /// 0` gate sent a paragraph's FIRST long run down the block path, which
    /// closes every line it makes — so `<p>long text… <span>x</span> more`
    /// put the span on a fresh line under the run instead of on the run's
    /// last line (article-typography's `.highlight`; every paragraph that
    /// opens with a long run and carries a link/em/strong later — most of
    /// them). The flow path at cursor 0 is the block path with the last
    /// line left open.
    fn text_splits_inline(child: &LayoutBox, _cursor_x: f32) -> bool {
        matches!(child.box_type, BoxType::Text(_))
            && !matches!(
                child.style.white_space,
                rustkit_css::WhiteSpace::Nowrap | rustkit_css::WhiteSpace::Pre
            )
    }

    /// The character at one edge of an inline-level box's text, with its
    /// font, when shaping would run straight across that edge: the box is a
    /// text run, or a non-atomic inline with no margin/border/padding on
    /// that side whose edge child is such a box (recursively). Whitespace
    /// edges and letter-spaced runs return None.
    fn seam_edge(b: &LayoutBox, last: bool) -> Option<SeamEdge> {
        match &b.box_type {
            BoxType::Text(text) => {
                if !is_zero_length(&b.style.letter_spacing) {
                    return None;
                }
                let c = if last { text.chars().next_back() } else { text.chars().next() }?;
                if c.is_whitespace() {
                    return None;
                }
                Some(SeamEdge::new(c, &b.style))
            }
            BoxType::Inline if b.style.display == rustkit_css::Display::Inline => {
                let s = &b.style;
                let (m, p, w, bs) = if last {
                    (&s.margin_right, &s.padding_right, &s.border_right_width, s.border_right_style)
                } else {
                    (&s.margin_left, &s.padding_left, &s.border_left_width, s.border_left_style)
                };
                let no_border = is_zero_length(w) || bs == rustkit_css::BorderStyle::None;
                if !(is_zero_length(m) && is_zero_length(p) && no_border) {
                    return None;
                }
                let child = if last { b.children.last() } else { b.children.first() }?;
                Self::seam_edge(child, last)
            }
            _ => None,
        }
    }

    /// The pair kern between the text left of an inline seam and the text
    /// right of it. Blink shapes a paragraph's text across element
    /// boundaries when the font is the same, so `abc<span>xyz</span>def`
    /// kerns `c|x` and `z|d` exactly as the one run `abcxyzdef` does;
    /// RustKit shapes per text node, so the seam pair is added here as a
    /// cursor offset (width("cx") - width("c") - width("x")).
    fn seam_kern(prev: Option<&SeamEdge>, next: Option<&SeamEdge>) -> f32 {
        let (Some(a), Some(b)) = (prev, next) else {
            return 0.0;
        };
        if !a.same_font(b) {
            return 0.0;
        }
        let measure = |s: &str| {
            measure_text_with_spacing(s, &a.family, a.size, a.weight, a.style, 0.0, 0.0).width
        };
        let pair: String = [a.ch, b.ch].iter().collect();
        let k = measure(&pair) - measure(&a.ch.to_string()) - measure(&b.ch.to_string());
        // Same bound as the shaper's own kerning deltas: anything larger is
        // not a pair adjustment (a fallback face, a ligature, a probe miss).
        if k.is_finite() && k.abs() <= a.size * 0.2 {
            k
        } else {
            0.0
        }
    }

    /// Lay out a text box that STARTS MID-LINE in an inline formatting
    /// context: the first line fills the remaining width of the current
    /// line box (container width minus `first_line_offset`), subsequent
    /// lines wrap at the container's full width (CSS2 §9.4.2).
    ///
    /// Positions the box at the top of the current line box (`line_top_y`);
    /// line 0 carries `x_offset = first_line_offset`. Returns
    /// `(line_count, last_line_width)` so the block child loop can continue
    /// the last line after this run. Only called for `BoxType::Text`
    /// children whose single-line width exceeds the remaining line space.
    ///
    /// `floats` are the floats of the container's formatting context, in
    /// its content coordinates, and `first_band` the `(left, width)` band
    /// the current line box has beside them (`FloatContext::line_band`).
    /// Every line beside a float is broken at its own shortened width and
    /// starts at the band's left edge (CSS 2.1 §9.5); a line too narrow for
    /// any content stays empty and the text moves down a line. With no
    /// floats this is the plain wrap at the container width.
    fn layout_text_in_flow(
        &mut self,
        containing_block: &Dimensions,
        line_top_y: f32,
        first_line_offset: f32,
        floats: &FloatContext,
        first_band: (f32, f32),
    ) -> (usize, f32) {
        incremental::count_visit();
        let BoxType::Text(ref text) = self.box_type else {
            return (0, 0.0);
        };
        let text = text.clone();
        let container_width = containing_block.content.width;
        let (first_left, first_band_width) = first_band;
        let first_line_width = (first_band_width - first_line_offset).max(0.0);
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };

        // Lines fit with their spacing (LETTER-SPACING-BREAK).
        let (letter, word) = style_spacing_px(&self.style, font_size);
        let shaper = TextShaper::new().with_spacing(letter, word);
        let chain = FontFamilyChain::from_css_value(&self.style.font_family);
        // A run that starts at an inline cursor past the line start says so
        // explicitly: with a zero-wide container the first and full budgets
        // are both 0 and the shaper's `first < max` proxy cannot tell — it
        // glued the first grapheme onto the open line. A run at the line
        // START (n49: the flow path now takes those too) wraps as the block
        // path did — an unbreakable first word overflows its line instead
        // of leaving an empty line box above itself.
        let wrapped = if first_line_offset > 0.0 {
            shaper.wrap_text_mid_line_white_space(
                &text,
                &chain,
                self.style.font_weight,
                self.style.font_style,
                self.style.font_stretch,
                font_size,
                first_line_width,
                container_width,
                effective_word_break(&self.style),
                self.style.overflow_wrap,
                self.style.white_space,
            )
        } else {
            shaper.wrap_text_white_space(
                &text,
                &chain,
                self.style.font_weight,
                self.style.font_style,
                self.style.font_stretch,
                font_size,
                container_width,
                effective_word_break(&self.style),
                self.style.overflow_wrap,
                self.style.white_space,
            )
        };
        let lines = match wrapped {
            Ok(lines) if !lines.is_empty() => lines,
            _ => {
                // Shaping failed — fall back to the block path's layout.
                self.layout_text(text, containing_block);
                return (1, self.dimensions.content.width);
            }
        };

        // The run's extents across all its lines (fallback faces included),
        // so the line height matches what `render_text` derives from
        // measuring the same text.
        let mut run_metrics = TextMetrics::default();
        for line in &lines {
            run_metrics.ascent = run_metrics.ascent.max(line.ascent());
            run_metrics.descent = run_metrics.descent.max(line.descent());
            for run in &line.runs {
                run_metrics.leading = run_metrics.leading.max(run.metrics.leading);
            }
        }
        let line_height = run_line_height(&self.style, font_size, &run_metrics);

        // Lines beside floats: re-broken one line at a time, each at its
        // own band. Only collapsible white space (`normal`) takes this path;
        // preserved spaces and forced breaks keep the plain wrap.
        let rel_top = line_top_y - containing_block.content.y;
        let beside_floats = !floats.is_empty()
            && rel_top < floats.clear_all()
            && self.style.white_space == rustkit_css::WhiteSpace::Normal
            && !text.contains(['\n', '\r']);
        let banded = if beside_floats {
            self.wrap_beside_floats(
                &text,
                &shaper,
                &chain,
                font_size,
                line_height,
                rel_top,
                first_line_offset,
                first_band,
                floats,
                container_width,
            )
        } else {
            None
        };
        let text_lines: Vec<TextLine> = match banded {
            Some(banded) => banded
                .into_iter()
                .map(|(text, width, x_offset)| TextLine {
                    text,
                    width,
                    x_offset,
                    justify_space: 0.0,
                })
                .collect(),
            None => lines
                .iter()
                .enumerate()
                .map(|(i, l)| TextLine {
                    text: l.text(),
                    width: shaper.spaced_width(l),
                    x_offset: if i == 0 {
                        first_left + first_line_offset
                    } else {
                        0.0
                    },
                    justify_space: 0.0,
                })
                .collect(),
        };
        let line_count = text_lines.len();
        let last_width = text_lines.last().map(|l| l.width).unwrap_or(0.0);
        self.text_lines = Some(text_lines);
        self.text_line_pitch = None;
        self.text_flow_first_offset = Some(first_line_offset);
        self.dimensions.content.x = containing_block.content.x;
        self.dimensions.content.y = line_top_y;
        self.dimensions.content.width = container_width;
        self.dimensions.content.height = line_count as f32 * line_height;
        (line_count, last_width)
    }

    /// `layout_text_in_flow` beside floats: break `text` one line at a time,
    /// each line at the width its band leaves (CSS 2.1 §9.5), until the
    /// lines pass the last float; the rest wraps at the full width in one
    /// go. Returns `(text, width, x_offset)` per line, `x_offset` from the
    /// container's content left. A line where the band is narrowed and not
    /// even one word fits is left empty and the text moves down one line
    /// (§9.5.1: a shortened line box too narrow for its content moves
    /// down; Blink moves it to the next float edge, this moves it by line
    /// heights). `None` if shaping fails (the caller keeps the plain wrap).
    #[allow(clippy::too_many_arguments)]
    fn wrap_beside_floats(
        &self,
        text: &str,
        shaper: &TextShaper,
        chain: &FontFamilyChain,
        font_size: f32,
        line_height: f32,
        rel_top: f32,
        first_line_offset: f32,
        first_band: (f32, f32),
        floats: &FloatContext,
        container_width: f32,
    ) -> Option<Vec<(String, f32, f32)>> {
        let s = &self.style;
        let wrap = |rest: &str, first: f32, max: f32, mid_line: bool| {
            if mid_line {
                shaper.wrap_text_mid_line_white_space(
                    rest,
                    chain,
                    s.font_weight,
                    s.font_style,
                    s.font_stretch,
                    font_size,
                    first,
                    max,
                    effective_word_break(s),
                    s.overflow_wrap,
                    s.white_space,
                )
            } else {
                shaper.wrap_text_white_space(
                    rest,
                    chain,
                    s.font_weight,
                    s.font_style,
                    s.font_stretch,
                    font_size,
                    max,
                    effective_word_break(s),
                    s.overflow_wrap,
                    s.white_space,
                )
            }
        };
        let clear_y = floats.clear_all();
        let mut out: Vec<(String, f32, f32)> = Vec::new();
        let mut pos = 0usize;
        let mut k = 0usize;
        loop {
            if k > 0 {
                // Collapsible spaces at a soft break are consumed by it.
                let skip = text[pos..].len() - text[pos..].trim_start_matches(' ').len();
                pos += skip;
            }
            if pos >= text.len() || k > 10_000 {
                break;
            }
            let rest = &text[pos..];
            let y = rel_top + k as f32 * line_height;
            let first = k == 0;
            let offset = if first { first_line_offset } else { 0.0 };
            let mid_line = first && first_line_offset > 0.0;
            let (left, band_width) = if first {
                first_band
            } else {
                floats.line_band(y, line_height, container_width)
            };
            let width = (band_width - offset).max(0.0);
            if y >= clear_y {
                // Past every float: the rest wraps at the full width.
                let lines = wrap(rest, width, container_width, mid_line).ok()?;
                for (i, l) in lines.iter().enumerate() {
                    let x = if i == 0 { left + offset } else { 0.0 };
                    out.push((l.text(), l.width, x));
                }
                break;
            }
            let lines = wrap(rest, width, width, mid_line).ok()?;
            let Some(l0) = lines.first() else { break };
            let narrowed = band_width < container_width - 0.5;
            let empty = l0.end_offset <= l0.start_offset;
            if empty || (narrowed && l0.width > width + 0.5) {
                out.push((String::new(), 0.0, left + offset));
                k += 1;
                continue;
            }
            out.push((l0.text(), l0.width, left + offset));
            pos += l0.end_offset;
            k += 1;
        }
        Some(out)
    }

    /// Layout a replaced element (image), resolving percentage heights
    /// against `containing_block.content.height`.
    #[cfg(test)]
    fn layout_image(
        &mut self,
        natural_width: f32,
        natural_height: f32,
        containing_block: &Dimensions,
    ) {
        self.layout_image_in(
            natural_width,
            natural_height,
            containing_block,
            Some(containing_block.content.height),
        );
    }

    /// Layout a replaced element (image). `percent_height_base` is the
    /// containing block's DEFINITE content height; `None` means it has none.
    /// On the flow path `containing_block.content.height` is the parent's
    /// cursor, not its height, so a percentage read from it resolved against
    /// the line position: google's logo (`max-height: 100%`, first in its
    /// block) came out 0x0. A percentage of an indefinite height is `auto`
    /// for `height` and `none` for `max-height` (CSS 2.1 §10.5, §10.7).
    fn layout_image_in(
        &mut self,
        natural_width: f32,
        natural_height: f32,
        containing_block: &Dimensions,
        percent_height_base: Option<f32>,
    ) {
        // A replaced element carries its own box decoration. Until 2026-08-22
        // this function left margin/border/padding at zero, so `border_box()`
        // WAS the content box and an image at its natural size never gained
        // its border: images-intrinsic test1 (100x100 natural,
        // `border: 1px solid red`) measured 100 where Chrome builds 102.
        // The eleven sized tests on that page hid it — under the corpus's
        // `box-sizing: border-box` a specified size IS the border box, so a
        // renderer that ignores the border and one that subtracts it agree
        // on every box except the `auto` one.
        let cb_width = containing_block.content.width;
        {
            // Through `length_to_px`, which knows the box's font size and the
            // viewport: `to_px(16.0, 16.0, ..)` took `2vw` padding for 0.
            let px = |l: &Length| self.length_to_px(l, cb_width);
            let edges = |t, r, b, l| EdgeSizes {
                top: px(t),
                right: px(r),
                bottom: px(b),
                left: px(l),
            };
            let st = &self.style;
            let margin = edges(
                &st.margin_top,
                &st.margin_right,
                &st.margin_bottom,
                &st.margin_left,
            );
            let border = edges(
                &st.border_top_width,
                &st.border_right_width,
                &st.border_bottom_width,
                &st.border_left_width,
            );
            let padding = edges(
                &st.padding_top,
                &st.padding_right,
                &st.padding_bottom,
                &st.padding_left,
            );
            let d = &mut self.dimensions;
            d.margin = margin;
            d.border = border;
            d.padding = padding;
        }
        let horizontal_decoration = self.dimensions.border.left
            + self.dimensions.border_with_gutter().right
            + self.dimensions.padding.left
            + self.dimensions.padding.right;
        let vertical_decoration = self.dimensions.border.top
            + self.dimensions.border_with_gutter().bottom
            + self.dimensions.padding.top
            + self.dimensions.padding.bottom;
        let border_box_sizing = self.style.box_sizing == BoxSizing::BorderBox;

        // Calculate explicit dimensions from style. Every specified size below
        // (width/height and the maxima) is converted to a CONTENT size, since
        // that is what the intrinsic-sizing rules and `dimensions.content` are
        // expressed in; `auto` stays absent and takes the natural size.
        let explicit_width = replaced_content_size(
            self.replaced_length(&self.style.width, Some(cb_width)),
            horizontal_decoration,
            border_box_sizing,
        );

        let explicit_height = replaced_content_size(
            self.replaced_length(&self.style.height, percent_height_base),
            vertical_decoration,
            border_box_sizing,
        );
        // Which axes the page left to the ratio: a minimum that grows the
        // other axis takes these along and leaves a specified size alone.
        let (width_is_auto, height_is_auto) = (explicit_width.is_none(), explicit_height.is_none());
        // No natural ratio (`NO_RATIO_KEY_PREFIX`): an axis the page left `auto` is its
        // natural size, and nothing below scales one axis by the other.
        let no_ratio = matches!(&self.box_type, BoxType::Image { url, .. } if key_has_no_ratio(url))
            && self.style.aspect_ratio.is_none();
        let (explicit_width, explicit_height, width_is_auto, height_is_auto) = if no_ratio {
            (
                Some(explicit_width.unwrap_or(natural_width)),
                Some(explicit_height.unwrap_or(natural_height)),
                false,
                false,
            )
        } else {
            (explicit_width, explicit_height, width_is_auto, height_is_auto)
        };

        // A specified `aspect-ratio` replaces the natural ratio before the
        // intrinsic-sizing rules run, so a missing axis is derived from the
        // ratio rather than from the image's own proportions.
        let (explicit_width, explicit_height) = preferred_ratio_sizes(
            explicit_width,
            explicit_height,
            if natural_width > 0.0 {
                Some(natural_width)
            } else {
                None
            },
            // `auto <ratio>`: the natural ratio wins when there is one.
            if self.style.aspect_ratio_auto && natural_width > 0.0 && natural_height > 0.0 {
                None
            } else {
                self.style.aspect_ratio
            },
            horizontal_decoration,
            vertical_decoration,
            border_box_sizing,
        );

        // Determine final dimensions using intrinsic size calculation
        let (mut width, mut height) = crate::images::calculate_intrinsic_size(
            if natural_width > 0.0 {
                Some(natural_width)
            } else {
                None
            },
            if natural_height > 0.0 {
                Some(natural_height)
            } else {
                None
            },
            explicit_width,
            explicit_height,
            containing_block.content.width,
        );

        // CSS 2.1 §10.4: max-width/max-height constrain replaced elements while
        // preserving the aspect ratio (max-width applied first, then max-height,
        // matching the constraint-violation table for the common cases).
        let max_width = replaced_content_size(
            self.replaced_length(&self.style.max_width, Some(cb_width)),
            horizontal_decoration,
            border_box_sizing,
        );
        let max_height = replaced_content_size(
            self.replaced_length(&self.style.max_height, percent_height_base),
            vertical_decoration,
            border_box_sizing,
        );
        // A specified height stays when `max-width` narrows the box: only a
        // height the page left to the ratio follows the clamp (IMG1; Chrome
        // 148: `width=300 height=100` under `max-width: 100%` in a 200px
        // box is 200x100, not 200x67). The `max-height` clamp below still
        // scales any width: an inline `<svg>` with a viewBox and no size
        // carries `width: 100%` as its stand-in for `auto`.
        if let Some(mw) = max_width {
            if width > mw && width > 0.0 {
                height = if height > 0.0 && height_is_auto {
                    mw * height / width
                } else {
                    height
                };
                width = mw;
            }
        }
        if let Some(mh) = max_height {
            if height > mh && height > 0.0 {
                width = if width > 0.0 && !no_ratio {
                    mh * width / height
                } else {
                    width
                };
                height = mh;
            }
        }

        // `min-width` and `min-height` (CSS 2.1 §10.4, §10.7), which were not
        // read here at all. A minimum wins over a maximum, and an axis the
        // page left `auto` follows the grown one across the ratio; a
        // specified axis stays (measured: `width: 16px; min-width: 2em` at a
        // 14px font is 28x28, `16px x 16px; min-height: 32px` is 16x32).
        let min_width = replaced_content_size(
            self.replaced_length(&self.style.min_width, Some(cb_width)),
            horizontal_decoration,
            border_box_sizing,
        );
        let min_height = replaced_content_size(
            self.replaced_length(&self.style.min_height, percent_height_base),
            vertical_decoration,
            border_box_sizing,
        );
        if let Some(mw) = min_width {
            if width < mw {
                if height_is_auto && width > 0.0 {
                    height = mw * height / width;
                }
                width = mw;
            }
        }
        if let Some(mh) = min_height {
            if height < mh {
                if width_is_auto && height > 0.0 {
                    width = mh * width / height;
                }
                height = mh;
            }
        }

        // Position within containing block. The CONTENT box sits inside this
        // element's own margin/border/padding, so the BORDER box starts at the
        // containing block's content edge — the same offsets
        // `calculate_block_position` applies to a block box.
        self.dimensions.content.x = containing_block.content.x
            + self.dimensions.margin.left
            + self.dimensions.border.left
            + self.dimensions.padding.left;
        self.dimensions.content.y = containing_block.content.y
            + containing_block.content.height
            + self.dimensions.margin.top
            + self.dimensions.border.top
            + self.dimensions.padding.top;
        self.dimensions.content.width = width;
        self.dimensions.content.height = height;
        self.layout_replaced_overlay();
    }

    /// A replaced box's only children are a media element's controls (MEDIA-AVF M1
    /// step 5, a user-agent shadow tree): they are laid out as blocks in its content
    /// box, which is final, and never size it. A later move of the box moves them
    /// (`shift_subtree`).
    pub(crate) fn layout_replaced_overlay(&mut self) {
        if self.children.is_empty() {
            return;
        }
        let content = self.dimensions.content;
        // The controls fill the box: their root is as tall as the box's content,
        // which is definite here whatever the element's own `height` says (an
        // `<audio>`'s is `auto`).
        for child in &mut self.children {
            child.style.height = Length::Px(content.height);
        }
        self.layout_block_children(Some(content.height));
        self.dimensions.content = content;
    }

    /// The content width of a replaced box whose `width` is `auto`, where no
    /// containing block works it out (`layout_image_in` does that for a box
    /// in flow): a flex base size and a min/max-content contribution. The
    /// USED height crosses the natural ratio (css-sizing-4 "transferred
    /// size"): `height` bounded by `max-height` and then `min-height`, or
    /// the natural height bounded the same way (CSS 2.1 §10.4, §10.7). A
    /// box whose height nothing changes is its natural width. `None` for a
    /// box that is not replaced, has no natural width, or whose width the
    /// page gave.
    ///
    /// `percent_height_base` is what a percentage `height`, `min-height` or
    /// `max-height` refers to, when the caller knows it: a flex container's
    /// definite cross size. With `None` a percentage counts as `auto`.
    ///
    /// The flex pass and the width estimators each read `natural_width`
    /// alone, or nothing: reddit's wordmark (`<svg viewBox="0 0 514 149"
    /// style="height: 22px">`) was 514 wide as a row item and 0 wide to the
    /// flex link around it, for Chrome's 75.89.
    pub(crate) fn replaced_auto_content_width(&self, percent_height_base: Option<f32>) -> Option<f32> {
        let BoxType::Image {
            natural_width,
            natural_height,
            ..
        } = &self.box_type
        else {
            return None;
        };
        if !matches!(self.style.width, Length::Auto) || *natural_width <= 0.0 {
            return None;
        }
        // No natural ratio: the height never reaches the width.
        if matches!(&self.box_type, BoxType::Image { url, .. } if key_has_no_ratio(url)) && self.style.aspect_ratio.is_none() {
            return Some(*natural_width);
        }
        let s = &self.style;
        let vertical_decoration = [&s.padding_top, &s.padding_bottom, &s.border_top_width, &s.border_bottom_width]
            .iter()
            .map(|l| self.length_to_px(l, 0.0))
            .sum();
        if *natural_height <= 0.0 {
            return Some(*natural_width);
        }
        let content_height = |length: &Length| {
            replaced_content_size(
                self.replaced_length(length, percent_height_base),
                vertical_decoration,
                s.box_sizing == BoxSizing::BorderBox,
            )
        };
        // §10.7: the maximum first, then the minimum, so the minimum wins.
        let bounded = |h: f32| {
            let h = content_height(&s.max_height).map_or(h, |max| h.min(max));
            content_height(&s.min_height).map_or(h, |min| h.max(min))
        };
        let used_height = bounded(content_height(&s.height).unwrap_or(*natural_height));
        Some(if (used_height - natural_height).abs() < 0.005 {
            *natural_width
        } else {
            used_height * natural_width / natural_height
        })
    }

    /// Whether `height`, `min-height` or `max-height` is a percentage that
    /// `replaced_auto_content_width` could not resolve. Its answer is then
    /// the natural width, which is right for a size the box may still be
    /// given and wrong as a minimum: `header { display: flex; height: 60px }
    /// img { height: 100% }` could not shrink below its natural 514.
    pub(crate) fn replaced_height_percentage_is_unresolved(&self, percent_height_base: Option<f32>) -> bool {
        let s = &self.style;
        percent_height_base.is_none()
            && [&s.height, &s.min_height, &s.max_height]
                .iter()
                .any(|l| matches!(l, Length::Percent(_)))
    }

    /// A specified size on a replaced element in pixels, or `None` for
    /// `auto`. `percent_base` is what a percentage refers to; `None` means
    /// that base is indefinite, and a percentage of it is `auto` (`none` for a
    /// maximum). Until 2026-10-07 only `px` and percentages were read here,
    /// so `svg { width: 1em; height: 1em }`, the usual way to size an icon to
    /// its text, came out at the viewBox size.
    fn replaced_length(&self, length: &Length, percent_base: Option<f32>) -> Option<f32> {
        match length {
            Length::Auto | Length::FitContent => None,
            Length::Px(px) => Some(*px),
            Length::Percent(pct) => percent_base.map(|base| pct / 100.0 * base),
            Length::Em(_)
            | Length::Rem(_)
            | Length::Vw(_)
            | Length::Vh(_)
            | Length::Vmin(_)
            | Length::Vmax(_) => Some(self.length_to_px(length, 0.0)),
            // These may hold a percentage. Against an indefinite base it
            // counts as zero, and a result that is not positive is `auto`.
            Length::Min(_) | Length::Max(_) | Length::Clamp(_) | Length::Calc(_) => {
                let px = self.length_to_px(length, percent_base.unwrap_or(0.0));
                (percent_base.is_some() || px > 0.0).then_some(px)
            }
            _ => None,
        }
    }

    /// Layout a form control (input, button, textarea, etc.)
    /// Layout a form control. `percent_height_base` is the containing block's
    /// definite content height, as for `layout_image_in`: the height of
    /// `containing_block` itself is the parent's flow cursor on the flow path.
    /// The padding + border (horizontal, vertical) a content-box text
    /// control adds around an author width/height (CH2.B17); `(0, 0)` for
    /// `box-sizing: border-box` and every other control. Chrome 143 UA:
    /// text input `padding: 1px 2px; border: 2px inset`, textarea
    /// `padding: 2px; border: 1px solid`, `type=search` border-box. A side
    /// the author left unset (`Length::Zero`) takes the UA value; a side
    /// whose border style is `none` has no border.
    pub(crate) fn content_box_control_extra(&self, control: &FormControlType, cb_width: f32) -> (f32, f32) {
        if self.style.box_sizing == BoxSizing::BorderBox {
            return (0.0, 0.0);
        }
        self.control_edge_extent(control, cb_width)
    }

    /// The horizontal and vertical extent of a text control's padding and
    /// border (the author's where set, Chrome's UA values where not),
    /// whatever its `box-sizing`: the least its border box can be.
    /// `(0, 0)` for every other control.
    pub(crate) fn control_edge_extent(&self, control: &FormControlType, cb_width: f32) -> (f32, f32) {
        let (ua_pad_v, ua_pad_h, ua_border) = match control {
            FormControlType::TextInput { input_type, .. } => {
                let t = input_type.to_ascii_lowercase();
                if !matches!(t.as_str(), "" | "text" | "password" | "email" | "url" | "tel" | "number") {
                    return (0.0, 0.0);
                }
                (1.0, 2.0, 2.0)
            }
            FormControlType::TextArea { .. } => (2.0, 2.0, 1.0),
            _ => return (0.0, 0.0),
        };
        let pad = |l: &Length, ua: f32| match l {
            Length::Zero => ua,
            other => self.length_to_px(other, cb_width),
        };
        // `border: none` / `border-style: none` is the only way the style
        // is None (the computed default is Solid), so test it first.
        let border = |w: &Length, s: BorderStyle| {
            if s == BorderStyle::None {
                0.0
            } else if matches!(w, Length::Zero) {
                ua_border
            } else {
                self.length_to_px(w, cb_width)
            }
        };
        let st = &self.style;
        (
            pad(&st.padding_left, ua_pad_h)
                + pad(&st.padding_right, ua_pad_h)
                + border(&st.border_left_width, st.border_left_style)
                + border(&st.border_right_width, st.border_right_style),
            pad(&st.padding_top, ua_pad_v)
                + pad(&st.padding_bottom, ua_pad_v)
                + border(&st.border_top_width, st.border_top_style)
                + border(&st.border_bottom_width, st.border_bottom_style),
        )
    }

    fn layout_form_control(
        &mut self,
        control: FormControlType,
        containing_block: &Dimensions,
        percent_height_base: Option<f32>,
    ) {
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };

        let (intrinsic_width, intrinsic_height) = form_control_intrinsic_size(&self.style, &control);

        // CSS 2.1 §10.1: a `position: fixed` control's containing block is
        // the viewport, so its percentages resolve against the viewport, not
        // against the box that laid it out (whose height here is its flow
        // cursor). A fixed `<input>` with `height: 50%` was its intrinsic
        // 19px against Chromium's half viewport (CH2.B13). Bare unit trees
        // with no viewport keep the passed block.
        let fixed_viewport = (self.position == Position::Fixed
            && self.viewport.0 > 0.0
            && self.viewport.1 > 0.0)
            .then_some(self.viewport);
        let width_base = fixed_viewport.map_or(containing_block.content.width, |v| v.0);
        let percent_height_base = match fixed_viewport {
            Some(v) => Some(v.1),
            None => percent_height_base,
        };

        // Override with explicit CSS dimensions if specified, but always fall back to intrinsic
        // if the explicit value resolves to zero (e.g., percent of zero-height container)
        // CH2.B17: Chrome's UA sheet leaves text inputs and textareas
        // `box-sizing: content-box`, so an author width/height sizes the
        // content box and the border box adds padding and border; the
        // content rect here IS the border box, so add them.
        let (extra_w, extra_h) = self.content_box_control_extra(&control, width_base);

        let width = match self.style.width {
            Length::Px(px) if px > 0.0 => px + extra_w,
            Length::Percent(pct) => {
                let resolved = pct / 100.0 * width_base;
                if resolved > 0.0 {
                    resolved + extra_w
                } else {
                    intrinsic_width
                }
            }
            Length::Em(em) if em > 0.0 => em * font_size + extra_w,
            // css-sizing-3 §3.1: a button's `min-content` is its longest word plus the horizontal
            // padding and border (Chrome 148: "Medium Button" 72.91, where max-content is 123.61).
            Length::Auto if self.style.width_min_content && matches!(control, FormControlType::Button { .. }) => {
                crate::grid::form_control_min_content_width(&self.style, &control)
            }
            Length::Auto | Length::Zero => intrinsic_width,
            // `vw`, `rem`, `calc()` and the rest: only px/%/em were read, so
            // a `width: calc(25vw + 10px)` button kept its intrinsic width
            // (CH2.B13).
            ref other => {
                let resolved = self.length_to_px(other, width_base);
                if resolved > 0.0 {
                    resolved + extra_w
                } else {
                    intrinsic_width
                }
            }
        };

        // A drop-down select is `box-sizing: border-box` (the UA's), so an author width sizes its
        // border box, which is never narrower than its horizontal padding + border: Chrome for
        // Testing 148 builds `width: 100%` in a 0px block as that floor (chrome.html's collapsed
        // sidebar: 24, where the intrinsic-width fallback above built 105), and 100% of 10px as
        // 24 too. An auto width stays intrinsic. Author `box-sizing` is not read: RustKit's
        // computed default is `content-box` for every element, so an author `content-box` on a
        // select (where Chrome would add the padding and border) cannot be told apart from none
        // until the UA sheet sets the select's `border-box`; nothing pins it yet.
        let width = match (&control, &self.style.width) {
            (FormControlType::Select { size, .. }, w) if *size <= 1 && !matches!(w, Length::Auto | Length::Zero) => {
                let [_, right, _, left] = self.drop_down_edges(font_size);
                let resolved = match w {
                    Length::Percent(pct) => pct / 100.0 * width_base,
                    other => self.length_to_px(other, width_base),
                };
                resolved.max(left + right)
            }
            _ => width,
        };

        let height = match self.style.height {
            Length::Px(px) if px > 0.0 => px + extra_h,
            // CSS 2.1 §10.5: `auto` under a content-sized parent.
            Length::Percent(_) if fixed_viewport.is_none() && self.percent_height_computes_to_auto() => {
                intrinsic_height
            }
            Length::Percent(pct) => {
                // The parent's definite height where the caller knows one. The
                // containing block's own height is the flow cursor (zero on a
                // line), so until 2026-10-07 `height: 100%` on a control was
                // its intrinsic height: ebay's search input sat 22.8px tall in
                // a 40px slot.
                let base = percent_height_base.unwrap_or(containing_block.content.height);
                let resolved = pct / 100.0 * base;
                // CRITICAL: Fall back to intrinsic height if percent resolves to 0
                // This fixes form controls in flex containers before flex layout runs
                if resolved > 0.0 {
                    resolved + extra_h
                } else {
                    intrinsic_height
                }
            }
            Length::Em(em) if em > 0.0 => em * font_size + extra_h,
            Length::Auto | Length::Zero => intrinsic_height,
            // `vh`, `rem`, `calc()` and the rest, as for the width: an
            // `<input>` with `height: 50vh` was 19 tall (Chromium 300).
            ref other => {
                let base = percent_height_base.unwrap_or(containing_block.content.height);
                let resolved = self.length_to_px(other, base);
                if resolved > 0.0 {
                    resolved + extra_h
                } else {
                    intrinsic_height
                }
            }
        };

        // CSS 2.1 §10.4 / §10.7: min/max sizes clamp a control as any box,
        // max first, then min (min wins). They name the same box `width`
        // and `height` do, so a content-box text control adds its padding
        // and border (CH2.B17b: `min-width: 60px` was ignored, 28 wide where
        // Chromium builds 68; `max-width: 40px` left a 100px input 108).
        // A percentage height against an indefinite base does not apply.
        let clamp = |size: f32, min: &Length, max: &Length, base: Option<f32>, extra: f32| {
            let mut size = size;
            if let Some(mx) = self.replaced_length(max, base) {
                size = size.min(mx + extra);
            }
            if let Some(mn) = self.replaced_length(min, base) {
                size = size.max(mn + extra);
            }
            size
        };
        let width = clamp(width, &self.style.min_width, &self.style.max_width, Some(width_base), extra_w);
        let height = clamp(height, &self.style.min_height, &self.style.max_height, percent_height_base, extra_h);

        // CSS Sizing 3 §3: the content box is floored at zero, so the
        // border box is never smaller than the control's padding plus
        // border, whichever box the author's lengths name. A content-box
        // control gets that from `extra` above; a `box-sizing: border-box`
        // one has `extra` 0, and `max-width: 10px` on 20px padding and 3px
        // borders made a 10px box where Chromium builds 46 (#985 R1 HOLD).
        let (edges_w, edges_h) = self.control_edge_extent(&control, width_base);
        let width = width.max(edges_w);
        let height = height.max(edges_h);

        // CB3d: a button's label wraps inside its border box when the width is narrower than the
        // label (a fixed `width`, `min-content`, a flexed or stretched width), one more line height
        // per line (Chrome 148: "Medium Button" in `width: 120px` is 42 tall, 24 on one line).
        // `white-space: nowrap`/`pre` keep one line; an author `height` is the author's.
        let height = match &control {
            FormControlType::Button { label, .. } if matches!(self.style.height, Length::Auto | Length::Zero) => {
                let (pad_sides, border_sides) = button_box_sides(&self.style, font_size);
                let inner = (width - pad_sides[1] - pad_sides[3] - border_sides[1] - border_sides[3]).max(0.0);
                let lines = crate::grid::wrapped_line_count(label, &self.style, inner);
                let line = (intrinsic_height - pad_sides[0] - pad_sides[2] - border_sides[0] - border_sides[2]).max(0.0);
                height.max(intrinsic_height + (lines.saturating_sub(1)) as f32 * line)
            }
            _ => height,
        };

        // Author margins are part of the control's margin box: the line box
        // advances by them and its height counts them (css-selectors §4/§6:
        // `input{margin:4px 0}` / `button{margin:4px}` rows built 37.5/33.5
        // where Chrome builds 43/39 — the margins were never resolved, so
        // margin_box() was the bare rect). The blob/composed height above is
        // the BORDER box, so padding/border stay folded into content here.
        let cw = width_base;
        self.dimensions.margin.top = self.length_to_px(&self.style.margin_top, cw);
        self.dimensions.margin.bottom = self.length_to_px(&self.style.margin_bottom, cw);
        self.dimensions.margin.left = self.length_to_px(&self.style.margin_left, cw);
        self.dimensions.margin.right = self.length_to_px(&self.style.margin_right, cw);

        // Position within containing block (the inline path re-places the
        // box from its margin edge; the block path lands here).
        self.dimensions.content.x = containing_block.content.x + self.dimensions.margin.left;
        self.dimensions.content.y = containing_block.content.y
            + containing_block.content.height
            + self.dimensions.margin.top;
        self.dimensions.content.width = width;
        self.dimensions.content.height = height;
    }

    /// Space the line-box strut leaves under an inline-level replaced element
    /// sitting on the baseline: font descent plus half-leading (CSS 2.1 §10.8).
    /// Approximation until a real line-box model exists — without it, a block
    /// containing a lone inline <img> is measurably shorter than Chrome's
    /// (the fixture-visible symptom: every .container ~6px short, compounding
    /// down the page). Computed from the CONTAINER's font/line-height, since
    /// the strut belongs to the line box, not the image.
    /// True when this inline-level box's baseline is its bottom margin edge
    /// (CSS2 §10.8.1): replaced elements (images), and atomic inlines with no
    /// in-flow line boxes. The line box then extends below the box by the
    /// strut's descent + half-leading; boxes with in-flow content carry their
    /// own below-baseline part inside their margin height instead.
    fn baseline_is_bottom_edge(&self) -> bool {
        if matches!(self.box_type, BoxType::Image { .. }) {
            return true;
        }
        // BARE form controls carry a SYNTHETIC baseline — the inner text
        // line's baseline (HTML UA behavior; Chrome CfT-148) — not their
        // bottom margin edge. Their below-baseline part lives INSIDE the
        // border box (form_control_baseline_hang), so the line must not
        // extend the strut descent under them: bottom-edge treatment made
        // every control line strut_descent too tall (input rows 25 vs Chrome
        // 24, a fixed 50px button line 56 vs Chrome 50), compounding per row.
        // Checkbox / radio have no inner text line: their baseline is the
        // bottom margin edge (Blink), so the strut hangs below them and a
        // sibling label's text drops to that baseline — css-selectors §4:
        // 20px checkbox + "Checkbox" label is a 23px line with the label's
        // top at +6 in Chrome.
        // Every other control (bare OR author-padded) uses the hang model.
        // Author-padded controls used to keep the bottom-edge model because
        // it "measured closer" (line 39 vs 30.3 for the pad-8 buttons) —
        // that calibration was made while the controls' MARGINS were never
        // resolved (n43); with the 4px margins in the margin box, the hang
        // model builds Chrome's 39 and the bottom-edge model overshoots to
        // 41.5 (margin box + strut descent).
        // A textarea is a scroll container (Chrome's UA `overflow: auto`),
        // so like any inline-block whose overflow is not visible its
        // baseline is the bottom margin edge (CSS2 §10.8.1) — n53
        // form-controls: a bare 32px textarea alone on a line builds a 38px
        // line in Chrome (the strut's descent hangs below it); the hang
        // model built 32 and slid every section below by 6.
        if let BoxType::FormControl(control) = &self.box_type {
            return matches!(
                control,
                FormControlType::Checkbox { .. }
                    | FormControlType::Radio { .. }
                    | FormControlType::TextArea { .. }
            );
        }
        if !self.style.display.is_atomic_inline() {
            return false;
        }
        // An inline-block with in-flow line boxes sits on its LAST line's
        // baseline (inline_block_baseline_y); one with none, or with an
        // overflow other than visible, on its bottom margin edge. The
        // overflow clause is CSS2 §10.8.1's and applies to inline-block
        // ONLY: an inline-flex/grid scroll container keeps its content
        // baseline (Blink ShouldIgnoreOverflowPropertyForInlineBlockBaseline
        // — about's `a.sponsor-btn { display: inline-flex; overflow: hidden }`
        // hung a strut descent under itself and shifted the page 3.4px).
        if self.children.is_empty() {
            return true;
        }
        let clipped = self.style.overflow_x != rustkit_css::Overflow::Visible
            || self.style.overflow_y != rustkit_css::Overflow::Visible;
        (clipped && self.style.display == rustkit_css::Display::InlineBlock)
            || self.inline_block_baseline_y().is_none()
    }

    /// CSS2 §10.8.1: the baseline of an inline-block with in-flow content is
    /// the baseline of its last line box — the last in-flow text run's last
    /// line (a wrapped `<label>` hangs its single-line siblings off its
    /// SECOND line), or, through nested blocks, the last descendant that
    /// carries a baseline (text, control, image). None when no in-flow
    /// descendant does (bottom-edge fallback). Absolute y in the box's
    /// current geometry — read BEFORE the box is shifted.
    fn inline_block_baseline_y(&self) -> Option<f32> {
        match self.last_line_baseline() {
            LineBaseline::At(y) => Some(y),
            LineBaseline::Stop | LineBaseline::None => None,
        }
    }

    /// Whether a block-level child is a block-flow scroll container: an
    /// `overflow` other than `visible` or `clip`, not a flex or grid
    /// container, not an atomic inline (those have their own baseline rule).
    fn is_block_flow_scroll_container(&self) -> bool {
        !self.style.display.is_atomic_inline()
            && !self.style.display.is_flex()
            && !self.style.display.is_grid()
            && [self.style.overflow_x, self.style.overflow_y]
                .iter()
                .any(|o| !matches!(o, rustkit_css::Overflow::Visible | rustkit_css::Overflow::Clip))
    }

    /// `inline_block_baseline_y`'s search. A scroll container's lines are
    /// not the box's (Chrome 148). In block flow the search ends at a
    /// block-flow scroll container, the last in-flow child or one nested in
    /// it, even an empty one, and even with lines in an earlier child:
    /// `Stop`, the bottom margin edge. A flex scroll container in block flow
    /// is passed over. A flex item that is a scroll container keeps its
    /// content's baseline clamped to its border box; one that ends in a
    /// block-flow scroll container has none (§8.5 then synthesizes one). netflix's FAQ answers are
    /// `overflow: hidden; max-height: 0` blocks in an inline-flex column:
    /// the hidden answers' last line set the baseline 54 px down and the
    /// line under the FAQ grew by it.
    fn last_line_baseline(&self) -> LineBaseline {
        let flex = self.style.display.is_flex();
        let grid = self.style.display.is_grid();
        for c in self.children.iter().rev() {
            if matches!(c.position, Position::Absolute | Position::Fixed)
                || c.float != Float::None
                || c.style.display == rustkit_css::Display::None
            {
                continue;
            }
            match &c.box_type {
                BoxType::Text(_) => {
                    let fs = match c.style.font_size {
                        Length::Px(px) => px,
                        _ => 16.0,
                    };
                    let m = measure_text_advanced(
                        "x",
                        &c.style.font_family,
                        fs,
                        c.style.font_weight,
                        c.style.font_style,
                    );
                    let (ascent, descent) = if m.ascent > 0.0 {
                        (m.ascent, m.descent)
                    } else {
                        (fs * 0.8, fs * 0.2)
                    };
                    let line_h = resolve_line_height(&c.style, fs);
                    let half_leading = half_leading(line_h, ascent, descent);
                    // Last line's baseline: the run's bottom minus the
                    // below-baseline part of one line (paint seats each
                    // line at content.y + i * line-height).
                    let bottom = c.dimensions.content.y + c.dimensions.content.height;
                    return LineBaseline::At(bottom - (half_leading + descent));
                }
                BoxType::FormControl(_) => {
                    let mb = c.dimensions.margin_box();
                    let hang = if c.baseline_is_bottom_edge() {
                        0.0
                    } else {
                        c.form_control_baseline_hang()
                    };
                    return LineBaseline::At(mb.y + mb.height - hang);
                }
                BoxType::Image { .. } => {
                    let mb = c.dimensions.margin_box();
                    return LineBaseline::At(mb.y + mb.height);
                }
                BoxType::LineBreak => continue,
                _ => {
                    if c.style.display.is_atomic_inline() && c.baseline_is_bottom_edge() {
                        let mb = c.dimensions.margin_box();
                        return LineBaseline::At(mb.y + mb.height);
                    }
                    // A flex item that is a scroll container keeps the
                    // baseline of its content, clamped to its border box
                    // (an item collapsed to `max-height: 0` sits on its
                    // bottom edge; youtube's and lyft's flex buttons hold
                    // an `overflow: hidden` text box and keep its line).
                    if flex && c.is_scroll_container_style() {
                        if let LineBaseline::At(y) = c.last_line_baseline() {
                            let bb = c.dimensions.border_box();
                            return LineBaseline::At(y.clamp(bb.y, bb.y + bb.height));
                        }
                        continue;
                    }
                    if !grid && c.is_block_flow_scroll_container() {
                        return LineBaseline::Stop;
                    }
                    // A block-level flex scroll container in block flow is
                    // passed over. An `inline-flex` one is a member of a
                    // line box, and its text is that line's (#1801 R2).
                    if !grid
                        && c.style.display.is_flex()
                        && !c.style.display.is_atomic_inline()
                        && c.is_scroll_container_style()
                    {
                        continue;
                    }
                    match c.last_line_baseline() {
                        LineBaseline::At(b) => return LineBaseline::At(b),
                        LineBaseline::Stop if !flex && !grid => return LineBaseline::Stop,
                        LineBaseline::Stop | LineBaseline::None => {}
                    }
                }
            }
        }
        match self.synthesized_flex_baseline_y() {
            Some(y) => LineBaseline::At(y),
            None => LineBaseline::None,
        }
    }

    /// An `overflow` other than `visible` or `clip`.
    fn is_scroll_container_style(&self) -> bool {
        [self.style.overflow_x, self.style.overflow_y]
            .iter()
            .any(|o| !matches!(o, rustkit_css::Overflow::Visible | rustkit_css::Overflow::Clip))
    }

    /// A flex container none of whose items has a baseline: css-flexbox-1
    /// §8.5 synthesizes one from the startmost item's border box, its
    /// bottom edge (Chrome 148: an inline-flex holding an empty 20px icon
    /// block sits on the icon's bottom, so a 32px button with a 1px border
    /// and the icon centred builds a 34px line at 14px, not 37). The
    /// startmost item is the first in order-modified document order on the
    /// first line, the last when the main axis is reversed (`row-reverse`,
    /// `column-reverse`), on the last line when the cross axis is
    /// (`wrap-reverse`), as Chrome 148 picks them. Lines are read from the
    /// laid-out geometry: in order, an item that starts before the previous
    /// one ends along the main axis opens a new line. None for any other
    /// box, or a flex container without items, which keep the bottom-edge
    /// baseline.
    fn synthesized_flex_baseline_y(&self) -> Option<f32> {
        if !self.style.display.is_flex() {
            return None;
        }
        let mut items: Vec<&LayoutBox> = self
            .children
            .iter()
            .filter(|c| {
                !matches!(c.position, Position::Absolute | Position::Fixed)
                    && c.style.display != rustkit_css::Display::None
                    && !matches!(&c.box_type, BoxType::Text(t) if t.trim().is_empty())
            })
            .collect();
        items.sort_by_key(|c| c.style.order);
        let row = self.style.flex_direction.is_row();
        let main_reversed = self.style.flex_direction.is_reverse();
        let span = |c: &LayoutBox| {
            let b = c.dimensions.border_box();
            if row { (b.x, b.x + b.width) } else { (b.y, b.y + b.height) }
        };
        let mut lines: Vec<Vec<&LayoutBox>> = Vec::new();
        let mut prev: Option<(f32, f32)> = None;
        for item in items {
            let (start, end) = span(item);
            let new_line = prev.is_none_or(|(p_start, p_end)| {
                if main_reversed { end > p_start + 0.01 } else { start + 0.01 < p_end }
            });
            if new_line {
                lines.push(Vec::new());
            }
            lines.last_mut().expect("a line was opened").push(item);
            prev = Some((start, end));
        }
        let line = if self.style.flex_wrap == rustkit_css::FlexWrap::WrapReverse {
            lines.last()?
        } else {
            lines.first()?
        };
        let item = if main_reversed { line.last()? } else { line.first()? };
        let border = item.dimensions.border_box();
        Some(border.y + border.height)
    }

    /// A drop-down select's padding + border per side (top, right, bottom, left), from its style:
    /// both are inside the control's content rect, which is its border box. The UA's are 0
    /// padding and a 1px border per side unless the author set them; `border-style: none` is no
    /// border (as `form_control_intrinsic_size` counts them). A percentage padding counts as 0
    /// here, as there; nothing pins Chrome's value for one yet.
    fn drop_down_edges(&self, font_size: f32) -> [f32; 4] {
        let st = &self.style;
        let px = |l: &Length| match l {
            Length::Percent(_) | Length::Auto => 0.0,
            other => other.to_px(font_size, rustkit_css::root_font_px(), 0.0),
        };
        let edge = |pad: &Length, width: &Length, style: BorderStyle, declared: bool| {
            let border = if style == BorderStyle::None {
                0.0
            } else {
                let w = px(width);
                if declared || w > 0.0 {
                    w
                } else {
                    1.0
                }
            };
            px(pad) + border
        };
        [
            edge(&st.padding_top, &st.border_top_width, st.border_top_style, st.border_declared[0]),
            edge(&st.padding_right, &st.border_right_width, st.border_right_style, st.border_declared[1]),
            edge(&st.padding_bottom, &st.border_bottom_width, st.border_bottom_style, st.border_declared[2]),
            edge(&st.padding_left, &st.border_left_width, st.border_left_style, st.border_declared[3]),
        ]
    }

    /// Distance from a form control's synthetic baseline (its inner text
    /// line's baseline) to its bottom margin edge: font descent +
    /// half-leading + author bottom padding/border. Chrome hangs exactly
    /// this much of a control below the line baseline (bare 19px input:
    /// ~4-5px), where the bottom-edge model hung the whole box + strut.
    fn form_control_baseline_hang(&self) -> f32 {
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let line_height = self.style.line_height.to_px(font_size);
        let metrics = measure_text_advanced(
            "x",
            &self.style.font_family,
            font_size,
            self.style.font_weight,
            self.style.font_style,
        );
        let (ascent, descent) = if metrics.ascent > 0.0 {
            (metrics.ascent, metrics.descent)
        } else {
            (font_size * 0.8, font_size * 0.2)
        };
        // A drop-down (menulist) carries its label line centred in its content box, and Chrome
        // seats the baseline on it at a whole pixel: floor(top edge + (content - (ascent +
        // descent)) / 2 + ascent). Chrome for Testing 148, Arial 13px: 20 of 31 with `padding:
        // 8px 12px; border: none`, 14 of 19 bare. Its padding and border are inside this box's
        // content rect (a control's content rect is its border box), so read them from the style
        // as `form_control_intrinsic_size` does: the UA's 0 padding and 1px border per side unless
        // the author set them (`border-style: none` is no border).
        if let BoxType::FormControl(FormControlType::Select { size, .. }) = &self.box_type {
            if *size <= 1 {
                let [top, _, bottom, _] = self.drop_down_edges(font_size);
                let height = self.dimensions.content.height;
                let content = (height - top - bottom).max(0.0);
                let baseline = (top + (content - (ascent + descent)) / 2.0 + ascent).floor();
                return (height - baseline).max(0.0) + self.dimensions.margin.bottom;
            }
        }
        // A button with no author height (CONTROL-LINE-HANG): its label line sits on its bottom
        // padding and border, which are inside this box's content rect (a control's content rect
        // is its border box), so `dimensions.padding` reads 0 here; read them from the style as
        // `form_control_intrinsic_size` does. The label line is the one that sized the button
        // (`normal` unless the button declares a line-height) and Blink seats its baseline with
        // whole-pixel metrics (`blink_baseline_offset`). Chrome for Testing 148: the settings
        // page's `.btn` hangs 13.59 of its 36.19 below the baseline and a bare button 6 of 21,
        // so a 16px block's strut stays inside them and the line is the button's height
        // (docs/diagnostics/2026-11-21/button_line_hang_cft148.json). Hanging only the label's
        // descent (about 3.4) put the strut's 4 under the button: 36.75 for 36.19, 21.62 for 21.
        if matches!(self.box_type, BoxType::FormControl(FormControlType::Button { .. }))
            && matches!(self.style.height, Length::Auto)
        {
            let (pad, border) = button_box_sides(&self.style, font_size);
            let line = if self.style.line_height_declared {
                line_height
            } else {
                normal_line_height(&self.style, font_size)
            };
            return line - blink_baseline_offset(line, ascent, descent)
                + pad[2]
                + border[2]
                + self.dimensions.margin.bottom;
        }
        let half_leading = half_leading(line_height, ascent, descent);
        // A single-line control taller than its text line (author `height`)
        // centres the line in its content box, so half the spare height
        // hangs below the baseline too. n54 form-controls §4: a `height:
        // 50px` button read as 44.6 above + 5.4 below; under the 6px strut
        // descent that is a 50.6px line for Chrome's 50.
        let centres_its_line = match &self.box_type {
            BoxType::FormControl(FormControlType::Button { .. })
            | BoxType::FormControl(FormControlType::TextInput { .. }) => true,
            BoxType::FormControl(FormControlType::Select { size, .. }) => *size <= 1,
            _ => false,
        };
        let spare_below = if centres_its_line && !matches!(self.style.height, Length::Auto) {
            ((self.dimensions.content.height - line_height) / 2.0).max(0.0)
        } else {
            0.0
        };
        descent
            + half_leading
            + spare_below
            + self.dimensions.padding.bottom
            + self.dimensions.border_with_gutter().bottom
    }

    /// Content area of a NON-REPLACED inline box and the half-leading that
    /// centers it in its own line box.
    ///
    /// CSS2 §10.6.1: an inline's height is its content area — font ascent +
    /// descent — NOT its line-height; §10.8.1 distributes the leading half
    /// above and half below. Chrome's element rects agree (an <a> at
    /// font-size 16 / line-height 1.5 reads ~18px tall at a ~3.8px offset,
    /// never 24). Reporting the line box as the element rect put every
    /// inline element's border box a half-leading high and a leading tall —
    /// 24.9% of all Gate A failure rows on the honest local board.
    fn inline_content_area(&self) -> (f32, f32) {
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let line_height = resolve_line_height(&self.style, font_size);
        let metrics = measure_text_advanced(
            "x",
            &self.style.font_family,
            font_size,
            self.style.font_weight,
            self.style.font_style,
        );
        let (ascent, descent) = if metrics.ascent > 0.0 {
            (metrics.ascent, metrics.descent)
        } else {
            (font_size * 0.8, font_size * 0.2)
        };
        // Blink's FontMetrics are whole pixels (SimpleFontData rounds ascent
        // and descent) and the leading above the text is floored
        // (FontHeight::AddLeading) — the same seat `text_line_box_extents`
        // sizes the line from and `blink_baseline_offset` paints on. The
        // rect is round(a) + round(d) tall and starts that floored leading
        // below the slot: report's 12px `.time-format` in a 32px/1 line is
        // 15 tall at baseline - 12 in Chrome 148, not 14.13 at baseline -
        // 11.6; a 16px `<a>` in a 24px line is 18 tall 3 below the top, not
        // 18.84 at 2.58. SIGNED: a line-height smaller than the content
        // area puts the rect above its slot (CSS2 §10.8.1), and the align
        // pass reads the slot as rect - half-leading, so the shift must be
        // applied for a negative value too or the line's baseline moves.
        let (ascent, descent) = (ascent.round(), descent.round());
        let content = ascent + descent;
        let half_leading = half_leading(line_height, ascent, descent).floor();
        (content, half_leading)
    }

    /// Seat a non-replaced inline's rect on its content area, a half-leading
    /// below the line top. Its direct TEXT children stay where they are: a
    /// text box is the line-height-tall slot at the line top, and paint seats
    /// the glyphs inside that slot from the run's own leading
    /// (`blink_baseline_offset`). Translating them too applied the leading
    /// twice — every `<span>`/`<a>`/`<strong>` on a line with leading painted
    /// its text below its neighbours (article-typography `.meta`, 14.4px on a
    /// 23.04px line: baseline 184 for Chrome's 181).
    ///
    /// Nested inlines (`<a><em>text</em></a>`) have no shift of their own — the
    /// outermost one carries their rects — so the rule recurses: inline rects
    /// move, text leaves at any inline depth stay, anything else (an atomic
    /// inline) moves whole. Stopping at direct children left `span > strong`
    /// text a full half-leading low (7px on a 16px/32px line).
    fn shift_inline_content_area(&mut self, half_leading: f32) {
        self.dimensions.content.y += half_leading;
        for sub in &mut self.children {
            // An abspos box that was inline-level is placed at the top of
            // the line slot, not of the content area (Chromium 148: inside
            // an `<a>` whose rect starts 6px down, it stays at the line's
            // top; CH2.B25b).
            if is_inline_level_oof(sub) {
                continue;
            }
            match sub.box_type {
                BoxType::Text(_) => {}
                BoxType::Inline => sub.shift_inline_content_area(half_leading),
                _ => crate::flex::translate_subtree(sub, 0.0, half_leading),
            }
        }
    }

    /// The same split for sizing a line box: the two parts sum to the
    /// line-height EXACTLY. Where a face's ascent + descent exceeds its
    /// `normal` line-height by a rounding sliver, the clamped half-leading
    /// above would make every text line that sliver taller than the run's
    /// own line boxes (4 lines read 73.69 for 73.60).
    ///
    /// The part above the baseline is a WHOLE pixel, as in Blink: a face's
    /// ascent and descent are rounded (SimpleFontData) and the half-leading
    /// added above is floored (FontHeight::AddLeading); the fraction of the
    /// line-height stays below. With the raw metrics a 36px wrapped label
    /// over a 16px/24px strut summed to 37.58 for Chrome's 37 (form-controls
    /// §5), and every such row pushed the page down by the sliver.
    fn text_line_box_extents(s: &ComputedStyle) -> (f32, f32) {
        let fs = match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let (ascent, descent) = Self::content_area_extents(s);
        let line_h = resolve_line_height(s, fs);
        let above = ascent + ((line_h - (ascent + descent)) / 2.0).floor();
        (above, (line_h - above).max(0.0))
    }

    /// The content area of a box in style `s` above and below its baseline:
    /// its font's ascent and descent in whole pixels, as Blink rounds them
    /// (SimpleFontData) and as text_line_box_extents seats a line of text.
    fn content_area_extents(s: &ComputedStyle) -> (f32, f32) {
        let fs = match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let m = measure_text_advanced("x", &s.font_family, fs, s.font_weight, s.font_style);
        if m.ascent > 0.0 {
            (m.ascent.round(), m.descent.round())
        } else {
            ((fs * 0.8).round(), (fs * 0.2).round())
        }
    }

    /// `vertical-align: text-top | text-bottom` on an atomic inline (an
    /// inline-block, inline-flex or inline-grid box, an image or a control):
    /// its extents above and below the line's baseline. CSS 2.1 §10.8.1:
    /// `text-top` puts the box's top on the top of the parent's content
    /// area and `text-bottom` its bottom on the bottom of it; the box's own
    /// baseline plays no part. `parent` is the style of the inline box the
    /// member sits in, or of the block (its strut). None for any other
    /// value or member. The one place every line pass reads the two values
    /// from: the sizing loops through line_member_baseline_extents, the
    /// align pass (apply_vertical_align) and seat_atomics_in_inline.
    /// Either extent may be negative (a box shorter than the ascent ends
    /// above the baseline); the strut floors the line box.
    /// The extents are relative to the parent's own baseline, so a parent
    /// span that is itself shifted (`vertical-align: super`, `sub`, a length)
    /// carries its text-top edge with it: seat_atomics_in_inline seats the
    /// atomics on the span's baseline, as far as the align pass shifts spans.
    fn text_edge_extents(&self, parent: &ComputedStyle) -> Option<(f32, f32)> {
        if !self.is_atomic_line_member() {
            return None;
        }
        let h = self.dimensions.margin_box().height;
        let (ascent, descent) = Self::content_area_extents(parent);
        match self.style.vertical_align {
            rustkit_css::VerticalAlign::TextTop => Some((ascent, h - ascent)),
            rustkit_css::VerticalAlign::TextBottom => Some((h - descent, descent)),
            _ => None,
        }
    }

    /// False for a member that does not hang its own baseline on the line's:
    /// `vertical-align: top|bottom` (from the line box's edges) and
    /// `text-top|text-bottom` (from the parent's content area,
    /// text_edge_extents). The block loops extend the strut under a
    /// bottom-edge box only when this is true.
    fn aligns_own_baseline(&self) -> bool {
        !matches!(
            self.style.vertical_align,
            rustkit_css::VerticalAlign::Top
                | rustkit_css::VerticalAlign::Bottom
                | rustkit_css::VerticalAlign::TextTop
                | rustkit_css::VerticalAlign::TextBottom
        )
    }

    /// This line member's extents above and below the line's baseline, for
    /// the line box's height (CSS2 §10.8.1: the line box spans the highest
    /// box top to the lowest box bottom once every member sits on the
    /// baseline, the strut included). Mirrors apply_vertical_align's
    /// placement arms. None for members the align pass leaves at the line
    /// top: `vertical-align: top|bottom` boxes,
    /// which hang from the line edge and swallow the strut instead of
    /// stacking on its descent; `middle` keeps the loop's own accounting
    /// (it centres on the container's x-height, not on this box's font).
    /// An atomic `text-top|text-bottom` member's extents come from `parent`'s
    /// content area (text_edge_extents); `parent` is the style of the inline
    /// box or block the member sits in.
    /// Reads the member's current geometry.
    fn line_member_baseline_extents(&self, parent: &ComputedStyle) -> Option<(f32, f32)> {
        if matches!(
            self.style.vertical_align,
            rustkit_css::VerticalAlign::Top
                | rustkit_css::VerticalAlign::Bottom
                | rustkit_css::VerticalAlign::Middle
        ) {
            return None;
        }
        if let Some(extents) = self.text_edge_extents(parent) {
            return Some(extents);
        }
        // A non-atomic inline sits on the baseline as a line of text in its
        // own font (its rect is only the content area; the line sees the
        // line-height split).
        if matches!(self.box_type, BoxType::Text(_)) {
            return Some(Self::text_line_box_extents(&self.style));
        }
        // The atomic inlines inside it are on the same line, at any depth
        // of inline boxes (CSS2 10.8: the line box holds every inline-level
        // box on the line, not only the container's own children). Left
        // out, `<a><img></a>` gave the line only the link's font: a linked
        // 30px image under `font-size: 0` made a line 0 tall and the next
        // block was laid over the image (16 at the default size).
        if matches!(self.box_type, BoxType::Inline) {
            let (mut above, mut below) = Self::text_line_box_extents(&self.style);
            self.for_each_atomic_in_inline(&mut |atomic, atomic_parent| {
                if let Some((a, b)) = atomic.line_member_baseline_extents(atomic_parent) {
                    above = above.max(a);
                    below = below.max(b);
                }
            });
            // The inline boxes inside it are on the line too, each as a
            // line of text in its own font (CSS2 10.8.1 counts every
            // inline box on the line). Left out, `<span><b style="font-
            // size:16px">Hi</b></span>` under `font-size: 0` gave the line
            // only the span's 0px font and the next block was laid over
            // the text (develop's 16px strut hid it); the same for nav
            // links whose font is restored inside a `font-size: 0` row.
            for c in &self.children {
                if c.style.display == rustkit_css::Display::None
                    || c.float != Float::None
                    || matches!(c.position, Position::Absolute | Position::Fixed)
                    || !matches!(c.box_type, BoxType::Inline)
                {
                    continue;
                }
                if let Some((a, b)) = c.line_member_baseline_extents(&self.style) {
                    above = above.max(a);
                    below = below.max(b);
                }
            }
            return Some((above, below));
        }
        let h = self.dimensions.margin_box().height;
        let above = if matches!(self.box_type, BoxType::FormControl(_))
            && !self.baseline_is_bottom_edge()
        {
            (h - self.form_control_baseline_hang()).max(0.0)
        } else if self.baseline_is_bottom_edge() {
            h
        } else if self.style.display.is_atomic_inline() {
            let d = &self.dimensions;
            let top = d.content.y - d.margin.top - d.border.top - d.padding.top;
            // Whole pixels, for the same reason as text_line_box_extents: the
            // inner baseline is a stack of line boxes plus a text ascent
            // whose fraction belongs BELOW it (a wrapped 2 x 18px label reads
            // 31.54 here; Blink's is 18 + 13 = 31).
            (self.inline_block_baseline_y()? - top + 0.01).floor()
        } else {
            return None;
        };
        Some((above, (h - above).max(0.0)))
    }

    /// Calls `f` with each atomic inline-level box (inline-block, image,
    /// control) inside this inline box, through any depth of inline boxes.
    fn for_each_atomic_in_inline(&self, f: &mut dyn FnMut(&LayoutBox, &ComputedStyle)) {
        for c in &self.children {
            if c.style.display == rustkit_css::Display::None
                || c.float != Float::None
                || matches!(c.position, Position::Absolute | Position::Fixed)
            {
                continue;
            }
            if c.is_atomic_line_member() {
                f(c, &self.style);
            } else if matches!(c.box_type, BoxType::Inline) {
                c.for_each_atomic_in_inline(f);
            }
        }
    }

    /// An inline-block, inline-flex or inline-grid box, an image or a form
    /// control: a box that sits on a line as one unit.
    fn is_atomic_line_member(&self) -> bool {
        self.style.display.is_atomic_inline()
            || matches!(self.box_type, BoxType::Image { .. } | BoxType::FormControl(_))
    }

    /// The tallest margin box among the atomic inlines inside this inline
    /// box (0 with none): the floor the block loops keep for a line's
    /// height, as for an atomic inline that is their own child.
    fn tallest_atomic_in_inline(&self) -> f32 {
        let mut tallest = 0.0f32;
        self.for_each_atomic_in_inline(&mut |atomic, _| {
            tallest = tallest.max(atomic.dimensions.margin_box().height);
        });
        tallest
    }

    /// Seats the atomic inlines inside this inline box on the line's
    /// baseline. An inline box lays its children out at its own top; once
    /// the box is on the baseline, a box inside it whose baseline is its
    /// bottom edge (or its last line) would hang below the line. One the
    /// align pass does not seat (`vertical-align: top|bottom|middle`) goes
    /// back to the line top, where it is left when it is the block's own
    /// child.
    fn seat_atomics_in_inline(&mut self, baseline_y: f32, line_top: f32) {
        for c in &mut self.children {
            if c.style.display == rustkit_css::Display::None
                || c.float != Float::None
                || matches!(c.position, Position::Absolute | Position::Fixed)
            {
                continue;
            }
            if c.is_atomic_line_member() {
                let target = match c.line_member_baseline_extents(&self.style) {
                    Some((above, _)) => baseline_y - above,
                    None => line_top,
                };
                let d = &c.dimensions;
                let top = d.content.y - d.margin.top - d.border.top - d.padding.top;
                let dy = target - top;
                if dy.abs() > 0.01 {
                    crate::flex::translate_subtree(c, 0.0, dy);
                }
            } else if matches!(c.box_type, BoxType::Inline) {
                c.seat_atomics_in_inline(baseline_y, line_top);
            }
        }
    }

    fn inline_strut_descent(&self) -> f32 {
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let line_height = resolve_line_height(&self.style, font_size);
        let metrics = measure_text_advanced(
            "x",
            &self.style.font_family,
            font_size,
            self.style.font_weight,
            self.style.font_style,
        );
        let (ascent, descent) = if metrics.ascent > 0.0 {
            (metrics.ascent, metrics.descent)
        } else {
            (font_size * 0.8, font_size * 0.2)
        };
        let half_leading = half_leading(line_height, ascent, descent);
        descent + half_leading
    }

    /// Get line height for text layout.
    fn get_line_height(&self) -> f32 {
        let font_size = match self.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        resolve_line_height(&self.style, font_size)
    }

    /// Perform layout with margin collapse context.
    /// The root entry the engine uses (an initial block formatting context
    /// whose sibling margins collapse); like `layout`, it ends with
    /// `apply_relative_offsets`. Layout's own callers use
    /// `layout_with_collapse_in`, which does not.
    pub fn layout_with_collapse(
        &mut self,
        containing_block: &Dimensions,
        margin_context: &mut MarginCollapseContext,
        float_context: &mut FloatContext,
    ) {
        layout_memo::bump_epoch();
        let fixed_before = FIXED_BOXES_PLACED.with(std::cell::Cell::get);
        self.layout_flow_box(containing_block, margin_context, float_context, None, false);
        self.apply_relative_offsets(containing_block);
        // Only a tree that placed a fixed box has one to place again.
        if FIXED_BOXES_PLACED.with(std::cell::Cell::get) != fixed_before {
            self.reanchor_fixed_boxes(None);
        }
        // The memo is per root layout: its snapshots must not stay on the tree (LAT21, R1 on #1073).
        if layout_memo::memo_mode() != layout_memo::MemoMode::Off {
            layout_memo::clear_memos(self);
        }
    }

    /// `layout_with_collapse`, plus the containing block's DEFINITE content
    /// height for percentage resolution (see
    /// `definite_content_height_for_children`). `None` keeps the historical
    /// behaviour: percentages read `containing_block.content.height`, which on
    /// the flow path is the parent's cursor.
    pub(crate) fn layout_with_collapse_in(
        &mut self,
        containing_block: &Dimensions,
        margin_context: &mut MarginCollapseContext,
        float_context: &mut FloatContext,
        percent_height_base: Option<f32>,
    ) {
        // Callers outside the single-pass block path (e.g. table cells,
        // inline wrapping and float clearance) may measure this box again.
        self.layout_flow_box(containing_block, margin_context, float_context, percent_height_base, true);
    }

    fn layout_flow_box(
        &mut self,
        containing_block: &Dimensions,
        margin_context: &mut MarginCollapseContext,
        float_context: &mut FloatContext,
        percent_height_base: Option<f32>,
        may_remeasure: bool,
    ) {
        incremental::count_visit();
        count_layout_visit();
        self.children_laid_at = None;
        // Handle clear property
        if self.clear != Clear::None {
            let clear_y = float_context.clear(self.clear);
            if clear_y > 0.0 {
                margin_context.reset();
            }
        }

        match &self.box_type {
            BoxType::Block | BoxType::AnonymousBlock => {
                self.layout_block_with_collapse(
                    containing_block,
                    margin_context,
                    float_context,
                    percent_height_base,
                    may_remeasure,
                );
            }
            BoxType::Inline => {
                self.layout_inline(containing_block);
            }
            BoxType::Text(text) => {
                self.layout_text(text.clone(), containing_block);
            }
            BoxType::Image {
                natural_width,
                natural_height,
                ..
            } => {
                self.layout_image_in(
                    *natural_width,
                    *natural_height,
                    containing_block,
                    percent_height_base,
                );
                // A block-level replaced box (`<video style="display:block">`) is a
                // block in the flow: its top margin collapses with the margins pending
                // before it, and its bottom margin stays pending for what follows, as
                // a block's do (`layout_block_with_collapse`). It is never empty, so
                // its own two margins never collapse through it (Chromium 148:
                // `float_margin_tests`, "video block h0"). `layout_image_in` placed it
                // one own top margin below the cursor; the collapsed margin replaces it.
                self.collapse_block_level_atomic_margins(margin_context);
            }
            BoxType::FormControl(ref control) => {
                self.layout_form_control(control.clone(), containing_block, percent_height_base);
                // A block-level form control's margins collapse as a block-level
                // replaced box's do (Chrome 148, row FORM-CONTROL-FLOAT-AVOID: an
                // `input` with margin-top 12 after margin-bottom 30 sits 30 below).
                self.collapse_block_level_atomic_margins(margin_context);
            }
            BoxType::LineBreak => {
                self.dimensions.content = Rect::new(
                    containing_block.content.x,
                    containing_block.content.y + containing_block.content.height,
                    0.0,
                    0.0,
                );
            }
        }

        // Handle float
        if self.float != Float::None {
            self.layout_float(containing_block, float_context, percent_height_base);
        }

        // Apply positioning offsets after normal layout
        self.apply_position_offsets(containing_block);
        // This box is final: anchor its abspos children to its padding box.
        self.reanchor_absolute_children();
    }

    /// The top margin of a block-level box laid out in one piece (a replaced box or a
    /// form control) collapses with the margins pending before it, and its bottom
    /// margin stays pending for what follows. Its layout placed it one own top margin
    /// below the cursor; the collapsed margin replaces that. An inline-level one is left.
    fn collapse_block_level_atomic_margins(&mut self, margin_context: &mut MarginCollapseContext) {
        if matches!(self.style.display, rustkit_css::Display::Inline) || self.style.display.is_atomic_inline() {
            return;
        }
        let top = self.dimensions.margin.top;
        if !std::mem::take(&mut margin_context.first_child_top_adjoined) {
            margin_context.add_margin(top);
        }
        let collapsed = margin_context.resolve();
        let dy = collapsed - top;
        self.dimensions.content.y += dy;
        // A media element's controls move with its box (`layout_replaced_overlay`).
        if matches!(self.box_type, BoxType::Image { .. }) {
            for child in &mut self.children {
                Self::shift_subtree(child, 0.0, dy);
            }
        }
        margin_context.reset();
        margin_context.add_margin(self.dimensions.margin.bottom);
    }

    /// Layout a block-level box with an explicit definite height for percentage resolution.
    fn layout_block_with_definite_height(
        &mut self,
        containing_block: &Dimensions,
        definite_height: Option<f32>,
    ) {
        tracing::trace!(
            containing_width = containing_block.content.width,
            definite_height = definite_height.unwrap_or(f32::NAN),
            "layout_block_with_definite_height called"
        );

        // Calculate width first (depends on containing block; a percentage
        // height's base matters only to an aspect-ratio width)
        self.calculate_block_width_based(containing_block, definite_height);

        tracing::trace!(
            calculated_width = self.dimensions.content.width,
            "After calculate_block_width"
        );

        // Position the box
        self.calculate_block_position(containing_block);

        // Layout children. Percentage-height children resolve against THIS
        // box's height when it is definite (CSS 2.1 §10.5); the containing
        // block they are handed carries the flow cursor instead.
        let mut definite_for_children =
            self.definite_content_height_for_children(
                definite_height.unwrap_or(0.0),
                definite_height.is_some(),
            );
        // An abspos box whose parent handed it its real containing block:
        // the height its re-anchor will give it is known now.
        if let Some(cb) = self.abspos_cb_hint.take() {
            if definite_for_children.is_none() {
                definite_for_children = self.abspos_used_content_height(&Dimensions {
                    content: cb,
                    ..Default::default()
                });
            }
        }
        self.mark_percent_height_bases(definite_for_children, containing_block);
        self.layout_block_children(definite_for_children);
        self.children_laid_at = definite_for_children.map(|h| (self.dimensions.content.width, h));

        // Height depends on children - use definite_height for percentage resolution
        self.calculate_block_height(definite_height);
    }

    /// Layout a block-level box with margin collapse.
    fn layout_block_with_collapse(
        &mut self,
        containing_block: &Dimensions,
        margin_context: &mut MarginCollapseContext,
        float_context: &mut FloatContext,
        percent_height_base: Option<f32>,
        may_remeasure: bool,
    ) {
        // Calculate width first (depends on containing block; a percentage
        // height's base matters only to an aspect-ratio width)
        self.calculate_block_width_based(containing_block, percent_height_base);

        // Calculate margin/padding/border
        self.calculate_block_vertical_box_model(containing_block);

        // CSS 2.1 §8.3.1 parent/first-child through-collapse. A box whose top
        // edge is open (no border-top, no padding-top, not a formatting root)
        // adjoins its first in-flow block child's top margin — recursively,
        // down the chain of open first children — with its own top margin
        // and the previous sibling's bottom margin, ABOVE its border box.
        // Before this, `.title{margin-bottom:10px}` followed by a plain
        // wrapper whose first child had `margin-top:4px` laid the wrapper's
        // child at 10 + 4 where Chrome puts it at max(10, 4): every
        // unpadded wrapper on css-selectors carried a +4 (and +8 for the
        // wrapper-in-wrapper), and every later section rode on it.
        let in_flow = !matches!(self.position, Position::Absolute | Position::Fixed)
            && self.float == Float::None;
        let is_formatting_root = margin_context.children_are_formatting_roots
            || establishes_bfc(&self.style, self.float);
        // Whether a float is already placed in this box's formatting
        // context: a `clear` inside it may then take clearance and give it
        // height (see `collapses_through`). Read before the children take
        // the floats.
        let floats_before = FloatSides::of_context(self.context_floats.as_ref());
        let top_chain = if is_formatting_root {
            Vec::new()
        } else {
            self.first_child_top_margin_chain(floats_before)
        };
        // The parent already adjoined this box's whole chain (its own top
        // margin included) into the parent's context: contribute nothing.
        let top_adjoined_by_parent =
            in_flow && std::mem::take(&mut margin_context.first_child_top_adjoined);
        if !top_adjoined_by_parent {
            margin_context.add_margin(self.dimensions.margin.top);
            for m in &top_chain {
                margin_context.add_margin(*m);
            }
        }
        let collapsed_margin = margin_context.resolve();

        // Position the box with collapsed margin
        self.dimensions.content.x = containing_block.content.x
            + self.dimensions.margin.left
            + self.dimensions.border.left
            + self.dimensions.padding.left;

        self.dimensions.content.y = containing_block.content.y
            + containing_block.content.height
            + collapsed_margin
            + self.dimensions.border.top
            + self.dimensions.padding.top;

        // Children start with a fresh margin context: this box consumed the
        // pending margin when it positioned itself above, so passing the
        // parent context down would re-apply an already-materialized margin
        // to the first child (double count). The through-collapse edges ride
        // on the flags instead: the first in-flow block child skips its top
        // margin when it was adjoined above, and the last child's bottom
        // margin stays pending when this box's bottom edge is open.
        // Knowable now, before any child flows: this box's own height when it
        // does not depend on its children. Children resolve percentage heights
        // against it (CSS 2.1 §10.5); `None` leaves them on the old path.
        let mut definite_for_children =
            self.definite_content_height_for_children(
                percent_height_base.unwrap_or(containing_block.content.height),
                percent_height_base.is_some(),
            );
        // As in `layout_block_with_definite_height`: an abspos box handed
        // its real containing block knows its used height now.
        if let Some(cb) = self.abspos_cb_hint.take() {
            if definite_for_children.is_none() {
                definite_for_children = self.abspos_used_content_height(&Dimensions {
                    content: cb,
                    ..Default::default()
                });
            }
        }
        self.mark_percent_height_bases(definite_for_children, containing_block);

        let mut child_margin_context = MarginCollapseContext::new();
        child_margin_context.children_are_formatting_roots =
            self.style.display.is_flex() || self.style.display.is_grid();
        child_margin_context.first_child_top_adjoined = !top_chain.is_empty();
        child_margin_context.last_child_collapses_through = !is_formatting_root
            && should_collapse_with_last_child(
                &self.style,
                self.float,
                self.dimensions.border_with_gutter().bottom,
                self.dimensions.padding.bottom,
            );

        // Check for flex or grid container - these have special child layout
        if self.style.display.is_flex() {
            // For flex containers, layout children normally first to get their intrinsic sizes
            self.layout_block_children_with_collapse(
                &mut child_margin_context,
                float_context,
                definite_for_children,
            );
            // Then apply flex layout algorithm. See the sibling call in
            // `layout_with_definite_height` for why no containing block goes
            // over from here. A percentage height resolved above is the
            // column's definite main size; style alone cannot say so.
            match definite_for_children {
                Some(h) if flex::has_percentage(&self.style.height) => {
                    flex::layout_flex_container_at_resolved_percent_height(self, h)
                }
                // An auto-height column's `min-height: <percentage>` floor
                // against a definite containing block (css-flexbox-1 §9.2
                // step 4): its items flex into the clamped size.
                _ => match percent_height_base.filter(|_| {
                    !self.style.flex_direction.is_row() && matches!(self.style.height, Length::Auto)
                }) {
                    Some(base) => match flex::percent_min_inner_main_size(self, base) {
                        Some(min) => flex::layout_flex_container_with_percent_min_height(self, min),
                        None => flex::layout_flex_container(self, &self.dimensions.clone()),
                    },
                    None => flex::layout_flex_container(self, &self.dimensions.clone()),
                },
            }
        } else if self.style.display.is_grid() {
            // For grid containers, layout children normally first
            self.layout_block_children_with_collapse(
                &mut child_margin_context,
                float_context,
                definite_for_children,
            );
            // Then apply grid layout algorithm, at the height a percentage
            // resolved to above (or none: it behaves as `auto`).
            grid::layout_grid_container_at_percent_height(
                self,
                self.dimensions.content.width,
                self.dimensions.content.height,
                definite_for_children,
            );
        } else if let Some(cols) =
            multicol::column_geometry(&self.style, self.dimensions.content.width)
        {
            // Multi-column: the children flow at the column width, then
            // balance over the columns (see multicol).
            let full_width = self.dimensions.content.width;
            self.dimensions.content.width = cols.width;
            self.layout_block_children_with_collapse(
                &mut child_margin_context,
                float_context,
                definite_for_children,
            );
            self.dimensions.content.width = full_width;
            multicol::balance_columns(self, &cols);
        } else {
            // A root block and its ordinary in-flow descendants run once.
            // Snapshotting every subtree here repeatedly copies the same
            // descendants at each depth, with no second visit to reuse them.
            // Flex/grid prepasses above and their item passes still memoise.
            if may_remeasure {
                self.layout_block_children_with_collapse(
                    &mut child_margin_context,
                    float_context,
                    definite_for_children,
                );
            } else {
                self.layout_block_children_with_collapse_run(
                    &mut child_margin_context,
                    float_context,
                    definite_for_children,
                    false,
                );
            }
            self.children_laid_at =
                definite_for_children.map(|h| (self.dimensions.content.width, h));
        }

        // Height depends on children
        self.calculate_block_height(percent_height_base.or_else(|| {
            (containing_block.content.height > 0.0).then_some(containing_block.content.height)
        }));

        // An empty block: its margins and whatever is pending collapse as one,
        // with the next box's too. When the parent's chain already took them,
        // the next in-flow block's top margin is in that chain as well.
        if in_flow
            && !is_formatting_root
            && self.dimensions.content.height <= 0.0
            && self.collapses_through(self.dimensions.content.width, floats_before)
        {
            if top_adjoined_by_parent && !floats_before.cleared_by(self.style.clear) {
                margin_context.first_child_top_adjoined = true;
            } else {
                margin_context.add_margin(self.dimensions.margin.bottom);
            }
            margin_context.child_collapsed_through = true;
            return;
        }

        // Reset margin context for next sibling, add bottom margin — and the
        // last child's bottom margin that collapsed through our open bottom
        // edge (it was left pending by layout_block_children_with_collapse).
        margin_context.reset();
        margin_context.add_margin(self.dimensions.margin.bottom);
        if child_margin_context.last_child_collapses_through {
            margin_context.absorb(&child_margin_context);
        }
    }

    /// CSS 2.1 §8.3.1: a block whose own margins adjoin: no height, border,
    /// padding or formatting context, and no in-flow content but blocks of the
    /// same kind. `width` is the percentage base, as in
    /// `first_child_top_margin_chain`.
    ///
    /// Decided before layout (the top margin chain needs it), so it has to
    /// agree with the height layout gives: an `aspect-ratio` box has height,
    /// and so may a box with a `clear` anywhere inside it once a float comes
    /// before that `clear`, in this box or earlier in the formatting context
    /// (`floats_before`). Neither collapses through here. A `clear` with no
    /// float before it, an empty clearfix, still does.
    fn collapses_through(&self, width: f32, floats_before: FloatSides) -> bool {
        self.collapses_through_in(width, floats_before, &mut CollapseMemo::new())
    }

    /// `collapses_through`, with what was decided about the boxes below in `memo` (one walk of one tree:
    /// boxes by address, with the floats before them; the width is the walk's). A chain of nested blocks
    /// asks about the same boxes at every level: each is decided once.
    fn collapses_through_in(&self, width: f32, floats_before: FloatSides, memo: &mut CollapseMemo) -> bool {
        let key = (self as *const LayoutBox as usize, floats_before);
        if let Some(&known) = memo.get(&key) {
            return known;
        }
        let through = self.collapses_through_uncached(width, floats_before, memo);
        memo.insert(key, through);
        through
    }

    fn collapses_through_uncached(&self, width: f32, floats_before: FloatSides, memo: &mut CollapseMemo) -> bool {
        count_margin_walk();
        matches!(self.box_type, BoxType::Block)
            && self.style.display != rustkit_css::Display::Inline
            && !self.style.display.is_atomic_inline()
            && !matches!(self.position, Position::Absolute | Position::Fixed)
            && !self.is_own_context_for_collapse()
            && !self.style.aspect_ratio.is_some_and(|r| r.is_finite() && r > 0.0)
            && is_margin_collapsible_through(
                &self.style,
                self.float,
                false,
                self.length_to_px(&self.style.border_top_width, width),
                self.length_to_px(&self.style.border_bottom_width, width),
                self.length_to_px(&self.style.padding_top, width),
                self.length_to_px(&self.style.padding_bottom, width),
                false,
            )
            && {
                let mut floats_before = floats_before;
                self.children.iter().all(|c| {
                    if !c.is_in_flow_child() {
                        floats_before.add(c.float);
                        return true;
                    }
                    let through = !floats_before.cleared_by(c.style.clear)
                        && c.collapses_through_in(width, floats_before, memo);
                    // `all` stops at the first that does not: its floats are not needed then.
                    if through {
                        c.holds_float(&mut floats_before);
                    }
                    through
                })
            }
    }

    /// Boxes Chromium 143 never collapses margins through, that
    /// `establishes_bfc` does not know: `flow-root`, `contain` with layout or
    /// paint (`contain_holds_fixed`), `content-visibility: auto | hidden`
    /// (they imply layout and paint containment), a size `container-type`, a declared vertical `writing-mode`
    /// (an orthogonal flow), `hr` (`overflow: hidden` in Chromium's UA sheet),
    /// `fieldset`, `details` (its summary line), and replaced elements.
    /// Only collapse-through reads this; `establishes_bfc` is unchanged.
    pub(crate) fn is_own_context_for_collapse(&self) -> bool {
        let s = &self.style;
        s.display_modifier == rustkit_css::DisplayModifier::FlowRoot
            || s.contain_holds_fixed
            || s.stacks & rustkit_css::STACKS_CONTENT_VISIBILITY != 0
            || s.container_type != rustkit_css::ContainerType::Normal
            || s.writing_mode_declared
            || self.identity.as_ref().is_some_and(|id| {
                matches!(
                    id.tag.as_str(),
                    "hr" | "fieldset"
                        | "details"
                        | "iframe"
                        | "canvas"
                        | "video"
                        | "audio"
                        | "object"
                        | "embed"
                        | "img"
                        | "svg"
                        | "input"
                        | "textarea"
                        | "select"
                        | "button"
                        | "progress"
                        | "meter"
                )
            })
    }

    /// Adds the sides of the floats in this box, and in any non-root box
    /// inside it, to `sides`.
    fn holds_float(&self, sides: &mut FloatSides) {
        count_margin_walk();
        for c in &self.children {
            sides.add(c.float);
            if c.float == Float::None && !establishes_bfc(&c.style, c.float) {
                c.holds_float(sides);
            }
        }
    }

    fn is_in_flow_child(&self) -> bool {
        !matches!(self.position, Position::Absolute | Position::Fixed) && self.float == Float::None
    }

    /// Every margin of a box that `collapses_through`, in order.
    fn through_margins(&self, width: f32, out: &mut Vec<f32>) {
        out.push(self.length_to_px(&self.style.margin_top, width));
        for c in self.children.iter().filter(|c| c.is_in_flow_child()) {
            c.through_margins(width, out);
        }
        out.push(self.length_to_px(&self.style.margin_bottom, width));
    }

    /// CSS 2.1 §8.3.1: the top margins that collapse THROUGH this box's top
    /// edge — its first in-flow block child's top margin, then that child's
    /// first in-flow block child's, ... — as long as each edge on the way is
    /// open (no border-top / padding-top, not a formatting root) and no line
    /// box or float intervenes. Empty when this box's own top edge is closed.
    /// Percentage margins resolve against this box's content width (the
    /// deeper widths are not laid out yet — ledgered approximation).
    fn first_child_top_margin_chain(&self, floats_before: FloatSides) -> Vec<f32> {
        let width = self.dimensions.content.width;
        let mut chain = Vec::new();
        let mut node = self;
        let mut float_before = floats_before;
        let mut memo = CollapseMemo::new();
        loop {
            let border_top = node.length_to_px(&node.style.border_top_width, width);
            let padding_top = node.length_to_px(&node.style.padding_top, width);
            if !should_collapse_with_first_child(&node.style, node.float, border_top, padding_top) {
                break;
            }
            // First in-flow child: out-of-flow boxes are skipped; anything
            // inline-level opens a line box and ends the chain. An empty block
            // adds its margins and the chain carries on to the next one.
            // Not past a `clear`: clearance may yet part it from what follows.
            // A `clear` box after a float is moved by clearance, which
            // parts its top margin from the chain.
            let mut first = None;
            for c in &node.children {
                if !c.is_in_flow_child() {
                    float_before.add(c.float);
                    continue;
                }
                // A `clear` with no float on its side before it gets no
                // clearance: the chain walks past it as past any empty box.
                if !c.collapses_through_in(width, float_before, &mut memo)
                    || float_before.cleared_by(c.style.clear)
                {
                    first = Some(c);
                    break;
                }
                c.holds_float(&mut float_before);
                c.through_margins(width, &mut chain);
            }
            let Some(child) = first else { break };
            if float_before.cleared_by(child.style.clear) {
                break;
            }
            // A block-level replaced box (`<img style="display:block">`) adjoins its top
            // margin and ends the chain: nothing is inside it (Chromium 148).
            if matches!(child.box_type, BoxType::Image { .. } | BoxType::FormControl(_))
                && !matches!(child.style.display, rustkit_css::Display::Inline)
                && !child.style.display.is_atomic_inline()
            {
                chain.push(child.length_to_px(&child.style.margin_top, width));
                break;
            }
            if !matches!(child.box_type, BoxType::Block | BoxType::AnonymousBlock)
                || child.style.display.is_atomic_inline()
            {
                break;
            }
            chain.push(child.length_to_px(&child.style.margin_top, width));
            // A child that is itself a formatting root still adjoins its own
            // margin, but nothing collapses through IT.
            if establishes_bfc(&child.style, child.float) {
                break;
            }
            node = child;
        }
        chain
    }

    /// Calculate vertical box model values (margin, border, padding).
    fn calculate_block_vertical_box_model(&mut self, containing_block: &Dimensions) {
        let style = &self.style;

        self.dimensions.margin.top =
            self.length_to_px(&style.margin_top, containing_block.content.width);
        self.dimensions.margin.bottom =
            self.length_to_px(&style.margin_bottom, containing_block.content.width);
        self.dimensions.border.top =
            self.length_to_px(&style.border_top_width, containing_block.content.width);
        self.dimensions.border.bottom =
            self.length_to_px(&style.border_bottom_width, containing_block.content.width);
        self.dimensions.scrollbar.bottom = self.scrollbar_reserve().1;
        self.dimensions.padding.top =
            self.length_to_px(&style.padding_top, containing_block.content.width);
        self.dimensions.padding.bottom =
            self.length_to_px(&style.padding_bottom, containing_block.content.width);
    }

    /// Layout a floated box.
    /// `percent_height_base` is the containing block's definite height, as
    /// the caller resolved it for this box; `containing_block.content.height`
    /// is only the parent's flow cursor here (CH2.B16).
    fn layout_float(
        &mut self,
        containing_block: &Dimensions,
        float_context: &mut FloatContext,
        percent_height_base: Option<f32>,
    ) {
        let laid_out_at = (self.dimensions.content.x, self.dimensions.content.y);
        // Calculate dimensions (the base gives a percentage-height aspect-ratio width)
        self.calculate_block_width_based(containing_block, percent_height_base);
        self.calculate_block_vertical_box_model(containing_block);

        // Find position based on float type
        let (left_edge, right_edge) = float_context.available_width(
            containing_block.content.y + containing_block.content.height,
            containing_block.content.width,
        );

        let box_width = self.dimensions.margin_box().width;

        match self.float {
            Float::Left => {
                self.dimensions.content.x = containing_block.content.x
                    + left_edge
                    + self.dimensions.margin.left
                    + self.dimensions.border.left
                    + self.dimensions.padding.left;

                float_context.add_left(self.dimensions.margin_box());
            }
            Float::Right => {
                self.dimensions.content.x = containing_block.content.x + right_edge - box_width
                    + self.dimensions.margin.left
                    + self.dimensions.border.left
                    + self.dimensions.padding.left;

                float_context.add_right(self.dimensions.margin_box());
            }
            Float::None => {}
        }

        self.dimensions.content.y = containing_block.content.y
            + containing_block.content.height
            + self.dimensions.margin.top
            + self.dimensions.border.top
            + self.dimensions.padding.top;

        // A flex container was laid out as one by the pass that called this
        // (at the same width: `calculate_block_width` is the same call);
        // only its place changed. Re-flowing its items with the block pass
        // below stacked them at the float's start edge, one under the other
        // (`float: left; display: flex` with 100px and 300px items; Chromium
        // 148 puts them side by side). Carry the laid-out items to the
        // float's place instead.
        if self.style.display.is_flex() {
            let (dx, dy) = (
                self.dimensions.content.x - laid_out_at.0,
                self.dimensions.content.y - laid_out_at.1,
            );
            if dx != 0.0 || dy != 0.0 {
                for child in &mut self.children {
                    crate::flex::translate_subtree(child, dx, dy);
                }
            }
            return;
        }

        // Layout children. A percentage height resolves against the
        // containing block's definite height (`percent_height_base`), exactly
        // as the block path does. The flow cursor is not a height: with it
        // the first float of a box (cursor 0) fell back to the viewport, so
        // `height: 50%` in a 200px parent was 300 at a 600px viewport (CH2.B16).
        let definite_for_children = self.definite_content_height_for_children(
            percent_height_base.unwrap_or(containing_block.content.height),
            percent_height_base.is_some(),
        );
        self.layout_block_children(definite_for_children);
        self.calculate_block_height(percent_height_base.or_else(|| {
            (containing_block.content.height > 0.0).then_some(containing_block.content.height)
        }));
        // A floated grid container is still one: the pass above re-flowed
        // its items as blocks, one under the other, at the float's width
        // (GR1: `float: left; display: grid; grid-template-columns: 100px
        // 300px` stacked both items at x 0, Chromium 148 puts them side by
        // side). Lay its grid out again in the float's final box, as the
        // in-flow path does.
        if self.style.display.is_grid() {
            grid::layout_grid_container_at_percent_height(
                self,
                self.dimensions.content.width,
                self.dimensions.content.height,
                definite_for_children,
            );
        }
    }

    /// Offsets with percent values resolved against the containing block.
    /// Build-time transfer can only pre-resolve absolute lengths; percents
    /// (e.g. `left: -100%` off-canvas shimmer overlays) need the containing
    /// block, so they resolve here at apply time from the computed style.
    ///
    /// Viewport units and math functions resolve here too (and any length
    /// the transfer did not pre-resolve): the transfer drops them, so `top: -100vh` read as `auto` and linkedin's skip link
    /// (`.-top-[100vh]`, parked a viewport above the page until focused)
    /// sat at its static position over the header.
    pub(crate) fn resolved_offsets(&self, containing_block: &Dimensions) -> PositionOffsets {
        let resolve = |pre: Option<f32>, st: &Option<Length>, basis: f32| {
            pre.or(match st {
                Some(Length::Percent(p)) => Some(p / 100.0 * basis),
                Some(Length::Auto | Length::FitContent) | None => None,
                // Every other length, `px`/`em`/`rem` included: a box the
                // transfer did not pre-resolve (one built by layout's own
                // callers) took `top: 20px` for `auto` and `top: 2vw` for 20.
                Some(l) => Some(self.length_to_px(l, basis)),
            })
        };
        PositionOffsets {
            top: resolve(
                self.offsets.top,
                &self.style.top,
                containing_block.content.height,
            ),
            bottom: resolve(
                self.offsets.bottom,
                &self.style.bottom,
                containing_block.content.height,
            ),
            left: resolve(
                self.offsets.left,
                &self.style.left,
                containing_block.content.width,
            ),
            right: resolve(
                self.offsets.right,
                &self.style.right,
                containing_block.content.width,
            ),
        }
    }

    /// How far a `position: relative` box moves from its static position
    /// (CSS 2.1 section 9.4.3): `left` wins over `right` (LTR) and `top`
    /// over `bottom`; a percentage resolves against the containing block,
    /// and a percentage `top`/`bottom` against a containing block whose
    /// height is not definite counts as `auto`, as Chrome resolves it.
    pub(crate) fn relative_shift(
        &self,
        containing_block: &Dimensions,
        height_definite: bool,
    ) -> (f32, f32) {
        let o = self.resolved_offsets(containing_block);
        let pct = |l: &Option<Length>| matches!(l, Some(Length::Percent(_)));
        let top = if !height_definite && pct(&self.style.top) {
            None
        } else {
            o.top
        };
        let bottom = if !height_definite && pct(&self.style.bottom) {
            None
        } else {
            o.bottom
        };
        let dx = o.left.or(o.right.map(|r| -r)).unwrap_or(0.0);
        let dy = top.or(bottom.map(|b| -b)).unwrap_or(0.0);
        (dx, dy)
    }

    /// Apply every `position: relative` offset in this tree, once the whole
    /// layout is final (CSS 2.1 section 9.4.3): a relative box and its
    /// subtree move by `relative_shift` (an absolutely positioned
    /// descendant's containing block moves with it) and nothing else
    /// moves, so the flow its siblings were laid out in is untouched.
    ///
    /// This is a pass after layout, not a step inside it, because layout
    /// measures: a flex or grid container reads its items' extents, a line
    /// box reads its members, and a shift applied inside a pass was read
    /// back as content (a Top 10 row's titles re-wrapped at the width of
    /// the shifted rank numbers). After the root has laid out nothing
    /// measures again, so the offsets are only ever paint and geometry.
    /// `layout` (the root entry) runs it; layout's own callers lay out a
    /// child with `layout_with_definite_height`, which does not.
    ///
    /// The engine transfers `position: relative` as `Position::Static` (its
    /// positioned paint path is not ready for relative boxes), so the
    /// computed style is what says "relative", as the paint order and the
    /// display-list builder read it; a box whose layout position is itself
    /// `Relative` took its offsets in `apply_position_offsets` and is left
    /// alone here. A percentage resolves against the containing block: the
    /// parent's content box, or for a child of an inline box the inline's
    /// own containing block. A percentage `top`/`bottom` is `auto` when the
    /// child's percentage heights are (`percent_height_is_auto`, marked by
    /// the parent at layout), as Chrome resolves it.
    pub fn apply_relative_offsets(&mut self, containing_block: &Dimensions) {
        Self::shift_relative_subtree(self, containing_block);
    }

    fn shift_relative_subtree(b: &mut LayoutBox, containing_block: &Dimensions) {
        if b.position == Position::Static
            && b.style.position == rustkit_css::Position::Relative
            && !matches!(
                b.box_type,
                BoxType::Text(_) | BoxType::AnonymousBlock | BoxType::LineBreak
            )
        {
            let (dx, dy) = b.relative_shift(containing_block, !b.percent_height_is_auto);
            if dx != 0.0 || dy != 0.0 {
                Self::shift_subtree(b, dx, dy);
            }
        }
        let inner = if matches!(
            b.box_type,
            BoxType::Inline | BoxType::Text(_) | BoxType::LineBreak
        ) {
            containing_block.clone()
        } else {
            b.dimensions.clone()
        };
        for child in &mut b.children {
            Self::shift_relative_subtree(child, &inner);
        }
    }

    /// `flex::translate_subtree` that also carries a sticky box's recorded
    /// origin, so `reset_sticky_positions` puts it back where the offset
    /// left it, not at its static position.
    fn shift_subtree(b: &mut LayoutBox, dx: f32, dy: f32) {
        b.dimensions.content.x += dx;
        b.dimensions.content.y += dy;
        if let Some(sticky) = b.sticky_state.as_mut() {
            sticky.original_rect.x += dx;
            sticky.original_rect.y += dy;
            if let Some(stuck) = sticky.stuck_rect.as_mut() {
                stuck.x += dx;
                stuck.y += dy;
            }
        }
        for child in &mut b.children {
            Self::shift_subtree(child, dx, dy);
        }
    }

    /// Apply position offsets for positioned elements.
    fn apply_position_offsets(&mut self, containing_block: &Dimensions) {
        // Children are laid out at the pre-offset (flow) origin, then this
        // runs. A positioned box that MOVES must carry its already-placed
        // subtree with it: content coordinates are absolute, so shifting only
        // the box origin strands every descendant (text, nested boxes) at the
        // flow position. That is why `position:absolute; bottom:0` overlay
        // captions (image-gallery cards) laid out below the card and were
        // clipped by overflow:hidden, and why a relative offset moved a box
        // but left its text behind. Capture the origin, apply offsets, then
        // translate the subtree by the delta. Static/sticky produce no origin
        // change (sticky only records a threshold), so this is a no-op there.
        let (origin_x, origin_y) = (self.dimensions.content.x, self.dimensions.content.y);
        match self.position {
            Position::Static => {
                // No offsets applied
            }
            Position::Relative => {
                // Offset from normal flow position. The engine never builds
                // this arm (it transfers `position: relative` as `Static`
                // and `apply_relative_offsets` shifts the box after the
                // tree is laid out); layout's own callers do.
                let (dx, dy) =
                    self.relative_shift(containing_block, containing_block.content.height > 0.0);
                self.dimensions.content.x += dx;
                self.dimensions.content.y += dy;
            }
            Position::Absolute => {
                // Shares the full CSS2 §10.3.7/§10.6.4 implementation with
                // Fixed — including the both-offsets-set + auto-size stretch
                // (`inset: 0` filling the containing block). The old inline
                // arm here handled single offsets only, so every
                // `position:absolute; inset:0` overlay (settings' toggle
                // sliders) kept its intrinsic size instead of filling.
                self.apply_position_offsets_absolute(containing_block);
            }
            Position::Fixed => {
                FIXED_BOXES_PLACED.with(|n| n.set(n.get().wrapping_add(1)));
                // CSS2 §10.1: a fixed element's containing block is the
                // VIEWPORT, not the block that laid it out. Resolving
                // bottom:0 against the root's flow height painted
                // bottom-anchored elements mid-page (viewport-probe: y=280
                // in a 600px viewport whose content ended at 320). Falls
                // back to the passed block only when no viewport has been
                // set (bare unit trees).
                if self.viewport.0 > 0.0 && self.viewport.1 > 0.0 {
                    let viewport_cb = Dimensions {
                        content: Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1),
                        ..Default::default()
                    };
                    self.apply_position_offsets_absolute(&viewport_cb);
                } else {
                    self.apply_position_offsets_absolute(containing_block);
                }
            }
            Position::Sticky => {
                // Sticky positioning: element stays in normal flow but can "stick"
                // when scrolled past its threshold.
                //
                // The offsets (top, left, etc.) define the sticky threshold, not
                // an initial offset like relative positioning.
                //
                // Store the original position and sticky offsets in StickyState.
                // The actual sticky adjustment happens during rendering based on scroll.
                let original_rect = self.dimensions.border_box();
                let sticky_offsets = StickyOffsets {
                    top: self.offsets.top,
                    right: self.offsets.right,
                    bottom: self.offsets.bottom,
                    left: self.offsets.left,
                };
                self.sticky_state = Some(StickyState::new(original_rect, sticky_offsets));
                // Position stays at normal flow - no offset applied during layout
            }
        }

        // Carry the already-laid-out subtree with a moved box origin (see the
        // note at the top of this fn). Only fires when the origin actually
        // changed, so static/sticky and unmoved relatives cost nothing.
        let (dx, dy) = (
            self.dimensions.content.x - origin_x,
            self.dimensions.content.y - origin_y,
        );
        if dx != 0.0 || dy != 0.0 {
            for child in &mut self.children {
                crate::flex::translate_subtree(child, dx, dy);
            }
        }
    }

    /// This box's inner (content-box) height when `height: auto` is made
    /// DEFINITE by opposite insets on an out-of-flow box, else `None`.
    ///
    /// CSS2 §10.6.4: for an absolutely positioned box with `height: auto`
    /// and neither `top` nor `bottom` auto, the used height is fixed by the
    /// constraint equation — it is as definite as a specified `height`, and
    /// it is the number every `inset: 0` overlay is built on. Nothing in the
    /// style carries it: `style.height` reads `Auto`, so every consumer that
    /// asks *style* whether the main size is definite answers "no" and falls
    /// back to sizing by content.
    ///
    /// It lives here, on `LayoutBox`, because the flex
    /// container path and `apply_position_offsets_absolute` must agree on
    /// the number to the last bit — two copies of this subtraction that
    /// drift apart are the defect class night 8 recorded.
    pub(crate) fn inset_definite_content_height(
        &self,
        containing_block: &Dimensions,
    ) -> Option<f32> {
        if !matches!(self.position, Position::Absolute | Position::Fixed) {
            return None;
        }
        if !matches!(self.style.height, Length::Auto) {
            return None;
        }
        let offsets = self.resolved_offsets(containing_block);
        let (top, bottom) = (offsets.top?, offsets.bottom?);
        Some(
            (containing_block.content.height
                - top
                - bottom
                - self.dimensions.margin.top
                - self.dimensions.margin.bottom
                - self.dimensions.border.top
                - self.dimensions.border_with_gutter().bottom
                - self.dimensions.padding.top
                - self.dimensions.padding.bottom)
                .max(0.0),
        )
    }

    /// Re-resolve an absolutely positioned box's offsets against its REAL
    /// containing block, carrying the already-laid-out subtree with it. The
    /// first pass positioned it against a stand-in whose height was the
    /// parent's flow cursor (static position); only `bottom`-anchored and
    /// `inset`-stretched boxes move here. `position: fixed` is untouched —
    /// its containing block is the viewport, not this parent.
    pub(crate) fn reanchor_absolute(&mut self, containing_block: &Dimensions) {
        if self.position != Position::Absolute {
            return;
        }
        let (origin_x, origin_y) = (self.dimensions.content.x, self.dimensions.content.y);
        let (origin_w, origin_h) = (
            self.dimensions.content.width,
            self.dimensions.content.height,
        );
        // CSS 2.1 §10.5: a percentage height resolves against the CONTAINING
        // BLOCK — for an out-of-flow box, the padding box this re-anchor is
        // handed. During flow layout the stand-in's `content.height` was the
        // parent's flow cursor (the static-position trick documented at both
        // `layout_block_children` call sites), so a percentage resolved
        // against "content laid out so far". chrome_rustkit's `.sidebar`
        // (`top: 84px; height: calc(100% - 84px)` in a 100px strip) read that
        // cursor as 84 and came out ZERO tall against Chrome's 16.
        //
        // Only the lengths that actually depend on the base are recomputed:
        // a `Px` height is already right, and an `auto` one is its content.
        // Set when the ratio below gives this box another width than the one
        // its children were laid out at: they are laid out again at it.
        let mut ratio_rewidth = false;
        if matches!(self.style.height, Length::Percent(_) | Length::Calc(_)) {
            // With an aspect-ratio the width follows that height: the flow
            // pass had no base and shrank it to its content (Chrome 148:
            // `height:50%; aspect-ratio:2` in a 200px positioned parent is
            // 200x100). The width goes first; the height is resolved after.
            if self.style.aspect_ratio.is_some() && matches!(self.box_type, BoxType::Block) {
                self.percent_height_is_auto = false;
                self.calculate_block_width_based(containing_block, Some(containing_block.content.height));
                ratio_rewidth = (self.dimensions.content.width - origin_w).abs() > 0.01;
            }
            self.calculate_block_height(Some(containing_block.content.height));
        }
        // A replaced box is sized by `layout_image_in`, not by
        // `calculate_block_height`, and on the flow path that ran with no
        // definite percent base (the stand-in's height is the parent's
        // cursor: `None`, or a stale cursor): `height: 100%` was `auto` and
        // the image took its natural ratio. This is the one place that holds
        // the real containing block, so the replaced sizing is re-run
        // against it: width against the padding-box width, height against
        // its height, decorations and `aspect-ratio` / min / max along with
        // them. The static position is kept (`layout_image_in` places the
        // box at the cursor it is handed); the offsets below move it.
        if let BoxType::Image {
            natural_width,
            natural_height,
            ..
        } = self.box_type
        {
            let cb = Dimensions {
                content: Rect::new(
                    containing_block.content.x,
                    containing_block.content.y,
                    containing_block.content.width,
                    0.0,
                ),
                ..Default::default()
            };
            self.layout_image_in(
                natural_width,
                natural_height,
                &cb,
                Some(containing_block.content.height),
            );
            self.dimensions.content.x = origin_x;
            self.dimensions.content.y = origin_y;
        }
        self.apply_position_offsets_absolute(containing_block);
        let (dx, dy) = (
            self.dimensions.content.x - origin_x,
            self.dimensions.content.y - origin_y,
        );
        if dx != 0.0 || dy != 0.0 {
            for child in &mut self.children {
                crate::flex::translate_subtree(child, dx, dy);
            }
        }
        // On the block path this is where an inset-stretched box's used height
        // FIRST becomes known: the child was laid out against a stand-in whose
        // height is the parent's flow cursor (the static-position trick), so
        // the containing block's real height was not available until now.
        //
        // A translate carries the subtree but does not re-justify it. A flex
        // container whose main size just changed has to redistribute its free
        // space, or `justify-content` keeps the answer it computed from the
        // cursor — `center` in a stand-in the size of its own content means no
        // free space at all, and every item stays packed against the start
        // edge. Passing the containing block as well keeps step 11d's
        // re-derivation on the same number.
        let mut relaid = false;
        // A flex or grid container whose width the ratio re-derived is laid
        // out again as itself (#1443 delta R1: through the block path its
        // flex row stacked); a plain block below.
        let plain_block = matches!(self.box_type, BoxType::Block | BoxType::AnonymousBlock)
            && !(self.style.display.is_flex() || self.style.display.is_grid() || self.style.display.is_table());
        if self.style.display.is_flex()
            && (ratio_rewidth || self.inset_definite_content_height(containing_block).is_some())
        {
            crate::flex::layout_flex_container_in(
                self,
                &self.dimensions.clone(),
                Some(containing_block),
            );
        } else if self.style.display.is_grid() && ratio_rewidth {
            grid::layout_grid_container(self, self.dimensions.content.width, self.dimensions.content.height);
        } else if (ratio_rewidth && plain_block) || self.needs_percent_relayout_after_reanchor(containing_block) {
            // (Also when the ratio re-derived a plain block's width: the
            // children were laid out at the flow pass's width, so a centred
            // line stayed at x=0 and text did not wrap; #1443 R1 nit 1.)
            // The block path has the same hole for percentages: the children
            // resolved `height: 100%` before this box had a height, so they
            // took the no-base fallback. `inset: 0` > `h-full` > `h-full`
            // (a video player's backdrop) drew as a 32px strip in an 800px
            // box where Chrome 148 fills the layer. The used height is known
            // now and definite (CSS2 §10.6.4, or a percentage of the real
            // containing block), so the children are laid out again against
            // it. This box keeps the height it was given.
            let height = self.dimensions.content.height;
            // Only when the children were laid out against another base: a
            // re-anchor that changes nothing (a parent re-anchoring its
            // children again, or a layer its parent already sized through
            // `abspos_cb_hint`) costs nothing (#1043 R1 nit 1).
            let width = self.dimensions.content.width;
            if self.children_laid_at.is_none_or(|(laid_width, base)| {
                (laid_width - width).abs() > 0.01 || (base - height).abs() > 0.01
            }) {
                self.mark_percent_height_bases(Some(height), containing_block);
                self.layout_block_children(Some(height));
                self.dimensions.content.height = height;
                self.children_laid_at = Some((width, height));
                relaid = true;
            }
        }

        // An `inset`-stretched box changes SIZE here, after its own children
        // were anchored to its pre-stretch box: a `bottom: 2px` knob inside
        // an `inset: 0` slider sat 22px above the slider (settings' toggles,
        // n46). Its abspos children are re-anchored to the new padding box.
        // The relayout above put its abspos children back on the stand-in.
        if relaid
            || self.dimensions.content.width != origin_w
            || self.dimensions.content.height != origin_h
        {
            self.reanchor_absolute_children();
        }
    }

    /// The content height an absolutely positioned box will be given against
    /// `containing_block` (a padding box): a percentage or `calc()` height of
    /// it, or opposite insets with `height: auto`. `None` otherwise (also for
    /// an `aspect-ratio` height, whose width is stretched only at the
    /// re-anchor).
    fn abspos_used_content_height(&self, containing_block: &Dimensions) -> Option<f32> {
        if self.position != Position::Absolute {
            return None;
        }
        match &self.style.height {
            Length::Percent(_) => {
                self.definite_content_height_for_children(containing_block.content.height, true)
            }
            Length::Calc(sum) if sum.percent != 0.0 => {
                self.definite_content_height_for_children(containing_block.content.height, true)
            }
            Length::Auto => self.inset_definite_content_height(containing_block),
            _ => None,
        }
    }

    /// Whether `reanchor_absolute` must lay this block's children out again:
    /// a plain block (not flex, grid, table or replaced) whose used height
    /// only became definite against its real containing block (opposite
    /// insets with `height: auto`, or a percentage / `calc()` height), with
    /// an in-flow child whose height, `min-height` or `max-height` carries a
    /// percentage. Anything else resolved nothing against the stand-in.
    fn needs_percent_relayout_after_reanchor(&self, containing_block: &Dimensions) -> bool {
        let has_percent = |l: &Length| match l {
            Length::Percent(_) => true,
            Length::Calc(sum) => sum.percent != 0.0,
            _ => false,
        };
        matches!(self.box_type, BoxType::Block | BoxType::AnonymousBlock)
            && !(self.style.display.is_flex()
                || self.style.display.is_grid()
                || self.style.display.is_table())
            && (has_percent(&self.style.height)
                || self.inset_definite_content_height(containing_block).is_some()
                // `aspect-ratio` with an auto height: the ratio of the
                // (stretched or specified) width (#1043 R1 nit 2).
                || (matches!(self.style.height, Length::Auto)
                    && self.style.aspect_ratio.is_some_and(|r| r > 0.0 && r.is_finite())))
            && self.children.iter().any(|c| {
                !matches!(c.position, Position::Absolute | Position::Fixed)
                    && (has_percent(&c.style.height)
                        || has_percent(&c.style.min_height)
                        || has_percent(&c.style.max_height))
            })
    }

    /// CSS 2.1 §10.1: the containing block of an absolutely positioned
    /// descendant is the PADDING box of its positioned ancestor. Expressed as
    /// a `Dimensions` whose content rect is that padding box, because
    /// `apply_position_offsets_absolute` reads `containing_block.content`.
    fn abspos_containing_block(&self) -> Dimensions {
        Dimensions {
            content: self.dimensions.padding_box(),
            ..Default::default()
        }
    }

    /// Re-anchor every absolutely positioned child against this box's FINAL
    /// padding box. Runs once this box's own size and position are settled —
    /// after its children laid out, its height resolved and its own offsets
    /// (including an `inset: 0` stretch) applied.
    ///
    /// During child layout an abspos child resolves `bottom:` against a
    /// stand-in whose height is the parent's flow cursor (its static
    /// position). The old re-anchor ran inside that loop and only when the
    /// parent's `height` was an absolute length, against the CONTENT box: a
    /// `bottom: 2px` knob inside an `inset: 0` slider (settings' toggles),
    /// inside any auto-height positioned box, or inside a padded one landed
    /// against the parent's top / short of the padding edge. Idempotent:
    /// offsets are recomputed absolutely, so a box the parent's own move
    /// already carried simply lands in the same place.
    pub(crate) fn reanchor_absolute_children(&mut self) {
        let cb = self.abspos_containing_block();
        // Only a containing block walks down through the static boxes under it, and its walk stops
        // at the next containing block: each box is walked once (#1765 R1, the deep-page cost). Any
        // other box re-anchors through static inlines only, as before; its containing block's own
        // walk, which runs after it, places what is under its static blocks.
        let deep = self.is_abspos_containing_block();
        for child in &mut self.children {
            child.reanchor_absolute(&cb);
            if deep {
                child.reanchor_absolute_in_flow(&cb);
            } else {
                child.reanchor_absolute_in_inline(&cb);
            }
        }
        // A flex container's out-of-flow children take their static
        // position as the sole flex item (Flexbox 1 §4.1). Step 13 placed
        // them with their pre-pass size, or never ran (only out-of-flow
        // children, so no lines); this box is final now, so place them
        // again in its final content box with their final size.
        if self.style.display.is_flex()
            && self.children.iter().any(|c| {
                matches!(
                    c.style.position,
                    rustkit_css::Position::Absolute | rustkit_css::Position::Fixed
                )
            })
        {
            let content = self.dimensions.content;
            let (main, cross) = if self.style.flex_direction.is_row() {
                (content.width, content.height)
            } else {
                (content.height, content.width)
            };
            crate::flex::place_static_position_children(self, &cb, content, main, cross);
        }
    }

    /// An abspos box inside a non-positioned box (an inline, `<a><img
    /// style="position: absolute; width: 100%">`, or a block, `<div
    /// style="position: relative"><div><span style="position: absolute;
    /// left: 16px">`) has the nearest positioned ancestor's containing block,
    /// not that box's (CSS 2.1 §10.1): re-anchor it against `cb` too. The
    /// box's own layout anchored it to itself: ebay Live's thumbnails were 0
    /// wide (Chrome 148 245x375), and a Material text field's floating label
    /// sat 12px right of where Chrome puts it. A box that is a containing
    /// block itself (`is_abspos_containing_block`) is left alone: its own
    /// re-anchor covers what it holds.
    fn reanchor_absolute_in_flow(&mut self, cb: &Dimensions) {
        if self.is_abspos_containing_block() || matches!(self.box_type, BoxType::Image { .. }) {
            return;
        }
        for child in &mut self.children {
            child.reanchor_absolute(cb);
            child.reanchor_absolute_in_flow(cb);
        }
    }

    /// An abspos box inside a non-positioned inline (`<a><img style="position:
    /// absolute; width: 100%">`) under a box that is not a containing block:
    /// re-anchored against that box's `cb`, as develop did (ebay Live's
    /// thumbnails). The nearest containing block's `reanchor_absolute_in_flow`
    /// places it again when its turn comes.
    fn reanchor_absolute_in_inline(&mut self, cb: &Dimensions) {
        if !matches!(self.box_type, BoxType::Inline) || self.is_abspos_containing_block() {
            return;
        }
        for child in &mut self.children {
            child.reanchor_absolute(cb);
            child.reanchor_absolute_in_inline(cb);
        }
    }

    /// Whether this box is the containing block of its absolutely
    /// positioned descendants: positioned (by its style; `relative` is laid
    /// out as `Static`, see `transfer_positioning`), or any box that holds
    /// fixed boxes (`holds_fixed_boxes`: a transform or the `translate` /
    /// `rotate` / `scale` properties, `perspective`, `preserve-3d`, a filter,
    /// `will-change` naming one of those, `contain: layout | paint`; #1765 R1).
    fn is_abspos_containing_block(&self) -> bool {
        self.style.position != rustkit_css::Position::Static
            || !matches!(self.position, Position::Static)
            || self.holds_fixed_boxes()
    }

    /// Apply absolute positioning offsets.
    fn apply_position_offsets_absolute(&mut self, containing_block: &Dimensions) {
        let offsets = self.resolved_offsets(containing_block);
        let has_left = offsets.left.is_some();
        let has_right = offsets.right.is_some();
        let has_top = offsets.top.is_some();
        let has_bottom = offsets.bottom.is_some();
        // CSS 2.1 §10.3.8 / §10.6.5: an absolutely positioned REPLACED box
        // with `width: auto` or `height: auto` keeps its intrinsic size; both
        // offsets set is over-constrained and the end-side one is ignored.
        // Only a non-replaced box stretches between its two offsets.
        let replaced_image = matches!(self.box_type, BoxType::Image { .. });

        // Handle horizontal positioning
        if has_left && has_right {
            // When both left and right are set with width: auto, stretch to fill
            let left = offsets.left.unwrap();
            let right = offsets.right.unwrap();

            // Calculate stretched width if width is auto. A definite height
            // and an aspect-ratio give the width instead (Chrome 148:
            // `left:0; right:0; height:100px; aspect-ratio:2` is 200 wide, not
            // the 600 between the insets); that width was set with the box.
            let pb_w = self.dimensions.border.left
                + self.dimensions.border_with_gutter().right
                + self.dimensions.padding.left
                + self.dimensions.padding.right;
            let ratio_width = self
                .aspect_ratio_width_from_height(containing_block, Some(containing_block.content.height), pb_w)
                .is_some();
            if matches!(self.style.width, Length::Auto) && !replaced_image && !ratio_width {
                let available_width = containing_block.content.width
                    - left
                    - right
                    - self.dimensions.margin.left
                    - self.dimensions.margin.right
                    - self.dimensions.border.left
                    - self.dimensions.border_with_gutter().right
                    - self.dimensions.padding.left
                    - self.dimensions.padding.right;
                self.dimensions.content.width = available_width.max(0.0);
            }

            // Position from left
            self.dimensions.content.x = containing_block.content.x
                + left
                + self.dimensions.margin.left
                + self.dimensions.border.left
                + self.dimensions.padding.left;
        } else if let Some(left) = offsets.left {
            self.dimensions.content.x = containing_block.content.x
                + left
                + self.dimensions.margin.left
                + self.dimensions.border.left
                + self.dimensions.padding.left;
        } else if let Some(right) = offsets.right {
            self.dimensions.content.x = containing_block.content.right()
                - right
                - self.dimensions.margin.right
                - self.dimensions.border_with_gutter().right
                - self.dimensions.padding.right
                - self.dimensions.content.width;
        }

        // Handle vertical positioning
        if has_top && has_bottom {
            // When both top and bottom are set with height: auto, stretch to fill
            let top = offsets.top.unwrap();

            // Calculate stretched height if height is auto. The subtraction
            // lives in `inset_definite_content_height` so the flex container
            // path resolves the identical number.
            if !replaced_image {
                if let Some(available_height) =
                    self.inset_definite_content_height(containing_block)
                {
                    self.dimensions.content.height = available_height;
                }
            }

            // Position from top
            self.dimensions.content.y = containing_block.content.y
                + top
                + self.dimensions.margin.top
                + self.dimensions.border.top
                + self.dimensions.padding.top;
        } else if let Some(top) = offsets.top {
            self.dimensions.content.y = containing_block.content.y
                + top
                + self.dimensions.margin.top
                + self.dimensions.border.top
                + self.dimensions.padding.top;
        } else if let Some(bottom) = offsets.bottom {
            self.dimensions.content.y = containing_block.content.bottom()
                - bottom
                - self.dimensions.margin.bottom
                - self.dimensions.border_with_gutter().bottom
                - self.dimensions.padding.bottom
                - self.dimensions.content.height;
        }
    }

    /// Calculate block width.
    /// The content width an in-flow block's `aspect-ratio` gives its auto
    /// width from a definite height (css-sizing-4 §5.1), or None to fill.
    /// Definite here means a plain length: a percentage height (or a
    /// function that may hold one) is left to fill, since its containing
    /// block's height may be indefinite. Under
    /// `border-box` the ratio is the border box's, so this box's horizontal
    /// padding and border (`padding_border_w`) come off the derived width.
    fn aspect_ratio_width_from_height(
        &self,
        containing_block: &Dimensions,
        percent_base: Option<f32>,
        padding_border_w: f32,
    ) -> Option<f32> {
        let ratio = self.style.aspect_ratio?;
        if !(ratio > 0.0) || !ratio.is_finite() || !matches!(self.box_type, BoxType::Block) {
            return None;
        }
        // A calc() with no percentage term is a length too (Chrome 148:
        // `calc(2em + 4px)`, ratio 2, under an auto-height parent is 72x36).
        let length = match &self.style.height {
            Length::Px(_) | Length::Em(_) | Length::Rem(_) | Length::Vw(_) | Length::Vh(_)
            | Length::Vmin(_) | Length::Vmax(_) | Length::Zero => true,
            Length::Calc(sum) => sum.percent == 0.0,
            _ => false,
        };
        // A percentage (bare, or a calc() term) is definite when the parent
        // hands down a definite base (`percent_base`, the definite height a
        // block's layout receives) and it does not compute to auto (Chrome
        // 148: `height:50%; aspect-ratio:2` in a 200px-tall parent is
        // 200x100). min()/max()/clamp() still fill.
        let percentage = matches!(self.style.height, Length::Percent(_) | Length::Calc(_))
            && !self.percent_height_computes_to_auto();
        let base = match (length, percentage, percent_base) {
            (true, _, _) => containing_block.content.height,
            (false, true, Some(base)) => base,
            _ => return None,
        };
        let height = self.length_to_px(&self.style.height, base);
        Some(if self.style.box_sizing == BoxSizing::BorderBox {
            (height * ratio - padding_border_w).max(0.0)
        } else {
            height * ratio
        })
    }

    /// `calculate_block_width_based` with no definite height handed down:
    /// the tests' entry point (layout itself passes the parent's base).
    #[cfg(test)]
    fn calculate_block_width(&mut self, containing_block: &Dimensions) {
        self.calculate_block_width_based(containing_block, None);
    }

    /// `calculate_block_width` with the definite height the parent hands
    /// down (`layout_with_percent_base`), which a percentage height needs to
    /// give an aspect-ratio width.
    fn calculate_block_width_based(&mut self, containing_block: &Dimensions, percent_base: Option<f32>) {
        let style = &self.style;

        // Get values from style
        let margin_left = self.length_to_px(&style.margin_left, containing_block.content.width);
        let margin_right = self.length_to_px(&style.margin_right, containing_block.content.width);
        let border_left =
            self.length_to_px(&style.border_left_width, containing_block.content.width);
        let border_right =
            self.length_to_px(&style.border_right_width, containing_block.content.width);
        let padding_left = self.length_to_px(&style.padding_left, containing_block.content.width);
        let padding_right = self.length_to_px(&style.padding_right, containing_block.content.width);

        let total_margin_border_padding =
            margin_left + margin_right + border_left + border_right + padding_left + padding_right;

        // Calculate content width
        let content_width = match style.width {
            Length::Auto => {
                let available =
                    (containing_block.content.width - total_margin_border_padding).max(0.0);
                if style.width_max_content {
                    // css-sizing-3 §3.1: `width: max-content` is the box's own max-content size, not
                    // the container's and not clamped to it (CB3c). The estimator returns a
                    // border-box width, so strip this box's padding and border.
                    let pb = border_left + border_right + padding_left + padding_right;
                    (crate::grid::estimate_max_content_width(self) - pb).max(0.0)
                } else if let Some(width) = self.aspect_ratio_width_from_height(
                    containing_block,
                    percent_base,
                    border_left + border_right + padding_left + padding_right,
                ) {
                    // css-sizing-4 §5.1: with a definite height, the ratio
                    // gives the auto width, ahead of fill AND of shrink-to-fit:
                    // a float, inline-block, absolutely positioned box (even
                    // with left and right) or table with `height:100px;
                    // aspect-ratio:2` is 200 wide in Chrome 148, and a ratio
                    // of 10 is 1000 wide in a 600px parent (not clamped).
                    width
                } else if style.display.is_atomic_inline() {
                    // CSS2 §10.3.9: an atomic inline (inline-block/-flex/
                    // -grid) with width:auto shrinks to fit —
                    // min(max(preferred_min, available), preferred) — it
                    // never fills the containing block. The estimators
                    // return border-box widths, so strip this box's own
                    // padding+border to compare in content space.
                    let pb = border_left + border_right + padding_left + padding_right;
                    let preferred = (crate::grid::estimate_max_content_width(self) - pb).max(0.0);
                    let preferred_min =
                        (crate::grid::estimate_min_content_width(self) - pb).max(0.0);
                    preferred_min.max(available.min(preferred))
                } else if auto_width_shrinks_to_fit(
                    self.position,
                    &self.resolved_offsets(containing_block),
                ) {
                    // Out of flow: CSS 2.1 §10.3.7 makes `width: auto`
                    // shrink-to-fit rather than fill. `.footer { position:
                    // fixed; bottom: 1rem }` on new_tab is the corpus's
                    // clearest case: Chrome sizes it to its text at 137.59px,
                    // RustKit stretched it across the whole 1280px viewport.
                    //
                    // Presence of left/right is read through `resolved_offsets`
                    // — the same accessor `apply_position_offsets_absolute`
                    // uses to decide the very same stretch-vs-solve question —
                    // so the two cannot disagree about whether an offset was
                    // specified.
                    //
                    // Known limit, stated rather than hidden: for `position:
                    // fixed` the containing block is the viewport, and this
                    // function is handed the flow parent. That only matters
                    // when it clamps, i.e. when max-content exceeds `available`.
                    shrink_to_fit_content_width(self, available)
                } else if self.float != Float::None || self.style.display.is_table() {
                    // CSS 2.1 §10.3.5: a float with width:auto shrinks to
                    // fit; filling the line would leave nothing beside it.
                    // An auto-width table does too (§17.5.2.2: its max-content
                    // width, clamped to the containing block).
                    shrink_to_fit_content_width(self, available)
                } else if matches!(self.box_type, BoxType::Block)
                    && self.identity.as_ref().is_some_and(|id| id.tag == "button")
                {
                    // HTML rendering §15.5.3: a `<button>` whose inline size
                    // is `auto` takes its fit-content size, whatever its
                    // `display`. A text-only button is a form-control leaf
                    // sized from its label; one with element children is a
                    // block, flex or grid box here, and filled its container:
                    // eBay's `display: flex` header chevron was 2px wide in a
                    // 2px flyout target (Chrome 148: 73, its min-content).
                    shrink_to_fit_content_width(self, available)
                } else {
                    // Fill available space (CSS 2.1 §10.3.3)
                    available
                }
            }
            // css-sizing-3 §3.2: `fit-content` is min(max-content,
            // max(min-content, available)), the shrink-to-fit width, in
            // every context; unlike `auto` it never fills a block. The
            // `_` arm below read it as 0 (`Length::to_px`).
            Length::FitContent => {
                let available =
                    (containing_block.content.width - total_margin_border_padding).max(0.0);
                shrink_to_fit_content_width(self, available)
            }
            _ => {
                let specified_width =
                    self.length_to_px(&style.width, containing_block.content.width);
                // With box-sizing: border-box, the specified width includes padding and border
                if style.box_sizing == BoxSizing::BorderBox {
                    (specified_width - padding_left - padding_right - border_left - border_right)
                        .max(0.0)
                } else {
                    specified_width
                }
            }
        };

        // Apply min-width constraint (also respects box-sizing)
        let min_width_raw = self.length_to_px(&style.min_width, containing_block.content.width);
        let min_width = if style.box_sizing == BoxSizing::BorderBox && min_width_raw > 0.0 {
            (min_width_raw - padding_left - padding_right - border_left - border_right).max(0.0)
        } else {
            min_width_raw
        };
        let content_width = content_width.max(min_width);

        // Apply max-width constraint (also respects box-sizing)
        let max_width = match style.max_width {
            Length::Auto | Length::Zero => f32::INFINITY,
            _ => {
                let max_width_raw =
                    self.length_to_px(&style.max_width, containing_block.content.width);
                if style.box_sizing == BoxSizing::BorderBox {
                    (max_width_raw - padding_left - padding_right - border_left - border_right)
                        .max(0.0)
                } else {
                    max_width_raw
                }
            }
        };
        let content_width = content_width.min(max_width);

        // CSS 2.1 §10.3.3: auto horizontal margins absorb the space left
        // over once the used width is known. With width:auto the content
        // has already consumed all available space (free space is zero),
        // so this only moves boxes whose width came from a specified
        // width or a min/max-width clamp — `margin: 0 auto` centers them.
        // Auto margins resolved to 0.0 above, so free space is computed
        // against the non-auto sides only.
        // Floats are excluded: their auto margins are used as 0 (§10.3.5).
        let margin_left_auto =
            matches!(style.margin_left, Length::Auto) && self.float == Float::None;
        let margin_right_auto =
            matches!(style.margin_right, Length::Auto) && self.float == Float::None;
        let (margin_left, margin_right) = if margin_left_auto || margin_right_auto {
            let free_space = containing_block.content.width
                - content_width
                - border_left
                - border_right
                - padding_left
                - padding_right
                - margin_left
                - margin_right;
            if free_space > 0.0 {
                if margin_left_auto && margin_right_auto {
                    (
                        margin_left + free_space / 2.0,
                        margin_right + free_space / 2.0,
                    )
                } else if margin_left_auto {
                    (margin_left + free_space, margin_right)
                } else {
                    (margin_left, margin_right + free_space)
                }
            } else {
                (margin_left, margin_right)
            }
        } else {
            (margin_left, margin_right)
        };

        // CH2.E7: a classic scrollbar sits between the padding and the
        // border, and comes out of the content box (Chrome): the border
        // box keeps its width. It is its own gutter
        // (`dimensions.scrollbar`), not border, so `clientWidth` (the
        // padding box) excludes it and `borderRightWidth` reads the border.
        let (scrollbar, _) = self.scrollbar_reserve();
        let content_width = (content_width - scrollbar).max(0.0);
        self.dimensions.scrollbar.right = scrollbar;

        self.dimensions.content.width = content_width;
        self.dimensions.margin.left = margin_left;
        self.dimensions.margin.right = margin_right;
        self.dimensions.border.left = border_left;
        self.dimensions.border.right = border_right;
        self.dimensions.padding.left = padding_left;
        self.dimensions.padding.right = padding_right;
    }

    /// Calculate block position.
    fn calculate_block_position(&mut self, containing_block: &Dimensions) {
        let style = &self.style;

        self.dimensions.margin.top =
            self.length_to_px(&style.margin_top, containing_block.content.width);
        self.dimensions.margin.bottom =
            self.length_to_px(&style.margin_bottom, containing_block.content.width);
        self.dimensions.border.top =
            self.length_to_px(&style.border_top_width, containing_block.content.width);
        self.dimensions.border.bottom =
            self.length_to_px(&style.border_bottom_width, containing_block.content.width);
        self.dimensions.scrollbar.bottom = self.scrollbar_reserve().1;
        self.dimensions.padding.top =
            self.length_to_px(&style.padding_top, containing_block.content.width);
        self.dimensions.padding.bottom =
            self.length_to_px(&style.padding_bottom, containing_block.content.width);

        // Position below the containing block's content
        self.dimensions.content.x = containing_block.content.x
            + self.dimensions.margin.left
            + self.dimensions.border.left
            + self.dimensions.padding.left;

        self.dimensions.content.y = containing_block.content.y
            + containing_block.content.height
            + self.dimensions.margin.top
            + self.dimensions.border.top
            + self.dimensions.padding.top;

        tracing::trace!(
            "calculate_block_position: cb.y={}, cb.height={}, margin_top={}, result_y={}",
            containing_block.content.y,
            containing_block.content.height,
            self.dimensions.margin.top,
            self.dimensions.content.y
        );
    }

    /// Layout block children.
    /// Place an already laid-out float among the floats of its flow
    /// (CSS 2.1 §9.5.1): as far left/right as earlier floats allow, no
    /// higher than `start_y`, moving down until it fits. `floats` is in
    /// content-box coordinates of `container`. Returns the float's top.
    fn place_float(
        child: &mut LayoutBox,
        floats: &mut FloatContext,
        container: &Dimensions,
        start_y: f32,
    ) -> f32 {
        let mb = child.dimensions.margin_box();
        // CSS 2.1 §9.5.2: a float with `clear` goes below the floats it clears.
        let start_y = if child.clear == Clear::None {
            start_y
        } else {
            start_y.max(floats.clear(child.clear))
        };
        let (fx, fy) = floats.find_float_position(
            child.float,
            mb.width,
            mb.height,
            start_y,
            container.content.width,
        );
        crate::flex::translate_subtree(
            child,
            container.content.x + fx - mb.x,
            container.content.y + fy - mb.y,
        );
        let placed = Rect::new(fx, fy, mb.width, mb.height);
        if child.float == Float::Left {
            floats.add_left(placed);
        } else {
            floats.add_right(placed);
        }
        fy
    }

    /// CSS 2.1 §9.5.2: a box with `clear` has its border edge put below
    /// the floats it clears. Called after the box is laid out at the flow
    /// cursor; moves it down if it would start beside one. Returns the
    /// shift applied.
    fn apply_clearance(child: &mut LayoutBox, floats: &mut FloatContext, container_y: f32) -> f32 {
        if child.clear == Clear::None || floats.is_empty() {
            return 0.0;
        }
        let clear_y = container_y + floats.clear(child.clear);
        let top = child.dimensions.border_box().y;
        if top < clear_y {
            crate::flex::translate_subtree(child, 0.0, clear_y - top);
            clear_y - top
        } else {
            0.0
        }
    }

    /// How far `apply_clearance` would move `child` (0 when it clears
    /// nothing), without moving it.
    fn clearance_shift(child: &LayoutBox, floats: &FloatContext, container_y: f32) -> f32 {
        if child.clear == Clear::None || floats.is_empty() {
            return 0.0;
        }
        let bottoms =
            |v: &Vec<FloatExclusion>| v.iter().map(|f| f.rect.bottom()).fold(0.0, f32::max);
        let cleared = match child.clear {
            Clear::Left => bottoms(&floats.left_floats),
            Clear::Right => bottoms(&floats.right_floats),
            _ => bottoms(&floats.left_floats).max(bottoms(&floats.right_floats)),
        };
        (container_y + cleared - child.dimensions.border_box().y).max(0.0)
    }

    /// CSS 2.1 §9.4.1 / §9.5: an in-flow block child that does not establish
    /// a formatting context shares its parent's, so the floats placed so far
    /// (`floats`, in `parent`'s content coordinates) reach its line boxes.
    /// Returns them in page coordinates for `context_floats`, or `None` for
    /// a child that does not share the context.
    fn shared_floats(
        child: &LayoutBox,
        hands_floats_down: bool,
        floats: &FloatContext,
        parent: &Dimensions,
    ) -> Option<FloatContext> {
        let shares = hands_floats_down
            && matches!(child.box_type, BoxType::Block | BoxType::AnonymousBlock)
            && !child.style.display.is_atomic_inline()
            && !crate::margin_collapse::establishes_bfc(&child.style, child.float);
        shares.then(|| floats.translated(parent.content.x, parent.content.y))
    }

    /// The band (see `FloatContext::line_band`) of the first line at or
    /// below `*y` where a box `width` wide fits beside the floats, moving
    /// `*y` down to the next float edge until it does or no float remains
    /// (CSS 2.1 §9.5: a line box too narrow for its content shifts down).
    fn fitting_band(
        floats: &FloatContext,
        y: &mut f32,
        width: f32,
        band_h: f32,
        container_width: f32,
    ) -> (f32, f32) {
        let mut band = floats.line_band(*y, band_h, container_width);
        while band.1 < width - 0.01 && band.1 < container_width {
            let next = floats.next_clear_y_after(*y);
            if next <= *y {
                break;
            }
            *y = next;
            band = floats.line_band(*y, band_h, container_width);
        }
        band
    }

    /// See `is_inline_level_oof`: the boxes of `inline_oof` that no recorded
    /// line holds are aligned as an empty line of the band they were placed
    /// in.
    fn align_lone_inline_oof(
        children: &mut [LayoutBox],
        inline_oof: &[(usize, f32)],
        line_ranges: &[(usize, usize)],
        text_align: TextAlign,
    ) {
        for &(i, band_width) in inline_oof {
            if line_ranges.iter().any(|&(start, end)| start <= i && i < end) {
                continue;
            }
            let dx = match text_align {
                TextAlign::Right => band_width.max(0.0),
                TextAlign::Center => (band_width / 2.0).max(0.0),
                TextAlign::Left | TextAlign::Justify => 0.0,
            };
            if dx > 0.0 {
                crate::flex::translate_subtree(&mut children[i], dx, 0.0);
            }
        }
    }

    /// Move the content already on a line right by `dx` (a left float was
    /// placed on it). A run split over several lines moves only its last
    /// line, the one on this line box; floats and positioned boxes stay,
    /// except an abspos box that was inline-level (`is_inline_level_oof`).
    fn shift_line_content(children: &mut [LayoutBox], dx: f32) {
        for sib in children {
            if sib.float != Float::None
                || (matches!(sib.position, Position::Absolute | Position::Fixed)
                    && !is_inline_level_oof(sib))
            {
                continue;
            }
            if sib.text_flow_first_offset.is_some() {
                if let Some(last) = sib.text_lines.as_mut().and_then(|t| t.last_mut()) {
                    last.x_offset += dx;
                    continue;
                }
            }
            crate::flex::translate_subtree(sib, dx, 0.0);
        }
    }

    /// CSS 2.1 §9.5: an in-flow box whose border box must not overlap the margin
    /// box of a float in its formatting context: a block-level replaced element, a
    /// table, or a block that establishes a new block formatting context (including
    /// `display: flow-root`, which `establishes_bfc` leaves to collapse-through).
    /// Block-level form controls and `fieldset` avoid floats too (row
    /// FORM-CONTROL-FLOAT-AVOID): Chrome 148 lays them out as their own formatting
    /// context, like replaced boxes.
    fn avoids_floats(child: &LayoutBox) -> bool {
        if child.float != Float::None || matches!(child.position, Position::Absolute | Position::Fixed) {
            return false;
        }
        match child.box_type {
            BoxType::Image { .. } | BoxType::FormControl(_) => {
                !matches!(child.style.display, rustkit_css::Display::Inline)
                    && !child.style.display.is_atomic_inline()
            }
            BoxType::Block => {
                crate::margin_collapse::establishes_bfc(&child.style, child.float)
                    || child.style.display_modifier == rustkit_css::DisplayModifier::FlowRoot
                    || child.identity.as_ref().is_some_and(|id| {
                        matches!(id.tag.as_str(), "fieldset" | "input" | "select" | "textarea" | "button")
                    })
            }
            _ => false,
        }
    }

    /// CSS 2.1 §9.5 (row REPLACED-FLOAT-AVOID): after `child` is laid out at the flow
    /// cursor (and cleared), put its border box where it overlaps no float of
    /// `floats`: down to the first band, over its whole height, at least as wide as
    /// its border box, then at the start of that band. Its own margins may lie over a
    /// float: a fixed start margin places the border box no earlier than it would sit
    /// with no float (Chrome 148: `margin-left: 20px` beside a 100px float sits at
    /// 100), and an auto start margin takes what the band leaves. Returns the
    /// vertical shift.
    fn place_beside_floats(child: &mut LayoutBox, floats: &FloatContext, container: &Dimensions) -> f32 {
        if floats.is_empty() || !Self::avoids_floats(child) {
            return 0.0;
        }
        let content = container.content;
        let bb = child.dimensions.border_box();
        let mut y = bb.y - content.y;
        let (left, band) = Self::fitting_band(floats, &mut y, bb.width, bb.height.max(1.0), content.width);
        let dy = y - (bb.y - content.y);
        let margin = child.dimensions.margin;
        let auto_start = matches!(child.style.margin_left, Length::Auto);
        let auto_end = matches!(child.style.margin_right, Length::Auto);
        // Whether a float narrows the band the box ends up in.
        let narrowed = band < content.width - 0.01 || left > 0.01;
        let x = if !narrowed && dy <= 0.001 {
            // No float beside it where it was laid out: where its own layout put it.
            bb.x - content.x
        } else if auto_start && auto_end {
            left + ((band - bb.width) / 2.0).max(0.0)
        } else if auto_start {
            left + (band - bb.width - margin.right.max(0.0)).max(0.0)
        } else if narrowed {
            // Beside a float a start margin may lie over it, never push the box
            // before the band (Chrome 148: margin-left -20 beside a right float
            // sits at 0).
            left.max(margin.left)
        } else {
            // Moved below every float: its own margin, negative too (Chrome: -20).
            margin.left
        };
        let dx = content.x + x - bb.x;
        if dx.abs() > 0.001 || dy > 0.001 {
            crate::flex::translate_subtree(child, dx, dy);
        }
        dy
    }

    /// CSS 2.1 §9.5: a block that establishes a formatting context
    /// (overflow other than visible, flex, grid) must not overlap the
    /// floats beside it; it is laid out in the band they leave free.
    fn narrow_beside_floats(
        child: &LayoutBox,
        floats: &FloatContext,
        cb: &mut Dimensions,
        cursor_y: f32,
    ) {
        if floats.is_empty()
            || !matches!(child.box_type, BoxType::Block)
            || !Self::avoids_floats(child)
        {
            return;
        }
        let width = cb.content.width;
        // A box with `clear` is laid out below the floats it clears
        // (`apply_clearance` moves it after its layout): the band beside
        // it is the one at that level, not at the cursor. Narrowed at the
        // cursor, a `clear: both; display: flex` box after a 180px float
        // sat under it at x 180, 620 wide (Chrome: 0, 800).
        let bottoms = |v: &Vec<FloatExclusion>| v.iter().map(|f| f.rect.bottom()).fold(0.0, f32::max);
        let y = match child.clear {
            Clear::None => cursor_y,
            Clear::Left => cursor_y.max(bottoms(&floats.left_floats)),
            Clear::Right => cursor_y.max(bottoms(&floats.right_floats)),
            _ => cursor_y
                .max(bottoms(&floats.left_floats))
                .max(bottoms(&floats.right_floats)),
        };
        let (left, right) = floats.available_width(y, width);
        if left > 0.0 || right < width {
            // The box's own margins may lie over the floats: only the part of a
            // float that reaches past a margin narrows it (Chrome 148: margin-left
            // 20 beside a 100px float is 100/300, margin-left 150 is 150/250). The
            // containing block is the band widened by the margins the floats cover,
            // so the margins laid out inside it put the border box at
            // `max(band start, margin)`. An auto margin counts as 0 here.
            let margin = |m: &Length| match m {
                Length::Auto => 0.0,
                m => child.length_to_px(m, width),
            };
            let (ml, mr) = (margin(&child.style.margin_left), margin(&child.style.margin_right));
            let start = left.max(ml) - ml;
            let end = right.min(width - mr) + mr;
            cb.content.x += start;
            cb.content.width = (end - start).max(0.0);
        }
    }

    fn layout_block_children(&mut self, definite_height: Option<f32>) {
        if self.style.display.is_table() {
            return table::layout_table_contents(self);
        }
        let mut cursor_y = 0.0;
        let mut cursor_x = 0.0;
        let mut line_height = 0.0_f32;
        // Extent of the current line BELOW the baseline contributed by boxes
        // whose bottom edge IS their baseline (empty atomic inlines, images):
        // the strut's descent extends the line box under them.
        let mut line_below_baseline = 0.0_f32;
        // Above/below-baseline extents of the current line's baseline-anchored
        // members; the strut floors both when the line closes (line_advance).
        let mut line_extents = (0.0_f32, 0.0_f32);
        let container_width = self.dimensions.content.width;
        let text_align = self.style.text_align;
        // INLINE-MID-LINE: a non-atomic inline starts mid-line and wraps on
        // left-aligned, left-to-right lines with no floats beside them. Centred
        // and right-aligned lines, and lines beside floats, keep moving an
        // inline that does not fit to the next line for now.
        let inline_flows = matches!(text_align, TextAlign::Left)
            && self.style.direction == rustkit_css::Direction::Ltr;
        let strut_descent = self.inline_strut_descent();
        let strut = Self::text_line_box_extents(&self.style);
        // A `<br>` on an otherwise empty line still produces a line box of
        // the container's line-height (CSS 2.1 §9.4.2 / §10.8).
        let empty_line_height = self.get_line_height();
        // white-space: nowrap|pre suppress soft-wrapping of inline-level
        // children — the line box grows past container_width and overflow
        // handles any scroll. Captured before the &mut children borrow.
        let container_allows_wrap = !matches!(
            self.style.white_space,
            rustkit_css::WhiteSpace::Nowrap | rustkit_css::WhiteSpace::Pre
        );
        // css-text-3 §5.1: an author `width: 0` is a RESOLVED used width, so
        // text in it wraps at every opportunity it has (WPT
        // break-boundary-2-chars-001: `a` / `b` / `c` down a zero-wide
        // break-all inline-block). The block path reads a bare 0 as "no
        // resolved width yet" (intrinsic pass); only the container can say
        // which zero this is. Absolute lengths only — a percentage of an
        // unresolved parent also lands on 0 and must keep the guard.
        let container_is_definite_zero = container_width <= 0.0
            && (matches!(self.style.width, Length::Zero)
                || matches!(self.style.width, Length::Px(px) if px <= 0.0));

        // Track lines for text-align adjustment after layout: (start_index, end_index, line_width)
        let mut lines: Vec<(usize, usize, f32, (f32, f32))> = Vec::new();
        let mut line_start_index: Option<usize> = None;
        let mut line_width = 0.0_f32;
        // IFC Slice B2: phase-5 mid-line splits whose CLOSED lines (line 0
        // + middles) need alignment after the loop: (line_start, text_index).
        let mut split_records: Vec<(usize, usize)> = Vec::new();
        // The edge of the text last placed on the open line, for the
        // cross-node seam kern (`seam_kern`).
        let mut seam: Option<SeamEdge> = None;
        // Floats placed among these children, in content-box coordinates
        // (x from 0 at the content edge, y relative to the content top).
        // A block that shares its parent's formatting context starts with
        // that context's floats (CSS 2.1 §9.5; see `context_floats`).
        let shares_context = self.context_floats.is_some();
        let mut floats = self
            .context_floats
            .take()
            .map(|f| f.translated(-self.dimensions.content.x, -self.dimensions.content.y))
            .unwrap_or_default();
        let mut last_float_top = 0.0_f32;
        // In-flow block children that do not establish a formatting context
        // share this one: they get its floats and hand theirs back. The
        // children of a flex, grid or multi-column container do not.
        let hands_floats_down = !(self.style.display.is_flex() || self.style.display.is_grid())
            && multicol::column_geometry(&self.style, container_width).is_none();
        // Content a left float placed mid-line pushed right: (start, end, dx).
        let mut line_shifts: Vec<(usize, usize, f32)> = Vec::new();
        // Abspos boxes that were inline-level, placed on a line: (index, the
        // width of that line's band beside the floats). `text-align` moves
        // them with their line (CH2.B25b).
        let mut inline_oof: Vec<(usize, f32)> = Vec::new();
        // The first of them placed while no line was open: the next line
        // that opens starts at it, so it is aligned with that line.
        let mut pending_oof: Option<usize> = None;

        // PRE-WRAP-NEWLINE-AT-INLINE-END: the inline before this child ended with a preserved
        // newline, so this child starts the next line box (`inline_ends_with_preserved_newline`).
        let mut break_after_inline = false;
        for (i, child) in self.children.iter_mut().enumerate() {
            if std::mem::take(&mut break_after_inline) {
                seam = None;
                if let Some(start) = line_start_index {
                    lines.push((
                        start,
                        i,
                        line_width,
                        floats.line_band(cursor_y, empty_line_height, container_width),
                    ));
                }
                cursor_y += if cursor_x > 0.0 || line_height > 0.0 {
                    line_advance(line_height, line_below_baseline, line_extents, strut)
                } else {
                    empty_line_height
                };
                cursor_x = 0.0;
                line_height = 0.0;
                line_below_baseline = 0.0;
                line_extents = (0.0, 0.0);
                line_start_index = None;
                line_width = 0.0;
                pending_oof = None;
            }
            break_after_inline = Self::inline_ends_with_preserved_newline(child);
            // Skip absolutely/fixed positioned children for flow layout.
            // The stand-in's height is the flow cursor (static position);
            // `bottom`/`inset` are re-resolved against the real padding box
            // by reanchor_absolute_children once this box is final.
            if child.position == Position::Absolute || child.position == Position::Fixed {
                let mut cb = self.dimensions.clone();
                // A block-level box would close the open line: its static
                // position is below that line box (CH2.B25). One that was
                // inline-level stays on the line, where it would have gone.
                cb.content.height = if child.style.abspos_was_inline_level {
                    let (line_left, band_width) =
                        floats.line_band(cursor_y, empty_line_height, container_width);
                    cb.content.x += line_left + cursor_x;
                    inline_oof.push((i, band_width));
                    if line_start_index.is_none() && pending_oof.is_none() {
                        pending_oof = Some(i);
                    }
                    cursor_y
                } else {
                    cursor_y + open_line_advance(cursor_x, line_height, line_below_baseline, line_extents, strut)
                };
                // This box is the child's containing block and knows its own
                // height: hand the child its real padding box, so it lays its
                // children out once, at the height its re-anchor will keep.
                if child.position == Position::Absolute && self.position != Position::Static {
                    if let Some(h) = definite_height {
                        let pb = self.dimensions.padding_box();
                        child.abspos_cb_hint = Some(Rect::new(
                            pb.x,
                            pb.y,
                            pb.width,
                            h + self.dimensions.padding.top + self.dimensions.padding.bottom,
                        ));
                    }
                }
                child.layout_with_definite_height(&cb, cb.content.height);
                // A box that is not a block never takes the hint (#1043 R1
                // LOW): it must not outlive this layout.
                child.abspos_cb_hint = None;
                continue;
            }

            // CSS 2.1 §9.5.1: a float leaves the flow. Its top is the
            // current line's top (never above an earlier float); it goes
            // as far left/right as the floats already placed allow, moving
            // down until it fits. The flow cursor does not advance. Before
            // this, a float laid out at x=0 like a block (left and right
            // floats alike), so a row of `float:left` items stacked on top
            // of each other.
            if child.float != Float::None {
                let mut cb = self.dimensions.clone();
                cb.content.height = cursor_y;
                child.layout_with_percent_base(
                    &cb,
                    definite_height.or((cb.content.height > 0.0).then_some(cb.content.height)),
                );
                // A float that does not fit beside the content already on
                // the line goes below that line (CSS 2.1 §9.5.1 rules 6
                // and 8: it may not overlap the line's content).
                let (old_left, old_width) =
                    floats.line_band(cursor_y, empty_line_height, container_width);
                let mut start_y = cursor_y.max(last_float_top);
                if cursor_x > 0.0
                    && cursor_x + child.dimensions.margin_box().width > old_width + 0.01
                {
                    start_y = start_y.max(
                        cursor_y
                            + line_advance(line_height, line_below_baseline, line_extents, strut),
                    );
                }
                last_float_top = Self::place_float(child, &mut floats, &self.dimensions, start_y);
                // A left float placed on the current line pushes the content
                // already on it right: the line box now starts after it.
                if cursor_x > 0.0 && child.float == Float::Left {
                    let new_left = floats
                        .line_band(cursor_y, empty_line_height, container_width)
                        .0;
                    if let Some(start) = line_start_index.filter(|_| new_left > old_left) {
                        line_shifts.push((start, i, new_left - old_left));
                    }
                }
                continue;
            }

            // `<br>`: forced line break — close the current line box. With
            // nothing on the line yet, the break still advances by one
            // empty line box.
            if matches!(child.box_type, BoxType::LineBreak) {
                seam = None;
                if let Some(start) = line_start_index {
                    lines.push((
                        start,
                        i,
                        line_width,
                        floats.line_band(cursor_y, empty_line_height, container_width),
                    ));
                }
                let advance = if cursor_x > 0.0 || line_height > 0.0 {
                    line_advance(line_height, line_below_baseline, line_extents, strut)
                } else {
                    empty_line_height
                };
                child.dimensions.content = Rect::new(
                    self.dimensions.content.x
                        + floats
                            .line_band(cursor_y, empty_line_height, container_width)
                            .0
                        + cursor_x,
                    self.dimensions.content.y + cursor_y,
                    0.0,
                    0.0,
                );
                cursor_y += advance;
                cursor_x = 0.0;
                line_height = 0.0;
                line_below_baseline = 0.0;
                line_extents = (0.0, 0.0);
                line_start_index = None;
                line_width = 0.0;
                pending_oof = None;
                continue;
            }

            // Check if child is an atomic inline (inline-block/-flex/-grid)
            let is_inline_block = child.style.display.is_atomic_inline();
            // CSS2 §9.4.2: ALL inline-level boxes share line boxes, not just
            // atomic inlines — non-atomic inline boxes (spans/links), inline
            // form controls and inline images flow on the same line. A text
            // run joins the current line only when it fits the remaining
            // space as a single line; longer text keeps the block path and
            // wraps there (full IFC text splitting is a later phase).
            // CSS 2.1 §9.5: the band this line box has beside the floats
            // (the whole content width when there are none).
            let (mut line_left, mut line_avail) =
                floats.line_band(cursor_y, empty_line_height, container_width);
            let flows_inline = is_inline_block
                || (child.style.display == rustkit_css::Display::Inline
                    && matches!(
                        child.box_type,
                        BoxType::Inline | BoxType::FormControl(_) | BoxType::Image { .. }
                    ))
                // IFC Slice B (symmetric join): a fitting text run joins the
                // line from ANY cursor position, including 0. The old
                // cursor_x > 0 gate sent the FIRST text sibling down the
                // block path, so `Some <b>bold</b> text` stacked as
                // "Some" / "bold text" — half line-model, half leaf-model
                // (session-3 falsification). Non-fitting text keeps the
                // block path (wrap or phase-5 split as before).
                // Under nowrap/pre, text never soft-wraps, so it joins the
                // line from any cursor position — even past container_width
                // (e.g. whitespace between inline-blocks in an overflow-x
                // scroller). Otherwise it flows inline only when it fits.
                || (matches!(child.box_type, BoxType::Text(_))
                    && (!container_allows_wrap
                        || child.text_single_line_width() <= line_avail - cursor_x));

            if flows_inline {
                // Cross-node shaping: kern the seam pair with the text
                // before this child, as one shaped run would.
                let kern = Self::seam_kern(seam.as_ref(), Self::seam_edge(child, false).as_ref());
                cursor_x += kern;
                line_width += kern;
                // Layout inline-level child to get its dimensions first
                let mut cb = self.dimensions.clone();
                cb.content.x = self.dimensions.content.x + line_left + cursor_x;
                cb.content.y = self.dimensions.content.y + cursor_y;
                // Children self-position at cb.y + cb.height; the cursor is
                // already baked into cb.y, so the height term must be zero.
                cb.content.height = 0.0;
                if inline_flows
                    && container_allows_wrap
                    && floats.is_empty()
                    && matches!(child.box_type, BoxType::Inline)
                    && child.style.display == rustkit_css::Display::Inline
                {
                    child.inline_flow = Some(InlineFlow {
                        left: self.dimensions.content.x + line_left,
                        width: line_avail,
                        line_top: self.dimensions.content.y + cursor_y,
                        pen: cursor_x,
                    });
                }
                child.layout_with_percent_base(
                    &cb,
                    definite_height.or((cb.content.height > 0.0).then_some(cb.content.height)),
                );

                let child_width = child.dimensions.margin_box().width;
                let child_height = child.dimensions.margin_box().height;
                let splits_across_lines = matches!(child.box_type, BoxType::Inline);
                // The width that must fit beside the floats before the box
                // may sit on a line (none for an inline, which splits).
                let fit_width = if splits_across_lines {
                    0.0
                } else {
                    child_width
                };

                // Check if child fits on current line (nowrap/pre never soft-wrap)
                // An inline that started here and wrapped in flow is already
                // split across the lines (INLINE-MID-LINE).
                if container_allows_wrap
                    && cursor_x > 0.0
                    && cursor_x + child_width > line_avail
                    && child.inline_flow_end.is_none()
                {
                    // Record completed line for text-align
                    if let Some(start) = line_start_index {
                        lines.push((
                            start,
                            i,
                            line_width,
                            floats.line_band(cursor_y, empty_line_height, container_width),
                        ));
                    }

                    // Wrap to next line
                    cursor_y += line_advance(line_height, line_below_baseline, line_extents, strut);
                    cursor_x = 0.0;
                    line_height = 0.0;
                    line_below_baseline = 0.0;
                    line_extents = (0.0, 0.0);
                    line_start_index = Some(i);
                    line_width = 0.0;

                    // Re-layout at new position
                    // The next line may be narrowed by floats too: move down
                    // until the box fits beside them or none remain. A
                    // non-atomic inline splits instead (it keeps the band).
                    (line_left, line_avail) = Self::fitting_band(
                        &floats,
                        &mut cursor_y,
                        fit_width,
                        empty_line_height,
                        container_width,
                    );
                    cb.content.x = self.dimensions.content.x + line_left;
                    cb.content.y = self.dimensions.content.y + cursor_y;
                    child.layout_with_percent_base(
                        &cb,
                        definite_height.or((cb.content.height > 0.0).then_some(cb.content.height)),
                    );
                }

                // At the start of a line beside floats, a box too wide for
                // the band moves down until it fits (CSS 2.1 §9.5).
                if container_allows_wrap
                    && !splits_across_lines
                    && cursor_x == 0.0
                    && child_width > line_avail + 0.01
                    && line_avail < container_width
                {
                    let y0 = cursor_y;
                    (line_left, _) = Self::fitting_band(
                        &floats,
                        &mut cursor_y,
                        child_width,
                        empty_line_height,
                        container_width,
                    );
                    if cursor_y != y0 {
                        cb.content.x = self.dimensions.content.x + line_left;
                        cb.content.y = self.dimensions.content.y + cursor_y;
                        child.layout_with_percent_base(
                            &cb,
                            definite_height
                                .or((cb.content.height > 0.0).then_some(cb.content.height)),
                        );
                    }
                }

                // Track line start
                if line_start_index.is_none() {
                    line_start_index = Some(pending_oof.take().unwrap_or(i));
                }

                // Position the child. The cursor addresses the MARGIN box;
                // the content rect sits margin+border+padding inside it
                // (dropping border/padding here shifted every decorated
                // inline-block up-left by border+padding).
                child.dimensions.content.x = self.dimensions.content.x
                    + line_left
                    + cursor_x
                    + child.dimensions.margin.left
                    + child.dimensions.border.left
                    + child.dimensions.padding.left;
                child.dimensions.content.y = self.dimensions.content.y
                    + cursor_y
                    + child.dimensions.margin.top
                    + child.dimensions.border.top
                    + child.dimensions.padding.top;

                // NON-REPLACED inline (§10.6.1/§10.8.1): the rect is the
                // content area, but the LINE still advances by the child's
                // line-height, and the content box sits a half-leading below
                // the line top. Replaced/atomic inlines keep border-box line
                // sizing. Without the decoupling, shrinking the rect would
                // collapse every line to font height — the advance and the
                // report are different quantities.
                if matches!(child.box_type, BoxType::Inline) {
                    let (_, half_leading) = child.inline_content_area();
                    // Negative too: the rect sits above its slot when the
                    // line-height is smaller than the content area.
                    if half_leading != 0.0 {
                        child.shift_inline_content_area(half_leading);
                    }
                    line_height = line_height.max(child.get_line_height());
                    // The inline's text wrapped onto several line boxes: the
                    // flow must advance past ALL of them, exactly as the
                    // phase-5 split below does for a bare text run. Before
                    // n50 the line advanced by ONE line-height and the next
                    // block sibling was laid over lines 2..n (`<p><span>long
                    // text</span></p>` was one line tall; `<pre><code>` six
                    // lines painted over the following paragraph).
                    let wrapped_pitch = Self::set_wrapped_pitch(child, strut);
                    if let Some((n_lines, last_end, _)) =
                        Self::inline_wrapped_tail(child, self.dimensions.content.x)
                    {
                        // SET2 (see the split run): the strut union per line.
                        let (own, lh, pitch) = wrapped_pitch.unwrap_or(((0.0, 0.0), line_height, line_height));
                        // WRAPPED-SPAN-STRUT: SET2 steps the lines by the strut union, but each
                        // line's baseline is also the LARGER ascent below its top, and the span
                        // was left at its own half-leading. When the strut reaches higher above
                        // the baseline than the run's box, the run sits that much lower on every
                        // line (Chrome for Testing 148: a 12.8px span with line-height 1.5 in a
                        // 16px Segoe UI block sits 17 - 15 = 2 lower; under Arial the two are
                        // equal). Only an inline that starts its line: one after other content
                        // shares a baseline the recorded-lines pass seats.
                        let seat = (strut.0 - own.0).max(0.0);
                        if wrapped_pitch.is_some() && cursor_x == 0.0 && seat > 0.0 {
                            crate::flex::translate_subtree(child, 0.0, seat);
                        }
                        if let Some(start) = line_start_index {
                            lines.push((
                                start,
                                i + 1,
                                line_width + child_width,
                                floats.line_band(cursor_y, empty_line_height, container_width),
                            ));
                        }
                        let first = (line_extents.0.max(own.0), line_extents.1.max(own.1));
                        cursor_y += line_advance(line_height, line_below_baseline, first, strut).max(lh)
                            + (n_lines as f32 - 2.0).max(0.0) * pitch;
                        cursor_x = (last_end
                            - floats
                                .line_band(cursor_y, empty_line_height, container_width)
                                .0)
                            .max(0.0);
                        line_width = cursor_x;
                        line_height = lh;
                        line_below_baseline = 0.0;
                        line_extents = own;
                        line_start_index = Some(i);
                        seam = Self::seam_edge(child, true);
                        continue;
                    }
                    // The atomic inlines inside it are on this line too.
                    // Not above: wrapped text inside one of them is counted
                    // there as the inline's own lines, and both together
                    // made a two-line `inline-block` heading in a link 130
                    // tall for its 76.
                    line_height = line_height.max(child.tallest_atomic_in_inline());
                } else {
                    line_height = line_height.max(child_height);
                }
                // Advance cursor
                cursor_x += child_width;
                line_width += child_width;
                seam = Self::seam_edge(child, true);
                // vertical-align: top|bottom boxes do not anchor to the
                // baseline at all (CSS2 §10.8): a top-aligned box hangs from
                // the line-box top, so a tall one SWALLOWS the strut instead
                // of stacking above its descent. Extending the strut under
                // them made every nowrap card row strut_descent too tall —
                // sticky-scroll's .horizontal-scroll read 156.8 where Chrome
                // reads 150 (+6.8 = descent + half-leading at line-height
                // 1.6), and the error cascaded into every later sibling's y.
                // Every baseline-anchored member raises the line's ascent or
                // deepens its descent; the line box is their sum, not the
                // tallest member (n54: `<label>Text:</label><input>` with no
                // whitespace between built a 19px line for Chrome's 24).
                let member_extents = match child.float {
                    Float::None => child.line_member_baseline_extents(&self.style),
                    _ => None,
                };
                if let Some((above, below)) = member_extents {
                    line_extents = (line_extents.0.max(above), line_extents.1.max(below));
                }
                if child.aligns_own_baseline() && child.baseline_is_bottom_edge() {
                    // Box bottom sits ON the baseline; the strut extends the
                    // line box below it (CSS2 §10.8.1).
                    line_below_baseline = line_below_baseline.max(child_height + strut_descent);
                }

                if child.float != Float::None {
                    // Floated elements don't affect cursor
                    cursor_x -= child_width;
                    line_width -= child_width;
                }
            } else if Self::text_splits_inline(child, cursor_x) {
                // Phase 5 (IFC text splitting): a text run that does NOT fit
                // the remaining space fills it and wraps onward at full
                // width instead of dropping to its own block row.
                let cb = self.dimensions.clone();
                let line_top = self.dimensions.content.y + cursor_y;
                let kern = Self::seam_kern(seam.as_ref(), Self::seam_edge(child, false).as_ref());
                cursor_x += kern;
                line_width += kern;
                let (n_lines, last_w) = child.layout_text_in_flow(
                    &cb,
                    line_top,
                    cursor_x,
                    &floats,
                    (line_left, line_avail),
                );
                seam = Self::seam_edge(child, true);
                let lh = child.get_line_height();
                if n_lines <= 1 {
                    // Degenerate (shaping fallback): continue the line.
                    cursor_x += last_w;
                    line_width += last_w;
                    line_height = line_height.max(lh);
                } else {
                    // Line 0 closes the current line box; middle lines are
                    // full; the LAST line stays open for following content.
                    // B2: the closed lines are aligned by align_split_close
                    // after the loop (the open last line is aligned by the
                    // recorded-lines pass when it eventually closes).
                    split_records.push((line_start_index.unwrap_or(i), i));
                    // SET2: every line is the union of the strut and the
                    // run's box, so the middle lines step by that pitch and
                    // the open last line carries the run's extents.
                    let (own, _, pitch) = Self::set_wrapped_pitch(child, strut).unwrap_or(((0.0, 0.0), lh, lh));
                    let first = (line_extents.0.max(own.0), line_extents.1.max(own.1));
                    cursor_y += line_advance(line_height, line_below_baseline, first, strut).max(lh)
                        + (n_lines as f32 - 2.0).max(0.0) * pitch;
                    cursor_x = last_w;
                    line_width = last_w;
                    line_height = lh;
                    line_below_baseline = 0.0;
                    line_extents = own;
                    line_start_index = Some(i);
                }
            } else {
                seam = None;
                // Regular block layout
                pending_oof = None;
                // First, finish any inline-block line
                if cursor_x > 0.0 {
                    if let Some(start) = line_start_index {
                        lines.push((
                            start,
                            i,
                            line_width,
                            floats.line_band(cursor_y, empty_line_height, container_width),
                        ));
                    }
                    cursor_y += line_advance(line_height, line_below_baseline, line_extents, strut);
                    cursor_x = 0.0;
                    line_height = 0.0;
                    line_below_baseline = 0.0;
                    line_extents = (0.0, 0.0);
                    line_start_index = None;
                    line_width = 0.0;
                }

                let mut cb = self.dimensions.clone();
                cb.content.height = cursor_y;
                Self::narrow_beside_floats(child, &floats, &mut cb, cursor_y);
                let shared =
                    Self::shared_floats(child, hands_floats_down, &floats, &self.dimensions);
                child.context_floats = shared.clone();
                match (container_is_definite_zero, &child.box_type) {
                    // Author `width: 0`: block-path text wraps against it
                    // (see layout_text_with_zero_wrap).
                    (true, BoxType::Text(t)) => {
                        let t = t.clone();
                        child.layout_text_with_zero_wrap(t, &cb, true);
                    }
                    _ => child.layout_with_percent_base(
                        &cb,
                        definite_height.or((cb.content.height > 0.0).then_some(cb.content.height)),
                    ),
                }
                // A cleared block that shares the floats is laid out again
                // where its clearance puts it, so its lines are broken
                // beside the floats it actually sits next to.
                let shift = Self::clearance_shift(child, &floats, self.dimensions.content.y);
                if shift > 0.0 && shared.is_some() {
                    cb.content.height += shift;
                    cursor_y += shift;
                    child.context_floats = shared;
                    child.layout_with_percent_base(
                        &cb,
                        definite_height.or((cb.content.height > 0.0).then_some(cb.content.height)),
                    );
                }
                cursor_y += Self::apply_clearance(child, &mut floats, self.dimensions.content.y);
                cursor_y += Self::place_beside_floats(child, &floats, &self.dimensions);
                if let Some(f) = child.context_floats.take() {
                    floats = f.translated(-self.dimensions.content.x, -self.dimensions.content.y);
                }

                // An inline-level box (e.g. a styled <span>/<a>) laid out on
                // its own is centered/right-aligned as a single-item line so
                // its box decoration follows text-align.
                if matches!(child.box_type, BoxType::Inline) {
                    lines.push((
                        i,
                        i + 1,
                        child.dimensions.margin_box().width,
                        (0.0, container_width),
                    ));
                }
                // IFC Slice A: a text run laid on the block path (a lone or
                // first text child — the inline gate requires cursor_x > 0)
                // is a single-item line. Leaves no longer self-align, so
                // without this record centered headings would go left.
                if matches!(child.box_type, BoxType::Text(_)) {
                    lines.push((
                        i,
                        i + 1,
                        child.dimensions.content.width,
                        (0.0, container_width),
                    ));
                }

                if child.float == Float::None {
                    cursor_y += child.dimensions.margin_box().height;
                    // An inline image on the baseline leaves the strut's
                    // descent + half-leading below it (see inline_strut_descent).
                    if matches!(child.box_type, BoxType::Image { .. })
                        && child.style.display == rustkit_css::Display::Inline
                    {
                        cursor_y += strut_descent;
                    }
                }
            }
        }

        // Record any remaining inline-block line
        if cursor_x > 0.0 {
            if let Some(start) = line_start_index {
                lines.push((
                    start,
                    self.children.len(),
                    line_width,
                    floats.line_band(cursor_y, empty_line_height, container_width),
                ));
            }
            cursor_y += line_advance(line_height, line_below_baseline, line_extents, strut);
        }

        // IFC Slice B2: align the CLOSED lines of each mid-line split
        // (line 0 = prior siblings + first fragment as one unit; middles
        // per-line) before the recorded-lines pass touches last fragments.
        for (start, end, dx) in line_shifts {
            Self::shift_line_content(&mut self.children[start..end], dx);
        }

        for (start, ti) in split_records {
            Self::align_split_close(
                &mut self.children,
                start,
                ti,
                container_width,
                text_align,
                &floats,
                self.dimensions.content.y,
                empty_line_height,
            );
        }

        // Apply text-align to all recorded lines
        let line_ranges: Vec<(usize, usize)> = lines.iter().map(|l| (l.0, l.1)).collect();
        let valign_font = self.style.clone();
        // YT-CARD-SUBTITLE: wrapped inlines align line by line over all their
        // records at once; the records they took are not aligned again.
        let records: Vec<(usize, usize, f32)> = lines.iter().map(|l| (l.0, l.1, (l.3).1)).collect();
        let aligned = Self::align_wrapped_inline_records(&mut self.children, &records, text_align);
        for (r, (start, end, width, (_, band_width))) in lines.into_iter().enumerate() {
            if !aligned[r] {
                Self::apply_text_align_offset(
                    &mut self.children[start..end],
                    width,
                    band_width,
                    text_align,
                );
            }
            // Slice C: vertical alignment about the line baseline.
            Self::apply_vertical_align(&mut self.children[start..end], &valign_font);
        }
        // An inline-level abspos box on no recorded line (alone, or before a
        // block or a break) sits on an empty line and is aligned as one
        // (Chromium 148: alone in a 400px `text-align:center` block, x 200).
        Self::align_lone_inline_oof(&mut self.children, &inline_oof, &line_ranges, text_align);

        // CSS 2.1 §10.6.7: a box that establishes a formatting context
        // grows to contain its floats (the auto height of a floated card
        // or an `overflow:hidden` row of floated items). Other boxes let
        // them overflow; a clearfix clears them above.
        if !floats.is_empty()
            && (self.formatting_root || crate::margin_collapse::establishes_bfc(&self.style, self.float))
        {
            cursor_y = cursor_y.max(floats.clear_all());
        }

        self.dimensions.content.height = cursor_y;
        if shares_context {
            self.context_floats =
                Some(floats.translated(self.dimensions.content.x, self.dimensions.content.y));
        }
    }

    /// IFC Slice C (CSS2 §10.8 subset): align line members VERTICALLY about
    /// the line's alphabetic baseline. Layout owns Y (same contract as
    /// Slice A owns X): text boxes place so their baseline (content top +
    /// half-leading + ascent, matching the paint emission math exactly)
    /// sits on the line baseline; bottom-edge boxes (images, empty atomic
    /// inlines) put their margin-bottom edge on it (`vertical-align:
    /// baseline`) or center on baseline − x-height/2 (`middle`); atomic
    /// inlines with `text-top|text-bottom` hang from the container's content
    /// area (text_edge_extents). Other vertical-align values intentionally
    /// fall through to baseline (Slice C subset). Text-only lines of one font shift by ZERO by
    /// construction — the pass only moves members when a taller neighbor
    /// raises the line's ascent (a 32px img next to 16px text: Chrome puts
    /// the text baseline at the img bottom; we top-aligned both and the
    /// text floated 17px high).
    fn apply_vertical_align(children: &mut [LayoutBox], container_font: &ComputedStyle) {
        let members: Vec<usize> = (0..children.len())
            .filter(|&i| {
                let c = &children[i];
                // A float sits in a line's index range but is not on it.
                !matches!(c.position, Position::Absolute | Position::Fixed)
                    && c.float == Float::None
                    && c.style.display != rustkit_css::Display::None
            })
            .collect();
        if members.is_empty() {
            return;
        }

        let font_px = |s: &ComputedStyle| match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        // Above/below-baseline extents for a text-carrying style, matching
        // the paint emission: glyph top = content_y + half_leading,
        // baseline = glyph top + ascent.
        //
        // Whole-pixel, as paint seats a run (`blink_baseline_offset`) and as
        // the line box is sized: on the fractional split a member dropped to
        // a neighbour's baseline landed between rows and painted one off.
        let text_extents = Self::text_line_box_extents;

        // A member's top on THIS line. A mid-line split run reaches the
        // recorded line only through its LAST visual line (the open one its
        // followers share); its box top is the top of its FIRST line, and
        // reading that as the line top hoisted every follower up to the
        // run's first line (n49: `<p>long run… <span>x</span>` put the span
        // on line 1 of a 4-line run).
        let member_top = |c: &LayoutBox| -> f32 {
            let d = &c.dimensions;
            let box_top = d.content.y - d.margin.top - d.border.top - d.padding.top;
            // A non-atomic inline's rect is its content area, a half-leading
            // below the line slot its text sits in; the slot is the member.
            // One whose text wrapped reaches this line through its last line
            // box, like a split run.
            if matches!(c.box_type, BoxType::Inline) {
                let slot_top = box_top - c.inline_content_area().1;
                return match Self::inline_wrapped_tail(c, 0.0) {
                    Some((n, _, lh)) => slot_top + (n as f32 - 1.0) * lh,
                    None => slot_top,
                };
            }
            match (&c.text_flow_first_offset, &c.text_lines) {
                (Some(_), Some(tls)) if tls.len() > 1 => {
                    box_top + (tls.len() as f32 - 1.0) * c.text_line_pitch.unwrap_or_else(|| c.get_line_height())
                }
                _ => box_top,
            }
        };
        // An inline-block's inner baseline in whole pixels, exactly as
        // line_member_baseline_extents sizes the line from it.
        let atomic_above = |above: f32| (above + 0.01).floor();
        // A non-atomic inline the pass can seat: baseline-aligned, all on one
        // line. `top|bottom|middle` inlines and wrapped ones stay put
        // (ledgered) but still count toward the line top.
        let seats_as_text = |c: &LayoutBox| -> bool {
            matches!(c.box_type, BoxType::Inline)
                && !matches!(
                    c.style.vertical_align,
                    rustkit_css::VerticalAlign::Top
                        | rustkit_css::VerticalAlign::Bottom
                        | rustkit_css::VerticalAlign::Middle
                )
                && Self::inline_wrapped_tail(c, 0.0).is_none()
        };
        let line_top = members
            .iter()
            .map(|&i| member_top(&children[i]))
            .fold(f32::INFINITY, f32::min);

        // Pass 1: the line's ascent = max above-baseline extent, floored by
        // the container strut.
        let (strut_above, _strut_below) = text_extents(container_font);
        let mut ascent = strut_above;
        let fs = font_px(container_font);
        // x-height ~= 0.5em (Slice C v1; the metrics type doesn't expose
        // x-height — refine when middle-alignment precision matters).
        let x_height = fs * 0.5;
        for &i in &members {
            let c = &children[i];
            let above = if seats_as_text(c) {
                // With the atomic inlines inside it, which sit on the same
                // baseline (line_member_baseline_extents).
                c.line_member_baseline_extents(container_font).map_or(text_extents(&c.style).0, |e| e.0)
            } else if matches!(c.box_type, BoxType::Text(_)) {
                text_extents(&c.style).0
            } else if let Some((above, _)) = c.text_edge_extents(container_font) {
                above
            } else if matches!(c.box_type, BoxType::FormControl(_)) && !c.baseline_is_bottom_edge()
            {
                // Bare control, synthetic baseline: the part above it is the
                // box minus the inner-text hang (form_control_baseline_hang).
                (c.dimensions.margin_box().height - c.form_control_baseline_hang()).max(0.0)
            } else if c.baseline_is_bottom_edge() {
                let h = c.dimensions.margin_box().height;
                match c.style.vertical_align {
                    rustkit_css::VerticalAlign::Middle => h / 2.0 + x_height / 2.0,
                    _ => h, // baseline (Slice C subset: others fall through)
                }
            } else if c.style.display.is_atomic_inline() {
                // Inline-block with in-flow content: its last line box's
                // baseline (CSS2 §10.8.1). n53 form-controls: every
                // `label { display: inline-block }` beside an input sat at
                // the line top, 5px above Chrome; a wrapped label hung its
                // row off its second line.
                match c.inline_block_baseline_y() {
                    Some(b) => atomic_above(b - member_top(c)),
                    None => continue,
                }
            } else {
                continue;
            };
            ascent = ascent.max(above);
        }
        let baseline_y = line_top + ascent;

        // Pass 2: shift members to the baseline. Zero-shift when a member's
        // own extent already defines the ascent.
        for &i in &members {
            let c = &mut children[i];
            // A small-font `<span>` beside body text sat at the line top —
            // its baseline a few px above its neighbours' (n54 settings: no
            // on-row text at all). Its slot drops like a text run's; the
            // rect and the text inside move together.
            let target_top = if matches!(c.box_type, BoxType::Text(_)) || seats_as_text(c) {
                baseline_y - text_extents(&c.style).0
            } else if let Some((above, _)) = c.text_edge_extents(container_font) {
                baseline_y - above
            } else if matches!(c.box_type, BoxType::FormControl(_)) && !c.baseline_is_bottom_edge()
            {
                baseline_y
                    - (c.dimensions.margin_box().height - c.form_control_baseline_hang()).max(0.0)
            } else if c.baseline_is_bottom_edge() {
                let mb = c.dimensions.margin_box();
                match c.style.vertical_align {
                    rustkit_css::VerticalAlign::Middle => {
                        baseline_y - x_height / 2.0 - mb.height / 2.0
                    }
                    _ => baseline_y - mb.height,
                }
            } else if c.style.display.is_atomic_inline() {
                match c.inline_block_baseline_y() {
                    Some(b) => baseline_y - atomic_above(b - member_top(c)),
                    None => continue,
                }
            } else {
                continue;
            };
            let current_top = member_top(c);
            let dy = target_top - current_top;
            let is_multi_line_split = c.text_flow_first_offset.is_some()
                && c.text_lines.as_ref().is_some_and(|t| t.len() > 1);
            // A split run's last line cannot move on its own (its lines
            // are content.y + i * line-height); a taller follower on that
            // line leaves the run where it is. Ledgered, not chased.
            if dy.abs() > 0.01 && !is_multi_line_split {
                crate::flex::translate_subtree(c, 0.0, dy);
                if matches!(c.box_type, BoxType::Inline) {
                    Self::keep_inline_oof_at_line_top(c, dy);
                }
            }
            if seats_as_text(c) {
                c.seat_atomics_in_inline(baseline_y, line_top);
            }
        }
    }

    /// Undo a baseline shift of `dy` for the inline-level abspos boxes inside
    /// the non-atomic inline `b` (through nested inlines): their static
    /// position is the line's top, which the baseline does not move
    /// (Chromium 148: `<a><ib 40px><abspos>` keeps the abspos at y 0 while
    /// the link's rect is 6px down; CH2.B25b).
    fn keep_inline_oof_at_line_top(b: &mut LayoutBox, dy: f32) {
        for sub in &mut b.children {
            if is_inline_level_oof(sub) {
                crate::flex::translate_subtree(sub, 0.0, -dy);
            } else if matches!(sub.box_type, BoxType::Inline) {
                Self::keep_inline_oof_at_line_top(sub, dy);
            }
        }
    }

    /// Apply text-align offset to inline children on a line.
    ///
    /// IFC Slice A: this is the SOLE owner of horizontal alignment. Leaves
    /// never self-align (layout_text places at the flow origin with zero
    /// per-line offsets), so every recorded line shifts as a unit here —
    /// mixed runs keep their relative positions.
    fn apply_text_align_offset(
        children: &mut [LayoutBox],
        line_width: f32,
        container_width: f32,
        text_align: TextAlign,
    ) {
        let offset = match text_align {
            TextAlign::Left => 0.0,
            TextAlign::Right => (container_width - line_width).max(0.0),
            TextAlign::Center => ((container_width - line_width) / 2.0).max(0.0),
            TextAlign::Justify => 0.0, // no line shift: gaps are distributed below
        };

        // css-text-3 §7.3: under `justify`, every line that ends in a soft
        // wrap spreads its slack across its word separators. A wrapped run's
        // last line is never justified — it is either the block's last line
        // or it continues into the next inline sibling (a mixed line, which
        // stays start-aligned: distributing across sibling runs is not
        // implemented). Line 0 of a mid-line split starts after prior
        // siblings for the same reason. Preserved-newline runs (pre-wrap /
        // pre-line) are left alone: their breaks may be forced.
        if matches!(text_align, TextAlign::Justify) {
            for child in children.iter_mut() {
                if !matches!(
                    child.style.white_space,
                    rustkit_css::WhiteSpace::Normal | rustkit_css::WhiteSpace::Nowrap
                ) {
                    continue;
                }
                // Line 0 of a split that starts past the line start is a
                // mixed line (prior siblings own part of it); a split that
                // starts AT the line start owns line 0 outright.
                let first_justifiable =
                    usize::from(child.text_flow_first_offset.is_some_and(|o| o > 0.0));
                let font_size = match child.style.font_size {
                    Length::Px(px) => px,
                    _ => 16.0,
                };
                let style = child.style.clone();
                let Some(text_lines) = child.text_lines.as_mut() else {
                    continue;
                };
                let n = text_lines.len();
                for tl in text_lines
                    .iter_mut()
                    .take(n.saturating_sub(1))
                    .skip(first_justifiable)
                {
                    let opportunities = TextLine::justification_opportunities(tl.text.trim_end());
                    let natural = TextLine::natural_ink_width(&tl.text, &style, font_size);
                    tl.justify_space = match natural {
                        Some(w) if opportunities > 0 && container_width - tl.x_offset - w > 0.0 => {
                            (container_width - tl.x_offset - w) / opportunities as f32
                        }
                        _ => 0.0,
                    };
                }
            }
            return;
        }

        for child in children {
            // A wrapped text run aligns each VISUAL line independently
            // against the container. Only Right/Center write offsets: under
            // Left/Justify any existing x_offset is a FLOW offset from the
            // phase-5 mid-line split (first line starts at the old cursor),
            // which alignment must not clobber.
            if matches!(text_align, TextAlign::Right | TextAlign::Center) {
                if let Some(text_lines) = child.text_lines.as_mut() {
                    if child.text_flow_first_offset.is_some() {
                        // IFC Slice B2: a mid-line split box reaches a
                        // recorded line only via its LAST visual line (the
                        // open line the split left behind; followers in
                        // this record shift by the same line offset).
                        // Earlier lines were closed by align_split_close —
                        // never re-stomp them. `+=` keeps the FLOW offset
                        // when the first and last line coincide.
                        if let Some(last) = text_lines.last_mut() {
                            last.x_offset += offset;
                        }
                        continue;
                    }
                    for tl in text_lines.iter_mut() {
                        tl.x_offset = match text_align {
                            TextAlign::Right => (container_width - tl.width).max(0.0),
                            TextAlign::Center => ((container_width - tl.width) / 2.0).max(0.0),
                            _ => 0.0,
                        };
                    }
                    continue;
                }
            }

            if offset > 0.0
                && child.float == Float::None
                && (child.style.display.is_atomic_inline()
                    || is_inline_level_oof(child)
                    || matches!(
                        child.box_type,
                        BoxType::Inline
                            | BoxType::Text(_)
                            | BoxType::FormControl(_)
                            | BoxType::Image { .. }
                    ))
            {
                // Shift the SUBTREE, not just the box origin: with leaf
                // self-align gone, a span's inner text only moves if the
                // line shift carries it (the old box-only shift depended on
                // the text re-centering itself — the dual-source hack Slice
                // A removes).
                crate::flex::translate_subtree(child, offset, 0.0);
            }
        }
    }

    /// YT-CARD-SUBTITLE: the child-index path from the non-atomic inline `b`
    /// down to the one wrapped text run it holds, through inlines that each
    /// hold exactly one in-flow box. `None` when `b` is not such an inline,
    /// when the run fits on one line, or when it is a phase-5 mid-line split
    /// (aligned by `align_split_close` and the split branch instead).
    pub(crate) fn wrapped_text_path(b: &LayoutBox) -> Option<Vec<usize>> {
        if !matches!(b.box_type, BoxType::Inline) || b.style.display.is_atomic_inline() {
            return None;
        }
        let mut path = Vec::new();
        let mut cur = b;
        loop {
            if matches!(cur.box_type, BoxType::Text(_)) {
                let wrapped = cur.text_flow_first_offset.is_none()
                    && cur.text_lines.as_ref().is_some_and(|t| t.len() > 1);
                return wrapped.then_some(path);
            }
            if !matches!(cur.box_type, BoxType::Inline) || cur.style.display.is_atomic_inline() {
                return None;
            }
            let mut in_flow = cur.children.iter().enumerate().filter(|(_, c)| {
                c.float == Float::None && !matches!(c.position, Position::Absolute | Position::Fixed)
            });
            let (i, only) = in_flow.next()?;
            if in_flow.next().is_some() {
                return None;
            }
            path.push(i);
            cur = only;
        }
    }

    /// YT-CARD-SUBTITLE: align, line by line, each non-atomic inline that holds one wrapped text
    /// run (`wrapped_text_path`: `<span>`, `<b><span>`, a custom element) under Center/Right
    /// (css-text-3 §7.1). Such an inline is recorded once per visual line, every record starting
    /// at it. Moving it as one box (the record pass) left every line at its left edge, plus one
    /// offset per record.
    ///
    /// Taken when the inline starts its first record and has no more records than visual lines,
    /// alone in all but the last. Line 0 counts the inline's left edges (margin, border, padding
    /// of the inlines on the path) and the middle lines align alone. The last line counts its
    /// right edges and, when its record also holds what follows the inline (` B`, a link, another
    /// span: R1 on #1407), aligns with that content as ONE line, which is placed after the
    /// inline's tail. Following content that wraps itself is not taken. Returns the records it
    /// aligned; the rest go through `apply_text_align_offset` as before.
    pub(crate) fn align_wrapped_inline_records(
        children: &mut [LayoutBox],
        records: &[(usize, usize, f32)],
        text_align: TextAlign,
    ) -> Vec<bool> {
        let mut aligned = vec![false; records.len()];
        if !matches!(text_align, TextAlign::Right | TextAlign::Center) {
            return aligned;
        }
        fn in_flow(c: &LayoutBox) -> bool {
            c.float == Float::None && !matches!(c.position, Position::Absolute | Position::Fixed)
        }
        fn wraps(c: &LayoutBox) -> bool {
            c.text_lines.as_ref().is_some_and(|t| t.len() > 1) || c.children.iter().any(wraps)
        }
        let align_in = |avail: f32, w: f32| match text_align {
            TextAlign::Right => (avail - w).max(0.0),
            _ => ((avail - w) / 2.0).max(0.0),
        };
        let mut r = 0;
        while r < records.len() {
            let (start, end, _) = records[r];
            let i = start;
            let eligible_start = i < end
                && in_flow(&children[i])
                && !records[..r].iter().any(|&(s, e, _)| s <= i && i < e);
            let path = if eligible_start { Self::wrapped_text_path(&children[i]) } else { None };
            let Some(path) = path else {
                r += 1;
                continue;
            };
            let group: Vec<usize> = (r..records.len()).take_while(|&k| records[k].0 == i).collect();
            let last = *group.last().expect("the group holds record r");
            let last_end = records[last].1;
            let text = path.iter().fold(&children[i], |b, &j| &b.children[j]);
            let n = text.text_lines.as_ref().map_or(0, Vec::len);
            let alone_before = group[..group.len() - 1]
                .iter()
                .all(|&k| (i + 1..records[k].1).all(|j| !in_flow(&children[j])));
            let followers: Vec<usize> = (i + 1..last_end).filter(|&j| in_flow(&children[j])).collect();
            if group.len() > n || n < 2 || !alone_before || followers.iter().any(|&j| wraps(&children[j])) {
                r += 1;
                continue;
            }
            let outer = children[i].dimensions.margin_box();
            let lines = text.text_lines.as_ref().expect("n > 1 lines");
            let lead = text.dimensions.content.x - outer.x;
            let trail = (outer.x + outer.width
                - (text.dimensions.content.x + text.dimensions.content.width))
                .max(0.0);
            let tail = lines[n - 1].width + trail;
            let follow: f32 = followers.iter().map(|&j| children[j].dimensions.margin_box().width).sum();
            // A record per visual line at most (a run of lines can share one): later lines take
            // the last record's band.
            let avail = |k: usize| records[group[k.min(group.len() - 1)]].2;
            let o0 = align_in(avail(0), lead + lines[0].width);
            let o_last = align_in(avail(n - 1), tail + follow);
            let xs: Vec<f32> = (1..n)
                .map(|k| {
                    let at = if k == n - 1 { o_last } else { align_in(avail(k), lines[k].width) };
                    at - o0 - lead
                })
                .collect();
            crate::flex::translate_subtree(&mut children[i], o0, 0.0);
            let text = path.iter().fold(&mut children[i], |b, &j| &mut b.children[j]);
            if let Some(lines) = text.text_lines.as_mut() {
                for (tl, x) in lines.iter_mut().skip(1).zip(xs) {
                    tl.x_offset = x;
                }
            }
            // What follows on the last line goes after the inline's tail, in order.
            let mut x = outer.x + o_last + tail;
            for &j in &followers {
                let dx = x - children[j].dimensions.margin_box().x;
                crate::flex::translate_subtree(&mut children[j], dx, 0.0);
                x += children[j].dimensions.margin_box().width;
            }
            for &k in &group {
                aligned[k] = true;
            }
            r = last + 1;
        }
        aligned
    }

    /// IFC Slice B2: align the CLOSED visual lines of a phase-5 mid-line
    /// text split under Center/Right.
    ///
    /// Line 0 mixes prior inline siblings with the text's FIRST visual
    /// line, so everything on it shifts by ONE offset computed from the
    /// assembled line's width — the first fragment ends up FLOW ⊕ ALIGN
    /// (`x_offset = first_line_offset + O₀`), never re-aligned as if it
    /// owned the whole line. Middle lines belong wholly to the run and
    /// align independently. The LAST line is left untouched: it stays open
    /// for following siblings and is aligned by the recorded-lines pass
    /// (`apply_text_align_offset`) when it closes.
    ///
    /// Under Left/Justify this is a no-op — FLOW offsets are already final.
    ///
    /// Beside floats each visual line aligns within its own band
    /// (`FloatContext::line_band`, `floats` in the container's content
    /// coordinates, whose top is `container_y`): line 0 with the band the
    /// flow gave it (line height `band_h`), the others at the run's line
    /// height.
    #[allow(clippy::too_many_arguments)]
    fn align_split_close(
        children: &mut [LayoutBox],
        line_start: usize,
        text_index: usize,
        container_width: f32,
        text_align: TextAlign,
        floats: &FloatContext,
        container_y: f32,
        band_h: f32,
    ) {
        if !matches!(text_align, TextAlign::Right | TextAlign::Center) {
            return;
        }
        let run = &children[text_index];
        let Some(text_lines) = run.text_lines.as_ref() else {
            return;
        };
        let n = text_lines.len();
        if n < 2 {
            return;
        }
        let top = run.dimensions.content.y - container_y;
        let lh = run.dimensions.content.height / n as f32;
        let band = |k: usize| {
            if k == 0 {
                floats.line_band(top, band_h, container_width)
            } else {
                floats.line_band(top + k as f32 * lh, lh, container_width)
            }
        };
        let (left0, width0) = band(0);
        let flow0 = text_lines[0].x_offset;
        let line0_width = flow0 - left0 + text_lines[0].width;
        let align_in = |avail: f32, w: f32| match text_align {
            TextAlign::Right => (avail - w).max(0.0),
            TextAlign::Center => ((avail - w) / 2.0).max(0.0),
            _ => 0.0,
        };
        let middle: Vec<f32> = (1..n - 1)
            .map(|k| {
                let (left, avail) = band(k);
                left + align_in(avail, text_lines[k].width)
            })
            .collect();
        let o0 = align_in(width0, line0_width);
        if o0 > 0.0 {
            let (prior, rest) = children.split_at_mut(text_index);
            for sib in &mut prior[line_start..] {
                // A prior sibling that is itself a mid-line split shares
                // this line box only through ITS last visual line —
                // shifting the whole box would drag its earlier lines
                // along.
                if sib.text_flow_first_offset.is_some() {
                    if let Some(tls) = sib.text_lines.as_mut() {
                        if let Some(last) = tls.last_mut() {
                            last.x_offset += o0;
                        }
                        continue;
                    }
                }
                crate::flex::translate_subtree(sib, o0, 0.0);
            }
            if let Some(tls) = rest[0].text_lines.as_mut() {
                tls[0].x_offset = flow0 + o0;
            }
        }
        // Middle lines (0 and last excluded): pure per-line alignment.
        if let Some(tls) = children[text_index].text_lines.as_mut() {
            for (tl, x) in tls[1..n - 1].iter_mut().zip(middle) {
                tl.x_offset = x;
            }
        }
    }

    /// Layout block children with margin collapse.
    pub(crate) fn layout_block_children_with_collapse_run(
        &mut self,
        margin_context: &mut MarginCollapseContext,
        float_context: &mut FloatContext,
        definite_height: Option<f32>,
        may_remeasure: bool,
    ) {
        if self.style.display.is_table() {
            return table::layout_table_contents(self);
        }
        let mut cursor_y = 0.0;
        let mut cursor_x = 0.0;
        let mut line_height = 0.0_f32;
        // See layout_block_children: below-baseline extent of the current line.
        let mut line_below_baseline = 0.0_f32;
        // Above/below-baseline extents of the current line's baseline-anchored
        // members; the strut floors both when the line closes (line_advance).
        let mut line_extents = (0.0_f32, 0.0_f32);
        let container_width = self.dimensions.content.width;
        let text_align = self.style.text_align;
        // INLINE-MID-LINE: a non-atomic inline starts mid-line and wraps on
        // left-aligned, left-to-right lines with no floats beside them. Centred
        // and right-aligned lines, and lines beside floats, keep moving an
        // inline that does not fit to the next line for now.
        let inline_flows = matches!(text_align, TextAlign::Left)
            && self.style.direction == rustkit_css::Direction::Ltr;
        let strut_descent = self.inline_strut_descent();
        let strut = Self::text_line_box_extents(&self.style);
        // See layout_block_children: a `<br>` on an empty line is a line box.
        let empty_line_height = self.get_line_height();
        // white-space: nowrap|pre suppress soft-wrapping (see layout_block_children).
        let container_allows_wrap = !matches!(
            self.style.white_space,
            rustkit_css::WhiteSpace::Nowrap | rustkit_css::WhiteSpace::Pre
        );
        // css-text-3 §5.1: an author `width: 0` is a RESOLVED used width, so
        // text in it wraps at every opportunity it has (WPT
        // break-boundary-2-chars-001: `a` / `b` / `c` down a zero-wide
        // break-all inline-block). The block path reads a bare 0 as "no
        // resolved width yet" (intrinsic pass); only the container can say
        // which zero this is. Absolute lengths only — a percentage of an
        // unresolved parent also lands on 0 and must keep the guard.
        let container_is_definite_zero = container_width <= 0.0
            && (matches!(self.style.width, Length::Zero)
                || matches!(self.style.width, Length::Px(px) if px <= 0.0));

        // Track lines for text-align adjustment after layout: (start_index, end_index, line_width)
        let mut lines: Vec<(usize, usize, f32, (f32, f32))> = Vec::new();
        let mut line_start_index: Option<usize> = None;
        let mut line_width = 0.0_f32;
        // IFC Slice B2: phase-5 mid-line splits whose CLOSED lines (line 0
        // + middles) need alignment after the loop: (line_start, text_index).
        let mut split_records: Vec<(usize, usize)> = Vec::new();
        // The edge of the text last placed on the open line, for the
        // cross-node seam kern (`seam_kern`).
        let mut seam: Option<SeamEdge> = None;

        // Floats placed among these children (see layout_block_children).
        // A block that shares its parent's formatting context starts with
        // that context's floats (CSS 2.1 §9.5; see `context_floats`).
        let shares_context = self.context_floats.is_some();
        let mut floats = self
            .context_floats
            .take()
            .map(|f| f.translated(-self.dimensions.content.x, -self.dimensions.content.y))
            .unwrap_or_default();
        let mut last_float_top = 0.0_f32;
        // In-flow block children that do not establish a formatting context
        // share this one: they get its floats and hand theirs back. The
        // children of a flex, grid or multi-column container do not.
        let hands_floats_down = !(self.style.display.is_flex() || self.style.display.is_grid())
            && multicol::column_geometry(&self.style, container_width).is_none();
        // Content a left float placed mid-line pushed right: (start, end, dx).
        let mut line_shifts: Vec<(usize, usize, f32)> = Vec::new();
        // Abspos boxes that were inline-level, placed on a line: (index, the
        // width of that line's band beside the floats). `text-align` moves
        // them with their line (CH2.B25b).
        let mut inline_oof: Vec<(usize, f32)> = Vec::new();
        // The first of them placed while no line was open: the next line
        // that opens starts at it, so it is aligned with that line.
        let mut pending_oof: Option<usize> = None;

        // `cb.content.height = cursor_y` below is the STATIC POSITION trick
        // (calculate_block_position stacks a box at cb.y + cb.height), not
        // the containing block's height — so `bottom: 0` / `inset: 0` on an
        // abspos child resolves against "content laid out so far". A
        // `::after { inset: 0 }` cover on a `height: 100px` div holding two
        // 27px lines came out 54px tall (WPT overflow-wrap-anywhere-001).
        // Once this box is final, reanchor_absolute_children re-resolves the
        // child against the real padding box (CSS 2.1 §10.1).

        // PRE-WRAP-NEWLINE-AT-INLINE-END (see layout_block_children).
        let mut break_after_inline = false;
        for (i, child) in self.children.iter_mut().enumerate() {
            if std::mem::take(&mut break_after_inline) {
                seam = None;
                if let Some(start) = line_start_index {
                    lines.push((
                        start,
                        i,
                        line_width,
                        floats.line_band(cursor_y, empty_line_height, container_width),
                    ));
                }
                cursor_y += if cursor_x > 0.0 || line_height > 0.0 {
                    line_advance(line_height, line_below_baseline, line_extents, strut)
                } else {
                    empty_line_height
                };
                cursor_x = 0.0;
                line_height = 0.0;
                line_below_baseline = 0.0;
                line_extents = (0.0, 0.0);
                line_start_index = None;
                line_width = 0.0;
                pending_oof = None;
            }
            break_after_inline = Self::inline_ends_with_preserved_newline(child);
            // Skip absolutely/fixed positioned children for flow layout
            if child.position == Position::Absolute || child.position == Position::Fixed {
                // Out-of-flow boxes do not participate in margin collapsing
                // (CSS 2.1 §8.3.1). The static position is past the pending
                // sibling margin, materialized here; the box's own top margin
                // goes on top of it rather than collapsing with it (Chromium:
                // `<p>` then `margin-top:50px` abspos sits 16 + 50 below the
                // text, WPT clip-path-rectangle-ref; CH2.B24). A replaced box
                // never reads a margin context, so it needs the cursor to
                // carry the margin as well. The live context stays intact for
                // the next in-flow sibling (an abspos box between two blocks
                // must not swallow the margin between them).
                //
                // An abspos box is blockified, and a block-level box closes
                // the open line: its static position is below that line box,
                // not at its top (Chromium 148: after a 20px inline-block
                // with `margin-bottom:15px`, 39 below the container top, not
                // 0; CH2.B25). An open line has already taken the pending
                // margin, so at most one of the two terms is non-zero.
                //
                // An abspos box that was inline-level before it was
                // blockified keeps the place it would have had on the line:
                // the line's top, after what the line holds so far (Chromium
                // 148: `ab<span style=position:absolute>` at x 19, y 0, not
                // below the line), past the floats that narrow the line. The
                // line's `text-align` moves it with the line (CH2.B25b).
                let mut cb = self.dimensions.clone();
                cb.content.height = cursor_y + margin_context.resolve();
                if child.style.abspos_was_inline_level {
                    let (line_left, band_width) =
                        floats.line_band(cursor_y, empty_line_height, container_width);
                    cb.content.x += line_left + cursor_x;
                    inline_oof.push((i, band_width));
                    if line_start_index.is_none() && pending_oof.is_none() {
                        pending_oof = Some(i);
                    }
                } else {
                    cb.content.height +=
                        open_line_advance(cursor_x, line_height, line_below_baseline, line_extents, strut);
                }
                // This box is the child's containing block and knows its own
                // height: hand the child its real padding box (see
                // `layout_block_children`).
                if child.position == Position::Absolute && self.position != Position::Static {
                    if let Some(h) = definite_height {
                        let pb = self.dimensions.padding_box();
                        child.abspos_cb_hint = Some(Rect::new(
                            pb.x,
                            pb.y,
                            pb.width,
                            h + self.dimensions.padding.top + self.dimensions.padding.bottom,
                        ));
                    }
                }
                let mut oof_margin_context = MarginCollapseContext::new();
                child.layout_with_collapse_in(&cb, &mut oof_margin_context, float_context, None);
                child.abspos_cb_hint = None;
                continue;
            }

            // A float leaves the flow (see layout_block_children). It is laid
            // out against throwaway contexts: floats take no part in margin
            // collapsing, and `layout_float`'s own placement (absolute
            // exclusion rects measured against a relative width) is replaced
            // by place_float's.
            if child.float != Float::None {
                let mut cb = self.dimensions.clone();
                cb.content.height = cursor_y;
                child.layout_with_collapse_in(
                    &cb,
                    &mut MarginCollapseContext::new(),
                    &mut FloatContext::new(),
                    definite_height,
                );
                // A float that does not fit beside the content already on
                // the line goes below that line (CSS 2.1 §9.5.1 rules 6
                // and 8: it may not overlap the line's content).
                let (old_left, old_width) =
                    floats.line_band(cursor_y, empty_line_height, container_width);
                // The block before it keeps its margin: the float starts past
                // the pending margin, and its own does not collapse with it
                // (CSS 2.1 §8.3.1). The context stays for the next block.
                let mut start_y = (cursor_y + margin_context.resolve()).max(last_float_top);
                if cursor_x > 0.0
                    && cursor_x + child.dimensions.margin_box().width > old_width + 0.01
                {
                    start_y = start_y.max(
                        cursor_y
                            + line_advance(line_height, line_below_baseline, line_extents, strut),
                    );
                }
                last_float_top = Self::place_float(child, &mut floats, &self.dimensions, start_y);
                // A left float placed on the current line pushes the content
                // already on it right: the line box now starts after it.
                if cursor_x > 0.0 && child.float == Float::Left {
                    let new_left = floats
                        .line_band(cursor_y, empty_line_height, container_width)
                        .0;
                    if let Some(start) = line_start_index.filter(|_| new_left > old_left) {
                        line_shifts.push((start, i, new_left - old_left));
                    }
                }
                continue;
            }

            // Check if child is an atomic inline (inline-block/-flex/-grid)
            let is_inline_block = child.style.display.is_atomic_inline();

            // Line boxes interrupt margin adjacency (CSS 2.1 §8.3.1): any
            // inline-level child (inline-block, inline, text, replaced) must
            // first materialize the pending block margin into the cursor —
            // otherwise the preceding block's bottom margin is silently
            // dropped — and must not collapse margins across the line box.
            // A replaced element (`BoxType::Image`) is inline-level only when it is
            // displayed inline: a block-level one (`<video style="display:block">`) is
            // a block box whose margins adjoin its siblings' (Chromium 148; a replaced
            // box is never empty, so they never collapse through it).
            // A form control likewise (row FORM-CONTROL-FLOAT-AVOID: Chrome 148
            // collapses a `display: block` input's top margin with the one before it).
            let is_inline_level = is_inline_block
                || matches!(
                    child.box_type,
                    BoxType::Inline | BoxType::Text(_) | BoxType::LineBreak
                )
                || (matches!(child.box_type, BoxType::Image { .. } | BoxType::FormControl(_))
                    && matches!(child.style.display, rustkit_css::Display::Inline));
            if is_inline_level {
                cursor_y += margin_context.resolve();
                margin_context.reset();
                // A line box ends a chain an empty first child had carried on.
                margin_context.first_child_top_adjoined = false;
            }

            // `<br>`: forced line break (see layout_block_children).
            if matches!(child.box_type, BoxType::LineBreak) {
                seam = None;
                if let Some(start) = line_start_index {
                    lines.push((
                        start,
                        i,
                        line_width,
                        floats.line_band(cursor_y, empty_line_height, container_width),
                    ));
                }
                let advance = if cursor_x > 0.0 || line_height > 0.0 {
                    line_advance(line_height, line_below_baseline, line_extents, strut)
                } else {
                    empty_line_height
                };
                child.dimensions.content = Rect::new(
                    self.dimensions.content.x
                        + floats
                            .line_band(cursor_y, empty_line_height, container_width)
                            .0
                        + cursor_x,
                    self.dimensions.content.y + cursor_y,
                    0.0,
                    0.0,
                );
                cursor_y += advance;
                cursor_x = 0.0;
                line_height = 0.0;
                line_below_baseline = 0.0;
                line_extents = (0.0, 0.0);
                line_start_index = None;
                line_width = 0.0;
                pending_oof = None;
                continue;
            }

            // CSS2 §9.4.2: ALL inline-level boxes share line boxes — see
            // layout_block_children for the full rationale.
            // CSS 2.1 §9.5: the band this line box has beside the floats
            // (the whole content width when there are none).
            let (mut line_left, mut line_avail) =
                floats.line_band(cursor_y, empty_line_height, container_width);
            let flows_inline = is_inline_block
                || (child.style.display == rustkit_css::Display::Inline
                    && matches!(
                        child.box_type,
                        BoxType::Inline | BoxType::FormControl(_) | BoxType::Image { .. }
                    ))
                // IFC Slice B (symmetric join): a fitting text run joins the
                // line from ANY cursor position, including 0. The old
                // cursor_x > 0 gate sent the FIRST text sibling down the
                // block path, so `Some <b>bold</b> text` stacked as
                // "Some" / "bold text" — half line-model, half leaf-model
                // (session-3 falsification). Non-fitting text keeps the
                // block path (wrap or phase-5 split as before).
                // Under nowrap/pre, text never soft-wraps, so it joins the
                // line from any cursor position — even past container_width
                // (e.g. whitespace between inline-blocks in an overflow-x
                // scroller). Otherwise it flows inline only when it fits.
                || (matches!(child.box_type, BoxType::Text(_))
                    && (!container_allows_wrap
                        || child.text_single_line_width() <= line_avail - cursor_x));

            if flows_inline {
                // Cross-node shaping: kern the seam pair with the text
                // before this child, as one shaped run would.
                let kern = Self::seam_kern(seam.as_ref(), Self::seam_edge(child, false).as_ref());
                cursor_x += kern;
                line_width += kern;
                // Inline-level content never collapses margins with siblings
                // (and an inline-block establishes its own BFC), so lay it
                // out against a throwaway context instead of leaking margins
                // into the parent's.
                let mut ib_margin_context = MarginCollapseContext::new();
                let margin_context = &mut ib_margin_context;
                // Layout to get dimensions first
                let mut cb = self.dimensions.clone();
                cb.content.x = self.dimensions.content.x + line_left + cursor_x;
                cb.content.y = self.dimensions.content.y + cursor_y;
                // Children self-position at cb.y + cb.height; the cursor is
                // already baked into cb.y, so the height term must be zero.
                cb.content.height = 0.0;
                if inline_flows
                    && container_allows_wrap
                    && floats.is_empty()
                    && matches!(child.box_type, BoxType::Inline)
                    && child.style.display == rustkit_css::Display::Inline
                {
                    child.inline_flow = Some(InlineFlow {
                        left: self.dimensions.content.x + line_left,
                        width: line_avail,
                        line_top: self.dimensions.content.y + cursor_y,
                        pen: cursor_x,
                    });
                }
                child.layout_with_collapse_in(&cb, margin_context, float_context, definite_height);

                let child_width = child.dimensions.margin_box().width;
                let child_height = child.dimensions.margin_box().height;
                let splits_across_lines = matches!(child.box_type, BoxType::Inline);
                // The width that must fit beside the floats before the box
                // may sit on a line (none for an inline, which splits).
                let fit_width = if splits_across_lines {
                    0.0
                } else {
                    child_width
                };

                // Check if child fits on current line (nowrap/pre never soft-wrap)
                // An inline that started here and wrapped in flow is already
                // split across the lines (INLINE-MID-LINE).
                if container_allows_wrap
                    && cursor_x > 0.0
                    && cursor_x + child_width > line_avail
                    && child.inline_flow_end.is_none()
                {
                    // Record completed line for text-align
                    if let Some(start) = line_start_index {
                        lines.push((
                            start,
                            i,
                            line_width,
                            floats.line_band(cursor_y, empty_line_height, container_width),
                        ));
                    }

                    // Wrap to next line
                    cursor_y += line_advance(line_height, line_below_baseline, line_extents, strut);
                    cursor_x = 0.0;
                    line_height = 0.0;
                    line_below_baseline = 0.0;
                    line_extents = (0.0, 0.0);
                    line_start_index = Some(i);
                    line_width = 0.0;

                    // Re-layout at new position
                    // The next line may be narrowed by floats too: move down
                    // until the box fits beside them or none remain. A
                    // non-atomic inline splits instead (it keeps the band).
                    (line_left, line_avail) = Self::fitting_band(
                        &floats,
                        &mut cursor_y,
                        fit_width,
                        empty_line_height,
                        container_width,
                    );
                    cb.content.x = self.dimensions.content.x + line_left;
                    cb.content.y = self.dimensions.content.y + cursor_y;
                    child.layout_with_collapse_in(
                        &cb,
                        margin_context,
                        float_context,
                        definite_height,
                    );
                }

                // At the start of a line beside floats, a box too wide for
                // the band moves down until it fits (CSS 2.1 §9.5).
                if container_allows_wrap
                    && !splits_across_lines
                    && cursor_x == 0.0
                    && child_width > line_avail + 0.01
                    && line_avail < container_width
                {
                    let y0 = cursor_y;
                    (line_left, _) = Self::fitting_band(
                        &floats,
                        &mut cursor_y,
                        child_width,
                        empty_line_height,
                        container_width,
                    );
                    if cursor_y != y0 {
                        cb.content.x = self.dimensions.content.x + line_left;
                        cb.content.y = self.dimensions.content.y + cursor_y;
                        child.layout_with_collapse_in(
                            &cb,
                            margin_context,
                            float_context,
                            definite_height,
                        );
                    }
                }

                // Track line start
                if line_start_index.is_none() {
                    line_start_index = Some(pending_oof.take().unwrap_or(i));
                }

                // Position the child. The cursor addresses the MARGIN box;
                // the content rect sits margin+border+padding inside it
                // (dropping border/padding here shifted every decorated
                // inline-block up-left by border+padding).
                child.dimensions.content.x = self.dimensions.content.x
                    + line_left
                    + cursor_x
                    + child.dimensions.margin.left
                    + child.dimensions.border.left
                    + child.dimensions.padding.left;
                child.dimensions.content.y = self.dimensions.content.y
                    + cursor_y
                    + child.dimensions.margin.top
                    + child.dimensions.border.top
                    + child.dimensions.padding.top;

                // NON-REPLACED inline (§10.6.1/§10.8.1): the rect is the
                // content area, but the LINE still advances by the child's
                // line-height, and the content box sits a half-leading below
                // the line top. Replaced/atomic inlines keep border-box line
                // sizing. Without the decoupling, shrinking the rect would
                // collapse every line to font height — the advance and the
                // report are different quantities.
                if matches!(child.box_type, BoxType::Inline) {
                    let (_, half_leading) = child.inline_content_area();
                    // Negative too: the rect sits above its slot when the
                    // line-height is smaller than the content area.
                    if half_leading != 0.0 {
                        child.shift_inline_content_area(half_leading);
                    }
                    line_height = line_height.max(child.get_line_height());
                    // The inline's text wrapped onto several line boxes: the
                    // flow must advance past ALL of them, exactly as the
                    // phase-5 split below does for a bare text run. Before
                    // n50 the line advanced by ONE line-height and the next
                    // block sibling was laid over lines 2..n (`<p><span>long
                    // text</span></p>` was one line tall; `<pre><code>` six
                    // lines painted over the following paragraph).
                    let wrapped_pitch = Self::set_wrapped_pitch(child, strut);
                    if let Some((n_lines, last_end, _)) =
                        Self::inline_wrapped_tail(child, self.dimensions.content.x)
                    {
                        // SET2 (see the split run): the strut union per line.
                        let (own, lh, pitch) = wrapped_pitch.unwrap_or(((0.0, 0.0), line_height, line_height));
                        // WRAPPED-SPAN-STRUT: SET2 steps the lines by the strut union, but each
                        // line's baseline is also the LARGER ascent below its top, and the span
                        // was left at its own half-leading. When the strut reaches higher above
                        // the baseline than the run's box, the run sits that much lower on every
                        // line (Chrome for Testing 148: a 12.8px span with line-height 1.5 in a
                        // 16px Segoe UI block sits 17 - 15 = 2 lower; under Arial the two are
                        // equal). Only an inline that starts its line: one after other content
                        // shares a baseline the recorded-lines pass seats.
                        let seat = (strut.0 - own.0).max(0.0);
                        if wrapped_pitch.is_some() && cursor_x == 0.0 && seat > 0.0 {
                            crate::flex::translate_subtree(child, 0.0, seat);
                        }
                        if let Some(start) = line_start_index {
                            lines.push((
                                start,
                                i + 1,
                                line_width + child_width,
                                floats.line_band(cursor_y, empty_line_height, container_width),
                            ));
                        }
                        let first = (line_extents.0.max(own.0), line_extents.1.max(own.1));
                        cursor_y += line_advance(line_height, line_below_baseline, first, strut).max(lh)
                            + (n_lines as f32 - 2.0).max(0.0) * pitch;
                        cursor_x = (last_end
                            - floats
                                .line_band(cursor_y, empty_line_height, container_width)
                                .0)
                            .max(0.0);
                        line_width = cursor_x;
                        line_height = lh;
                        line_below_baseline = 0.0;
                        line_extents = own;
                        line_start_index = Some(i);
                        seam = Self::seam_edge(child, true);
                        continue;
                    }
                    // The atomic inlines inside it are on this line too.
                    // Not above: wrapped text inside one of them is counted
                    // there as the inline's own lines, and both together
                    // made a two-line `inline-block` heading in a link 130
                    // tall for its 76.
                    line_height = line_height.max(child.tallest_atomic_in_inline());
                } else {
                    line_height = line_height.max(child_height);
                }
                // Advance cursor
                cursor_x += child_width;
                line_width += child_width;
                seam = Self::seam_edge(child, true);
                // vertical-align: top|bottom boxes do not anchor to the
                // baseline at all (CSS2 §10.8): a top-aligned box hangs from
                // the line-box top, so a tall one SWALLOWS the strut instead
                // of stacking above its descent. Extending the strut under
                // them made every nowrap card row strut_descent too tall —
                // sticky-scroll's .horizontal-scroll read 156.8 where Chrome
                // reads 150 (+6.8 = descent + half-leading at line-height
                // 1.6), and the error cascaded into every later sibling's y.
                // Every baseline-anchored member raises the line's ascent or
                // deepens its descent; the line box is their sum, not the
                // tallest member (n54: `<label>Text:</label><input>` with no
                // whitespace between built a 19px line for Chrome's 24).
                let member_extents = match child.float {
                    Float::None => child.line_member_baseline_extents(&self.style),
                    _ => None,
                };
                if let Some((above, below)) = member_extents {
                    line_extents = (line_extents.0.max(above), line_extents.1.max(below));
                }
                if child.aligns_own_baseline() && child.baseline_is_bottom_edge() {
                    // Box bottom sits ON the baseline; the strut extends the
                    // line box below it (CSS2 §10.8.1).
                    line_below_baseline = line_below_baseline.max(child_height + strut_descent);
                }

                if child.float != Float::None {
                    cursor_x -= child_width;
                    line_width -= child_width;
                }
            } else if Self::text_splits_inline(child, cursor_x) {
                // Phase 5 (IFC text splitting) — see layout_block_children.
                let cb = self.dimensions.clone();
                let line_top = self.dimensions.content.y + cursor_y;
                let kern = Self::seam_kern(seam.as_ref(), Self::seam_edge(child, false).as_ref());
                cursor_x += kern;
                line_width += kern;
                let (n_lines, last_w) = child.layout_text_in_flow(
                    &cb,
                    line_top,
                    cursor_x,
                    &floats,
                    (line_left, line_avail),
                );
                seam = Self::seam_edge(child, true);
                let lh = child.get_line_height();
                if n_lines <= 1 {
                    cursor_x += last_w;
                    line_width += last_w;
                    line_height = line_height.max(lh);
                } else {
                    // B2: closed lines aligned by align_split_close below.
                    split_records.push((line_start_index.unwrap_or(i), i));
                    // SET2: every line is the union of the strut and the
                    // run's box, so the middle lines step by that pitch and
                    // the open last line carries the run's extents.
                    let (own, _, pitch) = Self::set_wrapped_pitch(child, strut).unwrap_or(((0.0, 0.0), lh, lh));
                    let first = (line_extents.0.max(own.0), line_extents.1.max(own.1));
                    cursor_y += line_advance(line_height, line_below_baseline, first, strut).max(lh)
                        + (n_lines as f32 - 2.0).max(0.0) * pitch;
                    cursor_x = last_w;
                    line_width = last_w;
                    line_height = lh;
                    line_below_baseline = 0.0;
                    line_extents = own;
                    line_start_index = Some(i);
                }
            } else {
                seam = None;
                // Regular block layout with margin collapse
                pending_oof = None;
                // First, finish any inline-block line
                if cursor_x > 0.0 {
                    if let Some(start) = line_start_index {
                        lines.push((
                            start,
                            i,
                            line_width,
                            floats.line_band(cursor_y, empty_line_height, container_width),
                        ));
                    }
                    cursor_y += line_advance(line_height, line_below_baseline, line_extents, strut);
                    cursor_x = 0.0;
                    line_height = 0.0;
                    line_below_baseline = 0.0;
                    line_extents = (0.0, 0.0);
                    line_start_index = None;
                    line_width = 0.0;
                }

                let mut cb = self.dimensions.clone();
                cb.content.height = cursor_y;
                Self::narrow_beside_floats(child, &floats, &mut cb, cursor_y);
                let shared =
                    Self::shared_floats(child, hands_floats_down, &floats, &self.dimensions);
                child.context_floats = shared.clone();
                let margins_before = shared.as_ref().map(|_| margin_context.clone());
                match (container_is_definite_zero, &child.box_type) {
                    // Author `width: 0`: block-path text wraps against it
                    // (see layout_text_with_zero_wrap). Text has no margins
                    // to collapse, so bypassing the collapse entry is exact.
                    (true, BoxType::Text(t)) => {
                        let t = t.clone();
                        child.layout_text_with_zero_wrap(t, &cb, true);
                    }
                    _ => child.layout_flow_box(
                        &cb,
                        margin_context,
                        float_context,
                        definite_height,
                        may_remeasure || (shared.is_some() && child.clear != Clear::None && !floats.is_empty()),
                    ),
                }
                // A cleared block that shares the floats is laid out again
                // where its clearance puts it (same pending margins), so its
                // lines are broken beside the floats it actually sits next to.
                let shift = Self::clearance_shift(child, &floats, self.dimensions.content.y);
                if let (true, Some(before)) = (shift > 0.0, margins_before) {
                    *margin_context = before;
                    cb.content.height += shift;
                    child.context_floats = shared;
                    child.layout_with_collapse_in(
                        &cb,
                        margin_context,
                        float_context,
                        definite_height,
                    );
                }
                // cursor_y below is read from the child's border box, so the
                // clearance shift carries into the flow; so does the move down that
                // keeps a float-avoiding box off the floats (§9.5).
                Self::apply_clearance(child, &mut floats, self.dimensions.content.y);
                Self::place_beside_floats(child, &floats, &self.dimensions);
                if let Some(f) = child.context_floats.take() {
                    floats = f.translated(-self.dimensions.content.x, -self.dimensions.content.y);
                }

                // See layout_block_children: keep inline box decoration aligned.
                if matches!(child.box_type, BoxType::Inline) {
                    lines.push((
                        i,
                        i + 1,
                        child.dimensions.margin_box().width,
                        (0.0, container_width),
                    ));
                }
                // IFC Slice A: a text run laid on the block path (a lone or
                // first text child — the inline gate requires cursor_x > 0)
                // is a single-item line. Leaves no longer self-align, so
                // without this record centered headings would go left.
                if matches!(child.box_type, BoxType::Text(_)) {
                    lines.push((
                        i,
                        i + 1,
                        child.dimensions.content.width,
                        (0.0, container_width),
                    ));
                }

                // An empty block leaves the flow where it was, its margins all
                // pending. If clearance moved it, the flow resumes one TOP
                // margin above its border edge, with its own two margins
                // pending, so the next box sits at
                // `y - top + collapse(top, bottom, next top)` (Chromium 143,
                // top and bottom margins set apart, negative ones too).
                let through = std::mem::take(&mut margin_context.child_collapsed_through);
                if through && shift > 0.0 {
                    let (top, bottom) = (child.dimensions.margin.top, child.dimensions.margin.bottom);
                    margin_context.reset();
                    margin_context.add_margin(top);
                    margin_context.add_margin(bottom);
                    cursor_y = child.dimensions.border_box().y - self.dimensions.content.y - top;
                }
                if child.float == Float::None && !through {
                    cursor_y = child.dimensions.border_box().bottom() - self.dimensions.content.y;
                    // An inline image on the baseline leaves the strut's
                    // descent + half-leading below it (see inline_strut_descent).
                    if matches!(child.box_type, BoxType::Image { .. })
                        && child.style.display == rustkit_css::Display::Inline
                    {
                        cursor_y += strut_descent;
                    }
                }
            }
        }

        // Record any remaining inline-block line
        if cursor_x > 0.0 {
            if let Some(start) = line_start_index {
                lines.push((
                    start,
                    self.children.len(),
                    line_width,
                    floats.line_band(cursor_y, empty_line_height, container_width),
                ));
            }
            cursor_y += line_advance(line_height, line_below_baseline, line_extents, strut);
        }

        // IFC Slice B2: align the CLOSED lines of each mid-line split —
        // see layout_block_children.
        for (start, end, dx) in line_shifts {
            Self::shift_line_content(&mut self.children[start..end], dx);
        }

        for (start, ti) in split_records {
            Self::align_split_close(
                &mut self.children,
                start,
                ti,
                container_width,
                text_align,
                &floats,
                self.dimensions.content.y,
                empty_line_height,
            );
        }

        // Apply text-align to all recorded lines
        let line_ranges: Vec<(usize, usize)> = lines.iter().map(|l| (l.0, l.1)).collect();
        let valign_font = self.style.clone();
        // YT-CARD-SUBTITLE: wrapped inlines align line by line over all their
        // records at once; the records they took are not aligned again.
        let records: Vec<(usize, usize, f32)> = lines.iter().map(|l| (l.0, l.1, (l.3).1)).collect();
        let aligned = Self::align_wrapped_inline_records(&mut self.children, &records, text_align);
        for (r, (start, end, width, (_, band_width))) in lines.into_iter().enumerate() {
            if !aligned[r] {
                Self::apply_text_align_offset(
                    &mut self.children[start..end],
                    width,
                    band_width,
                    text_align,
                );
            }
            // Slice C: vertical alignment about the line baseline.
            Self::apply_vertical_align(&mut self.children[start..end], &valign_font);
        }
        // An inline-level abspos box on no recorded line (alone, or before a
        // block or a break) sits on an empty line and is aligned as one
        // (Chromium 148: alone in a 400px `text-align:center` block, x 200).
        Self::align_lone_inline_oof(&mut self.children, &inline_oof, &line_ranges, text_align);

        // CSS 2.1 §8.3.1: the last in-flow block child's bottom margin is
        // still pending in the context. When this box's own padding-bottom /
        // border-bottom / definite height blocks parent-child collapse, that
        // margin belongs INSIDE this box — materialize it into the content
        // height. (Every padded container was measuring 10px short: the
        // pending margin was silently dropped on return, and the form-control
        // bare-height blobs had calibrated themselves against the deficit.)
        // When collapse-through is allowed (the owner set the flag), the
        // margin stays pending: layout_block_with_collapse adjoins it to the
        // owner's own bottom margin. (It used to be silently dropped here —
        // `ul > li:last-child{margin-bottom:2px}` lost its 2px, and a plain
        // wrapper's last child lost its 4px on css-selectors.) Contexts
        // without the flag — flex/grid item re-layouts, closed bottom edges —
        // keep the margin inside the box, as a formatting root must.
        if !margin_context.last_child_collapses_through {
            cursor_y += margin_context.resolve();
            margin_context.reset();
        }

        // A formatting root's auto height contains its floats (see
        // layout_block_children).
        if !floats.is_empty()
            && (self.formatting_root || crate::margin_collapse::establishes_bfc(&self.style, self.float))
        {
            cursor_y = cursor_y.max(floats.clear_all());
        }

        self.dimensions.content.height = cursor_y;
        if shares_context {
            self.context_floats =
                Some(floats.translated(self.dimensions.content.x, self.dimensions.content.y));
        }
    }

    /// CSS 2.1 §10.5: the content height a percentage-height CHILD of this
    /// box resolves against. `Some` only when this box's own height is
    /// definite WITHOUT consulting its children, so it is knowable before
    /// they lay out; `None` means "depends on content".
    ///
    /// This exists because the containing block a child is handed carries the
    /// parent's FLOW CURSOR in `content.height` (the static-position trick in
    /// `layout_block_children_with_collapse`), not the parent's height — so a
    /// percentage child saw 0 and `calculate_block_height` fell back to the
    /// viewport. The same shape as the abspos defect `reanchor_absolute_children`
    /// closes, on the in-flow side.
    ///
    /// `min-height`/`max-height` are deliberately not consulted: they clamp
    /// the used height after children flow, which is exactly the "depends on
    /// content" case the spec makes `auto`.
    /// CSS 2.1 §10.5: when this box's height depends on its content, a
    /// percentage `height` on an in-flow child computes to `auto`. Before
    /// this the child fell back to the viewport: github's `position: fixed`
    /// header holds a `height: 100%` bar, and the header came out 832px tall
    /// where Chrome sizes it to its content.
    ///
    /// Every in-flow parent with no definite height is content-sized (x.com's
    /// `min-h-[440px] > h-full` column took the viewport's 800 too). The one
    /// indefinite parent that keeps the historical viewport fallback is an
    /// auto-height out-of-flow box stretched by `top` + `bottom`, whose
    /// height is definite but not computed here. The root is handed the
    /// initial containing block's height by its caller, so `html { height:
    /// 100% }` stays definite. Out-of-flow children are never marked: their
    /// containing block is a padding box, resolved at re-anchor time.
    fn mark_percent_height_bases(
        &mut self,
        definite_for_children: Option<f32>,
        containing_block: &Dimensions,
    ) {
        let content_sized = definite_for_children.is_none()
            && (self.percent_height_is_auto
                || !matches!(self.position, Position::Absolute | Position::Fixed)
                || (matches!(self.style.height, Length::Auto) && {
                    let offsets = self.resolved_offsets(containing_block);
                    offsets.top.is_none() || offsets.bottom.is_none()
                }));
        for child in &mut self.children {
            child.percent_height_is_auto = content_sized
                && !matches!(child.position, Position::Absolute | Position::Fixed);
        }
    }

    /// Whether this box's `height` carries a percentage that
    /// `percent_height_is_auto` turns into `auto`.
    fn percent_height_computes_to_auto(&self) -> bool {
        self.percent_height_is_auto
            && match &self.style.height {
                Length::Percent(_) => true,
                Length::Calc(sum) => sum.percent != 0.0,
                l @ (Length::Min(_) | Length::Max(_) | Length::Clamp(_)) => {
                    crate::flex::has_percentage(l)
                }
                _ => false,
            }
    }

    /// `base_is_definite`: the caller knows `containing_block_height` is a
    /// definite size, so a zero base is a real 0 rather than "unknown"
    /// (CH2.B7: `height: 100%` under a `height: 0` parent took its content).
    fn definite_content_height_for_children(
        &self,
        containing_block_height: f32,
        base_is_definite: bool,
    ) -> Option<f32> {
        if let Some(html_height) = &self.root_element_height {
            let icb_height = self.viewport.1;
            return match html_height {
                Length::Auto => None,
                Length::Percent(pct) => Some(pct / 100.0 * icb_height),
                other => Some(self.length_to_px(other, icb_height)),
            }
            .map(|h| h.max(0.0));
        }
        if self.percent_height_computes_to_auto() {
            return None;
        }
        let specified = match self.style.height {
            Length::Px(px) => px,
            Length::Percent(pct) if base_is_definite || containing_block_height > 0.0 => {
                pct / 100.0 * containing_block_height
            }
            // A `calc()` height is as definite as the terms it is made of: it
            // needs a base only where it carries a percentage term.
            Length::Calc(ref sum)
                if sum.percent == 0.0 || containing_block_height > 0.0 =>
            {
                self.length_to_px(&self.style.height, containing_block_height)
            }
            Length::Vh(vh) if self.viewport.1 > 0.0 => vh / 100.0 * self.viewport.1,
            Length::Em(em) => {
                let font_size = match self.style.font_size {
                    Length::Px(px) => px,
                    _ => 16.0,
                };
                em * font_size
            }
            Length::Rem(rem) => rem * rustkit_css::root_font_px(),
            // `min()`, `max()` and `clamp()` are definite on the same terms
            // as `calc()`: a base is needed only for a percentage inside.
            Length::Min(_) | Length::Max(_) | Length::Clamp(_)
                if !crate::flex::has_percentage(&self.style.height)
                    || base_is_definite
                    || containing_block_height > 0.0 =>
            {
                self.length_to_px(&self.style.height, containing_block_height)
            }
            _ => return None,
        };
        let content = if self.style.box_sizing == BoxSizing::BorderBox {
            specified
                - (self.dimensions.padding.top
                    + self.dimensions.padding.bottom
                    + self.dimensions.border.top
                    + self.dimensions.border_with_gutter().bottom)
        } else {
            specified
        };
        // Defensive, and measured to be exactly that: every consumer of this
        // base runs through `calculate_block_height`, whose min-height pass
        // floors a negative content height at 0 anyway, so no assertion can
        // require this clamp (mutation probe M10, 2026-09-20, survived the
        // whole 415-test suite). Kept because a negative CONTENT BOX is not a
        // thing to hand anyone, not because a test needs it.
        Some(content.max(0.0))
    }

    /// Calculate block height.
    /// `percent_base` is the containing block's DEFINITE content height, used
    /// for resolving percentage heights. `None` means the containing block has
    /// no definite height; the historical viewport fallback still applies
    /// there (CSS 2.1 §10.5 makes the value `auto` — see
    /// `an_auto_height_parent_hands_its_percentage_child_no_definite_base`).
    /// `Some(0.0)` is a DEFINITE zero and resolves to zero: a bare `f32` could
    /// not tell the two apart, so a `height: 0` parent handed its percentage
    /// child the viewport.
    fn calculate_block_height(&mut self, percent_base: Option<f32>) {
        // Get padding and border for box-sizing calculations
        let padding_top = self.dimensions.padding.top;
        let padding_bottom = self.dimensions.padding.bottom;
        let border_top = self.dimensions.border.top;
        let border_bottom = self.dimensions.border_with_gutter().bottom;
        let padding_border_height = padding_top + padding_bottom + border_top + border_bottom;
        let is_border_box = self.style.box_sizing == BoxSizing::BorderBox;
        let table_rows_height = self
            .style
            .display
            .is_table()
            .then_some(self.dimensions.content.height);

        // Lifted out of the match so the arm below can read the sum without
        // borrowing `self.style` across the assignment to `self.dimensions`.
        let calc_height = match &self.style.height {
            Length::Calc(sum) => Some(**sum),
            _ => None,
        };

        // If height is explicitly set, use it
        let percent_is_auto = self.percent_height_computes_to_auto();
        match self.style.height {
            // Content-sized parent: the percentage is `auto` (see
            // `mark_percent_height_bases`); the children already set it. As
            // for `auto`, an aspect-ratio gives the height from the width
            // (Chrome 148: `height:50%; aspect-ratio:1` in a 600px-wide
            // auto-height parent is 600x600).
            Length::Percent(_)
            | Length::Calc(_)
            | Length::Min(_)
            | Length::Max(_)
            | Length::Clamp(_)
                if percent_is_auto =>
            {
                let padding_border_width = self.dimensions.padding.left
                    + self.dimensions.padding.right
                    + self.dimensions.border.left
                    + self.dimensions.border_with_gutter().right;
                if let Some(h) = aspect_ratio_content_height(
                    &self.style,
                    self.dimensions.content.width,
                    padding_border_width,
                    padding_border_height,
                ) {
                    self.dimensions.content.height = h;
                }
            }
            Length::Px(h) => {
                // With box-sizing: border-box, specified height includes padding and border
                self.dimensions.content.height = if is_border_box {
                    (h - padding_border_height).max(0.0)
                } else {
                    h
                };
            }
            Length::Percent(pct) => {
                // A definite base resolves the percentage, zero included; with
                // no definite base the viewport fallback stands (unchanged).
                let reference_height = match percent_base {
                    Some(h) => Some(h),
                    None if self.viewport.1 > 0.0 => Some(self.viewport.1),
                    None => None,
                };
                if let Some(reference_height) = reference_height {
                    let specified = pct / 100.0 * reference_height;
                    self.dimensions.content.height = if is_border_box {
                        (specified - padding_border_height).max(0.0)
                    } else {
                        specified
                    };
                }
            }
            Length::Calc(_) => {
                // css-values-3 §8.1: a `calc()` over lengths and percentages
                // IS a length once the percentage basis is known, so it takes
                // exactly the base a bare percentage takes — including the
                // viewport fallback for an indefinite parent. A calc with no
                // percentage term needs no base at all and must not be lost
                // with one: `calc(2em + 4px)` is definite everywhere.
                let sum = calc_height.unwrap_or_default();
                let reference_height = match percent_base {
                    Some(h) => Some(h),
                    None if sum.percent == 0.0 => Some(0.0),
                    None if self.viewport.1 > 0.0 => Some(self.viewport.1),
                    None => None,
                };
                if let Some(reference_height) = reference_height {
                    let specified = self.length_to_px(&self.style.height, reference_height);
                    self.dimensions.content.height = if is_border_box {
                        (specified - padding_border_height).max(0.0)
                    } else {
                        specified
                    };
                }
            }
            Length::Vh(vh) => {
                if self.viewport.1 > 0.0 {
                    let specified = vh / 100.0 * self.viewport.1;
                    self.dimensions.content.height = if is_border_box {
                        (specified - padding_border_height).max(0.0)
                    } else {
                        specified
                    };
                }
            }
            Length::Em(em) => {
                let font_size = match self.style.font_size {
                    Length::Px(px) => px,
                    _ => 16.0,
                };
                let specified = em * font_size;
                self.dimensions.content.height = if is_border_box {
                    (specified - padding_border_height).max(0.0)
                } else {
                    specified
                };
            }
            Length::Rem(rem) => {
                let specified = rem * rustkit_css::root_font_px();
                self.dimensions.content.height = if is_border_box {
                    (specified - padding_border_height).max(0.0)
                } else {
                    specified
                };
            }
            // The comparison functions are lengths too, resolved like
            // `calc()`: a percentage inside takes the base a bare percentage
            // takes (viewport fallback included); without one no base is
            // needed. They fell to the `auto` arm, so every `height: clamp()`
            // laid out at its content height (perplexity's empty spacer
            // `clamp(10rem, calc(60vh - 10rem), 40vh)` stayed 0 tall). A
            // percentage against a content-sized parent took the
            // `percent_is_auto` arm above already.
            Length::Min(_) | Length::Max(_) | Length::Clamp(_) => {
                let reference_height = match percent_base {
                    Some(h) => Some(h),
                    None if !crate::flex::has_percentage(&self.style.height) => Some(0.0),
                    None if self.viewport.1 > 0.0 => Some(self.viewport.1),
                    None => None,
                };
                if let Some(reference_height) = reference_height {
                    let specified = self
                        .length_to_px(&self.style.height, reference_height)
                        .max(0.0);
                    self.dimensions.content.height = if is_border_box {
                        (specified - padding_border_height).max(0.0)
                    } else {
                        specified
                    };
                }
            }
            // The other viewport units are lengths like `vh`: they fell to
            // the `auto` arm, so `height: 2vw` was content-sized.
            Length::Vw(_) | Length::Vmin(_) | Length::Vmax(_) => {
                let specified = self.length_to_px(&self.style.height, 0.0);
                self.dimensions.content.height = if is_border_box {
                    (specified - padding_border_height).max(0.0)
                } else {
                    specified
                };
            }
            _ => {
                // Auto or Zero - content.height was set by layout_block_children
                // But if aspect-ratio is set and we have a width, calculate height from it
                let padding_border_width = self.dimensions.padding.left
                    + self.dimensions.padding.right
                    + self.dimensions.border.left
                    + self.dimensions.border_with_gutter().right;
                if let Some(h) = aspect_ratio_content_height(
                    &self.style,
                    self.dimensions.content.width,
                    padding_border_width,
                    padding_border_height,
                ) {
                    self.dimensions.content.height = h;
                }
                // `-webkit-line-clamp: N` on an auto height: the box ends
                // at its Nth line box; the rest is overflow.
                if self.style.height == Length::Auto {
                    if let Some(bottom) = self
                        .style
                        .line_clamp()
                        .and_then(|n| self.line_clamp_bottom(n))
                    {
                        self.dimensions.content.height =
                            (bottom - self.dimensions.content.y).max(0.0);
                    }
                }
            }
        }

        // Apply min-height constraint (also respects box-sizing)
        let min_height_raw = match self.style.min_height {
            Length::Px(px) => px,
            Length::Vh(vh) => vh / 100.0 * self.viewport.1,
            Length::Percent(pct) => pct / 100.0 * self.viewport.1,
            // Same basis as the `Percent` arm above, deliberately: a `calc()`
            // is a length, so it must not resolve against a different
            // reference from the bare percentage sitting next to it. (That
            // basis is `self.viewport.1` rather than `percent_base` here —
            // a pre-existing inconsistency with the height arm, left as it is
            // so this change carries one rule and not two.)
            Length::Calc(_) => self.length_to_px(&self.style.min_height, self.viewport.1),
            // Font-relative and viewport units, and the comparison functions:
            // lengths like any other. They fell through to "no minimum", so
            // `min-height: 2rem` did nothing on any box (GitHub's small
            // buttons, 22 tall for 32). Same basis as the arms above for a
            // percentage inside `max()` or `clamp()`.
            Length::Em(_)
            | Length::Rem(_)
            | Length::Vw(_)
            | Length::Vmin(_)
            | Length::Vmax(_)
            | Length::Min(_)
            | Length::Max(_)
            | Length::Clamp(_) => self.length_to_px(&self.style.min_height, self.viewport.1),
            _ => 0.0,
        };
        let min_height = if is_border_box && min_height_raw > 0.0 {
            (min_height_raw - padding_border_height).max(0.0)
        } else {
            min_height_raw
        };
        if self.dimensions.content.height < min_height {
            self.dimensions.content.height = min_height;
        }

        // Apply max-height constraint (also respects box-sizing)
        let max_height_raw = match self.style.max_height {
            Length::Px(px) => px,
            Length::Vh(vh) => vh / 100.0 * self.viewport.1,
            Length::Percent(pct) => pct / 100.0 * self.viewport.1,
            Length::Calc(_) => self.length_to_px(&self.style.max_height, self.viewport.1),
            // As for `min-height` above: these were "no maximum".
            Length::Em(_)
            | Length::Rem(_)
            | Length::Vw(_)
            | Length::Vmin(_)
            | Length::Vmax(_)
            | Length::Min(_)
            | Length::Max(_)
            | Length::Clamp(_) => self.length_to_px(&self.style.max_height, self.viewport.1),
            _ => f32::INFINITY,
        };
        let max_height = if is_border_box && max_height_raw < f32::INFINITY {
            (max_height_raw - padding_border_height).max(0.0)
        } else {
            max_height_raw
        };
        // min-height wins over a smaller max-height (CSS 2.1 §10.7); applied
        // in this order without the floor, max won (CH2.B7: `min-height:
        // 30px; max-height: 20px` was 20 tall, Chromium 30).
        if self.dimensions.content.height > max_height.max(min_height) {
            self.dimensions.content.height = max_height.max(min_height);
        }
        // A table's specified height is a minimum (CSS 2.1 §17.5.3): its
        // rows, laid out by table.rs before this runs, are never cut.
        if let Some(rows) = table_rows_height {
            self.dimensions.content.height = self.dimensions.content.height.max(rows);
        }
        // CH2.E7: a horizontal scrollbar comes out of a specified height
        // (border-box sizing already took it out with the border, through
        // `border_with_gutter`); an auto height grows by it instead.
        let (_, bar) = self.scrollbar_reserve();
        if bar > 0.0 && !is_border_box && !matches!(self.style.height, Length::Auto) {
            self.dimensions.content.height = (self.dimensions.content.height - bar).max(0.0);
        }
    }

    /// css-overflow-4 §4.2 (legacy `-webkit-line-clamp`): the bottom of
    /// this block's `n`th line box, counting the line boxes of its in-flow
    /// descendants in block order; `None` when it has `n` or fewer. There
    /// is no line box model, so the lines are recovered from what sits on
    /// them: text fragments and atomic inlines. Those on one line overlap
    /// vertically; consecutive lines only touch.
    fn line_clamp_bottom(&self, n: u32) -> Option<f32> {
        fn collect(b: &LayoutBox, bands: &mut Vec<(f32, f32)>) {
            for c in &b.children {
                if matches!(c.position, Position::Absolute | Position::Fixed)
                    || c.float != Float::None
                {
                    continue;
                }
                match &c.box_type {
                    BoxType::Text(_) => match c.text_line_fragments() {
                        Some(f) => bands.extend(f.iter().map(|r| (r.y, r.y + r.height))),
                        None => {
                            let r = c.dimensions.content;
                            bands.push((r.y, r.y + r.height));
                        }
                    },
                    BoxType::LineBreak => {}
                    _ if c.is_atomic_line_member() => {
                        let r = c.dimensions.margin_box();
                        bands.push((r.y, r.y + r.height));
                    }
                    _ => collect(c, bands),
                }
            }
        }
        let mut bands = Vec::new();
        collect(self, &mut bands);
        bands.retain(|(top, bottom)| bottom > top);
        bands.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut lines: Vec<(f32, f32)> = Vec::new();
        for (top, bottom) in bands {
            match lines.last_mut() {
                Some(line) if top < line.1 - 0.5 => line.1 = line.1.max(bottom),
                _ => lines.push((top, bottom)),
            }
        }
        (n >= 1 && lines.len() > n as usize).then(|| lines[n as usize - 1].1)
    }

    /// Convert a Length to pixels.
    fn length_to_px(&self, length: &Length, container_size: f32) -> f32 {
        let font_size = match &self.style.font_size {
            Length::Px(px) => *px,
            _ => 16.0,
        };
        length.to_px_with_viewport(
            font_size,
            rustkit_css::root_font_px(),
            container_size,
            self.viewport.0,
            self.viewport.1,
        )
    }

    /// Set viewport dimensions for this box and all children.
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport = (width, height);
        for child in &mut self.children {
            child.set_viewport(width, height);
        }
    }

    /// The z-index this box paints at among its siblings when it is
    /// positioned (CSS 2.1 Appendix E steps 3 and 8), or `None` for a box
    /// that paints in normal flow.
    ///
    /// The engine transfers `position: relative` as `Position::Static`
    /// (its geometry path is not ready), so
    /// `self.position` alone put a relative box in normal flow, under an
    /// earlier absolute sibling and with its `z-index` ignored: railway.com's
    /// `relative z-10` hero text painted under its `absolute inset-0` image
    /// (hand test 10-27, R2). Read the computed style for those. A text run
    /// copies its parent's style and an anonymous box is not an element, so
    /// only element boxes count. `sticky` is laid out as static too, and
    /// paints over what it sticks above.
    pub fn paint_z(&self) -> Option<i32> {
        if self.position != Position::Static {
            return Some(self.z_index);
        }
        let element = !matches!(
            self.box_type,
            BoxType::Text(_) | BoxType::AnonymousBlock | BoxType::LineBreak
        );
        let offset = matches!(self.style.position, rustkit_css::Position::Relative | rustkit_css::Position::Sticky);
        (element && offset).then_some(self.style.z_index)
    }

    /// The z-index `child` paints at among this box's children when it
    /// paints positioned (CSS 2.1 Appendix E steps 3 and 8), or `None` when
    /// it paints in normal flow. Asks `child.paint_z()` first (positioned and
    /// `relative` boxes), then the flex/grid item rule below.
    ///
    /// A flex or grid item whose `z-index` is not `auto` paints as if it
    /// were `position: relative`, even when it is static (CSS Flexbox §4.3,
    /// CSS Grid §9.5). netflix.com's hero text and email form are a
    /// `static; z-index: 3` flex item after an absolute poster-collage
    /// layer; in normal flow they painted under it (hand test 10-27, N1b).
    /// The engine keeps `z-index: auto` as 0, so an item with an explicit
    /// `z-index: 0` stays in normal flow here. Only element boxes count: a
    /// text run copies its parent's style and an anonymous box is no item.
    pub fn child_paint_z(&self, child: &LayoutBox) -> Option<i32> {
        if let Some(z) = child.paint_z() {
            return Some(z);
        }
        let item = matches!(
            self.style.display,
            rustkit_css::Display::Flex
                | rustkit_css::Display::InlineFlex
                | rustkit_css::Display::Grid
                | rustkit_css::Display::InlineGrid
        ) && !matches!(
            child.box_type,
            BoxType::Text(_) | BoxType::AnonymousBlock | BoxType::LineBreak
        );
        (item && child.style.z_index != 0).then_some(child.style.z_index)
    }

    /// Get children sorted by z-index for painting.
    pub fn get_paint_order(&self) -> Vec<&LayoutBox> {
        let mut normal_flow: Vec<&LayoutBox> = Vec::new();
        let mut positioned: Vec<(&LayoutBox, i32)> = Vec::new();

        for child in &self.children {
            match self.child_paint_z(child) {
                None => normal_flow.push(child),
                Some(z) => positioned.push((child, z)),
            }
        }

        // Sort positioned elements by z-index
        positioned.sort_by_key(|a| a.1);

        // Combine: negative z-index, normal flow, positive z-index
        let mut result: Vec<&LayoutBox> = Vec::new();

        // Add negative z-index positioned elements first
        for (child, z) in positioned.iter() {
            if *z < 0 {
                result.push(child);
            }
        }

        // Add normal flow elements
        result.extend(normal_flow);

        // Add zero and positive z-index positioned elements
        for (child, z) in positioned.iter() {
            if *z >= 0 {
                result.push(child);
            }
        }

        result
    }

    /// Perform hit testing at the given point.
    /// Returns the hit test result with information about the element at the point.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitTestResult> {
        let _generation = self.ensure_hit_overflow();
        self.hit_test_internal(x, y, (0.0, 0.0), 0, false, (false, false, false))
    }

    /// Hit test a point of the window (VIEWPORT coordinates) in a page
    /// scrolled by `scroll`, when `self` is the root of the layout.
    ///
    /// The page's boxes are in document coordinates and move with the
    /// scroll. A `position: fixed` box does not (the painter's
    /// `PushViewportFixed` run), so it is tested with the viewport point,
    /// wherever it sits in the tree: it is not inside its parent's box. A
    /// fixed box with a negative `z-index` is under the page; the others
    /// are over it, the highest `z-index` and then the latest first.
    pub fn hit_test_scrolled(&self, viewport_x: f32, viewport_y: f32, scroll: (f32, f32)) -> Option<HitTestResult> {
        let _generation = self.ensure_hit_overflow();
        let mut held = Vec::new();
        self.hit_test_held_fixed(viewport_x, viewport_y, 0, &mut held);
        self.top_held_or_page(held, viewport_x, viewport_y, scroll)
    }

    /// `hit_test_scrolled` with the fixed boxes already found
    /// (`held_fixed_paths` of this same layout). Finding them visits every
    /// box, and every pointer move is a hit test: with the paths in hand a
    /// hit test is those boxes and the pruned walk of the page.
    pub fn hit_test_scrolled_with(
        &self,
        viewport_x: f32,
        viewport_y: f32,
        scroll: (f32, f32),
        held_fixed: &[Vec<usize>],
    ) -> Option<HitTestResult> {
        let _generation = self.ensure_hit_overflow();
        let mut held = Vec::new();
        for path in held_fixed {
            let mut ancestors = Vec::with_capacity(path.len());
            let mut at = self;
            for &index in path {
                let Some(child) = at.children.get(index) else {
                    // Not this layout's paths: find the boxes again.
                    return self.hit_test_scrolled(viewport_x, viewport_y, scroll);
                };
                ancestors.push(at);
                at = child;
            }
            if at.position != Position::Fixed {
                return self.hit_test_scrolled(viewport_x, viewport_y, scroll);
            }
            // A fixed box is drawn in the first stacking context on its path (another fixed box, a
            // `relative; z-index: 0` box, ...): that context's `z-index` places it.
            let z_index = self.context_z(path, 0);
            if let Some(mut hit) = at.hit_test_internal(viewport_x, viewport_y, (0.0, 0.0), path.len() as u32, true, (false, false, false)) {
                hit.viewport_fixed = true;
                for ancestor in ancestors.iter().rev() {
                    ancestor.add_as_ancestor(&mut hit);
                }
                held.push((z_index, hit));
            }
        }
        self.top_held_or_page(held, viewport_x, viewport_y, scroll)
    }

    /// The hit among those in held fixed boxes (in tree order, each with
    /// its `z-index`) and the page under them.
    fn top_held_or_page(
        &self,
        held: Vec<(i32, HitTestResult)>,
        viewport_x: f32,
        viewport_y: f32,
        scroll: (f32, f32),
    ) -> Option<HitTestResult> {
        // `max_by_key` keeps the last of equals: the box painted last.
        let top = held.into_iter().max_by_key(|(z_index, _)| *z_index);
        let page = || self.hit_test_internal(viewport_x + scroll.0, viewport_y + scroll.1, (0.0, 0.0), 0, true, (false, false, false));
        match top {
            Some((z_index, hit)) if z_index >= 0 => {
                // Pages with no sticky box pay for nothing here.
                if !self.sticky_paths.borrow().is_empty() {
                    if let Some(over) = page().filter(|p| self.sticky_is_over(p, &hit)) {
                        return Some(over);
                    }
                }
                Some(hit)
            }
            Some((_, hit)) => page().or(Some(hit)),
            None => page(),
        }
    }

    /// Whether the page's hit `page` is in a sticky box painted over the held
    /// fixed box `fixed`. From where their paths part, each side is placed by
    /// the first stacking context on its way down: a higher `z-index` wins,
    /// then the later in the tree. A sticky box is positioned, so the page can
    /// be over a fixed box, and it moves to where the fixed box is.
    fn sticky_is_over(&self, page: &HitTestResult, fixed: &HitTestResult) -> bool {
        let (Some(page_node), Some(fixed_node)) = (page.node_id, fixed.node_id) else {
            return false;
        };
        let Some(fixed_path) = self.path_to_node(fixed_node) else {
            return false;
        };
        self.sticky_paths.borrow().iter().any(|path| {
            let Some(sticky) = path.iter().try_fold(self, |at, &index| at.children.get(index)) else {
                return false;
            };
            // A sticky box in the fixed box, or the fixed box in it, is one
            // stacking context with it.
            if fixed_path.starts_with(path) || path.starts_with(&fixed_path) {
                return false;
            }
            let parted = path.iter().zip(&fixed_path).take_while(|(a, b)| a == b).count();
            let (z, fixed_z) = (self.context_z(path, parted), self.context_z(&fixed_path, parted));
            (z > fixed_z || (z == fixed_z && path.as_slice() > fixed_path.as_slice()))
                && sticky.path_to_node(page_node).is_some()
        })
    }

    /// The `z-index` of the first stacking context on `path` below its first
    /// `parted` steps. The path ends at a sticky or fixed box, which is one.
    fn context_z(&self, path: &[usize], parted: usize) -> i32 {
        let mut at = self;
        for (step, &index) in path.iter().enumerate() {
            let Some(child) = at.children.get(index) else {
                break;
            };
            if step >= parted && at.child_forms_stacking_context(child) {
                return if at.z_index_applies(child) { child.style.z_index } else { 0 };
            }
            at = child;
        }
        0
    }

    /// Whether this box clips what it holds for stacking purposes: an overflow clip (not on `body` or
    /// `html`, whose overflow goes to the viewport while the root's is visible), a `clip` rectangle or a
    /// `clip-path`. A stacking context does not take positioned boxes out from under such a box: they
    /// keep its clip.
    pub(crate) fn clips_for_stacking(&self) -> bool {
        use rustkit_css::Overflow;
        let overflow = (self.style.overflow_x != Overflow::Visible || self.style.overflow_y != Overflow::Visible)
            && !matches!(self.box_type, BoxType::Text(_) | BoxType::LineBreak)
            && !self.identity.as_ref().is_some_and(|id| id.tag == "body" || id.tag == "html");
        overflow || self.style.clip.is_some() || !self.style.clip_path.is_empty()
    }

    /// This box's children in paint order (CSS 2 Appendix E), for the painter and the hit test alike:
    /// negative z-index layers, in-flow content, then floats, the z-index 0 layer and positive z-index
    /// layers, each layer in tree order.
    ///
    /// `lifts`: this box is a stacking context (or the root). It then also takes in, from inside its
    /// children that form no stacking context and do not clip, every positioned box (a flex or grid item
    /// with a z-index included) at its z-index and every stacking context that is not positioned
    /// (opacity, transform, filter, ...) at z-index 0, and such a direct child is painted in the z 0
    /// layer rather than in flow. `reached`: the stacking context above took this box's children of
    /// that kind already, so they are left out here.
    ///
    /// The boxes are named by their place under this box (`StackOrder::boxes`), so the order can be kept
    /// with the layout (`stack_order_kept`) and a lifted box shares the path above it with its siblings.
    pub(crate) fn stack_entries(&self, lifts: bool, reached: bool) -> StackOrder {
        let mut order = StackOrder { flags: (lifts, reached), ..StackOrder::default() };
        for (i, child) in self.children.iter().enumerate() {
            let i = i as u32;
            let context = self.child_forms_stacking_context(child);
            let paint_z = self.child_paint_z(child);
            if reached && (paint_z.is_some() || context) {
                continue;
            }
            let node = order.node(NO_NODE, i);
            let entry = |z: i32, positioned_like: bool| OrderEntry {
                node,
                key: (i, 0),
                z,
                lifted: false,
                context,
                positioned_like,
                held_on_path: false,
                via_len: 0,
            };
            if let Some(z) = paint_z {
                if z < 0 {
                    order.neg.push(entry(z, true));
                } else {
                    order.pos.push(entry(z, true));
                }
            } else if context && lifts {
                order.pos.push(entry(0, true));
            } else if child.float != Float::None {
                // Floats paint between in-flow content and the positioned layers, at 0 as before.
                order.pos.push(entry(0, false));
            } else {
                order.normal.push(entry(0, false));
            }
            if lifts && !context && !child.clips_for_stacking() {
                let mut sub = 0u32;
                let mut path = vec![(node, i)];
                child.lift_into(i, &mut sub, &mut path, child.holds_absolute_boxes() as u32, &mut order);
                order.close(node);
            }
        }
        order.neg.sort_by(|a, b| a.z.cmp(&b.z).then(a.key.cmp(&b.key)));
        order.pos.sort_by(|a, b| a.z.cmp(&b.z).then(a.key.cmp(&b.key)));
        order
    }

    /// `stack_entries` for the hit test, kept with the layout (`LayoutBox::stack_order`).
    fn stack_order_kept(&self, lifts: bool, reached: bool) -> std::sync::Arc<StackOrder> {
        let generation = HIT_GEN.with(|g| g.get());
        let kept = self
            .stack_order
            .0
            .borrow()
            .as_ref()
            .filter(|(g, o)| generation != 0 && *g == generation && o.flags == (lifts, reached))
            .map(|(_, o)| o.clone());
        let order = match kept {
            Some(order) => order,
            None => {
                let order = std::sync::Arc::new(self.stack_entries(lifts, reached));
                if generation != 0 {
                    *self.stack_order.0.borrow_mut() = Some((generation, order.clone()));
                }
                order
            }
        };
        order
    }

    /// The painter's order of this box: the one kept in generation `generation` with these flags, with the
    /// bounds the hit test has read into it (a list rebuilt over the same boxes, after an element scroll,
    /// keeps them: R4 MED C on #1151), else a new one, kept (0: not kept).
    fn paint_stack_order(&self, generation: u64, lifts: bool, reached: bool) -> std::sync::Arc<StackOrder> {
        if generation != 0 {
            let kept = self.stack_order.0.borrow().as_ref().and_then(|(g, o)| {
                (*g == generation && o.flags == (lifts, reached)).then(|| o.clone())
            });
            if let Some(order) = kept {
                return order;
            }
        }
        let order = std::sync::Arc::new(self.stack_entries(lifts, reached));
        if generation != 0 {
            *self.stack_order.0.borrow_mut() = Some((generation, order.clone()));
        }
        order
    }

    /// The positioned boxes and stacking contexts inside this box that belong to the stacking context
    /// above (see `stack_entries`), in tree order: one is taken, and the walk goes on through boxes that
    /// form no stacking context and do not clip. `path` is the boxes from the context's child down to
    /// here, each with its node once something under it is taken (`NO_NODE` before) and its index in its
    /// parent; `holders` counts those that hold absolute boxes.
    fn lift_into(&self, i: u32, sub: &mut u32, path: &mut Vec<(u32, u32)>, holders: u32, order: &mut StackOrder) {
        for (ci, child) in self.children.iter().enumerate() {
            let ci = ci as u32;
            let context = self.child_forms_stacking_context(child);
            let paint_z = self.child_paint_z(child);
            let mut node = NO_NODE;
            if paint_z.is_some() || context {
                *sub += 1;
                let z = paint_z.unwrap_or(0);
                // The boxes above get their nodes the first time one under them is taken.
                for k in 1..path.len() {
                    if path[k].0 == NO_NODE {
                        path[k].0 = order.node(path[k - 1].0, path[k].1);
                    }
                }
                node = order.node(path[path.len() - 1].0, ci);
                let entry = OrderEntry {
                    node,
                    key: (i, *sub),
                    z,
                    lifted: true,
                    context,
                    positioned_like: true,
                    held_on_path: holders > 0,
                    via_len: path.len() as u32,
                };
                if z < 0 {
                    order.neg.push(entry);
                } else {
                    order.pos.push(entry);
                }
            }
            if !context && !child.clips_for_stacking() {
                path.push((node, ci));
                child.lift_into(i, sub, path, holders + child.holds_absolute_boxes() as u32, order);
                order.close(path[path.len() - 1].0);
                path.pop();
            }
        }
    }

    /// Whether `child` is a stacking context. Only an element box can be: a
    /// text run copies its parent's style and an anonymous box is no element.
    fn child_forms_stacking_context(&self, child: &LayoutBox) -> bool {
        use rustkit_css::Position as Css;
        if matches!(child.box_type, BoxType::Text(_) | BoxType::AnonymousBlock | BoxType::LineBreak) {
            return false;
        }
        let style = &child.style;
        let fixed_or_sticky = child.position == Position::Fixed || matches!(style.position, Css::Fixed | Css::Sticky);
        fixed_or_sticky
            || (style.z_index_declared && self.z_index_applies(child))
            || style.opacity < 1.0
            || !style.transform.ops.is_empty()
            || style.translate.is_some()
            || style.rotate.is_some()
            || style.scale.is_some()
            || !style.filter.is_empty()
            || !style.clip_path.is_empty()
            || style.mask.images.iter().any(|image| *image != rustkit_css::BackgroundImage::None)
            || style.will_change_holds_fixed
            || style.contain_holds_fixed
            || style.stacks != 0
    }

    /// Whether a `z-index` on `child` counts: on a positioned box or an item of
    /// this flex or grid box. Elsewhere its stacking context sits at level 0.
    fn z_index_applies(&self, child: &LayoutBox) -> bool {
        child.position != Position::Static
            || child.style.position != rustkit_css::Position::Static
            || matches!(
                self.style.display,
                rustkit_css::Display::Flex
                    | rustkit_css::Display::InlineFlex
                    | rustkit_css::Display::Grid
                    | rustkit_css::Display::InlineGrid
            )
    }

    /// The child indices from this box to the first box of `node`.
    fn path_to_node(&self, node: usize) -> Option<Vec<usize>> {
        if self.node_id == Some(node) {
            return Some(Vec::new());
        }
        self.children.iter().enumerate().find_map(|(index, child)| {
            let mut path = child.path_to_node(node)?;
            path.insert(0, index);
            Some(path)
        })
    }

    /// A hit on this box, the root of the layout, for the root element
    /// `node_id`, whether or not it is a target: what a point of the window
    /// lands on when no box there is one (`body { pointer-events: none }`
    /// under an open menu).
    pub fn hit_as_root_element(&self, node_id: usize, x: f32, y: f32) -> Option<HitTestResult> {
        let mut hit = self.as_hit(x, y, 0);
        hit.node_id = Some(node_id);
        hit.link_href = None;
        Some(hit)
    }

    /// This box's transform in layout coordinates, about its
    /// `transform-origin`, as the painter draws it (`PushTransform`, the
    /// renderer's `affine_about_origin`): `None` when it has none.
    fn own_transform(&self) -> Option<[f32; 6]> {
        let transform = self.style.effective_transform();
        if transform.is_identity() {
            return None;
        }
        let border_box = self.dimensions.border_box();
        let m = transform.to_matrix(border_box.width, border_box.height);
        let origin = &self.style.transform_origin;
        let ox = border_box.x + origin.x.to_px(16.0, rustkit_css::root_font_px(), border_box.width);
        let oy = border_box.y + origin.y.to_px(16.0, rustkit_css::root_font_px(), border_box.height);
        // T(origin) · m · T(-origin)
        Some([
            m[0],
            m[1],
            m[2],
            m[3],
            m[4] + ox - (m[0] * ox + m[2] * oy),
            m[5] + oy - (m[1] * ox + m[3] * oy),
        ])
    }

    /// Whether the boxes inside this one are in a transformed box, where a
    /// fixed box moves with the page (the painter's `transformed_ancestors`).
    fn transforms_descendants(&self) -> bool {
        !self.style.effective_transform().is_identity()
    }

    /// The fixed boxes under this box move with it and with the page: it
    /// transforms them, or is their containing block (`holds_fixed_boxes`).
    fn carries_fixed_boxes(&self) -> bool {
        self.transforms_descendants() || self.holds_fixed_boxes()
    }

    /// Whether a point in this box can land on it: not when it is not
    /// shown, and not when it is `pointer-events: none`. Both inherit and
    /// a descendant can undo either, so its children are tested all the same.
    fn is_hit_target(&self) -> bool {
        self.style.visibility == rustkit_css::Visibility::Visible
            && self.style.pointer_events == rustkit_css::PointerEvents::Auto
    }

    /// The fixed boxes under this one that the scroll does not move (the
    /// ones `hit_test_held_fixed` tests), in tree order, each as the child
    /// indices that lead to it from here. The engine asks once per layout
    /// and hands them to `hit_test_scrolled_with`, so a page with none
    /// pays for no walk and a page with some pays for it once.
    pub fn held_fixed_paths(&self) -> Vec<Vec<usize>> {
        let mut paths = Vec::new();
        self.collect_held_fixed(&mut Vec::new(), &mut paths);
        paths
    }

    fn collect_held_fixed(&self, at: &mut Vec<usize>, paths: &mut Vec<Vec<usize>>) {
        if self.carries_fixed_boxes() {
            return;
        }
        for (index, child) in self.children.iter().enumerate() {
            at.push(index);
            if child.position == Position::Fixed {
                paths.push(at.clone());
            }
            // A fixed box inside this one is held too: the window, not
            // its fixed ancestor, is its containing block, so it can lie
            // outside that ancestor's box (a 0x0 fixed container holding
            // a full-window overlay).
            child.collect_held_fixed(at, paths);
            at.pop();
        }
    }

    /// Collect a hit at the point, with its `z-index`, for each fixed box
    /// the scroll does not move, in tree order. A fixed box inside another
    /// is one of them (`collect_held_fixed`), placed by the outermost
    /// one's `z-index` (`outer_z`).
    fn hit_test_held_fixed(&self, x: f32, y: f32, depth: u32, hits: &mut Vec<(i32, HitTestResult)>) {
        self.hit_test_held_fixed_in(x, y, depth, None, hits)
    }

    fn hit_test_held_fixed_in(
        &self,
        x: f32,
        y: f32,
        depth: u32,
        outer_z: Option<i32>,
        hits: &mut Vec<(i32, HitTestResult)>,
    ) {
        if self.carries_fixed_boxes() {
            return;
        }
        let first = hits.len();
        for child in &self.children {
            let fixed = child.position == Position::Fixed;
            // The first stacking context on the way down places what is inside it (a fixed box in a
            // `relative; z-index: 0` box sits at 0 there, whatever its own z-index).
            let context_z = outer_z.or_else(|| {
                self.child_forms_stacking_context(child)
                    .then(|| if self.z_index_applies(child) { child.style.z_index } else { 0 })
            });
            if fixed {
                if let Some(mut hit) = child.hit_test_internal(x, y, (0.0, 0.0), depth + 1, true, (false, false, false)) {
                    hit.viewport_fixed = true;
                    hits.push((context_z.unwrap_or(child.z_index), hit));
                }
            }
            child.hit_test_held_fixed_in(x, y, depth + 1, context_z, hits);
        }
        for (_, hit) in &mut hits[first..] {
            self.add_as_ancestor(hit);
        }
    }

    /// Add this box to the path of a hit in one of its descendants.
    fn add_as_ancestor(&self, result: &mut HitTestResult) {
        result.ancestors.push(HitTestAncestor {
            box_type: self.box_type.clone(),
            border_box: self.dimensions.border_box(),
            content_box: self.dimensions.content,
            z_index: self.z_index,
            position: self.position,
        });
        // Nearest link wins: only fill in from an ancestor if no
        // closer box already supplied one.
        if result.link_href.is_none() {
            result.link_href = self.link_href.clone();
        }
        // Same for the node: an anonymous box (a line, a text run
        // laid out without one) is hit on behalf of its nearest
        // ancestor that has a DOM node, or a click on it reaches no
        // element at all.
        if result.node_id.is_none() {
            result.node_id = self.node_id;
        }
    }

    /// Whether this box clips what it holds for hit testing, as it clips
    /// the painting: any `overflow` but `visible`. The root and the body
    /// hand theirs to the viewport.
    fn clips_hit_overflow(&self) -> bool {
        use rustkit_css::Overflow;
        (self.style.overflow_x != Overflow::Visible || self.style.overflow_y != Overflow::Visible)
            && !matches!(self.box_type, BoxType::Text(_) | BoxType::LineBreak)
            && !self.identity.as_ref().is_some_and(|id| id.tag == "body" || id.tag == "html")
    }

    /// Find, for every box of this layout, whether anything under it can
    /// be hit outside its border box (`hit_overflow`). A box outside its
    /// ancestor's box is still hit (an absolutely positioned menu under a
    /// short header, a float in a zero-height parent, content taller than
    /// an `overflow: visible` box), so the hit test cannot stop at a box
    /// the point is outside of unless it knows nothing of it reaches
    /// there. Made at the first hit test of a layout (the engine calls
    /// `forget_hit_overflow` when it stores or patches one).
    ///
    /// A clipping box keeps its in-flow content in; an absolute box under
    /// it gets out when its containing block is further up. A transformed
    /// or sticky box moves without a layout, so the boxes above one are
    /// always looked into.
    pub fn mark_hit_overflow(&self) {
        self.hit_reach();
    }

    /// The boxes of this layout changed (a new layout, a patched one, an
    /// animation frame): the next hit test from this root marks them
    /// again. The marks cost one walk, so they are made when a point asks.
    pub fn forget_hit_overflow(&self) {
        self.hit_overflow.set(0);
        // The kept paint orders are of the old boxes too.
        self.stack_gen.0.set(NEXT_STACK_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    }

    /// This root's generation for kept paint orders, started when first asked.
    fn tree_gen(&self) -> u64 {
        if self.stack_gen.0.get() == 0 {
            self.stack_gen.0.set(NEXT_STACK_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        }
        self.stack_gen.0.get()
    }

    /// The marks, made if this root has none.
    fn ensure_hit_overflow(&self) -> HitGen {
        if self.hit_overflow.get() == 0 {
            self.mark_hit_overflow();
        }
        HitGen::enter(self.tree_gen())
    }

    fn hit_reach(&self) -> HitReach {
        let own = self.dimensions.border_box();
        let (mut flow, mut absolute, mut fixed, mut below_moves) = (None, None, None, false);
        for child in &self.children {
            let reach = child.hit_reach();
            below_moves |= reach.moves;
            match child.position {
                Position::Absolute => absolute = union_reach(absolute, reach.flow),
                Position::Fixed => fixed = union_reach(fixed, reach.flow),
                _ => flow = union_reach(flow, reach.flow),
            }
            absolute = union_reach(absolute, reach.absolute);
            fixed = union_reach(fixed, reach.fixed);
        }
        let clips = self.clips_hit_overflow();
        let mut reach = Some(own);
        if !clips {
            reach = union_reach(reach, flow);
        }
        // The absolute (fixed) boxes this box is the containing block of
        // are its own overflow from here up, or clipped by it.
        if self.holds_absolute_boxes() {
            if !clips {
                reach = union_reach(reach, absolute);
            }
            absolute = None;
        }
        if self.carries_fixed_boxes() {
            if !clips {
                reach = union_reach(reach, fixed);
            }
            fixed = None;
        }
        let outside = |r: Option<Rect>| {
            r.is_some_and(|r| r.x < own.x || r.y < own.y || r.right() > own.right() || r.bottom() > own.bottom())
        };
        let reaches_out = below_moves || outside(reach) || outside(absolute) || outside(fixed);
        self.hit_overflow.set(if reaches_out { 2 } else { 1 });
        let moves = self.own_transform().is_some() || self.sticky_rule.get().is_some();
        HitReach { flow: reach, absolute, fixed, moves: below_moves || moves }
    }

    /// Internal hit test that tracks depth. `skip_held_fixed` leaves out
    /// the fixed boxes the scroll does not move (`hit_test_scrolled` tests
    /// those with the viewport point). `escaped` is what static scrollers
    /// since the nearest containing block of absolute boxes added to the
    /// point: an absolute box under them is not in their scrolling box.
    /// `clipped` says the point is outside a clipping ancestor: for this
    /// box, and for the absolute boxes under it whose containing block is
    /// above it. A clipped box is not hit; an absolute box under it whose
    /// containing block is outside the clip still is.
    fn hit_test_internal(
        &self,
        x: f32,
        y: f32,
        escaped: (f32, f32),
        depth: u32,
        skip_held_fixed: bool,
        clipped: (bool, bool, bool),
    ) -> Option<HitTestResult> {
        self.hit_test_in(x, y, escaped, depth, skip_held_fixed, clipped, (true, false))
    }

    /// `hit_test_internal` with this box's place in the stacking order (`stack_entries`'s `lifts` and
    /// `reached`): children are tested in the painter's order, topmost first.
    #[allow(clippy::too_many_arguments)]
    fn hit_test_in(
        &self,
        x: f32,
        y: f32,
        escaped: (f32, f32),
        depth: u32,
        skip_held_fixed: bool,
        clipped: (bool, bool, bool),
        stacking: (bool, bool),
    ) -> Option<HitTestResult> {
        // A transformed box and its descendants are drawn moved
        // (`PushTransform`): the point is taken back to where they are
        // laid out. A box squashed flat (`scale(0)`) is drawn nowhere.
        let (x, y) = match self.own_transform() {
            Some(m) => invert_affine(m).map(|inv| apply_affine(inv, x, y))?,
            None => (x, y),
        };
        // A sticky box and its descendants are drawn moved, in the same way.
        let shift = self.sticky_shift.get();
        let (x, y) = (x - shift.0, y - shift.1);

        // A `clip-path` clips hit testing as it clips painting (CSS Masking
        // 1 §5): outside the shape neither the box nor what it holds is hit,
        // whatever its bounding box. Rem lengths in it read a 16px root here.
        if !self.style.clip_path.is_empty() {
            if let Some(shape) = DisplayList::new().clip_path_clip(self) {
                if !shape.contains(x, y) {
                    return None;
                }
            }
        }

        // Get the border box for this element
        let border_box = self.dimensions.border_box();

        // Outside our border box the point can still be on something we
        // hold: a box that overflows us. `mark_hit_overflow` says when
        // nothing does.
        let inside = border_box.contains(x, y);
        if !inside && self.hit_overflow.get() == 1 {
            return None;
        }
        let flow_clipped =
            clipped.0 || (self.clips_hit_overflow() && !self.dimensions.padding_box().contains(x, y));
        let absolute_clipped = if self.holds_absolute_boxes() { flow_clipped } else { clipped.1 };
        // Fixed boxes are clipped as their containing block is: the viewport (nothing), or the nearest box
        // that holds fixed boxes (a transform, a filter, ...), with the clips above it.
        let fixed_clipped = if self.holds_fixed_boxes() { flow_clipped } else { clipped.2 };

        // Check children in reverse paint order (topmost first)
        let skip_held_fixed = skip_held_fixed && !self.carries_fixed_boxes();
        let (lifts, reached) = stacking;
        let passes_lift = lifts || reached;
        // What this box's own scroll adds to the point, for its children.
        let scroll = self.element_scroll.get();
        let (inner_x, inner_y) = (x + scroll.0, y + scroll.1);
        let inner_escaped = if self.holds_absolute_boxes() {
            (0.0, 0.0)
        } else {
            (escaped.0 + scroll.0, escaped.1 + scroll.1)
        };
        // The boxes between a lifted box and this one neither move nor clip what they hold (the walk
        // stops at those), so the point is theirs as it is here; with no scroll escaped, a box among them
        // that holds nothing outside itself and misses the point rules out every box under it.
        // Each entry's own bounds rule it out too, before its box is read: the point is the entry's own
        // here (no scroll escaped), and a box with bounds neither moves nor holds anything outside them.
        let order = self.stack_order_kept(lifts, reached);
        let prune = inner_escaped == (0.0, 0.0);
        let (missed, boxes) = order.scan(self, (inner_x, inner_y), prune);
        for e in order.rev_entries() {
            if missed[e.node as usize] {
                continue;
            }
            let Some(b) = boxes[e.node as usize] else { continue };
            let entry = StackEntry {
                b,
                lifted: e.lifted,
                context: e.context,
                positioned_like: e.positioned_like,
                held_on_path: e.held_on_path,
                via_len: e.via_len,
            };
            let child = entry.b;
            if skip_held_fixed && child.position == Position::Fixed {
                continue;
            }
            // A box lifted past the box that holds the absolute boxes under it (`held_on_path`), a fixed box
            // apart, is tested as in-flow content here: the context's clips and scroll apply to it and to
            // the absolute boxes in it, which escape nothing above (R3 HIGH 7 on #1151).
            let held_here = entry.held_on_path && child.position != Position::Fixed;
            let out_of_flow = !held_here && matches!(child.position, Position::Absolute | Position::Fixed);
            let (child_x, child_y, child_escaped) = if out_of_flow {
                (inner_x - inner_escaped.0, inner_y - inner_escaped.1, (0.0, 0.0))
            } else if held_here {
                (inner_x, inner_y, (0.0, 0.0))
            } else {
                (inner_x, inner_y, inner_escaped)
            };
            // Under a scroll this box escapes, the scan skips nothing; a child of this box is still skipped by
            // its own box at its own point (the test `hit_test_in` starts with, without its transform).
            if !prune
                && e.via_len == 0
                && child.hit_overflow.get() == 1
                && !child.holds_fixed_boxes()
                && child.sticky_rule.get().is_none()
                && !child.dimensions.border_box().contains(child_x, child_y)
            {
                continue;
            }
            let child_clipped = match child.position {
                _ if held_here => (flow_clipped, flow_clipped, fixed_clipped),
                Position::Absolute => (absolute_clipped, absolute_clipped, fixed_clipped),
                Position::Fixed => (fixed_clipped, fixed_clipped, fixed_clipped),
                _ => (flow_clipped, absolute_clipped, fixed_clipped),
            };
            let child_depth = depth + 1 + entry.via_len;
            let stacking = entry.child_flags(passes_lift);
            if let Some(mut result) =
                child.hit_test_in(child_x, child_y, child_escaped, child_depth, skip_held_fixed, child_clipped, stacking)
            {
                // A box taken in from inside a child: the boxes between are its ancestors too.
                let mut below = child;
                let mut up = order.nodes[e.node as usize].0;
                while up != NO_NODE {
                    let Some(between) = boxes[up as usize] else { break };
                    between.note_scroller_of_hit(below, &mut result);
                    between.add_as_ancestor(&mut result);
                    below = between;
                    up = order.nodes[up as usize].0;
                }
                let child = below;
                self.note_scroller_of_hit(child, &mut result);
                // Found a hit in a child - add ourselves to the path
                self.add_as_ancestor(&mut result);
                return Some(result);
            }
        }

        // No child was hit, so we are the target, if we can be one: a
        // see-through overlay or a closed menu leaves the point to
        // whatever is under it.
        if !inside || clipped.0 || !self.is_hit_target() {
            return None;
        }

        Some(self.as_hit(x, y, depth))
    }

    /// This box as the target of a hit at the point.
    fn as_hit(&self, x: f32, y: f32, depth: u32) -> HitTestResult {
        let border_box = self.dimensions.border_box();
        // Detect if element is scrollable by checking overflow style
        let is_scrollable = self.detect_overflow();

        HitTestResult {
            box_type: self.box_type.clone(),
            border_box,
            content_box: self.dimensions.content,
            padding_box: self.dimensions.padding_box(),
            local_x: x - border_box.x,
            local_y: y - border_box.y,
            depth,
            ancestors: Vec::new(),
            z_index: self.z_index,
            position: self.position,
            is_scrollable,
            link_href: self.link_href.clone(),
            node_id: self.node_id,
            cursor: self.style.cursor,
            viewport_fixed: false,
            scrollers: if self.is_element_scroller() { self.node_id.into_iter().collect() } else { Vec::new() },
            scroller_gap: ScrollerGap::None,
        }
    }

    /// Detect if this element has overflow and should be scrollable.
    fn detect_overflow(&self) -> bool {
        use rustkit_css::Overflow;

        // Check if overflow is set to scroll or auto
        let has_overflow_style = matches!(self.style.overflow_x, Overflow::Scroll | Overflow::Auto)
            || matches!(self.style.overflow_y, Overflow::Scroll | Overflow::Auto);

        if !has_overflow_style {
            return false;
        }

        // Check if content actually overflows the container
        let padding_box = self.dimensions.padding_box();
        let mut content_width = 0.0_f32;
        let mut content_height = 0.0_f32;

        // Calculate total content size including children
        for child in &self.children {
            let child_box = child.dimensions.margin_box();
            content_width = content_width.max(child_box.x + child_box.width - padding_box.x);
            content_height = content_height.max(child_box.y + child_box.height - padding_box.y);
        }

        // Element is scrollable if content exceeds container
        content_width > padding_box.width || content_height > padding_box.height
    }

    /// Check if a point is within the border box.
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        self.dimensions.border_box().contains(x, y)
    }

    /// Get all elements at a point (including overlapping elements).
    pub fn hit_test_all(&self, x: f32, y: f32) -> Vec<HitTestResult> {
        let mut results = Vec::new();
        self.hit_test_all_internal(x, y, 0, &mut results);
        results
    }

    /// Internal hit test that collects all results.
    fn hit_test_all_internal(&self, x: f32, y: f32, depth: u32, results: &mut Vec<HitTestResult>) {
        // Where `hit_test_internal` looks: a transformed box where it is drawn.
        let (x, y) = match self.own_transform() {
            Some(m) => match invert_affine(m) {
                Some(inv) => apply_affine(inv, x, y),
                None => return,
            },
            None => (x, y),
        };
        let border_box = self.dimensions.border_box();

        if !border_box.contains(x, y) {
            return;
        }

        // Add this element
        results.push(HitTestResult {
            box_type: self.box_type.clone(),
            border_box,
            content_box: self.dimensions.content,
            padding_box: self.dimensions.padding_box(),
            local_x: x - border_box.x,
            local_y: y - border_box.y,
            depth,
            ancestors: Vec::new(),
            z_index: self.z_index,
            position: self.position,
            is_scrollable: false,
            link_href: self.link_href.clone(),
            node_id: self.node_id,
            cursor: self.style.cursor,
            viewport_fixed: false,
            scrollers: Vec::new(),
            scroller_gap: ScrollerGap::None,
        });

        // Check all children
        let scroll = self.element_scroll.get();
        for child in &self.children {
            child.hit_test_all_internal(x + scroll.0, y + scroll.1, depth + 1, results);
        }
    }
}

/// A point under a 2D affine `[a, b, c, d, e, f]` (the painter's layout).
fn apply_affine(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// The inverse of a 2D affine, or `None` when it has none (it squashes
/// the plane onto a line or a point).
fn invert_affine(m: [f32; 6]) -> Option<[f32; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-6 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// While a hit passes up the tree: which boxes above it do not scroll it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollerGap {
    None,
    /// An absolute box: up to its containing block.
    ToContainingBlock,
    /// A fixed box: up to a transform, or for good.
    ToTransform,
}

/// No node: a box of the stacking context itself (`StackOrder::nodes`).
const NO_NODE: u32 = u32::MAX;

/// A stacking context's paint order (`LayoutBox::stack_entries`), its boxes named by their place in the
/// tree so the order can be kept with the layout.
#[derive(Debug, Default)]
pub struct StackOrder {
    /// The `(lifts, reached)` it was made for.
    flags: (bool, bool),
    /// Every box an entry names, and every box between a lifted one and the context: its parent's node
    /// (`NO_NODE` for the context itself) and its index there. A parent comes before its children.
    nodes: Vec<(u32, u32)>,
    /// Each node's descendants are the nodes after it up to (not including) this index: the walk makes a
    /// node before any node under it and finishes its subtree before the next one.
    ends: Vec<u32>,
    /// For the hit test, filled as its scans first reach each node (`missed_at`): the node's border box
    /// when the box holds nothing outside it and does not move what it paints (no transform, not sticky),
    /// so a point outside it misses the box and all it holds.
    bounds: std::sync::Mutex<Vec<Bound>>,
    neg: Vec<OrderEntry>,
    normal: Vec<OrderEntry>,
    pos: Vec<OrderEntry>,
}

/// A node's bounds for the hit test (`StackOrder::bounds`).
#[derive(Debug, Clone, Copy)]
enum Bound {
    /// Not read yet.
    Unknown,
    /// The box has to be asked: it moves what it paints or holds something outside itself.
    Open,
    /// A point outside this rect misses the box and everything it holds.
    Closed(Rect),
}

impl Bound {
    /// Read once the boxes are marked (`LayoutBox::hit_overflow`). `holds_fixed_boxes` covers every
    /// transform (filters only lose their bounds), read from the style without building the matrix.
    fn of(b: &LayoutBox) -> Self {
        if b.hit_overflow.get() == 1 && !b.holds_fixed_boxes() && b.sticky_rule.get().is_none() {
            Bound::Closed(b.dimensions.border_box())
        } else {
            Bound::Open
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct OrderEntry {
    node: u32,
    key: (u32, u32),
    z: i32,
    lifted: bool,
    context: bool,
    positioned_like: bool,
    held_on_path: bool,
    via_len: u32,
}

impl StackOrder {
    fn node(&mut self, parent: u32, index: u32) -> u32 {
        self.nodes.push((parent, index));
        self.ends.push(self.nodes.len() as u32);
        (self.nodes.len() - 1) as u32
    }

    /// The walk under `node` is done: its subtree ends here.
    fn close(&mut self, node: u32) {
        if node != NO_NODE {
            self.ends[node as usize] = self.nodes.len() as u32;
        }
    }

    /// The box of each node, under `owner` (the box this order was made for).
    pub(crate) fn boxes<'a>(&self, owner: &'a LayoutBox) -> Vec<&'a LayoutBox> {
        let mut boxes: Vec<&'a LayoutBox> = Vec::with_capacity(self.nodes.len());
        for &(parent, index) in &self.nodes {
            let above = if parent == NO_NODE { owner } else { boxes[parent as usize] };
            boxes.push(&above.children[index as usize]);
        }
        boxes
    }

    /// The three layers (negative, in flow, the rest), with their boxes (`boxes`).
    pub(crate) fn entries<'a>(&self, boxes: &[&'a LayoutBox]) -> (Vec<StackEntry<'a>>, Vec<StackEntry<'a>>, Vec<StackEntry<'a>>) {
        let layer = |list: &[OrderEntry]| -> Vec<StackEntry<'a>> {
            list.iter()
                .map(|e| StackEntry {
                    b: boxes[e.node as usize],
                    lifted: e.lifted,
                    context: e.context,
                    positioned_like: e.positioned_like,
                    held_on_path: e.held_on_path,
                    via_len: e.via_len,
                })
                .collect()
        };
        (layer(&self.neg), layer(&self.normal), layer(&self.pos))
    }

    /// One scan of the nodes for a point (in the context's space): for each node, whether the point misses it
    /// and all it holds (it, or a box above it, has bounds (`Bound`) the point is outside), and the box of
    /// every node the scan reached. A missed node's subtree is skipped whole; a node's bounds are read only
    /// the first time a scan reaches it (the boxes must be marked). With `prune` off, every node is reached
    /// and none is missed.
    pub(crate) fn scan<'a>(&self, owner: &'a LayoutBox, point: (f32, f32), prune: bool) -> (Vec<bool>, Vec<Option<&'a LayoutBox>>) {
        let n = self.nodes.len();
        let mut missed = vec![false; n];
        let mut boxes: Vec<Option<&'a LayoutBox>> = vec![None; n];
        let mut bounds = self.bounds.lock().unwrap_or_else(|e| e.into_inner());
        if bounds.len() != n {
            bounds.clear();
            bounds.resize(n, Bound::Unknown);
        }
        // The boxes above the node being read, each with the end of its subtree.
        let mut above: Vec<(usize, &'a LayoutBox)> = Vec::new();
        let mut i = 0;
        while i < n {
            while above.last().is_some_and(|&(end, _)| end <= i) {
                above.pop();
            }
            let (parent, index) = self.nodes[i];
            let holder = if parent == NO_NODE { owner } else { above[above.len() - 1].1 };
            let b = &holder.children[index as usize];
            boxes[i] = Some(b);
            let end = self.ends[i] as usize;
            if prune {
                if let Bound::Unknown = bounds[i] {
                    bounds[i] = Bound::of(b);
                }
                if let Bound::Closed(r) = bounds[i] {
                    if !r.contains(point.0, point.1) {
                        missed[i..end].fill(true);
                        i = end;
                        continue;
                    }
                }
            }
            above.push((end, b));
            i += 1;
        }
        (missed, boxes)
    }

    /// The entries from the top of the paint order down.
    fn rev_entries(&self) -> impl Iterator<Item = &OrderEntry> {
        self.neg.iter().chain(self.normal.iter()).chain(self.pos.iter()).rev()
    }

}

/// One box in a stacking context's paint order (`StackOrder::entries`).
#[derive(Debug, Clone)]
pub struct StackEntry<'a> {
    /// The box to paint or hit test.
    pub(crate) b: &'a LayoutBox,
    /// Taken from inside a child (the `via_len` boxes between are its ancestors too).
    pub(crate) lifted: bool,
    /// It is a stacking context.
    pub(crate) context: bool,
    /// Positioned, a z-indexed item, or a stacking context: paints over the outlines so far.
    pub(crate) positioned_like: bool,
    /// Lifted, and a box between it and the context holds absolute boxes: an absolute box's containing
    /// block is inside the context, so the context's clips (and its scroll) apply to it.
    pub(crate) held_on_path: bool,
    /// How many boxes are between it and the context.
    pub(crate) via_len: u32,
}

impl StackEntry<'_> {
    /// `(lifts, reached)` for this box's own children: it lifts when it is a stacking context; its
    /// children were taken by the context above when it is not one, does not clip, and was reached.
    pub(crate) fn child_flags(&self, passes_lift: bool) -> (bool, bool) {
        (self.context, !self.context && !self.b.clips_for_stacking() && (self.lifted || passes_lift))
    }
}

/// Result of a hit test operation.
#[derive(Debug, Clone)]
pub struct HitTestResult {
    /// The element scrollers whose scroll moves the hit box, innermost first,
    /// the box itself first if it is one (`Engine::scroll_at`).
    pub scrollers: Vec<usize>,
    /// See `ScrollerGap`.
    pub scroller_gap: ScrollerGap,
    /// The type of the hit box.
    pub box_type: BoxType,
    /// The border box of the hit element.
    pub border_box: Rect,
    /// The content box of the hit element.
    pub content_box: Rect,
    /// The padding box of the hit element.
    pub padding_box: Rect,
    /// X coordinate relative to the border box.
    pub local_x: f32,
    /// Y coordinate relative to the border box.
    pub local_y: f32,
    /// Depth in the layout tree (0 = root).
    pub depth: u32,
    /// Ancestor chain from parent to root.
    pub ancestors: Vec<HitTestAncestor>,
    /// Z-index of the hit element.
    pub z_index: i32,
    /// Position property of the hit element.
    pub position: Position,
    /// Whether the element is scrollable.
    pub is_scrollable: bool,
    /// `href` of the nearest `<a href>` ancestor (or the hit box itself).
    /// A click on a link's text, or on an image nested inside it, resolves
    /// to the same link — which is what makes a hit test navigable without
    /// walking back into the DOM.
    pub link_href: Option<String>,
    /// Raw `NodeId` of the hit box's DOM node, if it had one. Unlike
    /// `link_href` this is NOT inherited from ancestors: the caller wants
    /// the element actually under the cursor.
    pub node_id: Option<usize>,
    /// The hit box's computed `cursor` (CH2.E4; a text run's is its
    /// element's).
    pub cursor: rustkit_css::Cursor,
    /// The hit is in a `position: fixed` box the page's scroll does not
    /// move (`LayoutBox::hit_test_scrolled`): its boxes are where the
    /// window shows them, with no scroll to add.
    pub viewport_fixed: bool,
}

impl HitTestResult {
    /// Check if the hit was in the content area.
    pub fn is_in_content(&self) -> bool {
        self.content_box.contains(
            self.border_box.x + self.local_x,
            self.border_box.y + self.local_y,
        )
    }

    /// Check if the hit was in the padding area.
    pub fn is_in_padding(&self) -> bool {
        let abs_x = self.border_box.x + self.local_x;
        let abs_y = self.border_box.y + self.local_y;
        self.padding_box.contains(abs_x, abs_y) && !self.content_box.contains(abs_x, abs_y)
    }

    /// Check if the hit was in the border area.
    pub fn is_in_border(&self) -> bool {
        let abs_x = self.border_box.x + self.local_x;
        let abs_y = self.border_box.y + self.local_y;
        self.border_box.contains(abs_x, abs_y) && !self.padding_box.contains(abs_x, abs_y)
    }
}

/// Information about an ancestor in the hit test path.
#[derive(Debug, Clone)]
pub struct HitTestAncestor {
    /// Box type.
    pub box_type: BoxType,
    /// Border box.
    pub border_box: Rect,
    /// Content box.
    pub content_box: Rect,
    /// Z-index.
    pub z_index: i32,
    /// Position property.
    pub position: Position,
}

/// One corner's used radii in px: the horizontal and vertical semi-axes of
/// its quarter ellipse. A circle has `h == v`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CornerRadius {
    pub h: f32,
    pub v: f32,
}

impl CornerRadius {
    /// A quarter circle of radius `r`.
    pub fn circular(r: f32) -> Self {
        Self { h: r, v: r }
    }

    /// A corner with either radius zero is square (CSS Backgrounds 3 §5.1).
    pub fn is_zero(&self) -> bool {
        self.h <= 0.0 || self.v <= 0.0
    }

    /// The radii of the curve `dx` in from the vertical edge and `dy` in from
    /// the horizontal one: the padding edge for border widths (§5.2). Square
    /// once either inset swallows its radius.
    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        let inner = Self {
            h: (self.h - dx).max(0.0),
            v: (self.v - dy).max(0.0),
        };
        if inner.is_zero() {
            Self::default()
        } else {
            inner
        }
    }

    /// The radii of a shadow's corner when the box's shape is grown by
    /// `spread` px, or shrunk by a negative one (CSS Backgrounds 3 §6.1.1).
    ///
    /// A radius grows by the spread. One smaller than the spread grows by
    /// less, `spread * (1 + (r / spread - 1)^3)`, so a nearly square corner
    /// stays nearly square and a square one stays square.
    pub fn spread(&self, spread: f32) -> Self {
        if self.is_zero() || spread == 0.0 {
            return *self;
        }
        let grow = |r: f32| {
            if spread > 0.0 && r < spread {
                r + spread * (1.0 + (r / spread - 1.0).powi(3))
            } else {
                (r + spread).max(0.0)
            }
        };
        let out = Self {
            h: grow(self.h),
            v: grow(self.v),
        };
        if out.is_zero() {
            Self::default()
        } else {
            out
        }
    }
}

/// Border radius values for each corner.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BorderRadius {
    pub top_left: CornerRadius,
    pub top_right: CornerRadius,
    pub bottom_right: CornerRadius,
    pub bottom_left: CornerRadius,
}

impl BorderRadius {
    /// Create uniform, circular border radius.
    pub fn uniform(radius: f32) -> Self {
        let corner = CornerRadius::circular(radius);
        Self {
            top_left: corner,
            top_right: corner,
            bottom_right: corner,
            bottom_left: corner,
        }
    }

    /// Check if every corner is square (no rounding).
    pub fn is_zero(&self) -> bool {
        self.top_left.is_zero()
            && self.top_right.is_zero()
            && self.bottom_right.is_zero()
            && self.bottom_left.is_zero()
    }

    /// The radii as they are used on a `width` x `height` box: negative
    /// values dropped, a corner with one zero radius made square, and all of
    /// them scaled by one factor so that adjacent corners do not overlap
    /// (CSS Backgrounds 3 §5.5):
    /// `f = min(1, width / (two radii along a horizontal side), height / (two
    /// radii along a vertical side))`.
    ///
    /// One factor for all eight radii keeps every corner's shape. It is
    /// applied as `side * (r / sum)` for the side that overlaps most, so two
    /// equal radii on that side come out at exactly half of it: four equal
    /// circular radii give `min(r, width / 2, height / 2)` to the bit.
    pub fn fitted(&self, width: f32, height: f32) -> Self {
        let clean = |c: CornerRadius| {
            let c = CornerRadius {
                h: c.h.max(0.0),
                v: c.v.max(0.0),
            };
            if c.is_zero() {
                CornerRadius::default()
            } else {
                c
            }
        };
        let (tl, tr, br, bl) = (
            clean(self.top_left),
            clean(self.top_right),
            clean(self.bottom_right),
            clean(self.bottom_left),
        );
        // The side whose radii overlap most: (side length, sum of its two).
        let mut tightest: Option<(f32, f32)> = None;
        for (side, sum) in [
            (width.max(0.0), tl.h + tr.h),
            (width.max(0.0), bl.h + br.h),
            (height.max(0.0), tl.v + bl.v),
            (height.max(0.0), tr.v + br.v),
        ] {
            let tighter = match tightest {
                Some((s, total)) => side / sum < s / total,
                None => true,
            };
            if sum > side && tighter {
                tightest = Some((side, sum));
            }
        }
        let Some((side, sum)) = tightest else {
            return Self {
                top_left: tl,
                top_right: tr,
                bottom_right: br,
                bottom_left: bl,
            };
        };
        let scale = |c: CornerRadius| CornerRadius {
            h: side * (c.h / sum),
            v: side * (c.v / sum),
        };
        Self {
            top_left: scale(tl),
            top_right: scale(tr),
            bottom_right: scale(br),
            bottom_left: scale(bl),
        }
    }

    /// The radii of the same box drawn `sx` times as wide and `sy` times as
    /// tall.
    pub fn scaled(&self, sx: f32, sy: f32) -> Self {
        let scale = |c: CornerRadius| CornerRadius {
            h: c.h * sx,
            v: c.v * sy,
        };
        Self {
            top_left: scale(self.top_left),
            top_right: scale(self.top_right),
            bottom_right: scale(self.bottom_right),
            bottom_left: scale(self.bottom_left),
        }
    }

    /// The radii of this shape grown by `spread` px on every side: the
    /// corners of a box shadow (see `CornerRadius::spread`).
    pub fn spread(&self, spread: f32) -> Self {
        Self {
            top_left: self.top_left.spread(spread),
            top_right: self.top_right.spread(spread),
            bottom_right: self.bottom_right.spread(spread),
            bottom_left: self.bottom_left.spread(spread),
        }
    }
}

/// A paint command for rendering.
/// `PartialEq` (SKIP-IDENTICAL-RENDER): two lists of equal commands draw the same frame. Floats compare
/// as floats, so a NaN anywhere makes a list unequal to itself: drawn, never wrongly skipped.
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayCommand {
    /// Fill a rectangle with a solid color.
    SolidColor(Color, Rect),
    /// Fill a rounded rectangle with a solid color.
    RoundedRect {
        color: Color,
        rect: Rect,
        radius: BorderRadius,
    },
    /// Draw a border.
    Border {
        color: Color,
        rect: Rect,
        top: f32,
        right: f32,
        bottom: f32,
        left: f32,
    },
    /// Draw text.
    Text {
        text: String,
        x: f32,
        y: f32,
        color: Color,
        font_size: f32,
        font_family: String,
        font_weight: u16,
        font_style: u8,
        /// ADVANCE CONTRACT (text-stack unification, 2026-07-11): per-char
        /// horizontal advances from the LAYOUT shaper. When present, paint
        /// places glyphs at these advances instead of re-deriving its own —
        /// layout width and painted ink stay in lockstep (the ~3-4% drift
        /// class). None = legacy paths (forms/svg placeholders); the
        /// renderer falls back to its own advances.
        advances: Option<Vec<f32>>,
        /// Baseline ascent from the layout shaper (same contract): paint
        /// positions the baseline at y + ascent instead of consulting a
        /// third per-glyph shaper.
        ascent: Option<f32>,
        /// SHAPED-RUN CONTRACT, slice S0
        /// (docs/SHAPED_RUN_CONTRACT_2026-09-30.md): the frozen run layout
        /// shaped for this line. When present, paint places ITS glyph ids
        /// from ITS face and resolves no family list; `advances` is then
        /// this run's per-character projection and `font_family` is kept
        /// for the old path only. `None` where the run is outside the slice
        /// (a fallback character, an emoji, a platform whose shaper does
        /// not name its face) and on the legacy callers; paint then walks
        /// `text` as before. A lane that edits the emitter keeps this field.
        run: Option<std::sync::Arc<GlyphRun>>,
        /// FACE CONTRACT: the face each character was measured in
        /// (`rustkit_text::macos::select_face`, ONE decision per character,
        /// parallel to `advances`). Paint draws every character from the
        /// recorded face, colour or mask, and never decides a face itself,
        /// so the advance it owes and the glyph it draws are layout's. `None`
        /// on the legacy callers (paint then decides with the same function
        /// on its own font) and wherever `advances` is `None`.
        faces: Option<Vec<rustkit_text::GlyphFace>>,
        /// The glyphs are drawn from the undilated outline (Skia's path for
        /// unhinted text on macOS: `-webkit-font-smoothing: antialiased`,
        /// `text-rendering: geometricPrecision`). `false`, the default, is
        /// Chrome's normal macOS text: CoreGraphics-smoothed (dilated)
        /// masks with Skia's mask pre-blend for the text colour
        /// (`ComputedStyle::text_dilated`).
        undilated: bool,
    },
    /// Draw text decoration line (underline, strikethrough, overline).
    TextDecoration {
        x: f32,
        y: f32,
        width: f32,
        thickness: f32,
        color: Color,
        style: TextDecorationStyleValue,
    },
    /// Draw an image.
    Image {
        /// URL or cache key of the image
        url: String,
        /// Source rectangle in the image (for sprites or cropping)
        src_rect: Option<Rect>,
        /// Destination rectangle on screen
        dest_rect: Rect,
        /// Object-fit mode
        object_fit: ObjectFit,
        /// The element's content box: the object-fit container. The painter
        /// re-fits the decoded texture into it, because `dest_rect` was
        /// computed from whatever natural size layout knew (a placeholder
        /// when the image had not loaded yet) and is not clipped.
        content_box: Rect,
        /// `object-position` as a fraction of the free space per axis…
        object_position: (f32, f32),
        /// …plus a pixel offset (`right 10px` is 100% and -10px).
        object_position_offset: (f32, f32),
        /// Opacity (0.0 - 1.0)
        opacity: f32,
        /// The box's computed CSS `color` — what `currentColor` resolves to
        /// when the image is a vector document painted in place (an inline
        /// `<svg>` icon). Raster images ignore it.
        current_color: Color,
    },
    /// Draw a background image.
    BackgroundImage {
        /// URL or cache key of the image
        url: String,
        /// Destination rectangle
        rect: Rect,
        /// Background size
        size: BackgroundSize,
        /// Background position (0-1 range)
        position: (f32, f32),
        /// Px added to the position: a `background-position` length
        /// (`10px 20px`, a sprite's `-40px -30px`). Zero on an axis
        /// positioned by a percentage or keyword.
        offset: (f32, f32),
        /// Background repeat
        repeat: BackgroundRepeat,
    },
    /// Paint `color` through the alpha of a mask image (CSS Masking 1 §6):
    /// the icon idiom `background-color: currentColor; mask-image:
    /// url(icon.svg)`. The mask image is sized, positioned and repeated in
    /// `rect` exactly as a `BackgroundImage` is (see [`background_tiles`]),
    /// and nothing paints outside `rect`. Where the mask is transparent
    /// nothing paints; where it is opaque, `color` does.
    MaskedColor {
        /// The colour seen through the mask (the box's background colour).
        color: Color,
        /// URL or cache key of the mask image.
        url: String,
        /// The mask positioning area (the `mask-origin` box).
        rect: Rect,
        /// `mask-size`, resolved as `BackgroundImage::size` is.
        size: BackgroundSize,
        /// `mask-position` fractions (0-1).
        position: (f32, f32),
        /// `mask-position` px offsets.
        offset: (f32, f32),
        /// `mask-repeat`.
        repeat: BackgroundRepeat,
    },
    /// Draw a box shadow.
    BoxShadow {
        /// Shadow offset X
        offset_x: f32,
        /// Shadow offset Y
        offset_y: f32,
        /// Blur radius
        blur_radius: f32,
        /// Spread radius
        spread_radius: f32,
        /// Shadow color
        color: Color,
        /// Box rectangle (shadow is drawn outside this box, or inside if inset)
        rect: Rect,
        /// The box's used border-box corner radii. The shadow's shape is
        /// this shape moved and spread, and an outer shadow is clipped to
        /// outside this shape (CSS Backgrounds 3 §6.1).
        border_radius: BorderRadius,
        /// Whether this is an inset shadow
        inset: bool,
    },
    /// Apply a backdrop filter (blur, grayscale, etc.) to the pixels behind this rectangle.
    BackdropFilter {
        /// The rectangle to apply the filter to.
        rect: Rect,
        /// Border radius for clipping.
        border_radius: BorderRadius,
        /// The filter list's steps, in order; never empty.
        steps: Vec<FilterStep>,
        /// How many groups (`PushOpacity` / `PushFilter`) the box itself
        /// opened before this command. The backdrop is what is painted
        /// below them (Filter Effects 2 §3: up to the backdrop root); the
        /// filtered backdrop is drawn inside them, so the box's opacity
        /// fades it with the box, as in Chromium.
        own_groups: u8,
    },
    /// Draw a linear gradient.
    LinearGradient {
        rect: Rect,
        direction: rustkit_css::GradientDirection,
        stops: Vec<rustkit_css::ColorStop>,
        repeating: bool,
        border_radius: BorderRadius,
    },
    /// Draw a radial gradient.
    RadialGradient {
        rect: Rect,
        shape: rustkit_css::RadialShape,
        size: rustkit_css::RadialSize,
        center: (f32, f32),
        stops: Vec<rustkit_css::ColorStop>,
        repeating: bool,
        border_radius: BorderRadius,
    },
    /// Draw a conic gradient.
    ConicGradient {
        rect: Rect,
        from_angle: f32,
        center: (f32, f32),
        stops: Vec<rustkit_css::ColorStop>,
        repeating: bool,
        border_radius: BorderRadius,
    },
    /// Draw a text input field.
    TextInput {
        rect: Rect,
        value: String,
        placeholder: String,
        font_size: f32,
        text_color: Color,
        placeholder_color: Color,
        background_color: Color,
        border_color: Color,
        border_width: f32,
        focused: bool,
        caret_position: Option<usize>,
        /// The control's computed font — the renderer used to paint every
        /// control in a hardcoded sans-serif 400.
        font_family: String,
        font_weight: u16,
        /// Resolved author padding `[top, right, bottom, left]` (px, zero for
        /// a bare UA control). `rect` is the border box; the text line is
        /// seated inside border + padding, as Chrome's inner editor is.
        padding: [f32; 4],
        /// Which control this is; see `TextControlKind`.
        kind: TextControlKind,
        /// The selected characters `[start, end)` of `value` when the
        /// control is focused with a non-collapsed selection: painted in
        /// [`SELECTION_COLOR`] behind the text (`forms::calculate_selection_rects`).
        selection: Option<(usize, usize)>,
        /// The value's letter-spacing, word-spacing and text-transform; the
        /// caret and selection indices stay in `value`'s characters.
        spacing: crate::forms::TextInputSpacing,
    },
    /// Draw a list box (`<select>` with `size > 1` or `multiple`): one row
    /// per option inside the frame, the selected rows highlighted, rows past
    /// the frame clipped.
    ListBox {
        rect: Rect,
        options: Vec<String>,
        /// Indices into `options` of the selected rows.
        selected: Vec<usize>,
        row_height: f32,
        font_size: f32,
        font_family: String,
        font_weight: u16,
        text_color: Color,
        background_color: Color,
        border_color: Color,
        border_width: f32,
    },
    /// Draw a button.
    Button {
        rect: Rect,
        label: String,
        font_size: f32,
        text_color: Color,
        background_color: Color,
        border_color: Color,
        border_width: f32,
        border_radius: f32,
        pressed: bool,
        focused: bool,
        /// See `TextInput::font_family` / `padding`.
        font_family: String,
        font_weight: u16,
        padding: [f32; 4],
    },
    /// Draw a focus ring around an element.
    FocusRing {
        rect: Rect,
        color: Color,
        width: f32,
        offset: f32,
    },
    /// Draw a text caret (cursor).
    Caret {
        x: f32,
        y: f32,
        height: f32,
        color: Color,
    },
    /// Push a clip rect (for overflow handling).
    PushClip(Rect),
    /// Push a clip rect whose corners are rounded.
    ///
    /// `overflow` other than `visible` clips descendants to the padding box,
    /// and when the box has a border radius that clip is round. Emitting
    /// `PushClip` here instead loses the corner notches: a child painting its
    /// own background fills the square corner the parent's radius cut away.
    PushClipRounded { rect: Rect, radius: BorderRadius },
    /// Push a clip to an outline (`clip-path: polygon()`, `path()`,
    /// `shape()`; C8b), closed by `PopClip` like every clip. `contours` are
    /// closed polygons in document space, flattened; a point is inside by
    /// the nonzero rule, or the even-odd rule when `even_odd`. `rect` is
    /// their bounding box: a painter that cannot clip to an outline clips
    /// to it, which never shows more than the outline's own box.
    PushClipPath {
        rect: Rect,
        contours: Vec<Vec<(f32, f32)>>,
        even_odd: bool,
    },
    /// Solid borders around a border box with rounded corners. `rect` is
    /// the border box, `widths`/`colors` are `[top, right, bottom, left]`,
    /// and `radius` is the outer (border-edge) radius. The inner (padding)
    /// edge curves with `radius − width` per axis (CSS Backgrounds 3 §5.2).
    /// The side strips alone painted a square frame around a rounded
    /// background.
    RoundedBorder {
        rect: Rect,
        widths: [f32; 4],
        colors: [Color; 4],
        radius: BorderRadius,
    },
    /// Pop clip rect.
    PopClip,
    /// Start stacking context.
    PushStackingContext { z_index: i32, rect: Rect },
    /// End stacking context.
    PopStackingContext,
    /// Push a 2D transform matrix.
    /// The matrix is [a, b, c, d, e, f] representing:
    /// | a c e |
    /// | b d f |
    /// | 0 0 1 |
    /// Origin is the point around which the transform is applied.
    PushTransform {
        matrix: [f32; 6],
        origin: (f32, f32),
    },
    /// Pop a transform matrix.
    PopTransform,
    /// Fade everything up to the matching `PopOpacity` by this factor (CSS
    /// Color 4 §4 `opacity`, strictly between 0 and 1: a box at 0 emits
    /// nothing and a box at 1 needs no scope). Scopes nest and multiply.
    ///
    /// The group is to be faded as one picture: a child over its parent's
    /// background does not show the background through it. A painter that
    /// cannot draw the scope into a layer of its own fades each command
    /// instead, which differs only where the group's paint overlaps itself.
    PushOpacity(f32),
    /// End the innermost opacity scope.
    PopOpacity,
    /// Paint everything up to the matching `PopFilter` as one group and lay
    /// it down through this 4x5 row-major colour matrix, applied to
    /// unpremultiplied colour and clamped: the colour-matrix functions of
    /// CSS `filter` (Filter Effects 1 §13), composed in order. Scopes nest.
    PushFilter([f32; 20]),
    /// End the innermost filter scope.
    PopFilter,

    /// Start of a `position: fixed` box whose containing block is the
    /// viewport. What follows, up to the matching `PopViewportFixed`, does
    /// not move when the page scrolls. The pair draws nothing and the list
    /// stays in document coordinates: whoever draws a scrolled page undoes
    /// the scroll for this run (`Renderer::set_scroll_offset`). Runs do
    /// not nest: a fixed box inside one is already held.
    PushViewportFixed,
    /// End of a `PushViewportFixed` run.
    PopViewportFixed,

    /// Start of a `position: sticky` box that sticks to the window. What
    /// follows, up to the matching `PopWindowSticky`, is drawn moved by what
    /// the rule gives at the page's scroll, which only whoever draws the list
    /// knows (`Renderer::set_scroll_offset`), so a window scroll does not
    /// build the list again. These nest.
    PushWindowSticky(rustkit_css::StickyRule),
    /// End of a `PushWindowSticky` run.
    PopWindowSticky,

    /// Draw text with a gradient fill (for background-clip: text effect).
    GradientText {
        text: String,
        x: f32,
        y: f32,
        font_size: f32,
        font_family: String,
        font_weight: u16,
        font_style: u8,
        gradient: rustkit_css::Gradient,
        rect: Rect,
        /// ADVANCE CONTRACT — same semantics as Text: layout's per-char
        /// advances and ascent; paint places, never re-measures.
        advances: Option<Vec<f32>>,
        ascent: Option<f32>,
        /// FACE CONTRACT — same record as `Text::faces`: the face each
        /// character was measured in, parallel to `advances`. Paint takes
        /// that face's glyph as a coverage mask and tints it with the
        /// gradient (a colour face's artwork by its alpha); it decides no
        /// face itself. `None` wherever `advances` is `None`.
        faces: Option<Vec<rustkit_text::GlyphFace>>,
    },

    // SVG-specific commands
    /// Fill a rectangle with solid color.
    FillRect { rect: Rect, color: Color },
    /// Stroke a rectangle.
    StrokeRect {
        rect: Rect,
        color: Color,
        width: f32,
    },
    /// Fill a circle.
    FillCircle {
        cx: f32,
        cy: f32,
        radius: f32,
        color: Color,
    },
    /// Stroke a circle.
    StrokeCircle {
        cx: f32,
        cy: f32,
        radius: f32,
        color: Color,
        width: f32,
    },
    /// Fill an ellipse.
    FillEllipse { rect: Rect, color: Color },
    /// Draw a line.
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: Color,
        width: f32,
    },
    /// Draw a polyline (connected line segments).
    Polyline {
        points: Vec<(f32, f32)>,
        color: Color,
        width: f32,
    },
    /// Fill a polygon.
    FillPolygon {
        points: Vec<(f32, f32)>,
        color: Color,
    },
    /// Consecutive same-colour convex quadrilaterals of a vector fill.
    /// Each uses the same two triangles as a four-point FillPolygon.
    FillQuads {
        quads: std::sync::Arc<[[(f32, f32); 4]]>,
        color: Color,
    },
    /// Fill a convex polygon whose colour varies linearly across it: one
    /// colour per point (`colors[i]` at `points[i]`), blended between them
    /// as the renderer's triangles interpolate, non-premultiplied. An SVG
    /// linear gradient between two neighbouring stops is exactly this, so a
    /// gradient fill is a few of these instead of one flat polygon per
    /// pixel (SVG-GRADIENT-SHADED).
    GradientPolygon {
        points: Vec<(f32, f32)>,
        colors: Vec<Color>,
    },
    /// Stroke a polygon.
    StrokePolygon {
        points: Vec<(f32, f32)>,
        color: Color,
        width: f32,
    },
}

/// Text decoration style for display commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDecorationStyleValue {
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

/// CSS object-fit values for images.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectFit {
    /// Fill the box, possibly distorting the image
    #[default]
    Fill,
    /// Scale to fit inside the box, preserving aspect ratio
    Contain,
    /// Scale to cover the box, preserving aspect ratio
    Cover,
    /// Don't scale the image
    None,
    /// Like contain but never scale up
    ScaleDown,
}

impl ObjectFit {
    /// Parse from CSS value
    pub fn from_css(value: &str) -> Self {
        match value.trim().to_lowercase().as_str() {
            "fill" => ObjectFit::Fill,
            "contain" => ObjectFit::Contain,
            "cover" => ObjectFit::Cover,
            "none" => ObjectFit::None,
            "scale-down" => ObjectFit::ScaleDown,
            _ => ObjectFit::default(),
        }
    }

    /// Calculate the image rectangle within a container
    pub fn compute_rect(
        &self,
        container: Rect,
        image_width: f32,
        image_height: f32,
        position: (f32, f32),
    ) -> ImageDrawRect {
        if image_width == 0.0 || image_height == 0.0 {
            return ImageDrawRect {
                dest: container,
                src: None,
            };
        }

        let image_aspect = image_width / image_height;
        let container_aspect = container.width / container.height;

        let (draw_width, draw_height) = match self {
            ObjectFit::Fill => (container.width, container.height),

            ObjectFit::Contain => {
                if image_aspect > container_aspect {
                    (container.width, container.width / image_aspect)
                } else {
                    (container.height * image_aspect, container.height)
                }
            }

            ObjectFit::Cover => {
                if image_aspect > container_aspect {
                    (container.height * image_aspect, container.height)
                } else {
                    (container.width, container.width / image_aspect)
                }
            }

            ObjectFit::None => (image_width, image_height),

            ObjectFit::ScaleDown => {
                if image_width <= container.width && image_height <= container.height {
                    (image_width, image_height)
                } else if image_aspect > container_aspect {
                    (container.width, container.width / image_aspect)
                } else {
                    (container.height * image_aspect, container.height)
                }
            }
        };

        let x = container.x + (container.width - draw_width) * position.0;
        let y = container.y + (container.height - draw_height) * position.1;

        ImageDrawRect {
            dest: Rect {
                x,
                y,
                width: draw_width,
                height: draw_height,
            },
            src: None,
        }
    }
}

impl ObjectFit {
    /// Where an image paints and which part of it shows (CSS Images 3
    /// §5.5 `object-fit`, §5.6 `object-position`): the fitted object box,
    /// clipped to the content box, as a screen rect plus the matching
    /// normalized texture coordinates `[u0, v0, u1, v1]`.
    ///
    /// `cover` and an oversized `none` overflow the box; replaced content
    /// is clipped to it, so the overflow becomes a UV crop rather than
    /// paint outside the element. `None` when nothing is visible.
    pub fn paint_quad(
        &self,
        container: Rect,
        image_width: f32,
        image_height: f32,
        position: (f32, f32),
        offset: (f32, f32),
    ) -> Option<(Rect, [f32; 4])> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        if !(positive(container.width)
            && positive(container.height)
            && positive(image_width)
            && positive(image_height))
        {
            return None;
        }

        let mut object = self
            .compute_rect(container, image_width, image_height, position)
            .dest;
        object.x += offset.0;
        object.y += offset.1;

        let x0 = object.x.max(container.x);
        let y0 = object.y.max(container.y);
        let x1 = (object.x + object.width).min(container.x + container.width);
        let y1 = (object.y + object.height).min(container.y + container.height);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }

        let uv = [
            (x0 - object.x) / object.width,
            (y0 - object.y) / object.height,
            (x1 - object.x) / object.width,
            (y1 - object.y) / object.height,
        ];
        Some((Rect::new(x0, y0, x1 - x0, y1 - y0), uv))
    }
}

/// Result of computing image draw rectangle
#[derive(Debug, Clone)]
pub struct ImageDrawRect {
    /// Destination rectangle
    pub dest: Rect,
    /// Source rectangle (for cropping, e.g., in cover mode)
    pub src: Option<Rect>,
}

/// CSS background-size values.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum BackgroundSize {
    /// Stretch to fill
    Cover,
    /// Scale to fit
    Contain,
    /// Explicit size
    Explicit {
        width: Option<f32>,
        height: Option<f32>,
    },
    /// Auto sizing
    #[default]
    Auto,
}

impl BackgroundSize {
    /// Parse from CSS value
    pub fn from_css(value: &str) -> Self {
        match value.trim().to_lowercase().as_str() {
            "cover" => BackgroundSize::Cover,
            "contain" => BackgroundSize::Contain,
            "auto" => BackgroundSize::Auto,
            _ => {
                // Try to parse explicit size
                let parts: Vec<&str> = value.split_whitespace().collect();
                let width = parts.first().and_then(|s| parse_length(s));
                let height = parts.get(1).and_then(|s| parse_length(s));
                BackgroundSize::Explicit { width, height }
            }
        }
    }

    /// Calculate the background image size
    pub fn compute_size(&self, container: Rect, image_width: f32, image_height: f32) -> (f32, f32) {
        if image_width == 0.0 || image_height == 0.0 {
            return (0.0, 0.0);
        }

        let image_aspect = image_width / image_height;
        let container_aspect = container.width / container.height;

        match self {
            BackgroundSize::Cover => {
                if image_aspect > container_aspect {
                    (container.height * image_aspect, container.height)
                } else {
                    (container.width, container.width / image_aspect)
                }
            }

            BackgroundSize::Contain => {
                if image_aspect > container_aspect {
                    (container.width, container.width / image_aspect)
                } else {
                    (container.height * image_aspect, container.height)
                }
            }

            BackgroundSize::Auto => (image_width, image_height),

            BackgroundSize::Explicit { width, height } => match (width, height) {
                (Some(w), Some(h)) => (*w, *h),
                (Some(w), None) => (*w, *w / image_aspect),
                (None, Some(h)) => (*h * image_aspect, *h),
                (None, None) => (image_width, image_height),
            },
        }
    }
}

/// CSS background-repeat values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackgroundRepeat {
    /// Repeat in both directions
    #[default]
    Repeat,
    /// Repeat horizontally only
    RepeatX,
    /// Repeat vertically only
    RepeatY,
    /// No repeat
    NoRepeat,
    /// Space evenly
    Space,
    /// Round to fill
    Round,
}

impl BackgroundRepeat {
    /// Parse from CSS value
    pub fn from_css(value: &str) -> Self {
        match value.trim().to_lowercase().as_str() {
            "repeat" => BackgroundRepeat::Repeat,
            "repeat-x" => BackgroundRepeat::RepeatX,
            "repeat-y" => BackgroundRepeat::RepeatY,
            "no-repeat" => BackgroundRepeat::NoRepeat,
            "space" => BackgroundRepeat::Space,
            "round" => BackgroundRepeat::Round,
            _ => BackgroundRepeat::default(),
        }
    }

    /// Check if repeating on x-axis
    pub fn repeats_x(&self) -> bool {
        matches!(
            self,
            BackgroundRepeat::Repeat
                | BackgroundRepeat::RepeatX
                | BackgroundRepeat::Space
                | BackgroundRepeat::Round
        )
    }

    /// Check if repeating on y-axis
    pub fn repeats_y(&self) -> bool {
        matches!(
            self,
            BackgroundRepeat::Repeat
                | BackgroundRepeat::RepeatY
                | BackgroundRepeat::Space
                | BackgroundRepeat::Round
        )
    }
}

/// A vector mask image's paint (an SVG mask spliced in as commands),
/// recoloured for `MaskedColor`: every colour becomes `color`, and the
/// command's own alpha stays as coverage, so what paints is `color` times
/// the mask's alpha (CSS Masking 1 §6.2, `mask-mode: alpha`). Commands
/// that carry no colour (clips, transforms, raster images) are left.
pub fn tint_mask_commands(commands: &mut [DisplayCommand], color: Color) {
    let tint = |c: &mut Color| *c = Color { a: color.a * c.a, ..color };
    let tint_stops = |stops: &mut Vec<rustkit_css::ColorStop>| {
        for stop in stops {
            tint(&mut stop.color);
        }
    };
    for cmd in commands {
        match cmd {
            DisplayCommand::SolidColor(c, _)
            | DisplayCommand::RoundedRect { color: c, .. }
            | DisplayCommand::Text { color: c, .. }
            | DisplayCommand::FillRect { color: c, .. }
            | DisplayCommand::StrokeRect { color: c, .. }
            | DisplayCommand::FillCircle { color: c, .. }
            | DisplayCommand::StrokeCircle { color: c, .. }
            | DisplayCommand::FillEllipse { color: c, .. }
            | DisplayCommand::Line { color: c, .. }
            | DisplayCommand::Polyline { color: c, .. }
            | DisplayCommand::FillPolygon { color: c, .. }
            | DisplayCommand::FillQuads { color: c, .. }
            | DisplayCommand::StrokePolygon { color: c, .. }
            | DisplayCommand::MaskedColor { color: c, .. } => tint(c),
            DisplayCommand::LinearGradient { stops, .. }
            | DisplayCommand::RadialGradient { stops, .. }
            | DisplayCommand::ConicGradient { stops, .. } => tint_stops(stops),
            DisplayCommand::GradientPolygon { colors, .. } => {
                for c in colors {
                    tint(c);
                }
            }
            _ => {}
        }
    }
}

/// What of `command` is inside `clip` (both in document space), appended
/// to `out`.
///
/// The renderer clips quads against its clip stack, not polygons, circles
/// or strokes, so the `PushClip` around a vector background held nothing
/// in: a box showing one icon of a sprite sheet painted the whole sheet,
/// and carried every command of it into every frame (wikipedia.org's
/// portal: 21 boxes, 1.67 million commands). A command wholly inside is
/// kept as it is and one wholly outside is dropped. One across the edge
/// becomes the polygons the renderer would draw for it (a quad per stroke
/// segment, 48 sides to a circle), each cut at the edge.
pub fn clip_vector_command(
    command: DisplayCommand,
    clip: Rect,
    out: &mut Vec<DisplayCommand>,
) {
    use DisplayCommand as C;
    const SIDES: usize = 48;

    let (left, top, right, bottom) = (clip.x, clip.y, clip.x + clip.width, clip.y + clip.height);
    let misses = |b: (f32, f32, f32, f32)| b.2 <= left || b.0 >= right || b.3 <= top || b.1 >= bottom;
    let within = |b: (f32, f32, f32, f32)| b.0 >= left && b.2 <= right && b.1 >= top && b.3 <= bottom;
    let bounds = |points: &[(f32, f32)], half: f32| {
        points.iter().fold(
            (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY),
            |(x0, y0, x1, y1), &(x, y)| (x0.min(x - half), y0.min(y - half), x1.max(x + half), y1.max(y + half)),
        )
    };
    let around = |cx: f32, cy: f32, rx: f32, ry: f32| -> Vec<(f32, f32)> {
        (0..SIDES)
            .map(|i| {
                let angle = i as f32 / SIDES as f32 * std::f32::consts::TAU;
                (cx + rx * angle.cos(), cy + ry * angle.sin())
            })
            .collect()
    };
    // A filled polygon, cut.
    let fill = |points: Vec<(f32, f32)>, color, out: &mut Vec<C>| {
        let b = bounds(&points, 0.0);
        if points.is_empty() || misses(b) {
            return;
        }
        let points = if within(b) { points } else { clip_polygon(points, clip) };
        if points.len() >= 3 {
            out.push(C::FillPolygon { points, color });
        }
    };
    // The segments of a stroke, each as the quad the renderer draws for it.
    let stroke = |points: &[(f32, f32)], color, width: f32, out: &mut Vec<C>| {
        for pair in points.windows(2) {
            let ((x1, y1), (x2, y2)) = (pair[0], pair[1]);
            let (dx, dy) = (x2 - x1, y2 - y1);
            let length = (dx * dx + dy * dy).sqrt();
            if length > 0.0 {
                let (nx, ny) = (-dy / length * width * 0.5, dx / length * width * 0.5);
                let quad = vec![(x1 + nx, y1 + ny), (x2 + nx, y2 + ny), (x2 - nx, y2 - ny), (x1 - nx, y1 - ny)];
                fill(quad, color, out);
            }
        }
    };
    // Whole, gone, or neither.
    let place = |b: (f32, f32, f32, f32)| if misses(b) { None } else { Some(within(b)) };

    match command {
        C::FillPolygon { points, color } => fill(points, color, out),
        C::FillQuads { quads, color } => {
            for quad in quads.iter() {
                fill(quad.to_vec(), color, out);
            }
        }
        C::GradientPolygon { points, colors } => {
            let b = bounds(&points, 0.0);
            if points.len() < 3 || points.len() != colors.len() || misses(b) {
                return;
            }
            let (points, colors) = if within(b) { (points, colors) } else { clip_gradient_polygon(points, colors, clip) };
            if points.len() >= 3 {
                out.push(C::GradientPolygon { points, colors });
            }
        }
        C::FillRect { rect, color } => {
            let (x0, y0) = (rect.x.max(left), rect.y.max(top));
            let (x1, y1) = ((rect.x + rect.width).min(right), (rect.y + rect.height).min(bottom));
            if x1 > x0 && y1 > y0 {
                out.push(C::FillRect {
                    rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
                    color,
                });
            }
        }
        C::FillCircle { cx, cy, radius, color } => {
            match place((cx - radius, cy - radius, cx + radius, cy + radius)) {
                Some(true) => out.push(command),
                Some(false) => fill(around(cx, cy, radius, radius), color, out),
                None => {}
            }
        }
        C::FillEllipse { rect, color } => {
            match place((rect.x, rect.y, rect.x + rect.width, rect.y + rect.height)) {
                Some(true) => out.push(command),
                Some(false) => {
                    let (rx, ry) = (rect.width * 0.5, rect.height * 0.5);
                    fill(around(rect.x + rx, rect.y + ry, rx, ry), color, out);
                }
                None => {}
            }
        }
        C::StrokeCircle { cx, cy, radius, color, width } => {
            let outer = radius + width * 0.5;
            match place((cx - outer, cy - outer, cx + outer, cy + outer)) {
                Some(true) => out.push(command),
                Some(false) => {
                    // The annulus r ± w/2, a quad per side.
                    let inner = (radius - width * 0.5).max(0.0);
                    let (ring_out, ring_in) = (around(cx, cy, outer, outer), around(cx, cy, inner, inner));
                    for i in 0..SIDES {
                        let j = (i + 1) % SIDES;
                        fill(vec![ring_out[i], ring_out[j], ring_in[j], ring_in[i]], color, out);
                    }
                }
                None => {}
            }
        }
        C::Line { x1, y1, x2, y2, color, width } => match place(bounds(&[(x1, y1), (x2, y2)], width * 0.5)) {
            Some(true) => out.push(command),
            Some(false) => stroke(&[(x1, y1), (x2, y2)], color, width, out),
            None => {}
        },
        C::Polyline { ref points, color, width } => match place(bounds(points, width * 0.5)) {
            Some(true) => out.push(command),
            Some(false) => stroke(points, color, width, out),
            None => {}
        },
        C::StrokePolygon { ref points, color, width } => match place(bounds(points, width * 0.5)) {
            Some(true) => out.push(command),
            Some(false) => {
                let mut closed = points.clone();
                closed.extend(points.first().copied());
                stroke(&closed, color, width, out);
            }
            None => {}
        },
        // Kept whole when any of it may be inside.
        C::StrokeRect { rect, width, .. } => {
            let half = width * 0.5;
            if !misses((rect.x - half, rect.y - half, rect.x + rect.width + half, rect.y + rect.height + half)) {
                out.push(command);
            }
        }
        other => out.push(other),
    }
}

/// The part of the polygon `points` inside `clip` (Sutherland-Hodgman, one
/// pass per edge of the rectangle). A convex polygon stays convex.
pub fn clip_polygon(points: Vec<(f32, f32)>, clip: Rect) -> Vec<(f32, f32)> {
    let edges = [
        (true, clip.x, true),
        (true, clip.x + clip.width, false),
        (false, clip.y, true),
        (false, clip.y + clip.height, false),
    ];
    let mut output = points;
    for (vertical, bound, keep_from) in edges {
        let input = std::mem::take(&mut output);
        let Some(&last) = input.last() else {
            break;
        };
        let along = |p: (f32, f32)| if vertical { p.0 } else { p.1 };
        let inside = |p: (f32, f32)| if keep_from { along(p) >= bound } else { along(p) <= bound };
        let mut previous = last;
        for &current in &input {
            if inside(current) != inside(previous) {
                let t = (bound - along(previous)) / (along(current) - along(previous));
                let x = previous.0 + (current.0 - previous.0) * t;
                let y = previous.1 + (current.1 - previous.1) * t;
                output.push(if vertical { (bound, y) } else { (x, bound) });
            }
            if inside(current) {
                output.push(current);
            }
            previous = current;
        }
    }
    output
}

/// The part of the convex polygon `points` inside `clip`, as
/// [`clip_polygon`] cuts it, with a colour carried on each point.
pub fn clip_gradient_polygon(
    points: Vec<(f32, f32)>,
    colors: Vec<Color>,
    clip: Rect,
) -> (Vec<(f32, f32)>, Vec<Color>) {
    // `clip_polygon` with a colour carried on each point: a point made on a
    // clip edge takes the colour that far along its side, which is the
    // polygon's own (its colour is linear across it).
    let lerp = |a: Color, b: Color, t: f32| {
        let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
        Color::new(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b), a.a + (b.a - a.a) * t)
    };
    let edges = [
        (true, clip.x, true),
        (true, clip.x + clip.width, false),
        (false, clip.y, true),
        (false, clip.y + clip.height, false),
    ];
    let mut output: Vec<((f32, f32), Color)> = points.into_iter().zip(colors).collect();
    for (vertical, bound, keep_from) in edges {
        let input = std::mem::take(&mut output);
        let Some(&last) = input.last() else {
            break;
        };
        let along = |p: (f32, f32)| if vertical { p.0 } else { p.1 };
        let inside = |p: (f32, f32)| if keep_from { along(p) >= bound } else { along(p) <= bound };
        let mut previous = last;
        for &current in &input {
            if inside(current.0) != inside(previous.0) {
                let t = (bound - along(previous.0)) / (along(current.0) - along(previous.0));
                let x = previous.0 .0 + (current.0 .0 - previous.0 .0) * t;
                let y = previous.0 .1 + (current.0 .1 - previous.0 .1) * t;
                output.push((if vertical { (bound, y) } else { (x, bound) }, lerp(previous.1, current.1, t)));
            }
            if inside(current.0) {
                output.push(current);
            }
            previous = current;
        }
    }
    output.into_iter().unzip()
}

/// Where each copy of a background image goes: the tiles intersecting
/// `container` for an image of `image_width` x `image_height`, sized by
/// `size`, placed by `position` (0-1 per axis) plus `offset` px and laid
/// out by `repeat`.
/// Tiles are unclipped; the painter clips them to `container`.
///
/// Moved out of the renderer so the raster lane and the engine's SVG
/// splice (a vector background is painted as commands, not a texture)
/// place the same tiles.
pub fn background_tiles(
    container: Rect,
    size: &BackgroundSize,
    position: (f32, f32),
    offset: (f32, f32),
    repeat: BackgroundRepeat,
    image_width: f32,
    image_height: f32,
) -> Vec<Rect> {
    let mut tiles = Vec::new();
    if image_width == 0.0 || image_height == 0.0 {
        return tiles;
    }

    let (bg_width, bg_height) = size.compute_size(container, image_width, image_height);
    if bg_width == 0.0 || bg_height == 0.0 {
        return tiles;
    }

    let mut start_x = container.x + (container.width - bg_width) * position.0 + offset.0;
    let mut start_y = container.y + (container.height - bg_height) * position.1 + offset.1;

    // Adjust size and spacing for space/round modes
    let mut adjusted_bg_width = bg_width;
    let mut adjusted_bg_height = bg_height;
    let mut spacing_x = 0.0_f32;
    let mut spacing_y = 0.0_f32;

    match repeat {
        BackgroundRepeat::Space => {
            // Calculate how many full images fit
            let fit_count_x = (container.width / bg_width).floor().max(1.0);
            let fit_count_y = (container.height / bg_height).floor().max(1.0);

            // Calculate spacing to evenly distribute
            if fit_count_x > 1.0 {
                let total_image_width = fit_count_x * bg_width;
                let remaining_space_x = container.width - total_image_width;
                spacing_x = remaining_space_x / (fit_count_x - 1.0);
            }

            if fit_count_y > 1.0 {
                let total_image_height = fit_count_y * bg_height;
                let remaining_space_y = container.height - total_image_height;
                spacing_y = remaining_space_y / (fit_count_y - 1.0);
            }

            // Start at container edge for space mode
            start_x = container.x;
            start_y = container.y;
        }
        BackgroundRepeat::Round => {
            // Calculate integer repetitions by rounding
            let repetitions_x = (container.width / bg_width).round().max(1.0);
            let repetitions_y = (container.height / bg_height).round().max(1.0);

            // Scale image to fit exactly
            adjusted_bg_width = container.width / repetitions_x;
            adjusted_bg_height = container.height / repetitions_y;

            // Start at container edge for round mode
            start_x = container.x;
            start_y = container.y;
        }
        _ => {}
    }

    // Determine tiling based on repeat
    let (tile_x, tile_y) = match repeat {
        BackgroundRepeat::Repeat => (true, true),
        BackgroundRepeat::RepeatX => (true, false),
        BackgroundRepeat::RepeatY => (false, true),
        BackgroundRepeat::NoRepeat => (false, false),
        BackgroundRepeat::Space => (true, true),
        BackgroundRepeat::Round => (true, true),
    };

    if !tile_x && !tile_y {
        // Single image - drawn at the calculated position
        tiles.push(Rect {
            x: start_x,
            y: start_y,
            width: adjusted_bg_width,
            height: adjusted_bg_height,
        });
        return tiles;
    }

    let x_start = if tile_x && repeat != BackgroundRepeat::Space && repeat != BackgroundRepeat::Round {
        // Find the leftmost position that's visible (for repeat mode)
        let tiles_left = ((start_x - container.x) / adjusted_bg_width).ceil() as i32;
        start_x - (tiles_left as f32 * adjusted_bg_width)
    } else {
        start_x
    };

    let y_start = if tile_y && repeat != BackgroundRepeat::Space && repeat != BackgroundRepeat::Round {
        let tiles_up = ((start_y - container.y) / adjusted_bg_height).ceil() as i32;
        start_y - (tiles_up as f32 * adjusted_bg_height)
    } else {
        start_y
    };

    let mut y = y_start;
    while y < container.y + container.height {
        let mut x = x_start;
        while x < container.x + container.width {
            let tile_rect = Rect {
                x,
                y,
                width: adjusted_bg_width,
                height: adjusted_bg_height,
            };

            // Only tiles visible within the container
            if tile_rect.x + tile_rect.width > container.x
                && tile_rect.y + tile_rect.height > container.y
                && tile_rect.x < container.x + container.width
                && tile_rect.y < container.y + container.height
            {
                tiles.push(tile_rect);
            }

            if tile_x {
                x += adjusted_bg_width + spacing_x;
            } else {
                break;
            }
        }

        if tile_y {
            y += adjusted_bg_height + spacing_y;
        } else {
            break;
        }
    }
    tiles
}

/// Parse a CSS length value to pixels
fn parse_length(value: &str) -> Option<f32> {
    // Delegates to rustkit-css (duplication audit P0: this was a third,
    // px-only parse_length). Only px-resolvable values map to f32 here —
    // percent/em stay None exactly as before, but units and unitless zero
    // now parse consistently with the rest of the engine.
    match rustkit_css::parse_length(value)? {
        rustkit_css::Length::Px(v) => Some(v),
        rustkit_css::Length::Zero => Some(0.0),
        _ => None,
    }
}

/// How far a `clip-path: path()` / `shape()` curve may stray from the true
/// one when flattened, in CSS px (as `rustkit-svg` flattens `<path>`).
const CLIP_FLATTEN_TOLERANCE_PX: f32 = 0.1;

/// What a `clip-path` clips a box to, in document space.
#[derive(Debug, Clone)]
pub(crate) enum ShapeClip {
    /// A rectangle, its corners rounded when the radius is not zero.
    Rounded(Rect, BorderRadius),
    /// Closed polygons (`polygon()`, flattened `path()` / `shape()`) and
    /// their fill rule; `bounds` is their bounding box.
    Path {
        bounds: Rect,
        contours: Vec<Vec<(f32, f32)>>,
        even_odd: bool,
    },
}

impl ShapeClip {
    /// An outline clip; contours with no area (a valid `path('M 0 0 L 100
    /// 100')` or `path('M 10 10')`) clip everything, as in Chrome 148. An
    /// unparsable path never gets here: it is no clip (`path_data::is_valid`).
    fn outline(contours: Vec<Vec<(f32, f32)>>, even_odd: bool) -> ShapeClip {
        let contours: Vec<Vec<(f32, f32)>> = contours.into_iter().filter(|c| c.len() >= 3).collect();
        let (mut x0, mut y0) = (f32::INFINITY, f32::INFINITY);
        let (mut x1, mut y1) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for &(x, y) in contours.iter().flatten() {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        if !(x0 < x1 && y0 < y1) {
            return ShapeClip::Rounded(Rect::new(0.0, 0.0, 0.0, 0.0), BorderRadius::default());
        }
        let bounds = Rect::new(x0, y0, x1 - x0, y1 - y0);
        // A single axis-aligned rectangle is a plain rect clip.
        if let [only] = contours.as_slice() {
            let mut ring: Vec<(f32, f32)> = only.clone();
            if ring.len() == 5 && ring[0] == ring[4] {
                ring.pop();
            }
            let axis_aligned = ring.len() == 4
                && (0..4).all(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % 4]);
                    a.0 == b.0 || a.1 == b.1
                })
                && ring.iter().all(|&(x, y)| (x == x0 || x == x1) && (y == y0 || y == y1));
            if axis_aligned {
                return ShapeClip::Rounded(bounds, BorderRadius::default());
            }
        }
        ShapeClip::Path { bounds, contours, even_odd }
    }

    /// Whether the clip keeps the point (a hit test inside it).
    pub(crate) fn contains(&self, x: f32, y: f32) -> bool {
        match self {
            ShapeClip::Rounded(rect, radius) => rounded_rect_contains(*rect, radius, x, y),
            ShapeClip::Path { bounds, contours, even_odd } => {
                bounds.contains(x, y) && path_contains(contours, *even_odd, x, y)
            }
        }
    }
}

/// Whether `(x, y)` is inside `rect` with its corners rounded by `radius`.
fn rounded_rect_contains(rect: Rect, radius: &BorderRadius, x: f32, y: f32) -> bool {
    if !(x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height) {
        return false;
    }
    let (r, b) = (rect.x + rect.width, rect.y + rect.height);
    let corners = [
        (radius.top_left, rect.x + radius.top_left.h, rect.y + radius.top_left.v),
        (radius.top_right, r - radius.top_right.h, rect.y + radius.top_right.v),
        (radius.bottom_right, r - radius.bottom_right.h, b - radius.bottom_right.v),
        (radius.bottom_left, rect.x + radius.bottom_left.h, b - radius.bottom_left.v),
    ];
    for (i, (c, cx, cy)) in corners.into_iter().enumerate() {
        if c.h <= 0.0 || c.v <= 0.0 {
            continue;
        }
        let in_corner = match i {
            0 => x < cx && y < cy,
            1 => x > cx && y < cy,
            2 => x > cx && y > cy,
            _ => x < cx && y > cy,
        };
        if in_corner {
            let (dx, dy) = ((x - cx) / c.h, (y - cy) / c.v);
            return dx * dx + dy * dy <= 1.0;
        }
    }
    true
}

/// Whether `(x, y)` is inside the closed `contours` by the nonzero rule, or
/// the even-odd rule when `even_odd`.
pub fn path_contains(contours: &[Vec<(f32, f32)>], even_odd: bool, x: f32, y: f32) -> bool {
    let mut winding = 0i32;
    let mut crossings = 0u32;
    for contour in contours {
        let n = contour.len();
        for i in 0..n {
            let (a, b) = (contour[i], contour[(i + 1) % n]);
            if (a.1 <= y) != (b.1 <= y) {
                let t = (y - a.1) / (b.1 - a.1);
                if a.0 + t * (b.0 - a.0) > x {
                    crossings += 1;
                    winding += if b.1 > a.1 { 1 } else { -1 };
                }
            }
        }
    }
    if even_odd {
        crossings % 2 == 1
    } else {
        winding != 0
    }
}

/// A basic shape's optional leading `<fill-rule>,`: whether it is
/// `evenodd`, and the rest.
fn fill_rule_prefix(args: &str) -> (bool, &str) {
    for (keyword, even_odd) in [("nonzero", false), ("evenodd", true)] {
        if args.get(..7).is_some_and(|head| head.eq_ignore_ascii_case(keyword)) {
            let rest = args[7..].trim_start();
            return (even_odd, rest.strip_prefix(',').unwrap_or(rest).trim());
        }
    }
    (false, args)
}

/// `shape()` (css-shapes-1 §3.1.3) commands after the optional fill rule,
/// lowercased, as SVG path commands in px from the reference box's corner.
/// `px` resolves a length or percentage against a basis; `w`/`h` are the
/// reference box's size. `None` when any command does not read.
fn shape_commands(
    list: &str,
    px: &dyn Fn(&str, f32) -> Option<f32>,
    w: f32,
    h: f32,
) -> Option<Vec<path_data::PathCommand>> {
    use path_data::PathCommand as P;
    let x_of = |t: &str| match t {
        "left" => Some(0.0),
        "center" => Some(w / 2.0),
        "right" => Some(w),
        t => px(t, w),
    };
    let y_of = |t: &str| match t {
        "top" => Some(0.0),
        "center" => Some(h / 2.0),
        "bottom" => Some(h),
        t => px(t, h),
    };
    let pair = |t: &[&str]| -> Option<(f32, f32)> {
        match t {
            [x, y] => Some((x_of(x)?, y_of(y)?)),
            _ => None,
        }
    };
    let mut items = list.split(',').map(str::trim);
    let from: Vec<&str> = items.next()?.split_whitespace().collect();
    let (x, y) = match from.as_slice() {
        ["from", rest @ ..] => pair(rest)?,
        _ => return None,
    };
    let mut out = vec![P::MoveTo(x, y)];
    for item in items {
        let t: Vec<&str> = item.split_whitespace().collect();
        let by = t.get(1) == Some(&"by");
        if t.len() > 1 && !by && t[1] != "to" {
            return None;
        }
        let cmd = match t.as_slice() {
            ["close"] => P::Close,
            ["move", _, x, y] => {
                let (x, y) = pair(&[x, y])?;
                if by { P::MoveToRel(x, y) } else { P::MoveTo(x, y) }
            }
            ["line", _, x, y] => {
                let (x, y) = pair(&[x, y])?;
                if by { P::LineToRel(x, y) } else { P::LineTo(x, y) }
            }
            ["hline", _, x] => {
                let x = x_of(x)?;
                if by { P::HorizontalToRel(x) } else { P::HorizontalTo(x) }
            }
            ["vline", _, y] => {
                let y = y_of(y)?;
                if by { P::VerticalToRel(y) } else { P::VerticalTo(y) }
            }
            ["curve", _, x, y, "with", c @ ..] => {
                let (x, y) = pair(&[x, y])?;
                match c {
                    [c1x, c1y] => {
                        let (a, b) = pair(&[c1x, c1y])?;
                        if by { P::QuadToRel(a, b, x, y) } else { P::QuadTo(a, b, x, y) }
                    }
                    [c1x, c1y, "/", c2x, c2y] => {
                        let (a, b) = pair(&[c1x, c1y])?;
                        let (c, d) = pair(&[c2x, c2y])?;
                        if by { P::CubicToRel(a, b, c, d, x, y) } else { P::CubicTo(a, b, c, d, x, y) }
                    }
                    _ => return None,
                }
            }
            ["smooth", _, x, y] => {
                let (x, y) = pair(&[x, y])?;
                if by { P::SmoothQuadToRel(x, y) } else { P::SmoothQuadTo(x, y) }
            }
            ["smooth", _, x, y, "with", c2x, c2y] => {
                let (x, y) = pair(&[x, y])?;
                let (c, d) = pair(&[c2x, c2y])?;
                if by { P::SmoothCubicToRel(c, d, x, y) } else { P::SmoothCubicTo(c, d, x, y) }
            }
            ["arc", _, x, y, "of", rest @ ..] => {
                let (x, y) = pair(&[x, y])?;
                let mut radii = Vec::new();
                let mut i = 0;
                while i < rest.len() && radii.len() < 2 {
                    if matches!(rest[i], "cw" | "ccw" | "large" | "small" | "rotate") {
                        break;
                    }
                    radii.push(rest[i]);
                    i += 1;
                }
                let (rx, ry) = match radii.as_slice() {
                    [r] => (px(r, w)?, px(r, h)?),
                    [a, b] => (px(a, w)?, px(b, h)?),
                    _ => return None,
                };
                let (mut sweep, mut large, mut angle) = (false, false, 0.0);
                while i < rest.len() {
                    match rest[i] {
                        "cw" => sweep = true,
                        "ccw" => sweep = false,
                        "large" => large = true,
                        "small" => large = false,
                        "rotate" => {
                            i += 1;
                            let a = rest.get(i)?;
                            angle = if let Some(v) = a.strip_suffix("deg") {
                                v.parse().ok()?
                            } else if let Some(v) = a.strip_suffix("grad") {
                                v.parse::<f32>().ok()? * 0.9
                            } else if let Some(v) = a.strip_suffix("rad") {
                                v.parse::<f32>().ok()?.to_degrees()
                            } else if let Some(v) = a.strip_suffix("turn") {
                                v.parse::<f32>().ok()? * 360.0
                            } else if *a == "0" {
                                0.0
                            } else {
                                return None;
                            };
                        }
                        _ => return None,
                    }
                    i += 1;
                }
                if by {
                    P::ArcToRel(rx, ry, angle, large, sweep, x, y)
                } else {
                    P::ArcTo(rx, ry, angle, large, sweep, x, y)
                }
            }
            _ => return None,
        };
        out.push(cmd);
    }
    Some(out)
}

/// One box's outline, built and waiting to be painted.
///
/// Chromium paints the outlines of the normal-flow boxes of a paint layer
/// after all their content (a later block's background goes under an earlier
/// block's outline), children before parents and siblings in order, and
/// before the layer's positioned children. A box that paints as one unit
/// (positioned, floated, inline-block, a flex or grid item, or an effect's
/// group) is that layer for what is inside it. The clips the box was under
/// have closed by then, so they ride along to be opened again.
#[derive(Debug, Clone)]
struct PendingOutline {
    clips: Vec<(Rect, BorderRadius, (f32, f32))>,
    commands: Vec<DisplayCommand>,
}

/// The layout generation a display list keeps paint orders under (`DisplayList::stack_gen`). Printed as
/// `_`: two lists of the same commands print the same whichever layout generation built them.
#[derive(Clone, Copy)]
struct ListGen(u64);

impl std::fmt::Debug for ListGen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

/// A display list of paint commands.
#[derive(Debug, Clone)]
pub struct DisplayList {
    retained_text: retained_text::RetainedText,
    backgrounds: retained_text::BackgroundSlots,
    /// In document coordinates, for a page that is not scrolled. Whatever
    /// draws a scrolled page draws this same list with the renderer's
    /// scroll offset set (`Renderer::set_scroll_offset`), which moves the
    /// list and holds the `PushViewportFixed` runs still; a point is
    /// tested with `LayoutBox::hit_test_scrolled`.
    pub commands: PaintCommands,
    panels: Vec<panel::Slot>,
    /// Root element font size for rem unit calculations
    root_font_size: f32,
    /// Tree depth of the box being rendered (root = 0). The root's overflow
    /// propagates to the viewport, so the root box itself never clips.
    depth: u32,
    /// Whether the ROOT box's overflow is `visible`. When it is, `body`'s
    /// overflow propagates to the viewport instead (CSS 2.1 §11.1.1 /
    /// css-overflow-3 §3.3) and body does not clip either.
    root_overflow_visible: bool,
    /// Overflow clips pushed by NON-positioned boxes since the nearest
    /// positioned ancestor, outermost first. `overflow` only clips descendants
    /// whose containing block is the clipping box or lies inside it; an
    /// absolutely positioned box whose containing block is ABOVE a static
    /// clipper is not clipped by it (css-overflow-3 §3.1 — the classic
    /// dropdown escaping an `overflow: hidden` wrapper). Such a box pops
    /// exactly these clips before painting and re-pushes them after. The
    /// third field is the box's element scroll, a translate pushed just inside
    /// the clip: the same box's scroll is escaped with its clip.
    escapable_clips: Vec<(Rect, BorderRadius, (f32, f32))>,
    /// Outlines of boxes in normal flow, waiting for the outline phase of
    /// the box that paints them (see [`PendingOutline`]).
    pending_outlines: Vec<PendingOutline>,
    /// Whether the box about to be painted is a flex or grid item.
    painting_item: bool,
    /// The sum of the element scroll translates open at the box being
    /// painted. A fixed box takes it back: no element scroll moves it.
    open_element_scroll: (f32, f32),
    /// Whether the box being painted is inside a `PushViewportFixed` run.
    in_viewport_fixed: bool,
    /// `(lifts, reached)` for the next box `render_stacking_context` paints (`LayoutBox::stack_entries`);
    /// a root starts as a stacking context.
    next_stacking: (bool, bool),
    /// The next box `render_stacking_context` paints was lifted past the box that holds it
    /// (`StackEntry::held_on_path`): an absolute one keeps the clips above instead of escaping them.
    next_keeps_clips: bool,
    /// The generation of the layout root this list is built from (`LayoutBox::stack_gen`): each box's
    /// paint order is kept for the hit test under it. 0: not kept.
    stack_gen: ListGen,
    /// How many ancestors of the box being painted have a `transform` or
    /// otherwise hold fixed boxes (`LayoutBox::holds_fixed_boxes`). Such a
    /// box is the containing block of the fixed boxes inside it
    /// (css-transforms-1 §3), so those move with it and with the page.
    transformed_ancestors: u32,
    /// `text-overflow: ellipsis` scope of the nearest block container being
    /// painted (css-overflow-3 §5.1). Inline boxes, anonymous blocks and
    /// text runs paint inside it; a nested block container replaces it with
    /// its own (or none) for the duration of its subtree.
    ellipsis: Option<EllipsisScope>,
    /// The document selection to paint, by DOM text node: the selected
    /// characters `[start, end)` of each node's white-space-collapsed text
    /// (see [`TextSource`]). Empty when nothing is selected.
    text_selection: HashMap<usize, (usize, usize)>,
    /// The caret of a focused contenteditable host: a DOM text node and a
    /// collapsed character offset in it, painted as a `Caret` in the run
    /// that has that character.
    text_caret: Option<(usize, usize)>,
}

/// One block container's `text-overflow: ellipsis` state while its subtree
/// paints.
#[derive(Debug, Clone)]
struct EllipsisScope {
    /// End edge of the block's CONTENT box — the line box edge the
    /// ellipsis sits against. (The clip is at the padding edge; the
    /// ellipsis is not: css-overflow-3 §5.1 places it "at the end of the
    /// line box".)
    limit_x: f32,
    /// Line boxes (keyed by top) that already carry an ellipsis. Runs paint
    /// in inline order, so every run reaching a cut line AFTER the cut is
    /// past the ellipsis and does not paint — judged by order, not by x:
    /// a nowrap run's laid-out width is clamped to its container, so the
    /// sibling after an overflowing `<span>` is placed at the clamped end,
    /// short of where its content really is (repro: `Inline <b>bold run
    /// that overflows</b> the box` painted " th…" over the span's
    /// ellipsis when x decided).
    lines: Vec<f32>,
}

/// What `text-overflow` does to one painted run.
#[derive(Debug, Clone, PartialEq)]
enum TextOverflowCut {
    /// Fits (or cannot be measured): paint as laid out.
    Keep,
    /// Starts at or past an ellipsis already painted on this line.
    Hide,
    /// Cut so that `…` fits inside the block's content edge.
    Cut {
        text: String,
        advances: Vec<f32>,
        width: f32,
    },
}

impl EllipsisScope {
    /// css-overflow-3 §5.1 for one run painted at (`x`, line top
    /// `line_top`) with per-char `advances`: a run ending past the block's
    /// content edge is cut so that `…` (advance `ellipsis_advance`) fits;
    /// if not even the ellipsis fits, the ellipsis alone is painted (the
    /// clip cuts it — the spec says clip the ellipsis, not skip it). A run
    /// that fits is kept; a run reaching a line that already carries an
    /// ellipsis is hidden.
    fn cut(
        &mut self,
        text: &str,
        x: f32,
        line_top: f32,
        advances: &[f32],
        ellipsis_advance: f32,
    ) -> TextOverflowCut {
        const EPS: f32 = 0.01;
        if self.lines.iter().any(|&top| (top - line_top).abs() < 0.5) {
            return TextOverflowCut::Hide;
        }
        let total: f32 = advances.iter().sum();
        if x + total <= self.limit_x + EPS {
            return TextOverflowCut::Keep;
        }
        let available = self.limit_x - x - ellipsis_advance;
        let mut kept = 0usize;
        let mut kept_width = 0.0f32;
        for &adv in advances {
            if kept_width + adv > available + EPS {
                break;
            }
            kept_width += adv;
            kept += 1;
        }
        let mut cut: String = text.chars().take(kept).collect();
        cut.push('\u{2026}');
        let mut cut_advances: Vec<f32> = advances[..kept].to_vec();
        cut_advances.push(ellipsis_advance);
        self.lines.push(line_top);
        TextOverflowCut::Cut {
            text: cut,
            advances: cut_advances,
            width: kept_width + ellipsis_advance,
        }
    }
}

impl Default for DisplayList {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayList {
    /// Create an empty display list.
    pub fn new() -> Self {
        Self {
            retained_text: Default::default(),
            backgrounds: Default::default(),
            commands: PaintCommands::default(),
            panels: Vec::new(),
            root_font_size: 16.0,
            depth: 0,
            root_overflow_visible: true,
            escapable_clips: Vec::new(),
            pending_outlines: Vec::new(),
            painting_item: false,
            open_element_scroll: (0.0, 0.0),
            in_viewport_fixed: false,
            next_stacking: (true, false),
            next_keeps_clips: false,
            stack_gen: ListGen(0),
            transformed_ancestors: 0,
            ellipsis: None,
            text_selection: HashMap::new(),
            text_caret: None,
        }
    }

    fn for_root(root: &LayoutBox) -> Self {
        // ROOT-REM: `rem` is the root element's computed font-size. The layout root is the
        // anonymous viewport box, not <html>; the engine publishes <html>'s size.
        let root_font_size = rustkit_css::root_font_px();
        DisplayList {
            retained_text: Default::default(),
            backgrounds: Default::default(),
            commands: PaintCommands::default(),
            panels: Vec::new(),
            root_font_size,
            depth: 0,
            root_overflow_visible: root.style.overflow_x == rustkit_css::Overflow::Visible
                && root.style.overflow_y == rustkit_css::Overflow::Visible,
            escapable_clips: Vec::new(),
            pending_outlines: Vec::new(),
            painting_item: false,
            open_element_scroll: (0.0, 0.0),
            in_viewport_fixed: false,
            next_stacking: (true, false),
            next_keeps_clips: false,
            stack_gen: ListGen(root.tree_gen()),
            transformed_ancestors: 0,
            ellipsis: None,
            text_selection: HashMap::new(),
            text_caret: None,
        }
    }

    /// Build display list from a layout box with proper stacking order.
    pub fn build(root: &LayoutBox) -> Self {
        let mut list = DisplayList::for_root(root);
        list.render_stacking_context(root, 0, &mut 0);
        list
    }

    /// [`Self::build`], with the document selection painted behind the
    /// selected characters of each text run, in [`SELECTION_COLOR`]: one
    /// rect per line of each run, the height of the line box. `selection`
    /// is by DOM text node, in collapsed characters (see `text_selection`).
    /// `caret` is an editing caret to paint (see `text_caret`).
    pub fn build_with_selection(
        root: &LayoutBox,
        selection: HashMap<usize, (usize, usize)>,
        caret: Option<(usize, usize)>,
    ) -> Self {
        let mut list = DisplayList::for_root(root);
        list.text_selection = selection;
        list.text_caret = caret;
        list.render_stacking_context(root, 0, &mut 0);
        list
    }

    /// Build for a view replacing its last published list. The previous
    /// list may still be on screen and stays immutable throughout.
    pub fn build_replacing(
        root: &LayoutBox,
        selection: HashMap<usize, (usize, usize)>,
        caret: Option<(usize, usize)>,
        previous: Option<std::sync::Arc<Self>>,
    ) -> Self {
        let mut list = Self::for_root(root);
        if selection.is_empty() && caret.is_none() && !paint0_probe() {
            if text::pass_memo_mode() == text::PassMemoMode::On {
                list.retained_text.begin(previous);
            }
            list.backgrounds.begin();
        }
        list.text_selection = selection;
        list.text_caret = caret;
        list.render_stacking_context(root, 0, &mut 0);
        list.retained_text.finish();
        list.backgrounds.original_len = list.commands.len();
        list
    }

    /// The selected characters `[start, end)` of a text run, from the
    /// document selection and the run's sources. Sorted, not merged.
    fn run_selection(&self, layout_box: &LayoutBox) -> Vec<(usize, usize)> {
        if self.text_selection.is_empty() {
            return Vec::new();
        }
        layout_box
            .text_sources
            .iter()
            .filter_map(|src| {
                let &(start, end) = self.text_selection.get(&src.node)?;
                let from = start.max(src.skip);
                let to = end.min(src.skip + src.len);
                (from < to).then(|| (src.at + from - src.skip, src.at + to - src.skip))
            })
            .collect()
    }

    /// Build display list from a layout box with scroll state applied.
    ///
    /// This updates sticky positions based on the scroll state before building
    /// the display list. Use this when the scroll position has changed and
    /// sticky elements need to be repositioned.
    pub fn build_with_scroll(
        root: &mut LayoutBox,
        scroll_x: f32,
        scroll_y: f32,
        viewport: Rect,
    ) -> Self {
        // Update sticky positions based on scroll
        root.update_sticky_positions(scroll_x, scroll_y, viewport);

        // Build the display list
        let mut list = DisplayList::for_root(root);
        list.render_stacking_context(root, 0, &mut 0);
        list
    }

    /// Render a stacking context with proper z-ordering.
    fn render_stacking_context(&mut self, layout_box: &LayoutBox, parent_z: i32, layer: &mut u32) {
        let (lifts, reached) = std::mem::replace(&mut self.next_stacking, (true, false));
        let keeps_clips = std::mem::take(&mut self.next_keeps_clips);
        // `opacity` fades the box and its whole subtree as one group, and
        // at 0 the group paints nothing (it still takes its space and its
        // hits). Until 2026-10-08 only the image command carried it, so a
        // `div` at `opacity: 0` painted solid: google.com's search box
        // glow and every hover overlay that waits at 0.
        let opacity = Self::group_opacity(layout_box);
        if opacity <= 0.0 {
            return;
        }

        let z_index = if layout_box.position != Position::Static {
            layout_box.z_index
        } else {
            parent_z
        };

        // A positioned box is the containing block for the absolutely
        // positioned boxes inside it, so clips pushed by static boxes ABOVE it
        // are not escapable from within its subtree: scope them out for the
        // duration. An absolutely/fixed positioned box additionally escapes
        // those clips itself — its containing block is above them.
        //
        // "Positioned" is read from the COMPUTED STYLE, not `LayoutBox::position`:
        // the engine deliberately transfers `position: relative` as
        // `Position::Static` (its paint-side stacking path is not ready for
        // relative boxes), but a relative box is still the containing block of
        // its absolute children — image-gallery's `.gallery-item { position:
        // relative; overflow: hidden }` must keep its `.image-overlay` inside
        // the clip. `LayoutBox::position` alone would let the overlay escape.
        // A `clip-path` clips every descendant, positioned or not, so the
        // clips above it are scoped out of its subtree like a positioned
        // box's: an absolute descendant popping them would pop this one.
        let shape_clip = self.clip_path_clip(layout_box);
        let rect_clip = self.clip_rect_clip(layout_box);
        // A box that holds fixed boxes (a transform, a filter, ...) is the containing block of the absolute
        // and fixed boxes inside it too, so it scopes the clips above out as a positioned box does.
        let positioned = layout_box.position != Position::Static
            || layout_box.style.position != rustkit_css::Position::Static
            || shape_clip.is_some()
            || layout_box.holds_fixed_boxes();
        // A box lifted to its stacking context's list past the box that holds it (its containing block
        // is inside the context) is painted from the context's loop, so that holder never scoped the
        // context's clips out: the box keeps them, as it would under the holder (R2 HIGH 5 on #1151).
        let escapes = match layout_box.position {
            Position::Absolute => !keeps_clips,
            Position::Fixed => true,
            _ => false,
        };
        // A held box (lifted past the box that holds the absolute boxes under it) scopes them out too,
        // whatever it is: an opacity layer lifted from under a relative box keeps that box's absolute
        // children inside the context's clips (R3 HIGH 7 on #1151).
        let outer_escapable = if positioned || keeps_clips {
            let outer = std::mem::take(&mut self.escapable_clips);
            if escapes {
                for &(_, _, scroll) in outer.iter().rev() {
                    self.close_element_scroll(scroll);
                    self.commands.push(DisplayCommand::PopClip);
                }
            }
            Some(outer)
        } else {
            None
        };

        // A fixed box is held against the page's scroll with everything
        // it paints. The run opens after the clips it escapes are popped
        // and closes before they are pushed again: those belong to boxes
        // that scroll.
        let viewport_fixed = layout_box.position == Position::Fixed
            && !self.in_viewport_fixed
            && self.transformed_ancestors == 0;
        if viewport_fixed {
            self.in_viewport_fixed = true;
            self.commands.push(DisplayCommand::PushViewportFixed);
        }
        // A fixed box under a positioned scroller is still inside that
        // scroller's translate: undo it, for this box's subtree.
        let held_from_element_scroll = (layout_box.position == Position::Fixed
            && self.transformed_ancestors == 0
            && self.open_element_scroll != (0.0, 0.0))
            .then_some(self.open_element_scroll);
        if let Some((x, y)) = held_from_element_scroll {
            self.commands.push(Self::translate(x, y));
            self.open_element_scroll = (0.0, 0.0);
        }

        // A sticky box moves with everything it paints. What is under a
        // scroller is known now, and this list is built again when it scrolls;
        // what is under the window waits for the frame. In `open_element_scroll`
        // too, so a fixed box inside undoes it.
        let sticky_rule = layout_box.sticky_rule.get();
        let window_sticky = sticky_rule.filter(|rule| rule.port == rustkit_css::StickyPort::Window);
        let sticky_scroll = if sticky_rule.is_some() && window_sticky.is_none() {
            let (x, y) = layout_box.sticky_shift.get();
            (-x, -y)
        } else {
            (0.0, 0.0)
        };
        if let Some(rule) = window_sticky {
            self.commands.push(DisplayCommand::PushWindowSticky(rule));
        }
        self.open_scroll_of(sticky_scroll);

        // Check if this creates a new stacking context
        let creates_context = layout_box
            .stacking_context
            .as_ref()
            .map(|ctx| ctx.creates_context)
            .unwrap_or(false);

        if creates_context {
            self.commands.push(DisplayCommand::PushStackingContext {
                z_index,
                rect: layout_box.dimensions.border_box(),
            });
        }

        let fades = opacity < 1.0;
        if fades {
            self.commands.push(DisplayCommand::PushOpacity(opacity));
        }

        // `filter` applies before opacity (Filter Effects 1 §5), so its
        // group sits inside the opacity scope.
        //
        // TODO(filter blur/drop-shadow): the filter group is opened outside
        // the transform and the `clip-path` clip below, so today the clip
        // runs on the content first and the filter after. For the colour
        // matrices supported now that paints the same as Chrome, which
        // filters first and then clips (filter -> clip -> mask -> opacity,
        // in the element's transformed space), because a matrix is per
        // pixel. Once `blur()` or `drop-shadow()` paint, the clip must wrap
        // the filter: they bleed past the box, and Chrome clips that bleed
        // away. Pinned by
        // `rustkit_engine::filter_pins::filter_with_clip_path_clips_inside_the_filter_group`.
        let filter_matrix = if layout_box.style.filter.is_empty() {
            None
        } else {
            filter_color_matrix(&layout_box.style.filter)
        };
        if let Some(matrix) = filter_matrix {
            self.commands.push(DisplayCommand::PushFilter(matrix));
        }

        // Check if this box has a transform
        let transform = layout_box.style.effective_transform();
        let has_transform = !transform.is_identity();
        // Counted with the transformed ancestors: the fixed boxes under a
        // box that holds them move with the page too.
        let holds_fixed = !has_transform && layout_box.holds_fixed_boxes();
        if holds_fixed {
            self.transformed_ancestors += 1;
        }
        if has_transform {
            let border_box = layout_box.dimensions.border_box();
            // Compute transform matrix
            let matrix = transform.to_matrix(border_box.width, border_box.height);
            // Compute origin in absolute coordinates
            let origin_x = border_box.x
                + layout_box
                    .style
                    .transform_origin
                    .x
                    .to_px(16.0, rustkit_css::root_font_px(), border_box.width);
            let origin_y = border_box.y
                + layout_box
                    .style
                    .transform_origin
                    .y
                    .to_px(16.0, rustkit_css::root_font_px(), border_box.height);
            self.commands.push(DisplayCommand::PushTransform {
                matrix,
                origin: (origin_x, origin_y),
            });
            self.transformed_ancestors += 1;
        }

        // `clip-path` clips the box's own painting too, so it opens before
        // the box's content, inside its transform, and closes after its
        // subtree. The legacy `clip` rect is applied the same way, outside it.
        if let Some(rect) = rect_clip {
            self.commands.push(DisplayCommand::PushClip(rect));
        }
        match &shape_clip {
            Some(ShapeClip::Rounded(rect, radius)) if radius.is_zero() => {
                self.commands.push(DisplayCommand::PushClip(*rect));
            }
            Some(ShapeClip::Rounded(rect, radius)) => {
                self.commands.push(DisplayCommand::PushClipRounded { rect: *rect, radius: *radius });
            }
            Some(ShapeClip::Path { bounds, contours, even_odd }) => {
                self.commands.push(DisplayCommand::PushClipPath {
                    rect: *bounds,
                    contours: contours.clone(),
                    even_odd: *even_odd,
                });
            }
            None => {}
        }

        // Outlines (see `PendingOutline`). Taken here: the clips this box
        // pushes for its children do not clip its own outline.
        let is_item = std::mem::take(&mut self.painting_item);
        let paints_as_unit = self.depth == 0
            || positioned
            || creates_context
            || fades
            || filter_matrix.is_some()
            || has_transform
            || is_item
            || layout_box.float != Float::None
            || matches!(
                layout_box.style.display,
                rustkit_css::Display::InlineBlock
                    | rustkit_css::Display::InlineFlex
                    | rustkit_css::Display::InlineGrid
            );
        let outer_outlines = paints_as_unit.then(|| std::mem::take(&mut self.pending_outlines));
        let mut own_outline = Some(self.outline_commands(layout_box))
            .filter(|commands| !commands.is_empty())
            .map(|commands| PendingOutline { clips: self.escapable_clips.clone(), commands });

        // `backdrop-filter`: the content behind the box is filtered within
        // its border box before the box paints over it.
        self.backdrop_filter(layout_box, fades as u8 + filter_matrix.is_some() as u8);

        // Render this box
        self.render_box_content(layout_box);

        // A block container starts (or ends) the `text-overflow: ellipsis`
        // scope its line boxes paint under; restored after its subtree.
        let outer_ellipsis = self.enter_ellipsis_scope(layout_box);

        // A box that clips its overflow clips its DESCENDANTS to its padding
        // box (rounded when it has a radius). Pushed after the box's own
        // content — the background rounds itself via BorderRadius on its own
        // commands and must not be clipped twice — and popped after every
        // child. Positioned children are inside the clip too, EXCEPT an
        // absolutely positioned descendant whose containing block is above a
        // static clipper: that one escapes via `escapable_clips` when it is
        // rendered (see the top of this function).
        //
        // An element scroller's scroll is a translate just inside its clip:
        // the clip stays with the box and everything under it moves, as the
        // page's own scroll is one translate around the list.
        let overflow_clip = self.overflow_clip(layout_box);
        let element_scroll = layout_box.element_scroll.get();
        let mut panel_start = None;
        if let Some((rect, radius)) = overflow_clip {
            if radius.is_zero() {
                self.commands.push(DisplayCommand::PushClip(rect));
            } else {
                self.commands
                    .push(DisplayCommand::PushClipRounded { rect, radius });
            }
            if layout_box.is_element_scroller() && self.panels.len() < panel::MAX_PANELS {
                panel_start = Some(self.commands.len());
            }
            self.open_scroll_of(element_scroll);
            if !positioned {
                self.escapable_clips.push((rect, radius, element_scroll));
            }
        }
        self.depth += 1;

        // Children in paint order, the positioned boxes and stacking contexts inside its non-context
        // children taken in when this box is a stacking context (`LayoutBox::stack_entries`, which the
        // hit test reads too, so the picture and the hit agree).
        *layer += layout_box.children.len() as u32;
        let items_paint_as_units = matches!(
            layout_box.style.display,
            rustkit_css::Display::Flex
                | rustkit_css::Display::InlineFlex
                | rustkit_css::Display::Grid
                | rustkit_css::Display::InlineGrid
        );
        // No sorting or child order allocation for a single ordinary
        // text leaf. The parent's clip, ellipsis and scroll are open.
        // Hit testing can still compute an order on demand.
        let (negative_z, normal_flow, positive_z) = match layout_box.children.as_slice() {
            [] => Default::default(),
            [child] if Self::plain_text_leaf(child) => {
                self.render_box_content(child);
                Default::default()
            }
            // The enclosing context already lifted positioned children
            // and nested contexts. Without floats, the rest are precisely
            // the normal-flow entries of stack_entries, in child order.
            children if reached && !lifts && children.iter().all(|c| c.float == Float::None) => {
                self.render_reached_children(layout_box, z_index, layer, items_paint_as_units);
                Default::default()
            }
            _ => {
                let order = layout_box.paint_stack_order(self.stack_gen.0, lifts, reached);
                order.entries(&order.boxes(layout_box))
            }
        };
        let passes_lift = lifts || reached;

        // A positioned box with a clip does not list it in `escapable_clips`.
        let unlisted_clip = overflow_clip.filter(|_| positioned);

        // Render in correct order:
        // 1. Negative z-index layers
        for entry in &negative_z {
            self.next_stacking = entry.child_flags(passes_lift);
            self.next_keeps_clips = entry.held_on_path;
            self.painting_item = items_paint_as_units && !entry.lifted;
            self.render_stacking_context(entry.b, z_index, layer);
        }

        // 2. In-flow content
        for entry in &normal_flow {
            self.next_stacking = entry.child_flags(passes_lift);
            self.next_keeps_clips = entry.held_on_path;
            self.painting_item = items_paint_as_units;
            self.render_stacking_context(entry.b, z_index, layer);
        }

        // 3. Floats, then the z-index 0 and positive layers. Those paint over the outlines so far.
        for entry in &positive_z {
            if entry.positioned_like {
                self.flush_outlines(own_outline.take(), unlisted_clip, element_scroll);
            }
            self.next_stacking = entry.child_flags(passes_lift);
            self.next_keeps_clips = entry.held_on_path;
            self.painting_item = items_paint_as_units && !entry.lifted;
            self.render_stacking_context(entry.b, z_index, layer);
        }

        if let Some(outer) = outer_outlines {
            self.flush_outlines(own_outline.take(), unlisted_clip, element_scroll);
            self.pending_outlines = outer;
        } else if let Some(own) = own_outline.take() {
            self.pending_outlines.push(own);
        }

        self.depth -= 1;
        if overflow_clip.is_some() {
            self.close_element_scroll(element_scroll);
            self.commands.push(DisplayCommand::PopClip);
            if !positioned {
                self.escapable_clips.pop();
            }
        }
        // CH2.E7: a scroller's styled scrollbars, over its content, in the
        // border box but outside the padding-box clip.
        let before_bars = self.commands.len();
        self.commands.extend(scroll::scrollbar_commands(layout_box));
        // Checked again here: a slot is pushed when its scroller closes, and the inner of two nested
        // scrollers closes first. With 127 slots taken, both open under the cap; the inner closes into
        // the 128th and the outer, closing last, finds the list full and gets no slot (a change to the
        // outer is a full build). Checked only at open, the outer recorded a 129th.
        if let Some(start) = panel_start.filter(|_| self.panels.len() < panel::MAX_PANELS) {
            self.panels.push(panel::Slot {
                node: layout_box.node_id.unwrap(),
                start,
                close: before_bars - 1,
                end: self.commands.len(),
                offset: element_scroll,
            });
        }
        if let Some(outer) = outer_ellipsis {
            self.ellipsis = outer;
        }
        if shape_clip.is_some() {
            self.commands.push(DisplayCommand::PopClip);
        }
        if rect_clip.is_some() {
            self.commands.push(DisplayCommand::PopClip);
        }

        // Pop transform if we pushed one
        if has_transform {
            self.commands.push(DisplayCommand::PopTransform);
            self.transformed_ancestors -= 1;
        }
        if holds_fixed {
            self.transformed_ancestors -= 1;
        }

        if filter_matrix.is_some() {
            self.commands.push(DisplayCommand::PopFilter);
        }

        if fades {
            self.commands.push(DisplayCommand::PopOpacity);
        }

        if creates_context {
            self.commands.push(DisplayCommand::PopStackingContext);
        }

        self.close_element_scroll(sticky_scroll);
        if window_sticky.is_some() {
            self.commands.push(DisplayCommand::PopWindowSticky);
        }

        if let Some(open) = held_from_element_scroll {
            self.commands.push(DisplayCommand::PopTransform);
            self.open_element_scroll = open;
        }

        if viewport_fixed {
            self.commands.push(DisplayCommand::PopViewportFixed);
            self.in_viewport_fixed = false;
        }

        // Restore the clips this box's subtree was scoped out of; an escaping
        // box re-pushes the ones it popped so its later siblings are clipped
        // exactly as before.
        if let Some(outer) = outer_escapable {
            if escapes {
                for &(rect, radius, scroll) in &outer {
                    if radius.is_zero() {
                        self.commands.push(DisplayCommand::PushClip(rect));
                    } else {
                        self.commands
                            .push(DisplayCommand::PushClipRounded { rect, radius });
                    }
                    self.open_scroll_of(scroll);
                }
            }
            self.escapable_clips = outer;
        }
    }

    /// Paint children in flow once an enclosing stacking context has
    /// collected the positioned descendants and nested contexts. Ordinary
    /// inline wrappers keep the same clip, ellipsis and outline scopes, so
    /// they can paint their own content and continue this walk directly.
    fn render_reached_children(&mut self, parent: &LayoutBox, z_index: i32, layer: &mut u32, items: bool) {
        for child in &parent.children {
            if Self::plain_text_leaf(child) {
                self.render_box_content(child);
                continue;
            }
            if parent.child_paint_z(child).is_some() || parent.child_forms_stacking_context(child) {
                continue;
            }
            let reached = !child.clips_for_stacking();
            // child_forms_stacking_context already excludes transforms,
            // filters and opacity. A named animation can still settle faded.
            if reached && !items
                && matches!(child.box_type, BoxType::Inline)
                && child.style.display == rustkit_css::Display::Inline
                && child.style.position == rustkit_css::Position::Static
                && child.style.overflow_x == rustkit_css::Overflow::Visible
                && child.style.overflow_y == rustkit_css::Overflow::Visible
                && child.stacking_context.is_none()
                && child.sticky_rule.get().is_none()
                && child.style.backdrop_filter.is_empty()
                && child.style.outline.style == rustkit_css::OutlineStyle::None
                && Self::group_opacity(child) == 1.0
                && child.children.iter().all(|c| c.float == Float::None)
            {
                self.render_box_content(child);
                self.depth += 1;
                *layer += child.children.len() as u32;
                self.render_reached_children(child, z_index, layer, false);
                self.depth -= 1;
            } else {
                self.next_stacking = (false, reached);
                self.next_keeps_clips = false;
                self.painting_item = items;
                self.render_stacking_context(child, z_index, layer);
            }
        }
    }

    /// Paint the waiting outlines and then the box's own, each under the
    /// clips it was found under. `unlisted_clip` is the box's own clip when
    /// `escapable_clips` does not list it: the box's own outline goes outside.
    fn flush_outlines(
        &mut self,
        own: Option<PendingOutline>,
        unlisted_clip: Option<(Rect, BorderRadius)>,
        own_scroll: (f32, f32),
    ) {
        for outline in std::mem::take(&mut self.pending_outlines) {
            self.paint_outline_under_its_clips(outline);
        }
        let Some(own) = own else { return };
        if let Some((rect, radius)) = unlisted_clip {
            self.close_element_scroll(own_scroll);
            self.commands.push(DisplayCommand::PopClip);
            self.commands.extend(own.commands);
            self.push_clip(rect, radius);
            self.open_scroll_of(own_scroll);
        } else {
            self.paint_outline_under_its_clips(own);
        }
    }

    fn push_clip(&mut self, rect: Rect, radius: BorderRadius) {
        if radius.is_zero() {
            self.commands.push(DisplayCommand::PushClip(rect));
        } else {
            self.commands.push(DisplayCommand::PushClipRounded { rect, radius });
        }
    }

    /// Close the clips open now that the outline was not under, open the
    /// ones it was under, paint it, and put everything back.
    fn paint_outline_under_its_clips(&mut self, outline: PendingOutline) {
        let same = |a: &(Rect, BorderRadius, (f32, f32)), b: &(Rect, BorderRadius, (f32, f32))| {
            (a.0.x, a.0.y, a.0.width, a.0.height) == (b.0.x, b.0.y, b.0.width, b.0.height)
                && a.1 == b.1
                && a.2 == b.2
        };
        let open = self.escapable_clips.clone();
        let shared = open.iter().zip(&outline.clips).take_while(|(a, b)| same(a, b)).count();
        for &(_, _, scroll) in open[shared..].iter().rev() {
            self.close_element_scroll(scroll);
            self.commands.push(DisplayCommand::PopClip);
        }
        for &(rect, radius, scroll) in &outline.clips[shared..] {
            self.push_clip(rect, radius);
            self.open_scroll_of(scroll);
        }
        self.commands.extend(outline.commands);
        for &(_, _, scroll) in outline.clips[shared..].iter().rev() {
            self.close_element_scroll(scroll);
            self.commands.push(DisplayCommand::PopClip);
        }
        for &(rect, radius, scroll) in &open[shared..] {
            self.push_clip(rect, radius);
            self.open_scroll_of(scroll);
        }
    }

    /// The commands of a box's outline: none if it paints no outline.
    fn outline_commands(&self, layout_box: &LayoutBox) -> Vec<DisplayCommand> {
        use rustkit_css::OutlineStyle as Style;
        let s = &layout_box.style;
        if s.outline.style == Style::None
            || s.visibility != rustkit_css::Visibility::Visible
            || matches!(
                layout_box.box_type,
                BoxType::Text(_) | BoxType::AnonymousBlock | BoxType::LineBreak
            )
        {
            return Vec::new();
        }
        let font_size = match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let color = s.outline.color.unwrap_or(s.color);
        let offset = s.outline.used_offset(font_size, self.root_font_size);
        // `auto` is 2px whatever its width, its outer pixel outside the box,
        // rounded by 3px at least.
        let (width, reach) = if s.outline.style == Style::Auto {
            (2.0, offset + 1.0)
        } else {
            let width = s.outline.used_width(font_size, self.root_font_size);
            (width, offset + width)
        };
        if width <= 0.0 || color.a <= 0.0 {
            return Vec::new();
        }
        let border_box = outline_box(layout_box);
        // A negative offset shrinks the ring no smaller than twice its width
        // across, about the box's centre (CSS UI 4 §4.4; Chromium: an 80x50
        // box ringed 3px at -40px is a 6x6 block in its middle).
        let span = |start: f32, end: f32| {
            let (from, to) = (start - reach, end + reach);
            if to - from >= 2.0 * width {
                (from.round(), to.round())
            } else {
                let middle = (start + end) / 2.0;
                ((middle - width).round(), (middle + width).round())
            }
        };
        let (left, right) = span(border_box.x, border_box.right());
        let (top, bottom) = span(border_box.y, border_box.bottom());
        let outer = Rect::new(left, top, right - left, bottom - top);
        let radius = self.outline_radius(layout_box, reach);
        let (dark, light) = three_d_colors(color);
        let mut out = Vec::new();
        match s.outline.style {
            Style::None => {}
            Style::Solid => outline_ring(&mut out, outer, width, [color; 4], radius),
            Style::Auto => {
                let radius = BorderRadius {
                    top_left: at_least(radius.top_left, 3.0),
                    top_right: at_least(radius.top_right, 3.0),
                    bottom_right: at_least(radius.bottom_right, 3.0),
                    bottom_left: at_least(radius.bottom_left, 3.0),
                };
                outline_ring(&mut out, outer, width, [color; 4], radius);
            }
            Style::Dashed | Style::Dotted if radius.is_zero() => {
                let style = if s.outline.style == Style::Dashed {
                    rustkit_css::BorderStyle::Dashed
                } else {
                    rustkit_css::BorderStyle::Dotted
                };
                outline_dashes(&mut out, outer, width, color, style, self.visible_through_clips());
            }
            // The ring command has no dash pattern: a rounded one is drawn solid.
            Style::Dashed | Style::Dotted => {
                outline_ring(&mut out, outer, width, [color; 4], radius)
            }
            Style::Double if width < 3.0 => {
                outline_ring(&mut out, outer, width, [color; 4], radius)
            }
            Style::Double => {
                let stroke = (width / 3.0).round();
                outline_ring(&mut out, outer, stroke, [color; 4], radius);
                let inner = width - stroke;
                outline_ring(&mut out, inset(outer, inner), stroke, [color; 4], shrunk(radius, inner));
            }
            Style::Groove | Style::Ridge if width < 2.0 => {
                outline_ring(&mut out, outer, width, [color; 4], radius)
            }
            Style::Groove | Style::Ridge => {
                let (near, far) = if s.outline.style == Style::Groove { (dark, light) } else { (light, dark) };
                let outer_part = (width / 2.0).ceil();
                outline_ring(&mut out, outer, outer_part, [near, far, far, near], radius);
                outline_ring(
                    &mut out,
                    inset(outer, outer_part),
                    width - outer_part,
                    [far, near, near, far],
                    shrunk(radius, outer_part),
                );
            }
            Style::Inset => outline_ring(&mut out, outer, width, [dark, light, light, dark], radius),
            Style::Outset => outline_ring(&mut out, outer, width, [light, dark, dark, light], radius),
        }
        out
    }

    /// What the clips open around the box being painted let through, in its
    /// coordinates, or `None` when that is not known here: under a transform
    /// (the clips are outside it), or with no clip listed. Each listed clip
    /// sits outside its own scroll and the scrolls of the clips inside it.
    fn visible_through_clips(&self) -> Option<Rect> {
        if self.transformed_ancestors > 0 || self.escapable_clips.is_empty() {
            return None;
        }
        let (mut dx, mut dy) = (0.0, 0.0);
        let mut visible: Option<Rect> = None;
        for &(rect, _, (sx, sy)) in self.escapable_clips.iter().rev() {
            dx += sx;
            dy += sy;
            let clip = Rect::new(rect.x + dx, rect.y + dy, rect.width, rect.height);
            visible = Some(match visible {
                None => clip,
                Some(v) => {
                    let (x, y) = (v.x.max(clip.x), v.y.max(clip.y));
                    let right = v.right().min(clip.right()).max(x);
                    let bottom = v.bottom().min(clip.bottom()).max(y);
                    Rect::new(x, y, right - x, bottom - y)
                }
            });
        }
        visible
    }

    /// The outer radii of the ring around a box that has a radius: each grows
    /// with the ring's reach, and a corner with none stays square.
    fn outline_radius(&self, layout_box: &LayoutBox, reach: f32) -> BorderRadius {
        let radius = self.border_radius_px(layout_box);
        let grown = |c: CornerRadius| CornerRadius {
            h: if c.h > 0.0 { (c.h + reach).max(0.0) } else { 0.0 },
            v: if c.v > 0.0 { (c.v + reach).max(0.0) } else { 0.0 },
        };
        BorderRadius {
            top_left: grown(radius.top_left),
            top_right: grown(radius.top_right),
            bottom_right: grown(radius.bottom_right),
            bottom_left: grown(radius.bottom_left),
        }
    }

    fn translate(x: f32, y: f32) -> DisplayCommand {
        DisplayCommand::PushTransform {
            matrix: [1.0, 0.0, 0.0, 1.0, x, y],
            origin: (0.0, 0.0),
        }
    }

    /// Open the translate of an element scroll, if it scrolled.
    fn open_scroll_of(&mut self, scroll: (f32, f32)) {
        if scroll != (0.0, 0.0) {
            self.commands.push(Self::translate(-scroll.0, -scroll.1));
            self.open_element_scroll.0 += scroll.0;
            self.open_element_scroll.1 += scroll.1;
        }
    }

    /// Close what `open_scroll_of` opened.
    fn close_element_scroll(&mut self, scroll: (f32, f32)) {
        if scroll != (0.0, 0.0) {
            self.commands.push(DisplayCommand::PopTransform);
            self.open_element_scroll.0 -= scroll.0;
            self.open_element_scroll.1 -= scroll.1;
        }
    }

    /// The `opacity` this box fades its subtree by. A text run is not an
    /// element: its style is its parent's, copied (a pseudo-element's text
    /// child clones the whole pseudo style), so the value on it is the
    /// parent's own and applying it would fade the text twice.
    fn group_opacity(layout_box: &LayoutBox) -> f32 {
        if matches!(layout_box.box_type, BoxType::Text(_)) {
            return 1.0;
        }
        // Keyframe animations are parsed and not run, so a box that names one
        // paints the frame it settles on. The fade-in idiom (`opacity: 0;
        // animation: appear 1s forwards`) would otherwise be invisible for
        // good, and an animation that could not be settled is not faded, as
        // no box was before opacity was painted. Remove when the engine runs
        // animations.
        let animation = layout_box.style.animation_name.trim();
        if !animation.is_empty() && !animation.eq_ignore_ascii_case("none") {
            return layout_box.style.animation_settled_opacity.unwrap_or(1.0);
        }
        let opacity = layout_box.style.opacity;
        if opacity.is_nan() {
            1.0
        } else {
            opacity.clamp(0.0, 1.0)
        }
    }

    /// css-overflow-3 §5.1: `text-overflow` applies to block containers
    /// whose `overflow` is other than `visible`, and governs THEIR line
    /// boxes only. Entering a block container therefore replaces the
    /// current scope — with an ellipsis scope at the block's content edge,
    /// or with none — and returns the outer scope for the caller to
    /// restore. Inline-level and anonymous boxes return `None`: they paint
    /// inside the nearest block container's scope.
    fn enter_ellipsis_scope(&mut self, layout_box: &LayoutBox) -> Option<Option<EllipsisScope>> {
        if !matches!(layout_box.box_type, BoxType::Block) {
            return None;
        }
        let s = &layout_box.style;
        let clips = s.overflow_x != rustkit_css::Overflow::Visible
            || s.overflow_y != rustkit_css::Overflow::Visible;
        let scope = if clips && s.text_overflow == rustkit_css::TextOverflow::Ellipsis {
            let c = &layout_box.dimensions.content;
            Some(EllipsisScope {
                limit_x: c.x + c.width,
                lines: Vec::new(),
            })
        } else {
            None
        };
        Some(std::mem::replace(&mut self.ellipsis, scope))
    }

    /// Text has no outline, backdrop, shape clip or group opacity of its
    /// own. Pseudo-element text can still carry transforms and filters.
    fn plain_text_leaf(b: &LayoutBox) -> bool {
        matches!(b.box_type, BoxType::Text(_))
            && b.children.is_empty()
            && b.position == Position::Static
            && b.float == Float::None
            && b.sticky_rule.get().is_none()
            && b.stacking_context.is_none()
            && b.style.filter.is_empty()
            && b.style.transform.ops.is_empty()
            && b.style.translate.is_none()
            && b.style.rotate.is_none()
            && b.style.scale.is_none()
            && b.style.overflow_x == rustkit_css::Overflow::Visible
            && b.style.overflow_y == rustkit_css::Overflow::Visible
    }

    /// Render a layout box's own content (shadows, background, borders, text, images).
    fn render_box_content(&mut self, layout_box: &LayoutBox) {
        // `visibility: hidden` hides the box's own painting only; its
        // children are still visited and may be `visible` again.
        if layout_box.style.visibility != rustkit_css::Visibility::Visible {
            return;
        }
        // A text run is not an element (CSS 2.1 §14.2: backgrounds, borders
        // and shadows belong to elements), so it paints glyphs only. Its
        // style can still carry box decorations: the engine copies
        // `background_gradient` onto every text child for gradient text,
        // and a pseudo-element's text child clones the whole pseudo style.
        // Painting them repainted the parent's gradient, rescaled to the
        // run's own rect (image-gallery: a gradient tile behind every emoji).
        if matches!(layout_box.box_type, BoxType::Text(_)) {
            self.render_text(layout_box);
            return;
        }
        // Box shadows (outer) are drawn first, behind the element
        self.render_box_shadows(layout_box);
        // Then background
        self.render_background(layout_box);
        // Then inset shadows (on top of background, inside the box)
        self.render_inset_shadows(layout_box);
        // Then borders
        self.render_borders(layout_box);
        // Then text
        self.render_text(layout_box);
        // Then images (replaced content)
        self.render_replaced_content(layout_box);
    }

    /// Render a layout box and its children (legacy method).
    #[allow(dead_code)]
    fn render_box(&mut self, layout_box: &LayoutBox) {
        // Box shadows (outer) are drawn first, behind the element
        self.render_box_shadows(layout_box);
        // Then background
        self.render_background(layout_box);
        // Then inset shadows (on top of background, inside the box)
        self.render_inset_shadows(layout_box);
        // Then borders
        self.render_borders(layout_box);
        // Then text
        self.render_text(layout_box);
        // Then images (replaced content)
        self.render_replaced_content(layout_box);

        for child in &layout_box.children {
            self.render_box(child);
        }
    }

    /// The `BackdropFilter` command of a box with a `backdrop-filter`
    /// that paints something. A hidden box and a text run paint none.
    fn backdrop_filter(&mut self, layout_box: &LayoutBox, own_groups: u8) {
        let s = &layout_box.style;
        if s.backdrop_filter.is_empty()
            || s.visibility != rustkit_css::Visibility::Visible
            || matches!(layout_box.box_type, BoxType::Text(_))
        {
            return;
        }
        let font_px = match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let Some(steps) = filter_steps(&s.backdrop_filter, font_px, self.root_font_size) else {
            return;
        };
        let rect = layout_box.dimensions.border_box();
        if steps.is_empty() || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        self.commands.push(DisplayCommand::BackdropFilter {
            rect,
            border_radius: self.border_radius_px(layout_box),
            steps,
            own_groups,
        });
    }

    /// Render box shadows (must be called before background).
    fn render_box_shadows(&mut self, layout_box: &LayoutBox) {
        if layout_box.style.box_shadows.is_empty() {
            return;
        }
        let box_rect = layout_box.dimensions.border_box();
        let border_radius = self.border_radius_px(layout_box);

        // The first shadow is top-most (css-backgrounds-3 §7.1): painted
        // last.
        for shadow in layout_box.style.box_shadows.iter().rev() {
            if shadow.is_visible() && !shadow.inset {
                self.commands.push(DisplayCommand::BoxShadow {
                    offset_x: shadow.offset_x,
                    offset_y: shadow.offset_y,
                    blur_radius: shadow.blur_radius,
                    spread_radius: shadow.spread_radius,
                    color: shadow.color,
                    rect: box_rect,
                    border_radius,
                    inset: false,
                });
            }
        }
    }

    /// Render inset box shadows (called after background).
    fn render_inset_shadows(&mut self, layout_box: &LayoutBox) {
        if layout_box.style.box_shadows.is_empty() {
            return;
        }
        // An inset shadow is drawn inside the padding box, whose corners are
        // the border box's inset by the border widths (CSS Backgrounds 3
        // §7.1, §5.2).
        let d = &layout_box.dimensions;
        let box_rect = d.padding_box();
        let outer = self.border_radius_px(layout_box);
        let b = &d.border;
        let border_radius = BorderRadius {
            top_left: outer.top_left.inset(b.left, b.top),
            top_right: outer.top_right.inset(b.right, b.top),
            bottom_right: outer.bottom_right.inset(b.right, b.bottom),
            bottom_left: outer.bottom_left.inset(b.left, b.bottom),
        };

        for shadow in layout_box.style.box_shadows.iter().rev() {
            if shadow.is_visible() && shadow.inset {
                self.commands.push(DisplayCommand::BoxShadow {
                    offset_x: shadow.offset_x,
                    offset_y: shadow.offset_y,
                    blur_radius: shadow.blur_radius,
                    spread_radius: shadow.spread_radius,
                    color: shadow.color,
                    rect: box_rect,
                    border_radius,
                    inset: true,
                });
            }
        }
    }

    /// Render background.
    /// Supports multiple background layers painted bottom-to-top.
    /// Respects background-clip property (border-box, padding-box, content-box).
    /// The box's border-box corner radii as used: resolved to pixels per
    /// axis and reduced so adjacent corners do not overlap.
    ///
    /// The background, the border and the overflow clip all start from this
    /// one value, so they round in the same place; if they resolved radii
    /// separately the clip could cut into the paint it is meant to contain.
    fn border_radius_px(&self, layout_box: &LayoutBox) -> BorderRadius {
        let s = &layout_box.style;
        let border_rect = layout_box.dimensions.border_box();
        let font_size = match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let root_font_size = self.root_font_size;
        // A percentage is of the border box's width for the horizontal
        // radius and of its height for the vertical one (§5.1).
        let corner = |c: &rustkit_css::CornerRadius| CornerRadius {
            h: c.horizontal
                .to_px(font_size, root_font_size, border_rect.width),
            v: c.vertical
                .to_px(font_size, root_font_size, border_rect.height),
        };
        BorderRadius {
            top_left: corner(&s.border_top_left_radius),
            top_right: corner(&s.border_top_right_radius),
            bottom_right: corner(&s.border_bottom_right_radius),
            bottom_left: corner(&s.border_bottom_left_radius),
        }
        .fitted(border_rect.width, border_rect.height)
    }

    /// The clip a `clip-path` basic shape puts on the box and everything it
    /// paints, as the rounded rect the painter already clips to (CSS Masking
    /// 1 §5.1). `inset()` (with `round`), `circle()` and `ellipse()` are all
    /// exactly a rounded rect; `polygon()` is its bounding box, or nothing
    /// when it has no area. The reference box is the border box unless a
    /// `padding-box`, `content-box` or `margin-box` keyword names another.
    ///
    /// `None` (paint unclipped, as before) for `none`, for shapes that are not
    /// a rounded rect (`path()`, `url()`), for a bare box keyword,
    /// and for any value this does not read. A text run, an inline box or an
    /// anonymous block is never clipped on its own: a text run carries its
    /// parent's style, and the parent's clip already covers all three. A form
    /// control is clipped like a block: eBay's visually hidden header buttons
    /// are `<button>`s with `clip-path: inset(50%)`.
    /// The legacy `clip: rect()` of an absolutely or fixed positioned box
    /// (CSS 2.1 §11.1.2): a rect from the border box's top-left corner, each
    /// `auto` side at the border edge. It clips the box and every descendant,
    /// like `clip-path`. Static and relative boxes ignore it, as in Chromium.
    /// A right side left of the left side (or bottom above top) clips all:
    /// `rect(0,0,0,0)` and `rect(1px,1px,1px,1px)` are the visually-hidden
    /// pattern on most large sites.
    pub(crate) fn clip_rect_clip(&self, layout_box: &LayoutBox) -> Option<Rect> {
        let clip = layout_box.style.clip.as_ref()?;
        if !matches!(layout_box.position, Position::Absolute | Position::Fixed) {
            return None;
        }
        if !matches!(
            layout_box.box_type,
            BoxType::Block | BoxType::Image { .. } | BoxType::FormControl(_)
        ) {
            return None;
        }
        let font_size = match layout_box.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let root = self.root_font_size;
        let border = layout_box.dimensions.border_box();
        let side = |side: &Option<Length>, auto: f32| -> f32 {
            side.as_ref().map_or(auto, |l| l.to_px(font_size, root, 0.0))
        };
        let top = side(&clip.top, 0.0);
        let right = side(&clip.right, border.width);
        let bottom = side(&clip.bottom, border.height);
        let left = side(&clip.left, 0.0);
        Some(Rect::new(
            border.x + left,
            border.y + top,
            (right - left).max(0.0),
            (bottom - top).max(0.0),
        ))
    }

    pub(crate) fn clip_path_clip(&self, layout_box: &LayoutBox) -> Option<ShapeClip> {
        // A non-replaced inline is one box at its first line fragment here,
        // and Chrome clips a wrapped inline to that first fragment too (WPT
        // clip-path-reference-box-004), so its own boxes are the reference.
        if !matches!(
            layout_box.box_type,
            BoxType::Block | BoxType::Inline | BoxType::Image { .. } | BoxType::FormControl(_)
        ) {
            return None;
        }
        // Path data is case-sensitive (`M` and `m` differ); everything else
        // is read lowercased. Lowercasing ASCII keeps the byte offsets.
        let original = layout_box.style.clip_path.trim();
        let raw = original.to_ascii_lowercase();
        if raw.is_empty() || raw == "none" {
            return None;
        }
        let d = &layout_box.dimensions;
        // A `<geometry-box>`; on an HTML box the SVG boxes fall back
        // (css-masking-1 §8.1): `fill-box` to the content box, `stroke-box`
        // and `view-box` to the border box.
        let reference_box = |keyword: &str| -> Option<Rect> {
            Some(match keyword {
                "" | "border-box" | "stroke-box" | "view-box" => d.border_box(),
                "padding-box" => d.padding_box(),
                "content-box" | "fill-box" => d.content,
                // An inline's vertical margins take no space in the line,
                // so layout leaves them at zero, but its margin box still
                // has them (WPT clip-path-inline-004). A percentage, of the
                // containing block's width, is not known here and reads 0.
                "margin-box" if matches!(layout_box.box_type, BoxType::Inline) => {
                    let s = &layout_box.style;
                    let font = match s.font_size {
                        Length::Px(px) => px,
                        _ => 16.0,
                    };
                    let v = |l: &Length| match l {
                        Length::Percent(_) => 0.0,
                        l => l.to_px(font, self.root_font_size, 0.0),
                    };
                    let m = d.margin_box();
                    let (top, bottom) = (v(&s.margin_top), v(&s.margin_bottom));
                    Rect::new(m.x, m.y - top, m.width, m.height + top + bottom)
                }
                "margin-box" => d.margin_box(),
                _ => return None,
            })
        };
        // A `<geometry-box>` alone clips to that box. Its rounding (the
        // border radius, shrunk or grown to the box) is read only for the
        // border box; a rounded element's other boxes keep the old path
        // (unclipped) rather than clip square.
        if !raw.contains('(') {
            let rect = reference_box(&raw)?;
            let radii = self.border_radius_px(layout_box);
            if radii.is_zero() {
                return Some(ShapeClip::Rounded(rect, BorderRadius::default()));
            }
            if matches!(raw.as_str(), "border-box" | "stroke-box" | "view-box") {
                return Some(ShapeClip::Rounded(rect, radii.fitted(rect.width, rect.height)));
            }
            return None;
        }
        let open = raw.find('(')?;
        let close = raw.rfind(')')?;
        if close < open {
            return None;
        }
        // `<basic-shape> <geometry-box>?` in either order.
        let mut head: Vec<&str> = raw[..open].split_whitespace().collect();
        let name = head.pop()?;
        let args = raw[open + 1..close].trim();
        let keywords: Vec<&str> = head
            .into_iter()
            .chain(raw[close + 1..].split_whitespace())
            .collect();
        let keyword = match keywords.as_slice() {
            [] => "",
            [k] => *k,
            _ => return None,
        };
        let reference = reference_box(keyword)?;
        let font_size = match layout_box.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        let root = self.root_font_size;
        let px = |token: &str, basis: f32| -> Option<f32> {
            if token == "0" {
                return Some(0.0);
            }
            rustkit_css::parse_length(token).map(|l| l.to_px(font_size, root, basis))
        };
        let (w, h) = (reference.width, reference.height);

        // `at <position>`: one or two keywords or lengths, centre by default.
        let (shape, at) = match args.find(" at ").or_else(|| args.strip_prefix("at ").map(|_| 0)) {
            Some(i) => (args[..i].trim(), Some(args[i..].trim().trim_start_matches("at").trim())),
            None => (args, None),
        };
        let centre = |at: Option<&str>| -> Option<(f32, f32)> {
            let Some(at) = at else {
                return Some((w / 2.0, h / 2.0));
            };
            let t: Vec<&str> = at.split_whitespace().collect();
            let horizontal = |s: &str| matches!(s, "left" | "right");
            let vertical = |s: &str| matches!(s, "top" | "bottom");
            let (xs, ys) = match t.as_slice() {
                [a] if vertical(a) => ("center", *a),
                [a] => (*a, "center"),
                [a, b] if vertical(a) || horizontal(b) => (*b, *a),
                [a, b] => (*a, *b),
                _ => return None,
            };
            let x = match xs {
                "left" => 0.0,
                "center" => w / 2.0,
                "right" => w,
                v => px(v, w)?,
            };
            let y = match ys {
                "top" => 0.0,
                "center" => h / 2.0,
                "bottom" => h,
                v => px(v, h)?,
            };
            Some((x, y))
        };
        // A shape radius: a length, a percentage of `basis`, or the distance
        // to the closest or farthest side along the axes given.
        let radius = |token: &str, basis: f32, near: f32, far: f32| -> Option<f32> {
            match token {
                "closest-side" => Some(near),
                "farthest-side" => Some(far),
                v => px(v, basis).map(|r| r.max(0.0)),
            }
        };

        let (rect, radii) = match name {
            // `inset()`, and `rect()` / `xywh()` (css-shapes-1 §3.1), which
            // are the same rectangle written from the top and left edges.
            "inset" | "rect" | "xywh" => {
                let (offsets, round) = match shape.find("round") {
                    Some(i) => (shape[..i].trim(), Some(shape[i + 5..].trim())),
                    None => (shape, None),
                };
                let o: Vec<&str> = offsets.split_whitespace().collect();
                let rect = match name {
                    "inset" => {
                        let (t, r, b, l) = match o.as_slice() {
                            [a] => (*a, *a, *a, *a),
                            [a, b] => (*a, *b, *a, *b),
                            [a, b, c] => (*a, *b, *c, *b),
                            [a, b, c, d] => (*a, *b, *c, *d),
                            _ => return None,
                        };
                        let (t, r, b, l) = (px(t, h)?, px(r, w)?, px(b, h)?, px(l, w)?);
                        Rect::new(
                            reference.x + l,
                            reference.y + t,
                            (w - l - r).max(0.0),
                            (h - t - b).max(0.0),
                        )
                    }
                    "rect" => {
                        // Each edge from the top or left side; `auto` is the
                        // box's own edge. A right (bottom) edge before the
                        // left (top) one is clamped to it.
                        let [t, r, b, l] = o.as_slice() else {
                            return None;
                        };
                        let edge = |v: &str, basis: f32, auto: f32| -> Option<f32> {
                            if v == "auto" {
                                Some(auto)
                            } else {
                                px(v, basis)
                            }
                        };
                        let (t, l) = (edge(t, h, 0.0)?, edge(l, w, 0.0)?);
                        let (r, b) = (edge(r, w, w)?.max(l), edge(b, h, h)?.max(t));
                        Rect::new(reference.x + l, reference.y + t, r - l, b - t)
                    }
                    _ => {
                        // `xywh(x y width height)`; a negative size is invalid.
                        let [x, y, rw, rh] = o.as_slice() else {
                            return None;
                        };
                        let (rw, rh) = (px(rw, w)?, px(rh, h)?);
                        if rw < 0.0 || rh < 0.0 {
                            return None;
                        }
                        Rect::new(reference.x + px(x, w)?, reference.y + px(y, h)?, rw, rh)
                    }
                };
                let radii = match round {
                    None => BorderRadius::default(),
                    Some(round) => {
                        // The `border-radius` shorthand: 1–4 horizontal radii,
                        // optionally `/` and 1–4 vertical ones.
                        let (hs, vs) = match round.split_once('/') {
                            Some((a, b)) => (a.trim(), b.trim()),
                            None => (round, round),
                        };
                        let four = |list: &str, basis: f32| -> Option<[f32; 4]> {
                            let v = list
                                .split_whitespace()
                                .map(|s| px(s, basis).map(|r| r.max(0.0)))
                                .collect::<Option<Vec<f32>>>()?;
                            Some(match v.as_slice() {
                                [a] => [*a, *a, *a, *a],
                                [a, b] => [*a, *b, *a, *b],
                                [a, b, c] => [*a, *b, *c, *b],
                                [a, b, c, d] => [*a, *b, *c, *d],
                                _ => return None,
                            })
                        };
                        // A percentage is of the reference box, like the
                        // offsets, not of the inset rectangle (css-shapes-1
                        // §3.1; WPT clip-path-inset-round-percent).
                        let hr = four(hs, w)?;
                        let vr = four(vs, h)?;
                        let c = |i: usize| CornerRadius { h: hr[i], v: vr[i] };
                        BorderRadius {
                            top_left: c(0),
                            top_right: c(1),
                            bottom_right: c(2),
                            bottom_left: c(3),
                        }
                        .fitted(rect.width, rect.height)
                    }
                };
                (rect, radii)
            }
            "circle" | "ellipse" => {
                let (cx, cy) = centre(at)?;
                let (near_x, far_x) = (cx.abs().min((w - cx).abs()), cx.abs().max((w - cx).abs()));
                let (near_y, far_y) = (cy.abs().min((h - cy).abs()), cy.abs().max((h - cy).abs()));
                let t: Vec<&str> = shape.split_whitespace().collect();
                let (rx, ry) = if name == "circle" {
                    // A percentage is of the reference box's normalised
                    // diagonal, sqrt(w² + h²) / sqrt(2).
                    let diagonal = (w * w + h * h).sqrt() / std::f32::consts::SQRT_2;
                    let r = match t.as_slice() {
                        [] => near_x.min(near_y),
                        [a] => radius(a, diagonal, near_x.min(near_y), far_x.max(far_y))?,
                        _ => return None,
                    };
                    (r, r)
                } else {
                    match t.as_slice() {
                        [] => (near_x, near_y),
                        [a, b] => (radius(a, w, near_x, far_x)?, radius(b, h, near_y, far_y)?),
                        _ => return None,
                    }
                };
                let rect = Rect::new(
                    reference.x + cx - rx,
                    reference.y + cy - ry,
                    2.0 * rx,
                    2.0 * ry,
                );
                let corner = CornerRadius { h: rx, v: ry };
                (
                    rect,
                    BorderRadius {
                        top_left: corner,
                        top_right: corner,
                        bottom_right: corner,
                        bottom_left: corner,
                    },
                )
            }
            "polygon" => {
                // `polygon([<fill-rule>,]? <x> <y>#)`. A polygon with no area
                // (one point, `0 0,0 0`, or collinear points) clips everything:
                // eBay hides its header "Expand Cart" buttons and "Skip to
                // main content" link with `polygon(0 0,0 0)` until `:focus`.
                // An axis-aligned rectangle is a plain rect clip; any other
                // polygon clips to its outline.
                let (even_odd, list) = fill_rule_prefix(shape);
                let points = list
                    .split(',')
                    .map(|pair| match pair.split_whitespace().collect::<Vec<_>>().as_slice() {
                        [x, y] => Some((reference.x + px(x, w)?, reference.y + px(y, h)?)),
                        _ => None,
                    })
                    .collect::<Option<Vec<(f32, f32)>>>()?;
                let twice_area: f32 = points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .map(|(a, b)| (a.0 - reference.x) * (b.1 - reference.y) - (b.0 - reference.x) * (a.1 - reference.y))
                    .sum();
                if twice_area.abs() < 1e-3 {
                    return Some(ShapeClip::Rounded(Rect::new(reference.x, reference.y, 0.0, 0.0), BorderRadius::default()));
                }
                return Some(ShapeClip::outline(vec![points], even_odd));
            }
            "path" => {
                // `path([<fill-rule>,]? <string>)`: SVG path data in px from
                // the reference box's top-left corner (css-shapes-1 §3.1).
                let (even_odd, data) = fill_rule_prefix(original[open + 1..close].trim());
                let data = data
                    .strip_prefix('"')
                    .and_then(|d| d.strip_suffix('"'))
                    .or_else(|| data.strip_prefix('\'').and_then(|d| d.strip_suffix('\'')))?;
                // An unparsable string invalidates the declaration: no
                // clip at all, as Chrome 148 (`path('')` included).
                if !path_data::is_valid(data) {
                    return None;
                }
                let commands = path_data::parse(data);
                let contours: Vec<Vec<(f32, f32)>> = path_data::flatten(&commands, CLIP_FLATTEN_TOLERANCE_PX)
                    .into_iter()
                    .map(|c| c.into_iter().map(|(x, y)| (reference.x + x, reference.y + y)).collect())
                    .collect();
                return Some(ShapeClip::outline(contours, even_odd));
            }
            "shape" => {
                let (even_odd, list) = fill_rule_prefix(original[open + 1..close].trim());
                let commands = shape_commands(&list.to_ascii_lowercase(), &|token, basis| px(token, basis), w, h)?;
                let contours: Vec<Vec<(f32, f32)>> = path_data::flatten(&commands, CLIP_FLATTEN_TOLERANCE_PX)
                    .into_iter()
                    .map(|c| c.into_iter().map(|(x, y)| (reference.x + x, reference.y + y)).collect())
                    .collect();
                return Some(ShapeClip::outline(contours, even_odd));
            }
            _ => return None,
        };
        Some(ShapeClip::Rounded(rect, radii))
    }

    /// The rounded clip a box imposes on its descendants, if any.
    ///
    /// The clip a box imposes on its descendants: `None` unless `overflow`
    /// is anything but `visible` on either axis (a single non-visible axis
    /// computes the other to `auto`, css-overflow-3 §3.1, so both clip). The
    /// rect is the padding box; the radius is zero for square corners.
    ///
    /// The root box never clips — its overflow propagates to the viewport —
    /// and neither does `body` while the root's overflow is `visible`, because
    /// then body's is what propagates (CSS 2.1 §11.1.1). Clipping either to its
    /// own padding box would cut the page at the first screen of content.
    fn overflow_clip(&self, layout_box: &LayoutBox) -> Option<(Rect, BorderRadius)> {
        let s = &layout_box.style;
        let clips = s.overflow_x != rustkit_css::Overflow::Visible
            || s.overflow_y != rustkit_css::Overflow::Visible;
        if !clips {
            return None;
        }

        if self.depth == 0 {
            return None;
        }
        let is_body = layout_box
            .identity
            .as_ref()
            .map(|id| id.tag == "body")
            .unwrap_or(false);
        if is_body && self.root_overflow_visible {
            return None;
        }

        let radius = self.border_radius_px(layout_box);

        // Overflow clips to the PADDING box, and the clip's radius is the
        // border radius shrunk inward by the border it sits inside.
        let d = &layout_box.dimensions;
        let border_rect = d.border_box();
        // A padding box with no area still clips: it clips everything. The
        // chrome's collapsed sidebar is `width: 0; overflow: hidden` with its
        // sections still inside (CH2.B2), and Chromium paints none of them;
        // returning None here painted them all, unclipped, over the main
        // area. The renderer takes an empty clip as "nothing passes".
        let padding_rect = Rect::new(
            border_rect.x + d.border.left,
            border_rect.y + d.border.top,
            (border_rect.width - d.border.left - d.border_with_gutter().right).max(0.0),
            (border_rect.height - d.border.top - d.border_with_gutter().bottom).max(0.0),
        );

        // Each corner's horizontal radius shrinks by the vertical border it
        // meets and its vertical radius by the horizontal one, so unequal
        // borders give an elliptical padding edge (§5.2).
        let inner = BorderRadius {
            top_left: radius.top_left.inset(d.border.left, d.border.top),
            top_right: radius.top_right.inset(d.border_with_gutter().right, d.border.top),
            bottom_right: radius.bottom_right.inset(d.border_with_gutter().right, d.border_with_gutter().bottom),
            bottom_left: radius.bottom_left.inset(d.border.left, d.border_with_gutter().bottom),
        };

        Some((padding_rect, inner))
    }

    fn render_background(&mut self, layout_box: &LayoutBox) {
        let s = &layout_box.style;
        // A transparent border-box background with no layers emits no
        // commands. Other clip modes can still emit a clip pair.
        if s.background_color.a <= 0.0
            && s.background_layers.is_empty()
            && s.background_gradient.is_none()
            && s.background_clip == rustkit_css::BackgroundClip::BorderBox
        {
            return;
        }
        if self.render_masked_background(layout_box) {
            return;
        }
        let d = &layout_box.dimensions;
        let border_rect = d.border_box();

        // Get font size for relative length calculations
        let font_size = match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        // Use actual root font size for rem unit calculations
        let root_font_size = self.root_font_size;

        // Calculate border radius once (used for both solid color and gradient clipping)
        let radius = self.border_radius_px(layout_box);

        // Calculate the clipped rect based on background-clip property
        let clip_rect = match s.background_clip {
            rustkit_css::BackgroundClip::BorderBox => border_rect,
            rustkit_css::BackgroundClip::PaddingBox => {
                // Clip to padding box (inside borders)
                Rect::new(
                    border_rect.x + d.border.left,
                    border_rect.y + d.border.top,
                    border_rect.width - d.border.left - d.border_with_gutter().right,
                    border_rect.height - d.border.top - d.border_with_gutter().bottom,
                )
            }
            rustkit_css::BackgroundClip::ContentBox => {
                // Clip to content box (inside padding)
                Rect::new(
                    border_rect.x + d.border.left + d.padding.left,
                    border_rect.y + d.border.top + d.padding.top,
                    border_rect.width
                        - d.border.left
                        - d.border_with_gutter().right
                        - d.padding.left
                        - d.padding.right,
                    border_rect.height
                        - d.border.top
                        - d.border_with_gutter().bottom
                        - d.padding.top
                        - d.padding.bottom,
                )
            }
            rustkit_css::BackgroundClip::Text => {
                // background-clip:text — the background shows ONLY through
                // glyph shapes (render_text emits GradientText for that).
                // Falling through here painted the full-box background as a
                // slab behind the text (about's hero: a giant cyan bar where
                // Chrome shows thin gradient letterforms).
                return;
            }
        };

        // Only proceed if clip_rect has positive dimensions
        if clip_rect.width <= 0.0 || clip_rect.height <= 0.0 {
            return;
        }

        // Apply clipping if not border-box (the default)
        let needs_clip = !matches!(s.background_clip, rustkit_css::BackgroundClip::BorderBox);
        if needs_clip {
            self.commands.push(DisplayCommand::PushClip(clip_rect));
        }

        // Use clip_rect for painting (not border_rect) to ensure proper bounds
        let paint_rect = clip_rect;

        // Step 1: Paint solid background color FIRST (bottom layer)
        // This must be painted even if there's a gradient, as the gradient may be semi-transparent
        let color = s.background_color;
        if color.a > 0.0 {
            if let Some(node) = layout_box.node_id {
                self.backgrounds.record(node, self.commands.len());
            }
            if radius.is_zero() || needs_clip {
                // When clipping, use solid rect within the clipped area
                self.commands
                    .push(DisplayCommand::SolidColor(color, paint_rect));
            } else {
                self.commands.push(DisplayCommand::RoundedRect {
                    color,
                    rect: paint_rect,
                    radius,
                });
            }
        }

        // Step 2: Paint background layers (bottom-to-top, index 0 is bottommost)
        // This is the new multi-layer background support
        if !s.background_layers.is_empty() {
            for layer in &s.background_layers {
                self.render_background_layer(layer, paint_rect, font_size, root_font_size, radius);
            }
        } else if let Some(gradient) = &s.background_gradient {
            // Fallback to legacy single gradient for backwards compatibility
            self.render_gradient(gradient, paint_rect, radius);
        }

        // Pop the clip if we pushed one
        if needs_clip {
            self.commands.push(DisplayCommand::PopClip);
        }
    }

    /// CSS Masking 1 §6: a box with a mask image paints its background
    /// colour through each `url()` mask layer, one `MaskedColor` per layer,
    /// bottom layer first. Painting the same colour through each layer in
    /// turn, source-over, is the `add` composite of the layers' alphas, the
    /// initial `mask-composite`.
    ///
    /// Returns false, painting nothing, when the box has no `url()` mask
    /// layer; the ordinary background then paints, unmasked, as before.
    /// Also false when the box has a background image: only a colour is
    /// painted through a mask so far, and an image would otherwise vanish.
    ///
    /// Not masked yet (stated, not hidden): borders, shadows, text and
    /// descendants of a masked box, gradient mask layers and `url(#id)`
    /// references to an SVG `<mask>` element; `mask-mode: luminance`.
    fn render_masked_background(&mut self, layout_box: &LayoutBox) -> bool {
        let s = &layout_box.style;
        if !s.mask.has_image() || s.background_layers.iter().any(|l| l.has_image()) {
            return false;
        }
        let layers: Vec<rustkit_css::BackgroundLayer> = s
            .mask
            .layers()
            .into_iter()
            .filter(|l| matches!(&l.image, rustkit_css::BackgroundImage::Url(u) if !u.starts_with('#')))
            .collect();
        if layers.is_empty() {
            return false;
        }
        let color = s.background_color;
        if color.a <= 0.0 {
            return true;
        }
        let d = &layout_box.dimensions;
        let content = d.content;
        let padding = d.padding_box();
        let border = d.border_box();
        for layer in &layers {
            let rustkit_css::BackgroundImage::Url(url) = &layer.image else {
                continue;
            };
            let origin = match layer.origin {
                rustkit_css::BackgroundOrigin::BorderBox => border,
                rustkit_css::BackgroundOrigin::PaddingBox => padding,
                rustkit_css::BackgroundOrigin::ContentBox => content,
            };
            let clip = match layer.clip {
                rustkit_css::BackgroundClip::PaddingBox => padding,
                rustkit_css::BackgroundClip::ContentBox => content,
                _ => border,
            };
            if clip.width <= 0.0 || clip.height <= 0.0 || origin.width <= 0.0 || origin.height <= 0.0 {
                continue;
            }
            let clipped = (clip.x, clip.y, clip.width, clip.height)
                != (origin.x, origin.y, origin.width, origin.height);
            if clipped {
                self.commands.push(DisplayCommand::PushClip(clip));
            }
            let size = self.convert_background_size(&layer.size, origin);
            let (position, offset) = self.convert_background_position(&layer.position);
            let repeat = self.convert_background_repeat(layer.repeat);
            self.backgrounds.has_resources = true;
            self.commands.push(DisplayCommand::MaskedColor {
                color,
                url: url.clone(),
                rect: origin,
                size,
                position,
                offset,
                repeat,
            });
            if clipped {
                self.commands.push(DisplayCommand::PopClip);
            }
        }
        true
    }

    /// Render a single background layer.
    fn render_background_layer(
        &mut self,
        layer: &rustkit_css::BackgroundLayer,
        container: Rect,
        _font_size: f32,
        _root_font_size: f32,
        border_radius: BorderRadius,
    ) {
        match &layer.image {
            rustkit_css::BackgroundImage::None => {
                // No image, nothing to render
            }
            rustkit_css::BackgroundImage::Gradient(gradient) => {
                // Calculate the positioned rect for this gradient based on size/position
                let positioned_rect = self.calculate_background_rect(
                    container,
                    &layer.size,
                    &layer.position,
                    container.width, // For gradients, use container size as "intrinsic" size
                    container.height,
                );

                // The background painting area is the CONTAINER, always.
                // `background-size: 400% 400%` scales the gradient IMAGE, not
                // where it may paint — Chrome shows a 4x-zoomed slice inside
                // the box. Without this clip the oversized rect painted in
                // full: square-cornered, covering the neighbouring grid cards
                // (the gradient-backgrounds "-45deg Rainbow" card, 14.44% of
                // that parity case). The old comment claimed the viewport
                // would clip it; the viewport clips at the VIEWPORT, which is
                // exactly how far the bleed reached. Tile edges in the repeat
                // arms had the same leak — tiles were intersect-tested against
                // the container but each intersecting tile painted full-size.
                // One clip closes every path.
                //
                // The clip carries the box's radius. A plain `PushClip` cuts
                // the oversized rect to a SQUARE container, so a scaled
                // gradient under `border-radius` paints its own fill into the
                // corner notches — the part of the border box the arc cuts
                // away, where Chrome shows what is behind. That is P1's named
                // residual, and Gate B reports it as `missing_clip`:
                // gradient-backgrounds' `.linear-6` (`background-size: 400%
                // 400%`, `border-radius: 16px`) auto-failed on three corners,
                // 36 notch px, on the macOS board of 2026-09-08 — the first
                // board on which the element's geometry was exact enough for
                // the discrete detector to be allowed to speak about it.
                //
                // The unscaled path needs no clip and keeps its rounding via
                // `border_radius` on the gradient rect itself; this is the
                // same radius, applied to the container the scaled rect is
                // being cut to.
                //
                // Limit, stated: `border_radius` is the border-box radius. On
                // a `background-clip` of padding-box or content-box the
                // container is inset and the exact answer is the inner
                // radius, which nothing on this path computes — the solid
                // fill above drops the radius entirely in that case. This
                // change makes the scaled gradient agree with the unscaled
                // one; it does not close the inner-radius gap.
                let needs_clip = positioned_rect.x < container.x
                    || positioned_rect.y < container.y
                    || positioned_rect.x + positioned_rect.width > container.x + container.width
                    || positioned_rect.y + positioned_rect.height > container.y + container.height;
                if needs_clip {
                    if border_radius.is_zero() {
                        self.commands.push(DisplayCommand::PushClip(container));
                    } else {
                        self.commands.push(DisplayCommand::PushClipRounded {
                            rect: container,
                            radius: border_radius,
                        });
                    }
                }

                // Handle background-repeat for gradients
                match layer.repeat {
                    rustkit_css::BackgroundRepeat::NoRepeat => {
                        // Render gradient at its positioned rect
                        // Note: Large gradients extending outside container bounds will be
                        // clipped by the viewport/wgpu. The gradient t-values are calculated
                        // relative to the positioned_rect which preserves correct color mapping.
                        self.render_gradient(gradient, positioned_rect, border_radius);
                    }
                    rustkit_css::BackgroundRepeat::Repeat
                    | rustkit_css::BackgroundRepeat::RepeatX
                    | rustkit_css::BackgroundRepeat::RepeatY => {
                        // Tile the gradient
                        let tile_width = positioned_rect.width.max(1.0);
                        let tile_height = positioned_rect.height.max(1.0);

                        // If tile is larger than container in both dimensions, just render once
                        if tile_width >= container.width && tile_height >= container.height {
                            self.render_gradient(gradient, positioned_rect, border_radius);
                        } else {
                            let repeat_x =
                                !matches!(layer.repeat, rustkit_css::BackgroundRepeat::RepeatY);
                            let repeat_y =
                                !matches!(layer.repeat, rustkit_css::BackgroundRepeat::RepeatX);

                            // Calculate starting tile position
                            // The first tile's origin aligns with positioned_rect's origin
                            // We need to find which tiles intersect the container
                            let start_x = if repeat_x && tile_width < container.width {
                                // Find the leftmost tile that intersects the container
                                let offset =
                                    (positioned_rect.x - container.x).rem_euclid(tile_width);
                                container.x - offset
                            } else {
                                positioned_rect.x
                            };

                            let start_y = if repeat_y && tile_height < container.height {
                                let offset =
                                    (positioned_rect.y - container.y).rem_euclid(tile_height);
                                container.y - offset
                            } else {
                                positioned_rect.y
                            };

                            // Calculate how many tiles we need
                            let end_x = container.x + container.width;
                            let end_y = container.y + container.height;

                            let cols = if repeat_x && tile_width < container.width {
                                ((end_x - start_x) / tile_width).ceil() as i32
                            } else {
                                1
                            };
                            let rows = if repeat_y && tile_height < container.height {
                                ((end_y - start_y) / tile_height).ceil() as i32
                            } else {
                                1
                            };

                            // Limit tiles to prevent performance issues
                            let max_tiles_per_dim = 50;
                            let cols = cols.min(max_tiles_per_dim).max(1);
                            let rows = rows.min(max_tiles_per_dim).max(1);

                            for row in 0..rows {
                                for col in 0..cols {
                                    let tile_x = start_x + col as f32 * tile_width;
                                    let tile_y = start_y + row as f32 * tile_height;

                                    // Only render tiles that intersect the container
                                    let tile_end_x = tile_x + tile_width;
                                    let tile_end_y = tile_y + tile_height;

                                    if tile_end_x > container.x
                                        && tile_x < end_x
                                        && tile_end_y > container.y
                                        && tile_y < end_y
                                    {
                                        let tile_rect =
                                            Rect::new(tile_x, tile_y, tile_width, tile_height);
                                        self.render_gradient(gradient, tile_rect, border_radius);
                                    }
                                }
                            }
                        }
                    }
                    rustkit_css::BackgroundRepeat::Space | rustkit_css::BackgroundRepeat::Round => {
                        // For now, treat Space and Round like Repeat
                        // TODO: Implement proper spacing/scaling
                        self.render_gradient(gradient, positioned_rect, border_radius);
                    }
                }

                if needs_clip {
                    self.commands.push(DisplayCommand::PopClip);
                }
            }
            rustkit_css::BackgroundImage::Url(url) => {
                // For URL backgrounds, emit a BackgroundImage command
                // The actual image dimensions would come from the image cache
                // For now, use container size as fallback
                let size = self.convert_background_size(&layer.size, container);
                let (position, offset) = self.convert_background_position(&layer.position);
                let repeat = self.convert_background_repeat(layer.repeat);

                self.backgrounds.has_resources = true;
                self.commands.push(DisplayCommand::BackgroundImage {
                    url: url.clone(),
                    rect: container,
                    size,
                    position,
                    offset,
                    repeat,
                });
            }
        }
    }

    /// Calculate the rect for a background image/gradient based on size and position.
    fn calculate_background_rect(
        &self,
        container: Rect,
        size: &rustkit_css::BackgroundSize,
        position: &rustkit_css::BackgroundPosition,
        intrinsic_width: f32,
        intrinsic_height: f32,
    ) -> Rect {
        // Calculate the background size
        let (bg_width, bg_height) = match size {
            rustkit_css::BackgroundSize::Auto => (intrinsic_width, intrinsic_height),
            rustkit_css::BackgroundSize::Cover => {
                let scale_x = container.width / intrinsic_width;
                let scale_y = container.height / intrinsic_height;
                let scale = scale_x.max(scale_y);
                (intrinsic_width * scale, intrinsic_height * scale)
            }
            rustkit_css::BackgroundSize::Contain => {
                let scale_x = container.width / intrinsic_width;
                let scale_y = container.height / intrinsic_height;
                let scale = scale_x.min(scale_y);
                (intrinsic_width * scale, intrinsic_height * scale)
            }
            rustkit_css::BackgroundSize::Explicit { width, height } => {
                let w = width
                    .map(|v| {
                        if v < 0.0 {
                            container.width * (-v / 100.0)
                        } else {
                            v
                        }
                    })
                    .unwrap_or(intrinsic_width);
                let h = height
                    .map(|v| {
                        if v < 0.0 {
                            container.height * (-v / 100.0)
                        } else {
                            v
                        }
                    })
                    .unwrap_or(intrinsic_height);
                (w, h)
            }
        };

        // Calculate position
        let x = container.x + position.x.to_px(container.width, bg_width);
        let y = container.y + position.y.to_px(container.height, bg_height);

        Rect::new(x, y, bg_width, bg_height)
    }

    /// Render a gradient to a rect with optional border-radius clipping.
    fn render_gradient(
        &mut self,
        gradient: &rustkit_css::Gradient,
        rect: Rect,
        border_radius: BorderRadius,
    ) {
        match gradient {
            rustkit_css::Gradient::Linear(linear) => {
                self.commands.push(DisplayCommand::LinearGradient {
                    rect,
                    direction: linear.direction,
                    stops: linear.stops.clone(),
                    repeating: linear.repeating,
                    border_radius,
                });
            }
            rustkit_css::Gradient::Radial(radial) => {
                self.commands.push(DisplayCommand::RadialGradient {
                    rect,
                    shape: radial.shape,
                    size: radial.size,
                    center: radial.center,
                    stops: radial.stops.clone(),
                    repeating: radial.repeating,
                    border_radius,
                });
            }
            rustkit_css::Gradient::Conic(conic) => {
                self.commands.push(DisplayCommand::ConicGradient {
                    rect,
                    from_angle: conic.from_angle,
                    center: conic.center,
                    stops: conic.stops.clone(),
                    repeating: conic.repeating,
                    border_radius,
                });
            }
        }
    }

    /// Convert rustkit_css::BackgroundSize to layout BackgroundSize.
    ///
    /// A percentage rides the css `Explicit` variant as a negative value
    /// and is resolved here against `container`, as
    /// `calculate_background_rect` does for gradients: the painter knows
    /// only px.
    fn convert_background_size(&self, size: &rustkit_css::BackgroundSize, container: Rect) -> BackgroundSize {
        let resolve = |v: f32, extent: f32| if v < 0.0 { extent * (-v / 100.0) } else { v };
        match size {
            rustkit_css::BackgroundSize::Auto => BackgroundSize::Auto,
            rustkit_css::BackgroundSize::Cover => BackgroundSize::Cover,
            rustkit_css::BackgroundSize::Contain => BackgroundSize::Contain,
            rustkit_css::BackgroundSize::Explicit { width, height } => BackgroundSize::Explicit {
                width: width.map(|w| resolve(w, container.width)),
                height: height.map(|h| resolve(h, container.height)),
            },
        }
    }

    /// Convert rustkit_css::BackgroundPosition to the command's
    /// `(position, offset)`: a percentage is the 0-1 position with no
    /// offset, a length is position 0 with that many px of offset, and a
    /// far-edge offset or `calc()` is both.
    fn convert_background_position(&self, pos: &rustkit_css::BackgroundPosition) -> ((f32, f32), (f32, f32)) {
        let axis = |v: &rustkit_css::BackgroundPositionValue| match v {
            rustkit_css::BackgroundPositionValue::Percent(p) => (*p, 0.0),
            rustkit_css::BackgroundPositionValue::Px(px) => (0.0, *px),
            rustkit_css::BackgroundPositionValue::Calc { percent, px } => (*percent, *px),
        };
        let (x, offset_x) = axis(&pos.x);
        let (y, offset_y) = axis(&pos.y);
        ((x, y), (offset_x, offset_y))
    }

    /// Convert rustkit_css::BackgroundRepeat to layout BackgroundRepeat.
    fn convert_background_repeat(&self, repeat: rustkit_css::BackgroundRepeat) -> BackgroundRepeat {
        match repeat {
            rustkit_css::BackgroundRepeat::Repeat => BackgroundRepeat::Repeat,
            rustkit_css::BackgroundRepeat::RepeatX => BackgroundRepeat::RepeatX,
            rustkit_css::BackgroundRepeat::RepeatY => BackgroundRepeat::RepeatY,
            rustkit_css::BackgroundRepeat::NoRepeat => BackgroundRepeat::NoRepeat,
            rustkit_css::BackgroundRepeat::Space => BackgroundRepeat::Space,
            rustkit_css::BackgroundRepeat::Round => BackgroundRepeat::Round,
        }
    }

    /// Render borders.
    fn render_borders(&mut self, layout_box: &LayoutBox) {
        let d = &layout_box.dimensions;
        if d.border == EdgeSizes::default() {
            return;
        }
        let radius = self.border_radius_px(layout_box);
        let widths = [d.border.top, d.border.right, d.border.bottom, d.border.left];
        self.paint_border_ring(&layout_box.style, d.border_box(), widths, radius);
    }

    /// A border ring of `widths` (top, right, bottom, left) on the border
    /// box `bb`, in `s`'s border colours and styles, with corner `radius`.
    /// `render_borders` paints a box's border with it, and a form control,
    /// whose border is inside its content rect, paints its author frame
    /// with it (`render_form_control`).
    fn paint_border_ring(
        &mut self,
        s: &rustkit_css::ComputedStyle,
        bb: Rect,
        widths: [f32; 4],
        radius: BorderRadius,
    ) {

        // Rounded corners: one command, so the renderer can curve both
        // edges of the ring. The strips below painted a square frame around
        // a rounded background (rounded-corners §5). Solid rings only: the
        // ring command has no dash pattern, so a rounded dashed/dotted border
        // keeps the per-side path below (square corners, correct dashes).
        let all_solid = [
            s.border_top_style,
            s.border_right_style,
            s.border_bottom_style,
            s.border_left_style,
        ]
        .iter()
        .all(|st| matches!(st, rustkit_css::BorderStyle::Solid | rustkit_css::BorderStyle::None));
        if !radius.is_zero() && all_solid && widths.iter().any(|w| *w > 0.0) {
            self.commands.push(DisplayCommand::RoundedBorder {
                rect: bb,
                widths,
                colors: [
                    s.border_top_color,
                    s.border_right_color,
                    s.border_bottom_color,
                    s.border_left_color,
                ],
                radius,
            });
            return;
        }

        // Render each border side separately for correct colors. A side is
        // a strip along the whole border-box edge (corners overlap, as the
        // solid path always has); dashed/dotted sides are split into dashes
        // along it (see border_dash_pattern).
        let sides = [
            // (thickness, color, style, strip rect, horizontal)
            (
                widths[0],
                s.border_top_color,
                s.border_top_style,
                Rect::new(bb.x, bb.y, bb.width, widths[0]),
                true,
            ),
            (
                widths[1],
                s.border_right_color,
                s.border_right_style,
                Rect::new(bb.right() - widths[1], bb.y, widths[1], bb.height),
                false,
            ),
            (
                widths[2],
                s.border_bottom_color,
                s.border_bottom_style,
                Rect::new(bb.x, bb.bottom() - widths[2], bb.width, widths[2]),
                true,
            ),
            (
                widths[3],
                s.border_left_color,
                s.border_left_style,
                Rect::new(bb.x, bb.y, widths[3], bb.height),
                false,
            ),
        ];
        for (thickness, color, style, strip, horizontal) in sides {
            if thickness <= 0.0 {
                continue;
            }
            let length = if horizontal { strip.width } else { strip.height };
            let Some((dash, gap)) = border_dash_pattern(style, thickness, length) else {
                self.commands.push(DisplayCommand::SolidColor(color, strip));
                continue;
            };
            let mut offset = 0.0;
            while offset < length - 0.01 {
                let run = dash.min(length - offset);
                let rect = if horizontal {
                    Rect::new(strip.x + offset, strip.y, run, strip.height)
                } else {
                    Rect::new(strip.x, strip.y + offset, strip.width, run)
                };
                self.commands.push(DisplayCommand::SolidColor(color, rect));
                offset += dash + gap;
            }
        }
    }

    /// Render text with decorations.
    fn render_text(&mut self, layout_box: &LayoutBox) {
        if let BoxType::Text(ref raw_text) = layout_box.box_type {
            let style = &layout_box.style;

            let font_size = match &style.font_size {
                Length::Px(px) => *px,
                _ => 16.0,
            };
            // Text at `font-size: 0` has no glyphs to paint.
            if font_size <= 0.0 {
                return;
            }

            let x = layout_box.dimensions.content.x;
            let content_y = layout_box.dimensions.content.y;
            let text_width = layout_box.dimensions.content.width;

            let slot = if self.ellipsis.is_none() {
                self.retained_text.slot(layout_box, raw_text, font_size)
            } else {
                None
            };
            if let Some(key) = slot {
                if self.retained_text.replay(key, raw_text, style, font_size, &mut self.commands) {
                    return;
                }
            }
            let text = apply_text_transform(raw_text, style.text_transform);

            // Calculate half-leading for proper baseline alignment
            // CSS line-height creates extra space above and below the text content
            // The half-leading is split evenly above and below the text
            // (must resolve `normal` exactly as layout did, or the baseline moves)

            // Get font metrics for accurate baseline calculation
            let metrics = measure_text_advanced(
                &text,
                &style.font_family,
                font_size,
                style.font_weight,
                style.font_style,
            );
            let line_height = run_line_height(style, font_size, &metrics);

            // The face the baseline is seated on: united under `normal`,
            // the primary face under an explicit line-height (see
            // `seat_metrics`). Offset from a line's top to the y the text
            // command carries: paint seats the baseline at round(y +
            // seat_ascent), so this is the Blink seat (signed, floored
            // leading; see blink_baseline_offset) minus the fractional ascent.
            let (seat_ascent, seat_descent) = seat_metrics(style, font_size, &text, &metrics);
            let half_leading =
                blink_baseline_offset(line_height, seat_ascent, seat_descent) - seat_ascent;

            // Build the list of lines to emit: wrapped text boxes carry
            // per-line fragments (see LayoutBox::text_lines); single-run
            // boxes emit exactly one line, positioned as before.
            // Tuple: (text, x, y, width, line_top, justify_space) — shadowing
            // the outer names inside the loop keeps the emission code
            // identical for both cases. `line_top` is the line box's top (y
            // minus the half-leading), the key runs on one line share
            // regardless of their own font's leading. `justify_space` is the
            // per-word-separator expansion of a justified line (0 otherwise);
            // the line's width already includes it.
            // The selected characters of this run, and where each line
            // starts in the run's characters (lines drop the collapsed
            // space they broke at, so each is found after the last).
            let selected = self.run_selection(layout_box);
            // The editing caret, as a character of this run.
            let caret_at = self.text_caret.and_then(|(node, offset)| {
                layout_box
                    .text_sources
                    .iter()
                    .find(|s| s.node == node && offset >= s.skip && offset <= s.skip + s.len)
                    .map(|s| s.at + offset - s.skip)
            });
            let mut caret_painted = false;
            let mut line_starts: Vec<usize> = Vec::new();
            if !selected.is_empty() || caret_at.is_some() {
                if let Some(lines) = &layout_box.text_lines {
                    let mut cursor = 0usize;
                    for l in lines.iter().filter(|l| !l.text.is_empty()) {
                        let rest: String = raw_text.chars().skip(cursor).collect();
                        let found = rest.find(l.text.as_str()).map(|b| rest[..b].chars().count()).unwrap_or(0);
                        line_starts.push(cursor + found);
                        cursor += found + l.text.chars().count();
                    }
                }
            }
            // Stream fragments directly into the command buffer. An
            // unwrapped run can give its transformed string to the command.
            let single = layout_box.text_lines.is_none().then_some((
                text, x, content_y + half_leading, text_width, content_y, 0.0,
            ));
            let fragments = layout_box
                .text_lines
                .iter()
                .flatten()
                .enumerate()
                .filter(|(_, l)| !l.text.is_empty())
                .map(|(i, l)| {
                    // ONE definition of where a fragment sits, shared with
                    // the layout export's inline union (TextLine::
                    // fragment_rect). `x`/`content_y` are this box's
                    // content origin, which is what that rule takes.
                    let frag = l.fragment_rect(
                        i,
                        x,
                        content_y,
                        line_height,
                        layout_box.text_line_pitch.unwrap_or(line_height),
                    );
                    (
                        apply_text_transform(&l.text, style.text_transform),
                        frag.x,
                        frag.y + half_leading,
                        frag.width,
                        frag.y,
                        l.justify_space,
                    )
                });

            // PAINT-0 seating probe (RUSTKIT_PAINT_PROBE=1): log the layout
            // half of the glyph seating chain so flat-1.2 vs metrics-normal
            // builds can be diffed line-by-line (forensics 2026-07-16 §4.2).
            for (line_index, (text, x, y, text_width, line_top, justify_space)) in
                fragments.chain(single).enumerate()
            {
                if paint0_probe() {
                    eprintln!(
                        "PAINT0 layout text={:?} fs={} lh={} asc={} desc={} half={} content_y={} y_cmd={}",
                        text.chars().take(16).collect::<String>(),
                        font_size,
                        line_height,
                        seat_ascent,
                        seat_descent,
                        half_leading,
                        content_y,
                        y
                    );
                }
                let line_start = line_starts.get(line_index).copied().unwrap_or(0);
                // ADVANCE CONTRACT: ONE shape call feeds BOTH command types —
                // layout's per-char advances and ascent ride the command so
                // paint places glyphs exactly where layout measured them.
                // (GradientText was skipped by the old continue-before-shape
                // and re-owned pitch + baseline in paint — the last dual
                // text path.)
                let PaintedLine { advances, faces, run: line_run, .. } =
                    paint_line(&text, style, font_size, justify_space).unwrap_or_default();

                // The document selection, behind this line's glyphs: from
                // the advance of the characters before it to the advance
                // of the selected ones, the height of the line box.
                let line_len = text.chars().count();
                for &(from, to) in &selected {
                    let a = from.max(line_start).min(line_start + line_len) - line_start;
                    let b = to.max(line_start).min(line_start + line_len) - line_start;
                    if a >= b {
                        continue;
                    }
                    let width_of = |range: std::ops::Range<usize>| -> f32 {
                        match &advances {
                            Some(adv) => adv.get(range).map(|r| r.iter().sum()).unwrap_or(0.0),
                            None => {
                                let piece: String = text.chars().skip(range.start).take(range.len()).collect();
                                measure_text_advanced(&piece, &style.font_family, font_size, style.font_weight, style.font_style).width
                            }
                        }
                    };
                    let left = x + width_of(0..a);
                    let width = width_of(a..b);
                    if width > 0.0 {
                        self.commands.push(DisplayCommand::SolidColor(
                            SELECTION_COLOR,
                            Rect::new(left, line_top, width, line_height),
                        ));
                    }
                }
                if let Some(at) = caret_at.filter(|at| !caret_painted && *at >= line_start && *at <= line_start + line_len) {
                    let before = at - line_start;
                    let offset: f32 = match &advances {
                        Some(adv) => adv.iter().take(before).sum(),
                        None => {
                            let piece: String = text.chars().take(before).collect();
                            measure_text_advanced(&piece, &style.font_family, font_size, style.font_weight, style.font_style)
                                .width
                        }
                    };
                    self.commands.push(DisplayCommand::Caret {
                        x: x + offset,
                        y: line_top,
                        height: line_height,
                        color: style.color,
                    });
                    caret_painted = true;
                }

                // `text-overflow: ellipsis` on the enclosing block container
                // (css-overflow-3 §5.1): cut the run at the block's content
                // edge and paint `…` in the run's own font. Without per-char
                // advances there is nothing to cut against — the run paints
                // as laid out and the clip alone applies.
                let (text, advances, faces, text_width, line_run) = match (self.ellipsis.as_mut(), &advances) {
                    (Some(scope), Some(adv)) => {
                        let ellipsis_advance = shape_line_advances("\u{2026}", style, font_size)
                            .and_then(|a| a.first().copied())
                            .unwrap_or_else(|| {
                                measure_text_with_spacing(
                                    "\u{2026}",
                                    &style.font_family,
                                    font_size,
                                    style.font_weight,
                                    style.font_style,
                                    0.0,
                                    0.0,
                                )
                                .width
                            });
                        match scope.cut(&text, x, line_top, adv, ellipsis_advance) {
                            TextOverflowCut::Keep => (text, advances, faces, text_width, line_run),
                            TextOverflowCut::Hide => continue,
                            TextOverflowCut::Cut {
                                text,
                                advances,
                                width,
                            } => {
                                // The run is cut where the characters were:
                                // the kept glyphs, then the ellipsis shaped
                                // alone in the same face (as its advance was).
                                let kept = advances.len().saturating_sub(1);
                                let ellipsis = paint_line("\u{2026}", style, font_size, 0.0);
                                // The faces are cut the same way; the
                                // ellipsis carries the face it was shaped in.
                                let faces = faces.map(|f| {
                                    let mut cut: Vec<_> = f.into_iter().take(kept).collect();
                                    cut.push(
                                        ellipsis
                                            .as_ref()
                                            .and_then(|e| e.first_face)
                                            .unwrap_or(rustkit_text::GlyphFace::Primary),
                                    );
                                    cut
                                });
                                let line_run = line_run.and_then(|run| {
                                    ellipsis
                                        .as_ref()
                                        .and_then(|tail| tail.run.as_deref())
                                        .and_then(|tail| run.cut_with_tail(kept, tail))
                                        .map(std::sync::Arc::new)
                                });
                                (text, Some(advances), faces, width, line_run)
                            }
                        }
                    }
                    _ => (text, advances, faces, text_width, line_run),
                };

                // Check if this is gradient text (background-clip: text with gradient and transparent fill)
                let is_gradient_text = style.background_clip == rustkit_css::BackgroundClip::Text
                    && style.webkit_text_fill_color == Some(rustkit_css::Color::TRANSPARENT)
                    && style.background_gradient.is_some();

                if is_gradient_text {
                    // Emit gradient text command
                    if let Some(gradient) = &style.background_gradient {
                        self.commands.push(DisplayCommand::GradientText {
                            text,
                            x,
                            y,
                            font_size,
                            font_family: style.font_family.clone(),
                            font_weight: style.font_weight.0,
                            font_style: match style.font_style {
                                rustkit_css::FontStyle::Normal => 0,
                                rustkit_css::FontStyle::Italic => 1,
                                rustkit_css::FontStyle::Oblique => 2,
                            },
                            gradient: gradient.clone(),
                            rect: Rect::new(x, y, text_width, line_height),
                            advances,
                            ascent: Some(seat_ascent),
                            faces,
                        });
                        continue; // Skip regular text rendering for this line
                    }
                }

                let decoration_line = style.text_decoration_line;
                let decorated = decoration_line.underline
                    || decoration_line.overline
                    || decoration_line.line_through;
                let decoration_metrics = decorated.then(|| {
                    measure_text_advanced(
                        &text,
                        &style.font_family,
                        font_size,
                        style.font_weight,
                        style.font_style,
                    )
                });
                self.commands.push(DisplayCommand::Text {
                    text,
                    x,
                    y,
                    color: style.color,
                    font_size,
                    font_family: style.font_family.clone(),
                    font_weight: style.font_weight.0,
                    font_style: match style.font_style {
                        rustkit_css::FontStyle::Normal => 0,
                        rustkit_css::FontStyle::Italic => 1,
                        rustkit_css::FontStyle::Oblique => 2,
                    },
                    advances,
                    ascent: Some(seat_ascent),
                    run: line_run,
                    faces,
                    undilated: !style.text_dilated(),
                });
                if let Some(key) = slot {
                    self.retained_text.record(key, half_leading, &self.commands);
                }

                // Draw text decorations
                if let Some(metrics) = decoration_metrics {
                    let decoration_color = style.text_decoration_color.unwrap_or(style.color);
                    let decoration_style = match style.text_decoration_style {
                        rustkit_css::TextDecorationStyle::Solid => TextDecorationStyleValue::Solid,
                        rustkit_css::TextDecorationStyle::Double => {
                            TextDecorationStyleValue::Double
                        }
                        rustkit_css::TextDecorationStyle::Dotted => {
                            TextDecorationStyleValue::Dotted
                        }
                        rustkit_css::TextDecorationStyle::Dashed => {
                            TextDecorationStyleValue::Dashed
                        }
                        rustkit_css::TextDecorationStyle::Wavy => TextDecorationStyleValue::Wavy,
                    };

                    // Calculate thickness from style or font metrics
                    let thickness = match style.text_decoration_thickness {
                        Length::Px(px) => px,
                        Length::Em(em) => em * font_size,
                        _ => {
                            // Use font metrics if available, otherwise fallback
                            if metrics.underline_thickness > 0.0 {
                                metrics.underline_thickness
                            } else {
                                font_size / 14.0
                            }
                        }
                    };

                    // Use actual metrics for positioning
                    let ascent = if metrics.ascent > 0.0 {
                        metrics.ascent
                    } else {
                        font_size * 0.8
                    };

                    // Underline: position below baseline using font metrics
                    if decoration_line.underline {
                        let underline_y = if metrics.underline_offset != 0.0 {
                            // Font provides underline position (negative = below baseline)
                            y + ascent - metrics.underline_offset
                        } else {
                            // Fallback: position slightly below baseline
                            y + ascent + font_size * 0.1
                        };

                        self.commands.push(DisplayCommand::TextDecoration {
                            x,
                            y: underline_y,
                            width: text_width,
                            thickness,
                            color: decoration_color,
                            style: decoration_style,
                        });
                    }

                    // Overline: position at top of text
                    if decoration_line.overline {
                        let overline_y = if metrics.overline_offset != 0.0 {
                            y + ascent - metrics.overline_offset
                        } else {
                            y // At top of text box
                        };

                        self.commands.push(DisplayCommand::TextDecoration {
                            x,
                            y: overline_y,
                            width: text_width,
                            thickness,
                            color: decoration_color,
                            style: decoration_style,
                        });
                    }

                    // Line-through (strikethrough): position at middle of x-height
                    if decoration_line.line_through {
                        let strikethrough_y = if metrics.strikethrough_offset != 0.0 {
                            y + ascent - metrics.strikethrough_offset
                        } else {
                            // Fallback: approximately middle of x-height
                            y + ascent * 0.35
                        };

                        self.commands.push(DisplayCommand::TextDecoration {
                            x,
                            y: strikethrough_y,
                            width: text_width,
                            thickness,
                            color: decoration_color,
                            style: decoration_style,
                        });
                    }
                }
            } // end per-line loop
        }
    }

    /// Render replaced content (images).
    fn render_replaced_content(&mut self, layout_box: &LayoutBox) {
        match &layout_box.box_type {
            BoxType::Image {
                url,
                natural_width,
                natural_height,
            } => {
                let dims = &layout_box.dimensions;
                let container = Rect {
                    x: dims.content.x,
                    y: dims.content.y,
                    width: dims.content.width,
                    height: dims.content.height,
                };

                // Parse object-fit from style
                let object_fit = match layout_box.style.object_fit.as_str() {
                    "fill" => ObjectFit::Fill,
                    "contain" => ObjectFit::Contain,
                    "cover" => ObjectFit::Cover,
                    "none" => ObjectFit::None,
                    "scale-down" => ObjectFit::ScaleDown,
                    // Unknown keyword falls back to the INITIAL value (fill,
                    // CSS Images 3 §5.5), not to a different behaviour. The
                    // old `contain` fallback silently letterboxed anything
                    // whose object-fit failed to parse.
                    _ => ObjectFit::Fill,
                };

                // Generate image display command
                self.backgrounds.has_resources = true;
                let cmd = crate::images::render_image(
                    url,
                    container,
                    *natural_width,
                    *natural_height,
                    object_fit,
                    layout_box.style.object_position,
                    layout_box.style.object_position_offset,
                    layout_box.style.opacity,
                    layout_box.style.color,
                );

                // Replaced content is trimmed to the content edge curve
                // (CSS Backgrounds 3 §5.3): the border radius inset by the
                // border and padding beside each corner. `img { border-radius:
                // 50% }` is how most avatars are written, with no
                // `overflow: hidden` box around them.
                let radius = self.border_radius_px(layout_box);
                let (b, p) = (&dims.border, &dims.padding);
                let content_radius = BorderRadius {
                    top_left: radius.top_left.inset(b.left + p.left, b.top + p.top),
                    top_right: radius.top_right.inset(b.right + p.right, b.top + p.top),
                    bottom_right: radius
                        .bottom_right
                        .inset(b.right + p.right, b.bottom + p.bottom),
                    bottom_left: radius.bottom_left.inset(b.left + p.left, b.bottom + p.bottom),
                };
                if content_radius.is_zero() {
                    self.commands.push(cmd);
                } else {
                    self.commands.push(DisplayCommand::PushClipRounded {
                        rect: container,
                        radius: content_radius,
                    });
                    self.commands.push(cmd);
                    self.commands.push(DisplayCommand::PopClip);
                }
            }
            BoxType::FormControl(control) => {
                self.render_form_control(layout_box, control);
            }
            _ => {}
        }
    }

    /// Render a form control.
    fn render_form_control(&mut self, layout_box: &LayoutBox, control: &FormControlType) {
        let dims = &layout_box.dimensions;
        let rect = Rect {
            x: dims.content.x,
            y: dims.content.y,
            width: dims.content.width,
            height: dims.content.height,
        };

        let font_size = match layout_box.style.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };

        let text_color = layout_box.style.color;
        let bg_color = layout_box.style.background_color;
        let border_color = layout_box.style.border_top_color;
        // The control's painted frame: 1px (the UA border stand-in) unless
        // the author removed it. `border: none` on a styled search box drew
        // a 1px frame anyway and seated the text 1px right of Chrome's
        // (shelf's command input). An author width is the frame (CH2.B18c:
        // `border: 40px solid` painted a 1px hairline; Chromium 143 paints
        // 40). `Length::Zero` is the unset UA default, as in
        // `content_box_control_extra`; an author `0px` paints none. Widths
        // snap as Chromium's do (0 < w < 1 paints 1, else floor). The frame
        // is one width for all four sides, so it follows the author only
        // when the four sides agree; otherwise (e.g. `border-top: 0` on a
        // bordered input) it keeps the old frame rather than painting the
        // top side's width everywhere.
        let style = &layout_box.style;
        let side = |s: rustkit_css::BorderStyle, w: &Length| -> Option<f32> {
            if s == rustkit_css::BorderStyle::None {
                return Some(0.0);
            }
            match w {
                Length::Zero => None,
                Length::Percent(_) | Length::Auto => Some(1.0),
                w => {
                    let px = w.to_px(font_size, self.root_font_size, 0.0).max(0.0);
                    Some(if px > 0.0 && px < 1.0 { 1.0 } else { px.floor() })
                }
            }
        };
        let sides = [
            side(style.border_top_style, &style.border_top_width),
            side(style.border_right_style, &style.border_right_width),
            side(style.border_bottom_style, &style.border_bottom_width),
            side(style.border_left_style, &style.border_left_width),
        ];
        let border_width = if sides.iter().all(|s| *s == sides[0]) {
            sides[0].unwrap_or(1.0)
        } else if style.border_top_style == rustkit_css::BorderStyle::None {
            0.0
        } else {
            1.0
        };
        // The box's own decorations are the author's (CB1b). Its background
        // was painted under this by `render_background`, with its radius
        // and image layers; the control commands re-filled the box square
        // over it (chrome.html's rounded Mode select painted square). An
        // author frame, every side an explicit width, is painted here as a
        // border ring, with its radius and dashes (the new-tab button's
        // `1px dashed` painted solid); the commands' own frame is only the
        // stand-in of a control without one.
        let author_frame = sides.iter().all(|w| w.is_some_and(|w| w > 0.0));
        if author_frame {
            let widths = sides.map(|w| w.unwrap_or(0.0));
            let radius = self.border_radius_px(layout_box);
            self.paint_border_ring(&layout_box.style, rect, widths, radius);
        }
        let font_family = layout_box.style.font_family.clone();
        let font_weight = layout_box.style.font_weight.0;
        // Same resolution layout_form_control composes the box from, so the
        // painter's text seat and the box's height agree on the padding.
        // `rem` resolves against the root font: settings' `padding: 0.5rem
        // 0.75rem` read as 0 here while the box was sized with it, so every
        // select/number label sat on the control's left border.
        let root_font_size = self.root_font_size;
        let padding = {
            let px = |l: &Length| match l {
                Length::Px(v) => *v,
                Length::Em(em) => em * font_size,
                Length::Rem(rem) => rem * root_font_size,
                _ => 0.0,
            };
            [
                px(&layout_box.style.padding_top),
                px(&layout_box.style.padding_right),
                px(&layout_box.style.padding_bottom),
                px(&layout_box.style.padding_left),
            ]
        };

        match control {
            FormControlType::TextInput {
                value,
                placeholder,
                input_type,
                ..
            } => {
                // A password paints one bullet per character. Masked HERE,
                // so the value is in no display command, dump or frame.
                let password = input_type.eq_ignore_ascii_case("password");
                let value = if password {
                    value.chars().map(|_| PASSWORD_MASK).collect()
                } else {
                    value.clone()
                };
                self.commands.push(DisplayCommand::TextInput {
                    rect,
                    kind: if password {
                        TextControlKind::Password
                    } else {
                        TextControlKind::Text
                    },
                    value,
                    placeholder: placeholder.clone(),
                    font_size,
                    font_family: font_family.clone(),
                    font_weight,
                    padding,
                    text_color,
                    placeholder_color: Color::new(160, 160, 160, 1.0),
                    // The UA layer supplies the default background for form
                    // controls, so an authored `transparent` survives here
                    // instead of being replaced with white at paint time.
                    background_color: Color::TRANSPARENT,
                    border_color: if author_frame {
                        Color::TRANSPARENT
                    } else if border_color.a > 0.0 {
                        border_color
                    } else {
                        Color::new(200, 200, 200, 1.0)
                    },
                    border_width,
                    // Focus and caret come from the engine's live edit state,
                    // carried on the box via `focused_caret` (unblocked by
                    // LayoutBox::node_id).
                    focused: layout_box.focused_caret.is_some(),
                    caret_position: layout_box.focused_caret,
                    selection: layout_box.focused_selection.filter(|_| layout_box.focused_caret.is_some()),
                    spacing: text_input_spacing(&layout_box.style, font_size),
                });
            }
            FormControlType::TextArea {
                value, placeholder, ..
            } => {
                self.commands.push(DisplayCommand::TextInput {
                    rect,
                    kind: TextControlKind::TextArea,
                    value: value.clone(),
                    placeholder: placeholder.clone(),
                    font_size,
                    font_family: font_family.clone(),
                    font_weight,
                    padding,
                    text_color,
                    placeholder_color: Color::new(160, 160, 160, 1.0),
                    // The UA layer supplies the default background for form
                    // controls, so an authored `transparent` survives here
                    // instead of being replaced with white at paint time.
                    background_color: Color::TRANSPARENT,
                    border_color: if author_frame {
                        Color::TRANSPARENT
                    } else if border_color.a > 0.0 {
                        border_color
                    } else {
                        Color::new(200, 200, 200, 1.0)
                    },
                    border_width,
                    focused: layout_box.focused_caret.is_some(),
                    caret_position: layout_box.focused_caret,
                    selection: layout_box.focused_selection.filter(|_| layout_box.focused_caret.is_some()),
                    spacing: text_input_spacing(&layout_box.style, font_size),
                });
            }
            FormControlType::Button { label, .. } => {
                self.commands.push(DisplayCommand::Button {
                    rect,
                    label: label.clone(),
                    font_size,
                    font_family: font_family.clone(),
                    font_weight,
                    padding,
                    text_color: if text_color.a > 0.0 {
                        text_color
                    } else {
                        Color::BLACK
                    },
                    // ButtonFace comes from the UA style (engine), so an
                    // authored `transparent` survives here (CH2.B3).
                    background_color: Color::TRANSPARENT,
                    border_color: if author_frame {
                        Color::TRANSPARENT
                    } else if border_color.a > 0.0 {
                        border_color
                    } else {
                        Color::new(180, 180, 180, 1.0)
                    },
                    border_width,
                    border_radius: 4.0,
                    pressed: false,
                    focused: false,
                });
            }
            FormControlType::Checkbox { checked } => {
                // Draw checkbox as a small rect with optional checkmark
                let check_color = if *checked {
                    text_color
                } else {
                    Color::TRANSPARENT
                };
                self.commands.push(DisplayCommand::SolidColor(
                    if bg_color.a > 0.0 {
                        bg_color
                    } else {
                        Color::WHITE
                    },
                    rect,
                ));
                self.commands.push(DisplayCommand::Border {
                    color: Color::new(150, 150, 150, 1.0),
                    rect,
                    top: 1.0,
                    right: 1.0,
                    bottom: 1.0,
                    left: 1.0,
                });
                if *checked {
                    // Draw a simple checkmark using lines (simplified)
                    let inner = Rect {
                        x: rect.x + 3.0,
                        y: rect.y + 3.0,
                        width: rect.width - 6.0,
                        height: rect.height - 6.0,
                    };
                    self.commands
                        .push(DisplayCommand::SolidColor(check_color, inner));
                }
            }
            FormControlType::Radio { checked, .. } => {
                // Draw radio as a circle (using ellipse)
                self.commands.push(DisplayCommand::FillEllipse {
                    rect,
                    color: if bg_color.a > 0.0 {
                        bg_color
                    } else {
                        Color::WHITE
                    },
                });
                // Outer ring
                self.commands.push(DisplayCommand::StrokeCircle {
                    cx: rect.x + rect.width / 2.0,
                    cy: rect.y + rect.height / 2.0,
                    radius: rect.width / 2.0 - 1.0,
                    color: Color::new(150, 150, 150, 1.0),
                    width: 1.0,
                });
                if *checked {
                    // Inner dot
                    self.commands.push(DisplayCommand::FillCircle {
                        cx: rect.x + rect.width / 2.0,
                        cy: rect.y + rect.height / 2.0,
                        radius: rect.width / 4.0,
                        color: text_color,
                    });
                }
            }
            FormControlType::Select {
                options,
                selected,
                size,
                ..
            } if *size > 1 => {
                self.commands.push(DisplayCommand::ListBox {
                    rect,
                    options: options.clone(),
                    selected: selected.clone(),
                    row_height: list_box_row_height(font_size),
                    font_size,
                    font_family: font_family.clone(),
                    font_weight,
                    text_color,
                    background_color: Color::TRANSPARENT,
                    border_color: if author_frame {
                        Color::TRANSPARENT
                    } else if border_color.a > 0.0 {
                        border_color
                    } else {
                        Color::new(200, 200, 200, 1.0)
                    },
                    border_width,
                });
            }
            FormControlType::Select {
                options,
                selected_index,
                ..
            } => {
                // A drop-down: the selected option's label, and the arrow
                // the painter draws for `MenuList`.
                let display_text = selected_index
                    .and_then(|i| options.get(i))
                    .cloned()
                    .unwrap_or_default();

                // `appearance: none` drops the native parts, the arrow and
                // the label's 4px inset: the label paints as a text field's
                // value does (Chrome 148, form_control_decoration_tests).
                let kind = if layout_box.style.appearance == rustkit_css::Appearance::None {
                    TextControlKind::Text
                } else {
                    TextControlKind::MenuList
                };
                self.commands.push(DisplayCommand::TextInput {
                    rect,
                    kind,
                    value: display_text,
                    placeholder: String::new(),
                    font_size,
                    font_family: font_family.clone(),
                    font_weight,
                    padding,
                    text_color,
                    placeholder_color: Color::new(160, 160, 160, 1.0),
                    // The UA layer supplies the default background for form
                    // controls, so an authored `transparent` survives here
                    // instead of being replaced with white at paint time.
                    background_color: Color::TRANSPARENT,
                    border_color: if author_frame {
                        Color::TRANSPARENT
                    } else if border_color.a > 0.0 {
                        border_color
                    } else {
                        Color::new(200, 200, 200, 1.0)
                    },
                    border_width,
                    focused: false,
                    caret_position: None,
                    selection: None,
                    spacing: crate::forms::TextInputSpacing::default(),
                });
            }
        }
    }
}

/// Per-character pair kerning for `text` in `font_family` (a CSS family list), as page text
/// is kerned (`TextShaper::pair_kerning`); zeros where it is not measured (not macOS). Text
/// controls add it to their per-character advances (INPUT-PAIR-KERNING).
pub fn text_pair_kerning(text: &str, font_family: &str, font_size: f32, font_weight: u16) -> Vec<f32> {
    #[cfg(target_os = "macos")]
    {
        TextShaper::new().pair_kerning(
            text,
            &FontFamilyChain::from_css_value(font_family),
            rustkit_css::FontWeight(font_weight),
            font_size,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (font_family, font_size, font_weight);
        vec![0.0; text.chars().count()]
    }
}

/// Measure text using the text shaper.
///
/// This provides accurate text measurement using DirectWrite on Windows.
pub fn measure_text_advanced(
    text: &str,
    font_family: &str,
    font_size: f32,
    font_weight: rustkit_css::FontWeight,
    font_style: rustkit_css::FontStyle,
) -> TextMetrics {
    measure_text_with_spacing(
        text,
        font_family,
        font_size,
        font_weight,
        font_style,
        0.0,
        0.0,
    )
}

/// Entries the per-thread text-measurement memo of
/// [`measure_text_with_spacing`] holds in its clock, plus `cap / 16` recently
/// turned-away ones; past it, entries are evicted one at a time
/// (`text_memo`), never all at once. An entry is about 200 bytes (a 64-byte
/// key in an `Rc`, 40 bytes of metrics, map and ring slots, the text and
/// family name on the heap): about 3.5 MB per thread when full of short
/// strings.
pub(crate) const TEXT_MEASURE_MEMO_CAP: usize = 16384;

/// The text-measure memo's key (TEXT-MEMO-KEY): the text, the family name
/// and the numbers that select a measurement. Owned only when stored; a
/// lookup borrows the strings ([`MeasureKeyLike`]).
#[derive(PartialEq, Eq)]
struct MeasureKey {
    text: String,
    family: String,
    nums: MeasureNums,
}

/// Size, weight, style, letter and word spacing, as bits.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MeasureNums(u32, u16, u8, u32, u32);

/// One view of a measure key, owned or borrowed: both hash and compare
/// through `parts`, so a borrowed probe finds the owned entry.
trait MeasureKeyLike {
    fn parts(&self) -> (&str, &str, MeasureNums);
}

impl MeasureKeyLike for MeasureKey {
    fn parts(&self) -> (&str, &str, MeasureNums) {
        (&self.text, &self.family, self.nums)
    }
}

impl MeasureKeyLike for (&str, &str, MeasureNums) {
    fn parts(&self) -> (&str, &str, MeasureNums) {
        *self
    }
}

impl std::hash::Hash for MeasureKey {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.parts().hash(h)
    }
}

impl std::hash::Hash for dyn MeasureKeyLike + '_ {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.parts().hash(h)
    }
}

impl PartialEq for dyn MeasureKeyLike + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn MeasureKeyLike + '_ {}

impl<'a> std::borrow::Borrow<dyn MeasureKeyLike + 'a> for std::rc::Rc<MeasureKey> {
    fn borrow(&self) -> &(dyn MeasureKeyLike + 'a) {
        &**self
    }
}

/// Measure text using the text shaper with letter-spacing and word-spacing.
///
/// This provides accurate text measurement using DirectWrite on Windows,
/// with support for CSS letter-spacing and word-spacing properties.
///
/// Results are memoised per thread. Intrinsic sizing (flex and grid
/// min/max-content, shrink-to-fit) walks the same subtree once per ancestor
/// that asks, so a deep flex page measures each word dozens of times:
/// netflix spent 17 s of its first layout in Core Text shaping, reached
/// from `own_min_content_width` / `own_max_content_width` again and again.
/// The answer depends only on the arguments and on the installed
/// `@font-face` set, so entries are dropped whenever that set changes.
pub fn measure_text_with_spacing(
    text: &str,
    font_family: &str,
    font_size: f32,
    font_weight: rustkit_css::FontWeight,
    font_style: rustkit_css::FontStyle,
    letter_spacing: f32,
    word_spacing: f32,
) -> TextMetrics {
    use std::cell::RefCell;

    thread_local! {
        static MEMO: RefCell<text_memo::TextMemo<MeasureKey, TextMetrics>> =
            RefCell::new(text_memo::TextMemo::new(TEXT_MEASURE_MEMO_CAP));
    }

    let generation = rustkit_text::webfonts::generation();
    let nums = MeasureNums(
        font_size.to_bits(),
        font_weight.0,
        font_style as u8,
        letter_spacing.to_bits(),
        word_spacing.to_bits(),
    );
    // Looked up by the borrowed text and family name: only a miss builds the
    // owned key it stores (TEXT-MEMO-KEY).
    let probe = (text, font_family, nums);
    let cached = MEMO.with(|m| {
        let mut m = m.borrow_mut();
        m.sync_generation(generation);
        m.get_by(&probe as &dyn MeasureKeyLike)
    });
    if let Some(metrics) = cached {
        return metrics;
    }
    #[cfg(test)]
    TEXT_MEASURE_KEYS.with(|n| n.set(n.get() + 1));
    let key = MeasureKey { text: text.to_string(), family: font_family.to_string(), nums };
    let metrics = shape_text_metrics(
        text,
        font_family,
        font_size,
        font_weight,
        font_style,
        letter_spacing,
        word_spacing,
    );
    MEMO.with(|m| m.borrow_mut().insert(key, metrics.clone()));
    metrics
}

#[cfg(test)]
thread_local! {
    /// Uncached text measurements on this thread (see
    /// `measure_text_with_spacing`).
    static TEXT_SHAPES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Owned memo keys `measure_text_with_spacing` built on this thread (a
    /// copy of the text and of the family name each): TEXT-MEMO-KEY.
    pub(crate) static TEXT_MEASURE_KEYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Shape `text` and return its metrics (uncached; see
/// `measure_text_with_spacing`).
fn shape_text_metrics(
    text: &str,
    font_family: &str,
    font_size: f32,
    font_weight: rustkit_css::FontWeight,
    font_style: rustkit_css::FontStyle,
    letter_spacing: f32,
    word_spacing: f32,
) -> TextMetrics {
    #[cfg(test)]
    TEXT_SHAPES.with(|n| n.set(n.get() + 1));

    let shaper = TextShaper::new();
    let chain = FontFamilyChain::from_css_value(font_family);

    match shaper.shape(
        text,
        &chain,
        font_weight,
        font_style,
        rustkit_css::FontStretch::Normal,
        font_size,
    ) {
        Ok(mut run) => {
            // Apply letter-spacing and word-spacing
            run.apply_spacing(letter_spacing, word_spacing);
            run.metrics
        }
        Err(_) => {
            // Fallback to simple measurement with spacing
            let mut metrics = measure_text_simple(text, font_size);
            // Apply letter-spacing (one per character)
            let char_count = text.chars().count();
            metrics.width += letter_spacing * char_count as f32;
            // Apply word-spacing (one per whitespace)
            let space_count = text.chars().filter(|c| c.is_whitespace()).count();
            metrics.width += word_spacing * space_count as f32;
            metrics
        }
    }
}

/// A text control's [`forms::TextInputSpacing`]: its style's spacing in px
/// at `font_size`, and its `text-transform`.
fn text_input_spacing(style: &rustkit_css::ComputedStyle, font_size: f32) -> crate::forms::TextInputSpacing {
    let (letter_spacing, word_spacing) = style_spacing_px(style, font_size);
    crate::forms::TextInputSpacing { letter_spacing, word_spacing, text_transform: style.text_transform }
}

/// `style`'s `letter-spacing` and `word-spacing` in px at `font_size`.
fn style_spacing_px(style: &rustkit_css::ComputedStyle, font_size: f32) -> (f32, f32) {
    let px = |l: &Length| match *l {
        Length::Px(px) => px,
        Length::Em(em) => em * font_size,
        Length::Rem(rem) => rem * rustkit_css::root_font_px(),
        _ => 0.0,
    };
    (px(&style.letter_spacing), px(&style.word_spacing))
}

/// The position-independent part of a text command. Retain this instead
/// of the shaper's temporary glyphs. Placement, selection, ellipsis,
/// decoration and colour still come from the current display list.
#[derive(Clone, Debug, Default)]
struct PaintedLine {
    advances: Option<Vec<f32>>,
    faces: Option<Vec<rustkit_text::GlyphFace>>,
    run: Option<std::sync::Arc<GlyphRun>>,
    // Ellipsis uses the first glyph even when there is no 1:1 projection.
    first_face: Option<rustkit_text::GlyphFace>,
}

impl PaintedLine {
    fn new(text: &str, shaped: &ShapedRun, justify_space: f32) -> Self {
        let mut advances = char_advances_of(shaped);
        if justify_space > 0.0 {
            if let Some(adv) = advances.as_mut() {
                for (a, c) in adv.iter_mut().zip(text.chars()) {
                    if TextLine::is_word_separator(c) {
                        *a += justify_space;
                    }
                }
            }
        }
        Self {
            advances,
            faces: char_faces_of(shaped),
            run: GlyphRun::freeze(shaped, justify_space).map(std::sync::Arc::new),
            first_face: shaped.glyphs.first().map(|g| g.face),
        }
    }

    fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        self.advances.as_ref().map_or(0, |v| v.capacity() * size_of::<f32>())
            + self.faces.as_ref().map_or(0, |v| v.capacity() * size_of::<rustkit_text::GlyphFace>())
            + self.run.as_ref().map_or(0, |r| {
                size_of::<GlyphRun>() + 2 * size_of::<usize>() + r.face.postscript_name.capacity()
                    + r.glyphs.capacity() * size_of::<RunGlyph>()
                    + r.variations.capacity() * size_of::<(u32, f32)>()
                    + r.language.as_ref().map_or(0, String::capacity)
            })
    }
}

/// `paint_line`'s whole input and the web-font generation.
struct LineRunKey {
    text: String,
    family: String,
    weight: u16,
    style: rustkit_css::FontStyle,
    stretch: rustkit_css::FontStretch,
    size: u32,
    letter_spacing: u32,
    word_spacing: u32,
    justify_space: u32,
    generation: u64,
}

thread_local! {
    pub(crate) static LINE_RUN_MEMO: std::cell::RefCell<pass_memo::PassMemo<LineRunKey, PaintedLine>> =
        std::cell::RefCell::new(pass_memo::PassMemo::new(&text::TEXT_PASS_MEMO_BUDGET));
}

/// The view whose display list is built now (PASS-MEMO): painted lines it does not repeat from
/// its last list are dropped after this one. The engine calls it once per display list.
pub fn begin_paint_pass(owner: u64) {
    LINE_RUN_MEMO.with(|m| m.borrow_mut().begin(owner));
}

/// The view whose layout pass starts now (PASS-MEMO); see [`text::begin_layout_pass`].
pub fn begin_layout_pass(owner: u64) {
    text::begin_layout_pass(owner);
    if tracing::enabled!(tracing::Level::DEBUG) {
        let (bytes, evictions) = text::pass_memo_budget();
        let (wrap_hits, wrap_misses) = text::wrap_memo_counts();
        let (line_hits, line_misses) = line_run_memo_counts();
        tracing::debug!(
            owner, bytes, evictions, wrap_hits, wrap_misses, line_hits, line_misses,
            "pass memo: layout pass begins"
        );
    }
}

/// This thread's line-run memo hits and misses so far (PASS-MEMO).
pub fn line_run_memo_counts() -> (u64, u64) {
    LINE_RUN_MEMO.with(|m| m.borrow().counts())
}

/// One line of `text` shaped in `style`, letter/word-spacing applied: the
/// single shape call behind `shape_line_advances` and `shape_line_run`.
/// Kept between display lists (PASS-MEMO, TEXT-RELAYOUT): a line a relayout
/// did not change is not shaped again; the key is compared in full.
fn paint_line(
    text: &str,
    style: &rustkit_css::ComputedStyle,
    font_size: f32,
    justify_space: f32,
) -> Option<PaintedLine> {
    let fresh = || {
        shape_line_uncached(text, style, font_size)
            .map(|s| PaintedLine::new(text, &s, justify_space))
    };
    if !text::pass_memo_on() {
        return fresh();
    }
    use std::hash::{Hash, Hasher};
    let (letter_spacing, word_spacing) = style_spacing_px(style, font_size);
    let generation = rustkit_text::webfonts::generation();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    style.font_family.hash(&mut h);
    style.font_weight.0.hash(&mut h);
    std::mem::discriminant(&style.font_style).hash(&mut h);
    std::mem::discriminant(&style.font_stretch).hash(&mut h);
    font_size.to_bits().hash(&mut h);
    letter_spacing.to_bits().hash(&mut h);
    word_spacing.to_bits().hash(&mut h);
    justify_space.to_bits().hash(&mut h);
    generation.hash(&mut h);
    let hash = h.finish();
    let matches = |k: &LineRunKey| {
        k.text == text
            && k.family == style.font_family
            && k.weight == style.font_weight.0
            && k.style == style.font_style
            && k.stretch == style.font_stretch
            && k.size == font_size.to_bits()
            && k.letter_spacing == letter_spacing.to_bits()
            && k.word_spacing == word_spacing.to_bits()
            && k.justify_space == justify_space.to_bits()
            && k.generation == generation
    };
    if let Some(run) = LINE_RUN_MEMO.with(|m| m.borrow_mut().get(hash, matches)) {
        if text::pass_memo_mode() == text::PassMemoMode::Verify {
            match fresh() {
                Some(fresh) => text::verify_pass_memo_hit("line-run", text, &run, &fresh),
                None => panic!(
                    "PASS-MEMO verify: the line-run memo answered {text:?} but the uncached shape \
                     failed"
                ),
            }
        }
        return Some(run);
    }
    let run = fresh()?;
    if rustkit_text::webfonts::generation() == generation {
        use std::mem::size_of;
        let bytes = size_of::<LineRunKey>() + text.len() + style.font_family.len() + 64
            + size_of::<PaintedLine>() + run.heap_bytes();
        let key = LineRunKey {
            text: text.to_owned(),
            family: style.font_family.clone(),
            weight: style.font_weight.0,
            style: style.font_style,
            stretch: style.font_stretch,
            size: font_size.to_bits(),
            letter_spacing: letter_spacing.to_bits(),
            word_spacing: word_spacing.to_bits(),
            justify_space: justify_space.to_bits(),
            generation,
        };
        if text::pass_memo_room(bytes) {
            LINE_RUN_MEMO.with(|m| m.borrow_mut().insert(hash, key, run.clone(), bytes));
        }
    }
    Some(run)
}

fn shape_line_uncached(
    text: &str,
    style: &rustkit_css::ComputedStyle,
    font_size: f32,
) -> Option<ShapedRun> {
    let (letter_spacing, word_spacing) = style_spacing_px(style, font_size);
    let shaper = TextShaper::new();
    let chain = FontFamilyChain::from_css_value(&style.font_family);
    let mut run = shaper
        .shape(
            text,
            &chain,
            style.font_weight,
            style.font_style,
            style.font_stretch,
            font_size,
        )
        .ok()?;
    run.apply_spacing(letter_spacing, word_spacing);
    Some(run)
}

/// The per-character projection of a shaped line: `None` when a glyph is
/// not one character (the vector cannot describe it).
fn char_advances_of(run: &ShapedRun) -> Option<Vec<f32>> {
    if run.glyphs.len() != run.text.chars().count() {
        return None;
    }
    Some(run.glyphs.iter().map(|g| g.advance).collect())
}

/// Per-CHAR faces from the layout shaper (FACE CONTRACT), parallel to
/// `char_advances_of` and `None` in the same cases.
fn char_faces_of(run: &ShapedRun) -> Option<Vec<rustkit_text::GlyphFace>> {
    if run.glyphs.len() != run.text.chars().count() {
        return None;
    }
    Some(run.glyphs.iter().map(|g| g.face).collect())
}

/// Per-CHAR advances from the layout shaper, letter/word-spacing applied
/// (ADVANCE CONTRACT, text-stack unification 2026-07-11). Returns None when
/// shaping fails or when glyph count != char count (ligature clusters) — the
/// renderer then falls back to its own advances instead of misaligning.
pub fn shape_line_advances(
    text: &str,
    style: &rustkit_css::ComputedStyle,
    font_size: f32,
) -> Option<Vec<f32>> {
    paint_line(text, style, font_size, 0.0)?.advances
}

/// The frozen run for one line of `text` in `style` (SHAPED-RUN CONTRACT,
/// slice S0): the shape `shape_line_advances` projects, kept whole.
/// `justify_space` is added to each word separator before the freeze.
/// `None` when shaping fails or the run is outside the slice
/// (`GlyphRun::freeze`).
pub fn shape_line_run(
    text: &str,
    style: &rustkit_css::ComputedStyle,
    font_size: f32,
    justify_space: f32,
) -> Option<GlyphRun> {
    paint_line(text, style, font_size, justify_space)?
        .run
        .map(std::sync::Arc::unwrap_or_clone)
}

/// Simple text measurement (fallback when shaping is unavailable).
pub fn measure_text_simple(text: &str, font_size: f32) -> TextMetrics {
    // Approximate metrics based on font size
    // Typical Latin font has ~0.5em average character width
    let avg_char_width = font_size * 0.5;
    let width = text.chars().count() as f32 * avg_char_width;

    TextMetrics {
        width,
        ..TextMetrics::with_font_size(font_size)
    }
}

/// Measure text (simplified - uses average character width approximation).
///
/// For more accurate measurement, use `measure_text_advanced`.
#[deprecated(
    since = "0.1.0",
    note = "Use measure_text_advanced for accurate measurement"
)]
pub fn measure_text(text: &str, _font_family: &str, font_size: f32) -> text::TextMetrics {
    measure_text_simple(text, font_size)
}

/// The box an outline goes around: the border box, and for an inline box
/// what its inline content reaches as well.
fn outline_box(layout_box: &LayoutBox) -> Rect {
    let mut rect = layout_box.dimensions.border_box();
    // A table's ring goes around its wrapper: the grid and its captions'
    // margin boxes (Chromium).
    if matches!(layout_box.style.display, rustkit_css::Display::Table | rustkit_css::Display::InlineTable) {
        for caption in &layout_box.children {
            if caption.style.display == rustkit_css::Display::TableCaption {
                let reach = caption.dimensions.margin_box();
                let (right, bottom) = (rect.right().max(reach.right()), rect.bottom().max(reach.bottom()));
                rect.x = rect.x.min(reach.x);
                rect.y = rect.y.min(reach.y);
                rect.width = right - rect.x;
                rect.height = bottom - rect.y;
            }
        }
    }
    if matches!(layout_box.box_type, BoxType::Inline) {
        for child in &layout_box.children {
            if child.position == Position::Static && child.float == Float::None {
                let reach = outline_box(child);
                let (right, bottom) = (rect.right().max(reach.right()), rect.bottom().max(reach.bottom()));
                rect.x = rect.x.min(reach.x);
                rect.y = rect.y.min(reach.y);
                rect.width = right - rect.x;
                rect.height = bottom - rect.y;
            }
        }
    }
    rect
}

fn inset(rect: Rect, by: f32) -> Rect {
    Rect::new(
        rect.x + by,
        rect.y + by,
        (rect.width - 2.0 * by).max(0.0),
        (rect.height - 2.0 * by).max(0.0),
    )
}

fn at_least(corner: CornerRadius, r: f32) -> CornerRadius {
    CornerRadius { h: corner.h.max(r), v: corner.v.max(r) }
}

fn shrunk(radius: BorderRadius, by: f32) -> BorderRadius {
    let less = |c: CornerRadius| CornerRadius { h: (c.h - by).max(0.0), v: (c.v - by).max(0.0) };
    BorderRadius {
        top_left: less(radius.top_left),
        top_right: less(radius.top_right),
        bottom_right: less(radius.bottom_right),
        bottom_left: less(radius.bottom_left),
    }
}

/// The dark and the light side of Chromium's `inset`/`outset`/`groove`/`ridge`.
/// The dark is the colour less a third of its brightness (each channel in
/// 256ths, floored), which takes a very dark colour to black; the light side
/// is the colour itself, unless that is nearly black, when it is brightened
/// by a third. Black's light side is 0x545454. Read off Chromium's frames on
/// eight colours.
fn three_d_colors(color: Color) -> (Color, Color) {
    let channels = [color.r, color.g, color.b].map(|c| c as f32 / 255.0);
    let value = channels.iter().cloned().fold(0.0_f32, f32::max);
    let scaled = |multiplier: f32| {
        let [r, g, b] = channels.map(|c| ((c * multiplier * 256.0).floor()).min(255.0) as u8);
        Color { r, g, b, a: color.a }
    };
    let dark = if value > 0.33 { scaled((value - 0.33) / value) } else { Color { r: 0, g: 0, b: 0, a: color.a } };
    let squared: i32 = [color.r, color.g, color.b].iter().map(|c| (*c as i32).pow(2)).sum();
    let light = if value <= 0.0 {
        Color { r: 0x54, g: 0x54, b: 0x54, a: color.a }
    } else if squared < 3 * 0x20 * 0x20 {
        scaled((value + 0.33).min(1.0) / value)
    } else {
        color
    };
    (dark, light)
}

/// A ring `width` thick inside `outer`, colours top, right, bottom, left.
/// Its parts do not overlap: a translucent ring blends once at the corners.
fn outline_ring(
    out: &mut Vec<DisplayCommand>,
    outer: Rect,
    width: f32,
    colors: [Color; 4],
    radius: BorderRadius,
) {
    if !radius.is_zero() {
        out.push(DisplayCommand::RoundedBorder {
            rect: outer,
            widths: [width; 4],
            colors,
            radius: radius.fitted(outer.width, outer.height),
        });
        return;
    }
    let (x, y, w, h) = (outer.x, outer.y, outer.width, outer.height);
    let (across, down) = (width.min(w / 2.0), width.min(h / 2.0));
    if colors.iter().all(|c| *c == colors[0]) {
        let strips = [
            Rect::new(x, y, w, down),
            Rect::new(x, y + h - down, w, down),
            Rect::new(x, y + down, across, h - 2.0 * down),
            Rect::new(x + w - across, y + down, across, h - 2.0 * down),
        ];
        for strip in strips {
            if strip.width > 0.0 && strip.height > 0.0 {
                out.push(DisplayCommand::SolidColor(colors[0], strip));
            }
        }
        return;
    }
    // Sides of different colours meet on the diagonal.
    let (l, t, r, b) = (x, y, x + w, y + h);
    let (il, it, ir, ib) = (l + across, t + down, r - across, b - down);
    let sides = [
        vec![(l, t), (r, t), (ir, it), (il, it)],
        vec![(r, t), (r, b), (ir, ib), (ir, it)],
        vec![(r, b), (l, b), (il, ib), (ir, ib)],
        vec![(l, b), (l, t), (il, it), (il, ib)],
    ];
    for (points, color) in sides.into_iter().zip(colors) {
        out.push(DisplayCommand::FillPolygon { points, color });
    }
}

/// A dashed or dotted ring, side by side. A dash outside `visible` (what
/// the clips let through) is not drawn: a long list of dashed rows in a
/// scroller drew every dash of every row (#867 R1).
fn outline_dashes(
    out: &mut Vec<DisplayCommand>,
    outer: Rect,
    width: f32,
    color: Color,
    style: rustkit_css::BorderStyle,
    visible: Option<Rect>,
) {
    let shows = |r: &Rect| {
        visible.is_none_or(|v| r.x < v.right() && r.right() > v.x && r.y < v.bottom() && r.bottom() > v.y)
    };
    let (x, y, w, h) = (outer.x, outer.y, outer.width, outer.height);
    let (across, down) = (width.min(w / 2.0), width.min(h / 2.0));
    for (strip, horizontal) in [
        (Rect::new(x, y, w, down), true),
        (Rect::new(x, y + h - down, w, down), true),
        (Rect::new(x, y + down, across, h - 2.0 * down), false),
        (Rect::new(x + w - across, y + down, across, h - 2.0 * down), false),
    ] {
        let length = if horizontal { strip.width } else { strip.height };
        if length <= 0.0 || !shows(&strip) {
            continue;
        }
        let Some((dash, gap)) = border_dash_pattern(style, width, length) else {
            out.push(DisplayCommand::SolidColor(color, strip));
            continue;
        };
        let mut at = 0.0;
        while at < length - 0.01 {
            let run = dash.min(length - at);
            let rect = if horizontal {
                Rect::new(strip.x + at, strip.y, run, strip.height)
            } else {
                Rect::new(strip.x, strip.y + at, strip.width, run)
            };
            if shows(&rect) {
                out.push(DisplayCommand::SolidColor(color, rect));
            }
            at += dash + gap;
        }
    }
}

/// Blink's dash pattern for one border side of `length` px
/// (`StrokeData::SetupPaintDashPathEffect` + `SelectBestDashGap`): a dashed
/// side draws dashes of 2x its thickness with 1x gaps (3x / 2x under 3px),
/// a dotted side 1x / 1x; the gap is then stretched or squeezed so the side
/// starts AND ends on a whole dash, choosing the dash count whose gap is
/// nearest the nominal one. A side too short for two dashes paints solid.
/// Returns `(dash, gap)`, or `None` for a solid side.
///
/// Thick dotted borders are round dots in Chrome; they are square here.
fn border_dash_pattern(
    style: rustkit_css::BorderStyle,
    thickness: f32,
    length: f32,
) -> Option<(f32, f32)> {
    let (dash, gap) = match style {
        // `None` never reaches paint with a width (the cascade zeroes it).
        rustkit_css::BorderStyle::Solid | rustkit_css::BorderStyle::None => return None,
        rustkit_css::BorderStyle::Dashed if thickness < 3.0 => (thickness * 3.0, thickness * 2.0),
        rustkit_css::BorderStyle::Dashed => (thickness * 2.0, thickness),
        rustkit_css::BorderStyle::Dotted => (thickness, thickness),
    };
    if dash <= 0.0 || length <= dash * 2.0 {
        return None;
    }
    let min_dashes = ((length + gap) / (dash + gap)).floor();
    let max_dashes = min_dashes + 1.0;
    let min_gap = if min_dashes > 1.0 {
        (length - min_dashes * dash) / (min_dashes - 1.0)
    } else {
        f32::INFINITY
    };
    let max_gap = (length - max_dashes * dash) / (max_dashes - 1.0);
    let best = if max_gap <= 0.0 || (min_gap - gap).abs() < (max_gap - gap).abs() {
        min_gap
    } else {
        max_gap
    };
    Some((dash, best))
}

/// PAINT-0 seating probe gate (forensics 2026-07-16-paint0-glyph-seat).
/// RUSTKIT_PAINT_PROBE=1 logs the layout half of the glyph seating chain
/// (line_height -> half_leading -> y_cmd) so flat-1.2 and metrics-normal
/// builds can be diffed line-by-line. Zero cost when off.
fn paint0_probe() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RUSTKIT_PAINT_PROBE").as_deref() == Ok("1"))
}


#[cfg(test)]
mod paint_list_tests;
#[cfg(test)]
mod inline_float_tests;
#[cfg(test)]
mod layout_core_tests;
#[cfg(test)]
mod hit_stack_tests;
#[cfg(test)]
mod object_fit_default_tests;
#[cfg(test)]
mod object_fit_paint_quad_tests;
#[cfg(test)]
mod w3_zero_width_wrap_tests;
#[cfg(test)]
mod inline_fragment_union_tests;
#[cfg(test)]
mod border_radius_emit_tests;
#[cfg(test)]
mod seam_kern_tests;
#[cfg(test)]
mod mask_paint_tests;
#[cfg(test)]
mod overlay_hit_tests;

thread_local! {
    /// Boxes laid out on this thread since the last [`take_layout_visits`]: one per call of
    /// `layout_with_collapse_in` or `layout_with_percent_base`. A box laid out k times in one pass
    /// counts k, so `visits / boxes` is the pass's re-layout multiplicity (LAT21: walmart ran
    /// ~160 visits per box).
    static LAYOUT_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline]
fn count_layout_visit() {
    LAYOUT_VISITS.with(|n| n.set(n.get() + 1));
}

std::thread_local! {
    /// Calls of `collapses_through` and `holds_float` on this thread: the margin-collapse walk's work
    /// (a deep chain of blocks once made it grow with the fourth power of the depth).
    static MARGIN_WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline]
fn count_margin_walk() {
    MARGIN_WALKS.with(|n| n.set(n.get() + 1));
}

/// Calls of the margin-collapse walk (`collapses_through`, `holds_float`) on this thread so far.
pub fn margin_walks() -> u64 {
    MARGIN_WALKS.with(|n| n.get())
}

/// The number of box layouts on this thread since the last call, and a fresh count.
pub fn take_layout_visits() -> u64 {
    LAYOUT_VISITS.with(|n| n.replace(0))
}

thread_local! {
    /// Flex containers laid out on this thread since the last [`take_flex_layouts`] (FLEX-MEMO):
    /// each run of the flex algorithm counts one; a layout the memo restores does not.
    static FLEX_LAYOUTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[inline]
pub(crate) fn count_flex_layout() {
    FLEX_LAYOUTS.with(|n| n.set(n.get() + 1));
}

/// The number of flex-container layouts on this thread since the last call, and a fresh count.
pub fn take_flex_layouts() -> u64 {
    FLEX_LAYOUTS.with(|n| n.replace(0))
}
