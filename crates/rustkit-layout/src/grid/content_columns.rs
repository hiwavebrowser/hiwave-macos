//! Columns sized by what is in them: the growth limit of an `auto` or `max-content` column.

use super::*;

/// An item's max-content contribution to column sizing (margin box), never below its minimum one.
pub(super) fn max_content_contribution(item: &GridItem, container_width: f32) -> f32 {
    (max_content_contribution_width(item.layout_box) + horizontal_margins(&item.layout_box.style))
        .max(item.get_width_contribution(container_width))
}

/// Give each column whose maximum is `auto` or `max-content` its items' max-content as its growth
/// limit (css-grid-1 §12.5), so that maximize tracks (§12.6) grows it to that before the flexible
/// columns and the stretch. Without it an `auto` column beside `1fr` wrapped every word, and two
/// `auto` columns shared the space from their longest words up (Chromium 148: a
/// `place-content: center` card is its text's max-content, centered).
///
/// Single-span items set the limit; then each spanning item, narrowest span first, hands
/// what its max-content needs beyond the spanned columns' limits (and gaps) to the measured
/// columns it spans, in equal shares (§12.5, the max-content maximums). A span over a
/// flexible column, or over another column whose size this does not measure, is left out.
/// Chromium 148: a centered `auto auto` under a full-width header is 65:370 with its two
/// 180px items side by side; skipping the column left both at min-content (#1805 R1/R2).
///
/// `fill_auto`: `auto` columns share what is left. One `auto` column among fixed ones then takes
/// all of it whatever is in it, so its items are not walked: every plain `display: grid` is that.
pub(super) fn measure_max_content_limits(
    columns: &mut [GridTrack],
    items: &[GridItem],
    container_width: f32,
    gap: f32,
    fill_auto: bool,
) {
    let measured: Vec<bool> = columns
        .iter()
        .map(|t| t.is_max_content && !t.is_flexible && !t.collapsed && t.fit_content_limit.is_none())
        .collect();
    let growing = columns.iter().filter(|t| !t.collapsed && !track_is_fixed(t)).count();
    let takes_the_rest = fill_auto && growing == 1 && columns.iter().any(|t| t.stretches && !t.collapsed);
    if takes_the_rest || !measured.contains(&true) {
        return;
    }
    for (column, track) in columns.iter_mut().enumerate() {
        if !measured[column] {
            continue;
        }
        let own = items
            .iter()
            .filter(|item| item.column_span.max(1) == 1 && (item.column_start - 1).max(0) as usize == column)
            .map(|item| max_content_contribution(item, container_width))
            .fold(0.0f32, f32::max);
        track.growth_limit = own.max(track.base_size);
    }
    let mut spanning: Vec<&GridItem> = items.iter().filter(|item| item.column_span > 1).collect();
    spanning.sort_by_key(|item| item.column_span);
    for item in spanning {
        let start = (item.column_start - 1).max(0) as usize;
        let end = (start + item.column_span as usize).min(columns.len());
        if start >= end
            || !measured[start..end].contains(&true)
            || (start..end).any(|i| !measured[i] && !track_is_fixed(&columns[i]))
        {
            continue;
        }
        let extra = max_content_contribution(item, container_width)
            - columns[start..end].iter().map(|t| t.growth_limit).sum::<f32>()
            - gap * (end - start - 1) as f32;
        if extra <= 0.0 {
            continue;
        }
        let open: Vec<usize> = (start..end).filter(|&i| measured[i]).collect();
        let share = extra / open.len() as f32;
        for i in open {
            columns[i].growth_limit += share;
        }
    }
}
