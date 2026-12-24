//! Columns sized by what is in them: the width of a column-flow grid, and the growth limit of an
//! `auto` or `max-content` column.

use super::*;

/// An item's max-content contribution to column sizing (margin box), never below its minimum one.
pub(super) fn max_content_contribution(item: &GridItem, container_width: f32) -> f32 {
    let width = estimate_max_content_width(item.layout_box).min(length_max_width_border_box(item.layout_box));
    (width + horizontal_margins(&item.layout_box.style)).max(item.get_flexible_width_contribution(container_width))
}

/// Give each `auto` or `max-content` column its items' max-content as its growth limit
/// (css-grid-1 §12.5), so that maximize tracks (§12.6) grows it to that before the flexible
/// columns and the stretch. The limit stayed infinite, which maximize skips: an `auto` column
/// beside `1fr` wrapped every word, and two `auto` columns shared the space from their longest
/// words up (Chromium 148: 150px and 40px of content in 400 are 255 and 145).
///
/// Single-span items set the limit; then each spanning item, narrowest span first, hands
/// what its max-content needs beyond the spanned columns' limits (and gaps) to the measured
/// columns it spans, in equal shares (§12.5, the max-content maximums). A span over a
/// flexible column, or over another column whose size this does not measure, is left out.
/// Chromium 148: a centered `auto auto` under a full-width header is 65:370 with its two
/// 180px items side by side; skipping the column left both at min-content (#1805 R1/R2).
pub(super) fn measure_max_content_limits(columns: &mut [GridTrack], items: &[GridItem], container_width: f32, gap: f32) {
    let measured: Vec<bool> = columns
        .iter()
        .map(|t| {
            t.is_max_content
                && !t.is_flexible
                && !t.collapsed
                && t.fit_content_limit.is_none()
                && (t.growth_limit == 0.0 || t.growth_limit == f32::INFINITY)
        })
        .collect();
    if !measured.contains(&true) {
        return;
    }
    let columns_of = |item: &GridItem| {
        let start = (item.column_start - 1).max(0) as usize;
        (start, (start + item.column_span.max(1) as usize).min(columns.len()))
    };
    let placed: Vec<(usize, usize, &GridItem)> = items
        .iter()
        .map(|item| {
            let (start, end) = columns_of(item);
            (start, end, item)
        })
        .collect();
    for (column, track) in columns.iter_mut().enumerate() {
        if !measured[column] {
            continue;
        }
        let own = placed
            .iter()
            .filter(|(start, _, item)| *start == column && item.column_span <= 1)
            .map(|(_, _, item)| max_content_contribution(item, container_width))
            .fold(0.0f32, f32::max);
        // Never 0, which `size_grid_tracks_filling` reads as not measured, and too little to show.
        track.growth_limit = own.max(track.base_size).max(1e-6);
    }
    let mut spanning: Vec<_> = placed.into_iter().filter(|(_, _, item)| item.column_span > 1).collect();
    spanning.sort_by_key(|(_, _, item)| item.column_span);
    for (start, end, item) in spanning {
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

/// `grid_columns_content_width` for `grid-auto-flow: column`: the items are placed as layout
/// places them, and each column is as wide as what is in it, or as its own length. The walk over
/// the children took them as stacked, so a strip of cards was as wide as its widest card.
///
/// The `fr` columns share one size, as there. `None` for a column this has no size for (a
/// percentage, `minmax()` other than with an `fr` or `auto` maximum, `fit-content()`).
pub(super) fn column_flow_content_width(layout_box: &LayoutBox, min: bool) -> Option<f32> {
    let style = &layout_box.style;
    let gap = layout_box.length_to_px(&style.column_gap, 0.0);
    let mut grid = GridLayout::new(
        &style.grid_template_columns,
        &style.grid_template_rows,
        &style.grid_auto_columns,
        &style.grid_auto_rows,
        gap,
        0.0,
        style.grid_auto_flow,
    );
    let items = place_grid_items(&mut grid, &layout_box.children, style);
    if items.is_empty() {
        return None;
    }
    let template = &style.grid_template_columns.tracks;
    let size_of = |column: usize| template.get(column).map_or(&style.grid_auto_columns, |t| &t.size);
    let mut widths = vec![0.0f32; grid.columns.len()];
    // The largest `fr` size any flexible column needs, and each column's factor.
    let mut factors = vec![0.0f32; widths.len()];
    for (column, width) in widths.iter_mut().enumerate() {
        match size_of(column) {
            TrackSize::MinMax(low, high) => {
                if !matches!(low.as_ref(), TrackSize::Px(_) | TrackSize::Auto) {
                    return None;
                }
                if let TrackSize::Px(low) = low.as_ref() {
                    *width = *low;
                }
                match high.as_ref() {
                    TrackSize::Fr(fr) => factors[column] = *fr,
                    TrackSize::Auto | TrackSize::MaxContent => {}
                    _ => return None,
                }
            }
            TrackSize::Px(px) => *width = *px,
            TrackSize::Fr(fr) => factors[column] = *fr,
            TrackSize::Auto | TrackSize::MinContent | TrackSize::MaxContent => {}
            TrackSize::Percent(_) | TrackSize::FitContent(_) => return None,
        }
    }
    // What an item asks of a column under this constraint; `None`: its content does not size it.
    let wanted = |item: &GridItem, column: usize| -> Option<f32> {
        let content = |min: bool| {
            let low = grid_item_min_content_width(item.layout_box);
            let floor = minimum_contribution_width(item.layout_box, low);
            let content = if min { low } else { estimate_max_content_width(item.layout_box) };
            content.min(length_max_width_border_box(item.layout_box)).max(floor)
        };
        let minimum = || minimum_contribution_width(item.layout_box, grid_item_min_content_width(item.layout_box));
        let width = match size_of(column) {
            TrackSize::Px(_) => return None,
            TrackSize::MinMax(low, _) if min && matches!(low.as_ref(), TrackSize::Px(_)) => return None,
            TrackSize::MinContent => content(true),
            TrackSize::MaxContent => content(false),
            _ if min => minimum(),
            _ => content(false),
        };
        Some(width + horizontal_margins(&item.layout_box.style))
    };
    let mut spans: Vec<&GridItem> = items.iter().collect();
    spans.sort_by_key(|item| item.column_span);
    for item in spans {
        let start = (item.column_start - 1).max(0) as usize;
        let end = (start + item.column_span.max(1) as usize).min(widths.len());
        let open: Vec<usize> = (start..end).filter(|&c| wanted(item, c).is_some()).collect();
        let Some(&first) = open.first() else {
            continue;
        };
        let held = widths[start..end].iter().sum::<f32>() + gap * (end - start - 1) as f32;
        let share = (wanted(item, first).unwrap_or(0.0) - held).max(0.0) / open.len() as f32;
        for c in open {
            widths[c] += share;
        }
    }
    if !min {
        let fr = widths.iter().zip(&factors).filter(|(_, f)| **f > 0.0).map(|(w, f)| w / f.max(1.0)).fold(0.0, f32::max);
        for (width, factor) in widths.iter_mut().zip(&factors) {
            *width = width.max(fr * factor);
        }
    }
    Some(widths.iter().sum::<f32>() + gap * (widths.len() as f32 - 1.0))
}
