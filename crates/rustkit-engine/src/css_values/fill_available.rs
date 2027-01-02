//! `stretch` and `-webkit-fill-available` as a size (css-sizing-4 §6): the box fills its containing block, its own margins,
//! borders and padding taken off. That is `calc(100% - them)`, and like a percentage it is `auto` where the containing
//! block's size is not definite.

use rustkit_css::{BorderStyle, BoxSizing, CalcSum, ComputedStyle, Length, Position};

/// The value while the declarations are applied. No other value is written like this: a `calc()` of one unit is that unit.
fn pending() -> Length {
    Length::Calc(Box::new(CalcSum { percent: 100.0, ..CalcSum::default() }))
}

pub(crate) fn parse_fill(value: &str) -> Option<Length> {
    let value = value.trim();
    (value.eq_ignore_ascii_case("stretch") || value.eq_ignore_ascii_case("-webkit-fill-available")).then(pending)
}

/// Once every declaration is applied: the sizes that fill are less than the whole by the box's own edges.
pub(crate) fn settle_fills(s: &mut ComputedStyle) {
    let is_pending = |l: &Length| matches!(l, Length::Calc(sum) if **sum == CalcSum { percent: 100.0, ..CalcSum::default() });
    if [&s.width, &s.min_width, &s.max_width].into_iter().any(is_pending) {
        let size = less(
            [&s.margin_left, &s.margin_right],
            [&s.padding_left, &s.padding_right],
            [(&s.border_left_width, s.border_left_style), (&s.border_right_width, s.border_right_style)],
            [&s.left, &s.right],
            s,
            true,
        );
        for l in [&mut s.width, &mut s.min_width, &mut s.max_width] {
            if is_pending(l) {
                *l = size.clone();
            }
        }
    }
    if [&s.height, &s.min_height, &s.max_height].into_iter().any(is_pending) {
        let size = less(
            [&s.margin_top, &s.margin_bottom],
            [&s.padding_top, &s.padding_bottom],
            [(&s.border_top_width, s.border_top_style), (&s.border_bottom_width, s.border_bottom_style)],
            [&s.top, &s.bottom],
            s,
            false,
        );
        for l in [&mut s.height, &mut s.min_height, &mut s.max_height] {
            if is_pending(l) {
                *l = size.clone();
            }
        }
    }
}

/// 100% without the edges. Of the block axis only lengths are taken: a percentage there is one of the width.
fn less(
    margins: [&Length; 2],
    paddings: [&Length; 2],
    borders: [(&Length, BorderStyle); 2],
    insets: [&Option<Length>; 2],
    s: &ComputedStyle,
    inline_axis: bool,
) -> Length {
    let mut sum = CalcSum { percent: 100.0, ..CalcSum::default() };
    let mut take = |l: &Length, percent: bool| {
        let Some(l) = l.to_calc_sum() else { return };
        sum.px -= l.px;
        sum.em -= l.em;
        sum.rem -= l.rem;
        sum.vw -= l.vw;
        sum.vh -= l.vh;
        sum.vmin -= l.vmin;
        sum.vmax -= l.vmax;
        if percent {
            sum.percent -= l.percent;
        }
    };
    margins.into_iter().for_each(|l| take(l, inline_axis));
    if s.box_sizing == BoxSizing::ContentBox {
        paddings.into_iter().for_each(|l| take(l, inline_axis));
        borders.into_iter().filter(|(_, style)| *style != BorderStyle::None).for_each(|(l, _)| take(l, false));
    }
    if matches!(s.position, Position::Absolute | Position::Fixed) {
        insets.into_iter().flatten().for_each(|l| take(l, true));
    }
    if sum == (CalcSum { percent: sum.percent, ..CalcSum::default() }) {
        return Length::Percent(sum.percent);
    }
    Length::Calc(Box::new(sum))
}
