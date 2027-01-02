//! The CSS-wide keywords (CSS Cascade 5 §7.3): `inherit`, `initial`,
//! `unset`, `revert` and `revert-layer`, for every property and for `all`.
//!
//! Each keyword copies the property's fields from another style: the parent's,
//! the initial one, the UA sheet's, or the author stylesheets' as they stood
//! before the `style` attribute. So a property needs one arm in [`copy`] and
//! has all five. `css_wide_tests` reads the property names out of
//! `apply_style_property_with_weight` and fails for one with no arm here.

use super::*;
use rustkit_css::Length;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CssWide {
    Inherit,
    Initial,
    Unset,
    Revert,
    RevertLayer,
}

impl CssWide {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        // The keywords are 5 to 12 bytes: most values stop here.
        if !(5..=12).contains(&value.len()) {
            return None;
        }
        [
            ("inherit", Self::Inherit),
            ("initial", Self::Initial),
            ("unset", Self::Unset),
            ("revert", Self::Revert),
            ("revert-layer", Self::RevertLayer),
        ]
        .into_iter()
        .find_map(|(name, keyword)| value.eq_ignore_ascii_case(name).then_some(keyword))
    }
}

thread_local! {
    static INITIAL: std::rc::Rc<ComputedStyle> = std::rc::Rc::new(initial_style());
    /// The element's style as the UA sheet left it, for `revert`. Taken only
    /// when a matched rule or the `style` attribute says `revert`.
    static UA_STYLE: std::cell::RefCell<Option<Box<ComputedStyle>>> = const { std::cell::RefCell::new(None) };
    /// As the author stylesheets' normal rules left it, for `revert-layer`
    /// in the `style` attribute.
    static AUTHOR_STYLE: std::cell::RefCell<Option<Box<ComputedStyle>>> = const { std::cell::RefCell::new(None) };
}

/// Every property at its initial value. `ComputedStyle::new` differs where
/// its Rust default stands for "not declared": `display` and the borders.
fn initial_style() -> ComputedStyle {
    let mut style = ComputedStyle::new();
    style.display = rustkit_css::Display::Inline;
    for (width, side_style, _) in border_sides_mut(&mut style) {
        *width = Length::Px(3.0);
        *side_style = rustkit_css::BorderStyle::None;
    }
    style
}

/// Holds the two snapshots for one element's (or pseudo-element's) cascade.
pub(crate) struct CssWideScope {
    ua: Option<Box<ComputedStyle>>,
    author: Option<Box<ComputedStyle>>,
}

impl CssWideScope {
    pub(crate) fn enter() -> Self {
        Self {
            ua: UA_STYLE.with(|c| c.replace(None)),
            author: AUTHOR_STYLE.with(|c| c.replace(None)),
        }
    }

    pub(crate) fn note_ua(style: &ComputedStyle) {
        UA_STYLE.with(|c| *c.borrow_mut() = Some(Box::new(style.clone())));
    }

    pub(crate) fn note_author(style: &ComputedStyle) {
        AUTHOR_STYLE.with(|c| *c.borrow_mut() = Some(Box::new(style.clone())));
    }
}

impl Drop for CssWideScope {
    fn drop(&mut self) {
        UA_STYLE.with(|c| *c.borrow_mut() = self.ua.take());
        AUTHOR_STYLE.with(|c| *c.borrow_mut() = self.author.take());
    }
}

/// Whether a `style` attribute may hold `revert` or `revert-layer`.
pub(crate) fn mentions_revert(style_attr: &str) -> bool {
    style_attr.as_bytes().windows(6).any(|w| w.eq_ignore_ascii_case(b"revert"))
}

/// What `all` sets (CSS Cascade 5 §3.2): everything but `direction`,
/// `unicode-bidi` and custom properties. Shorthands stand for their
/// longhands. The tests check it reaches every field a property writes.
pub(crate) const ALL_PROPERTIES: &[&str] = &[
    "align-content", "align-items", "align-self", "animation", "appearance", "aspect-ratio",
    "backdrop-filter", "background", "border", "border-collapse", "border-radius",
    "border-spacing", "bottom", "box-shadow", "box-sizing", "clear", "clip", "clip-path", "color",
    "column-count", "columns", "contain", "container", "content", "content-visibility",
    "counter-increment", "counter-reset", "counter-set", "cursor",
    "display", "filter", "flex", "flex-direction", "flex-wrap", "float", "font", "gap",
    "grid-area", "grid-auto-columns", "grid-auto-flow", "grid-auto-rows", "grid-template",
    "height", "isolation", "justify-content", "justify-items", "justify-self", "left",
    "letter-spacing", "line-break", "list-style", "margin", "mask", "max-height", "max-width", "min-height",
    "min-width", "mix-blend-mode", "object-fit", "object-position", "opacity", "order", "outline",
    "outline-offset", "overflow", "overflow-wrap", "padding", "perspective", "pointer-events",
    "position", "quotes", "right", "rotate", "scale", "scrollbar-color", "scrollbar-width", "text-align",
    "text-decoration", "text-overflow", "text-rendering", "text-transform", "top", "transform",
    "transform-origin", "transform-style", "transition", "translate", "vertical-align",
    "view-transition-name", "visibility", "white-space", "width", "will-change", "word-break",
    "word-spacing", "writing-mode", "z-index", "-webkit-box-align", "-webkit-box-direction",
    "-webkit-box-flex", "-webkit-box-ordinal-group", "-webkit-box-orient", "-webkit-box-pack",
    "-webkit-font-smoothing", "-webkit-line-clamp", "-webkit-text-fill-color",
];

impl layout_ctx::LayoutCtx {
    /// `property: keyword` on an element whose parent computed to `parent`.
    pub(crate) fn apply_css_wide(
        &self,
        style: &mut ComputedStyle,
        parent: Option<&ComputedStyle>,
        property: &str,
        keyword: CssWide,
    ) {
        if property == "all" {
            for property in ALL_PROPERTIES {
                self.apply_css_wide(style, parent, property, keyword);
            }
            return;
        }
        if let Some(logical) = logical_to_physical(property) {
            let flow = style.logical_flow;
            let (first, second) = match logical {
                LogicalMapping::Side(p) => (p, None),
                LogicalMapping::Pair(a, b) | LogicalMapping::Both(a, b) => (a, Some(b)),
            };
            for physical in std::iter::once(first).chain(second) {
                self.apply_css_wide(style, parent, &flow_side(physical, flow), keyword);
            }
            return;
        }
        let keyword = match keyword {
            CssWide::Unset if is_inherited_property(property) => CssWide::Inherit,
            CssWide::Unset => CssWide::Initial,
            k => k,
        };
        match keyword {
            CssWide::Revert | CssWide::RevertLayer => {
                if let Some((sides, parts)) = border_property_parts(property) {
                    revert_border(style, sides, parts, keyword == CssWide::RevertLayer);
                }
                let author = (keyword == CssWide::RevertLayer
                    && INLINE_STYLE_PASS.with(std::cell::Cell::get))
                .then(|| AUTHOR_STYLE.with(|c| c.take()))
                .flatten();
                let from_author = author.is_some();
                let Some(from) = author.or_else(|| UA_STYLE.with(|c| c.take())) else {
                    // No UA rule (a pseudo-element): `revert` is `unset`.
                    let ua_border = UA_BORDER.with(|c| c.borrow().is_some());
                    if border_property_parts(property).is_none() || !ua_border {
                        self.apply_css_wide(style, parent, property, CssWide::Unset);
                    }
                    return;
                };
                if border_property_parts(property).is_none() {
                    copy(style, &from, property, false);
                }
                restore_declared(style, &from, property);
                let slot = if from_author { &AUTHOR_STYLE } else { &UA_STYLE };
                slot.with(|c| *c.borrow_mut() = Some(from));
            }
            _ => {
                match parent.filter(|_| keyword == CssWide::Inherit) {
                    Some(parent) => {
                        if !is_inherited_property(property) {
                            style.explicit_inherits |= animations::prop_mask(property);
                        }
                        copy(style, parent, property, true)
                    }
                    // Also the root's `inherit`.
                    None => copy(style, &INITIAL.with(std::rc::Rc::clone), property, false),
                };
                note_declared(style, property);
            }
        }
    }
}

/// Whether a declaration that wins gives a pseudo-element a `color` of its own (`ComputedStyle::pseudo_has_own_color`).
/// `value` is `None` where it is invalid at computed-value time.
pub(crate) fn note_own_color(style: &mut ComputedStyle, property: &str, value: Option<&str>) {
    if !matches!(property, "color" | "all") {
        return;
    }
    let own = match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("inherit" | "unset" | "revert" | "revert-layer" | "currentcolor") => false,
        Some("initial") => true,
        // One that does not parse changes nothing.
        Some(value) => style.pseudo_has_own_color || (property == "color" && parse_color(value).is_some()),
    };
    style.pseudo_has_own_color = own;
}

/// The sides (top, right, bottom, left) a padding or border property covers.
pub(crate) fn box_sides(property: &str) -> &'static [usize] {
    let Some(rest) = property.strip_prefix("padding").or_else(|| property.strip_prefix("border")) else {
        return &[];
    };
    match rest {
        "" | "-width" | "-style" => &[0, 1, 2, 3],
        "-top" | "-top-width" | "-top-style" => &[0],
        "-right" | "-right-width" | "-right-style" => &[1],
        "-bottom" | "-bottom-width" | "-bottom-style" => &[2],
        "-left" | "-left-width" | "-left-style" => &[3],
        _ => &[],
    }
}

/// The `*_declared` flags after `inherit` or `initial`: a form control keeps
/// the UA's padding, border and line only where nothing was declared.
fn note_declared(style: &mut ComputedStyle, property: &str) {
    for &i in box_sides(property) {
        if property.starts_with("padding") {
            style.padding_declared[i] = true;
            style.padding_v_declared |= i % 2 == 0;
        } else {
            let none = border_sides(style)[i].1 == rustkit_css::BorderStyle::None;
            // A style alone sets the width only when it is `none`.
            style.border_declared[i] |= !property.ends_with("-style") || none;
            style.border_v_declared |= i % 2 == 0;
        }
    }
    match property {
        "line-height" | "font" => style.line_height_declared = true,
        "width" => style.size_declared[0] = true,
        "height" => style.size_declared[1] = true,
        _ => {}
    }
}

/// The flags as they were in `from`, for `revert`.
fn restore_declared(style: &mut ComputedStyle, from: &ComputedStyle, property: &str) {
    for &i in box_sides(property) {
        if property.starts_with("padding") {
            style.padding_declared[i] = from.padding_declared[i];
            style.padding_v_declared = style.padding_declared[0] || style.padding_declared[2];
        } else {
            style.border_declared[i] = from.border_declared[i];
            style.border_v_declared = style.border_declared[0] || style.border_declared[2];
        }
    }
    match property {
        "line-height" | "font" => style.line_height_declared = from.line_height_declared,
        "width" => style.size_declared[0] = from.size_declared[0],
        "height" => style.size_declared[1] = from.size_declared[1],
        _ => {}
    }
}

/// Width, style and colour of the top, right, bottom and left borders.
fn border_sides_mut(
    s: &mut ComputedStyle,
) -> [(&mut Length, &mut rustkit_css::BorderStyle, &mut rustkit_css::Color); 4] {
    [
        (&mut s.border_top_width, &mut s.border_top_style, &mut s.border_top_color),
        (&mut s.border_right_width, &mut s.border_right_style, &mut s.border_right_color),
        (&mut s.border_bottom_width, &mut s.border_bottom_style, &mut s.border_bottom_color),
        (&mut s.border_left_width, &mut s.border_left_style, &mut s.border_left_color),
    ]
}

fn border_sides(s: &ComputedStyle) -> [(&Length, rustkit_css::BorderStyle, rustkit_css::Color); 4] {
    [
        (&s.border_top_width, s.border_top_style, s.border_top_color),
        (&s.border_right_width, s.border_right_style, s.border_right_color),
        (&s.border_bottom_width, s.border_bottom_style, s.border_bottom_color),
        (&s.border_left_width, s.border_left_style, s.border_left_color),
    ]
}

/// A size the child inherits: the parent's computed value. An `em` length
/// computes to pixels in the parent's font (CSS Values 4 §6.1.1), so it is
/// handed down as pixels; everything else is handed down as written.
fn inherited_size(length: &Length, parent: &ComputedStyle) -> Length {
    match (length, &parent.font_size) {
        (Length::Em(n), Length::Px(font)) => Length::Px(n * font),
        _ => length.clone(),
    }
}

/// Copy the fields `property` sets from `from`. `inherit` says `from` is the
/// parent. False, changing nothing, for a property the engine does not know.
pub(crate) fn copy(style: &mut ComputedStyle, from: &ComputedStyle, property: &str, inherit: bool) -> bool {
    let size = |l: &Length| if inherit { inherited_size(l, from) } else { l.clone() };
    let corner = |c: &rustkit_css::CornerRadius| rustkit_css::CornerRadius {
        horizontal: size(&c.horizontal),
        vertical: size(&c.vertical),
    };
    macro_rules! take {
        ($($field:ident).+ $(, $($more:ident).+)*) => {{
            style.$($field).+ = from.$($field).+.clone();
            $(style.$($more).+ = from.$($more).+.clone();)*
        }};
    }
    macro_rules! sizes {
        ($($field:ident),+) => {{ $(style.$field = size(&from.$field);)+ }};
    }
    macro_rules! insets {
        ($($field:ident),+) => {{ $(style.$field = from.$field.as_ref().map(&size);)+ }};
    }
    macro_rules! corners {
        ($($field:ident),+) => {{ $(style.$field = corner(&from.$field);)+ }};
    }
    macro_rules! stacks {
        ($bit:ident) => {
            style.stacks = (style.stacks & !rustkit_css::$bit) | (from.stacks & rustkit_css::$bit)
        };
    }

    // A laid-out `-webkit-box` holds its used flex values; its author's are the ones to copy.
    let authored;
    let from = match property {
        "flex-direction" | "flex-wrap" | "flex-flow" | "align-items" | "justify-content" | "place-content"
        | "place-items" => {
            authored = from.with_authored_flex();
            &*authored
        }
        _ => from,
    };

    if let Some((sides, parts)) = border_property_parts(property) {
        for (i, ((width, side_style, color), (w, s, c))) in
            border_sides_mut(style).into_iter().zip(border_sides(from)).enumerate()
        {
            let bit = 1u8 << i;
            if sides & bit == 0 {
                continue;
            }
            if parts & BORDER_PART_WIDTH != 0 {
                *width = size(w);
            }
            if parts & BORDER_PART_COLOR != 0 {
                *color = c;
            }
            if parts & BORDER_PART_STYLE != 0 {
                *side_style = s;
                // `Solid` with an unset width is a side with no style.
                if !(s == rustkit_css::BorderStyle::Solid && *w == Length::Zero) {
                    note_border_style(bit);
                }
                medium_if_unset(width, s);
            }
        }
        return true;
    }
    if rustkit_css::mask::canonical_mask_property(property).is_some() {
        style.mask.copy(property, &from.mask);
        return true;
    }

    match property {
        "color" => take!(color),
        "opacity" => take!(opacity),
        "visibility" => take!(visibility),
        "pointer-events" => take!(pointer_events),
        "cursor" => take!(cursor),

        // Fonts and text.
        "font-family" => style.set_font_families(from.font_families()),
        "font-size" => style.copy_font_size_from(from),
        "font-weight" => take!(font_weight),
        "font-style" => take!(font_style),
        "font-variation-settings" | "font-optical-sizing" | "font-stretch" => {
            style_font::copy_option(style, from, property)
        }
        "line-height" => take!(line_height),
        "font" => {
            style.copy_font_size_from(from);
            take!(font_family, font_weight, font_style, font_stretch, line_height);
        }
        "letter-spacing" => sizes!(letter_spacing),
        "word-spacing" => sizes!(word_spacing),
        "text-align" => take!(text_align),
        "text-transform" => take!(text_transform),
        "text-decoration" => take!(
            text_decoration_line,
            text_decoration_color,
            text_decoration_style,
            text_decoration_thickness
        ),
        "text-decoration-line" => take!(text_decoration_line),
        "text-decoration-color" => take!(text_decoration_color),
        "text-decoration-style" => take!(text_decoration_style),
        "text-decoration-thickness" => take!(text_decoration_thickness),
        "text-overflow" => take!(text_overflow),
        "text-rendering" => take!(text_rendering_geometric_precision),
        "-webkit-font-smoothing" | "font-smooth" => take!(font_smoothing),
        "-webkit-text-fill-color" => take!(webkit_text_fill_color),
        "white-space" => take!(white_space),
        "white-space-collapse" => style.white_space = from.white_space.with_wrap(style.white_space.wraps()),
        "text-wrap" | "text-wrap-mode" => style.white_space = style.white_space.with_wrap(from.white_space.wraps()),
        "word-break" => take!(word_break),
        "overflow-wrap" | "word-wrap" => take!(overflow_wrap),
        "line-break" => take!(line_break),
        "vertical-align" => take!(vertical_align),
        "writing-mode" | "-webkit-writing-mode" => take!(writing_mode_declared),
        "-webkit-box-orient" => take!(webkit_box_orient_vertical),
        "-webkit-box-direction" => take!(webkit_box_reverse),
        "-webkit-box-align" => take!(webkit_box_align),
        "-webkit-box-pack" => take!(webkit_box_pack),
        "-webkit-box-flex" => take!(webkit_box_flex),
        "-webkit-box-ordinal-group" => take!(webkit_box_ordinal),
        "-webkit-line-clamp" => take!(webkit_line_clamp),
        "content" => take!(content, content_none, content_counters),
        "list-style" => take!(list_style_type, list_style_inside, list_style_image),
        "list-style-type" => take!(list_style_type),
        "list-style-position" => take!(list_style_inside),
        "list-style-image" => take!(list_style_image),
        "quotes" => take!(quotes),
        "counter-reset" => take!(counter_reset),
        "counter-increment" => take!(counter_increment),
        "counter-set" => take!(counter_set),

        // The box.
        "display" => {
            take!(display, display_modifier, webkit_box, display_contents_declared);
            // A `contents` box hands its children a parent style whose
            // `display` is the grandparent's, for blockification; the
            // flag says what the parent computed to.
            if from.display_contents_declared {
                style.display = rustkit_css::Display::Contents;
            }
        }
        "position" => take!(position),
        "float" => take!(float),
        "clear" => take!(clear),
        "z-index" => take!(z_index, z_index_declared),
        "top" => insets!(top),
        "right" => insets!(right),
        "bottom" => insets!(bottom),
        "left" => insets!(left),
        "inset" => insets!(top, right, bottom, left),
        "box-sizing" => take!(box_sizing),
        "width" => {
            sizes!(width);
            take!(width_max_content, width_min_content);
            style.width_keywords = (style.width_keywords & !1) | (from.width_keywords & 1);
        }
        "min-width" => {
            sizes!(min_width);
            style.width_keywords = (style.width_keywords & !2) | (from.width_keywords & 2);
        }
        "max-width" => {
            sizes!(max_width);
            style.width_keywords = (style.width_keywords & !4) | (from.width_keywords & 4);
        }
        "height" => sizes!(height),
        "min-height" => sizes!(min_height),
        "max-height" => sizes!(max_height),
        "aspect-ratio" => take!(aspect_ratio, aspect_ratio_pair, aspect_ratio_auto),
        "margin" => sizes!(margin_top, margin_right, margin_bottom, margin_left),
        "margin-top" => sizes!(margin_top),
        "margin-right" => sizes!(margin_right),
        "margin-bottom" => sizes!(margin_bottom),
        "margin-left" => sizes!(margin_left),
        "padding" => sizes!(padding_top, padding_right, padding_bottom, padding_left),
        "padding-top" => sizes!(padding_top),
        "padding-right" => sizes!(padding_right),
        "padding-bottom" => sizes!(padding_bottom),
        "padding-left" => sizes!(padding_left),
        "border-radius" => corners!(
            border_top_left_radius,
            border_top_right_radius,
            border_bottom_right_radius,
            border_bottom_left_radius
        ),
        "border-top-left-radius" | "border-start-start-radius" => corners!(border_top_left_radius),
        "border-top-right-radius" | "border-start-end-radius" => corners!(border_top_right_radius),
        "border-bottom-right-radius" | "border-end-end-radius" => corners!(border_bottom_right_radius),
        "border-bottom-left-radius" | "border-end-start-radius" => corners!(border_bottom_left_radius),
        "border-spacing" => take!(border_spacing),
        "border-collapse" => take!(border_collapse),
        // The shorthand leaves `outline-offset` alone.
        "outline" => take!(outline.style, outline.width, outline.color),
        "outline-style" => take!(outline.style),
        "outline-width" => take!(outline.width),
        "outline-color" => take!(outline.color),
        "outline-offset" => take!(outline.offset),
        "overflow" => take!(overflow_x, overflow_y),
        "overflow-x" => take!(overflow_x),
        "overflow-y" => take!(overflow_y),
        "scrollbar-width" => take!(scrollbar_width),
        "scrollbar-color" => take!(scrollbar_color),
        "appearance" | "-webkit-appearance" => take!(appearance),
        "container-type" => take!(container_type),
        "container-name" => take!(container_name),
        "container" => take!(container_type, container_name),
        "contain" => take!(contain_holds_fixed),
        "column-count" => take!(column_count),
        "columns" | "column-width" => take!(columns_declared),

        // Backgrounds.
        "background-color" => take!(background_color),
        "background" => take!(
            background_color,
            background_layers,
            background_gradient,
            background_longhands,
            background_clip
        ),
        // The images are the source's; the other longhands stay this
        // element's, matched to the new layers.
        "background-image" => {
            take!(background_gradient);
            style.background_layers = from
                .background_layers
                .iter()
                .map(|l| rustkit_css::BackgroundLayer { image: l.image.clone(), ..Default::default() })
                .collect();
            style.background_longhands.apply(&mut style.background_layers);
        }
        "background-clip" | "-webkit-background-clip" => take!(background_clip),
        _ if rustkit_css::background::BackgroundLonghands::records(property) => {
            style.background_longhands.inherit(property, from);
            style.background_longhands.apply(&mut style.background_layers);
        }

        // Flex and grid.
        "flex" => take!(flex_grow, flex_shrink, flex_basis),
        "flex-grow" => take!(flex_grow),
        "flex-shrink" => take!(flex_shrink),
        "flex-basis" => take!(flex_basis),
        "flex-direction" => take!(flex_direction),
        "flex-wrap" => take!(flex_wrap),
        "flex-flow" => take!(flex_direction, flex_wrap),
        "order" => take!(order),
        "justify-content" => take!(justify_content),
        "justify-items" => take!(justify_items),
        "justify-self" => take!(justify_self),
        "align-content" => take!(align_content),
        "align-items" => take!(align_items, align_items_stretch),
        "align-self" => take!(align_self),
        "place-content" => take!(align_content, justify_content),
        "place-items" => take!(align_items, align_items_stretch, justify_items),
        "place-self" => take!(align_self, justify_self),
        "gap" | "grid-gap" => sizes!(row_gap, column_gap),
        "row-gap" => sizes!(row_gap),
        "column-gap" => sizes!(column_gap),
        "grid-template-columns" => take!(grid_template_columns),
        "grid-template-rows" => take!(grid_template_rows),
        "grid-template-areas" => take!(grid_template_areas),
        "grid-template" => take!(grid_template_columns, grid_template_rows, grid_template_areas),
        "grid-auto-columns" => take!(grid_auto_columns),
        "grid-auto-rows" => take!(grid_auto_rows),
        "grid-auto-flow" => take!(grid_auto_flow),
        "grid-area" => take!(grid_row_start, grid_row_end, grid_column_start, grid_column_end),
        "grid-column" => take!(grid_column_start, grid_column_end),
        "grid-column-start" => take!(grid_column_start),
        "grid-column-end" => take!(grid_column_end),
        "grid-row" => take!(grid_row_start, grid_row_end),
        "grid-row-start" => take!(grid_row_start),
        "grid-row-end" => take!(grid_row_end),

        // Effects.
        "box-shadow" => take!(box_shadows),
        "clip-path" | "-webkit-clip-path" => take!(clip_path),
        "clip" => take!(clip),
        "filter" | "-webkit-filter" => take!(filter),
        "backdrop-filter" => {
            stacks!(STACKS_BACKDROP);
            take!(backdrop_filter);
        }
        "will-change" => {
            stacks!(STACKS_WILL_CHANGE);
            take!(will_change_holds_fixed);
        }
        "isolation" => stacks!(STACKS_ISOLATION),
        "mix-blend-mode" => stacks!(STACKS_BLEND),
        "perspective" => stacks!(STACKS_PERSPECTIVE),
        "transform-style" => stacks!(STACKS_PRESERVE_3D),
        "content-visibility" => stacks!(STACKS_CONTENT_VISIBILITY),
        "view-transition-name" => stacks!(STACKS_VIEW_TRANSITION),
        "object-fit" => take!(object_fit),
        "object-position" => take!(object_position, object_position_offset),
        "transform" => take!(transform),
        "transform-origin" => take!(transform_origin),
        "translate" => take!(translate),
        "rotate" => take!(rotate),
        "scale" => take!(scale),

        _ if property.starts_with("transition") => return animations::copy_transition(style, from, property),
        _ if property.starts_with("animation") => return animations::copy_animation(style, from, property),
        _ => return false,
    }
    true
}
