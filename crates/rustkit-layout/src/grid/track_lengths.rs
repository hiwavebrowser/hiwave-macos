//! Track sizes that need the grid container: `calc(8.33% - 14px)`, `min(100%, 300px)`, `20vw`.

use super::*;
use std::borrow::Cow;

/// The container's style with those sizes in px, or `None` when it has none. A column's
/// percentage is of the grid's width, a row's of its height, `auto` while that is indefinite.
pub(super) fn with_track_lengths(container: &LayoutBox, width: f32, height: Option<f32>) -> Option<ComputedStyle> {
    let style = &container.style;
    let column = |l: &Length| Some(container.length_to_px(l, width));
    let row = |l: &Length| {
        (height.is_some() || !crate::flex::has_percentage(l)).then(|| container.length_to_px(l, height.unwrap_or(0.0)))
    };
    let columns = style.grid_template_columns.resolve_lengths(&column);
    let rows = style.grid_template_rows.resolve_lengths(&row);
    let needed = matches!(columns, Cow::Owned(_))
        || matches!(rows, Cow::Owned(_))
        || style.grid_auto_columns.has_length()
        || style.grid_auto_rows.has_length();
    needed.then(|| {
        let mut out = ComputedStyle::clone(style);
        out.grid_auto_columns = style.grid_auto_columns.resolve_lengths(&column);
        out.grid_auto_rows = style.grid_auto_rows.resolve_lengths(&row);
        out.grid_template_columns = columns.into_owned();
        out.grid_template_rows = rows.into_owned();
        out
    })
}
