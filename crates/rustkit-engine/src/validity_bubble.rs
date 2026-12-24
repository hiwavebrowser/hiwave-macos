//! The message bubble at an invalid form control: what `reportValidity()` or a submission stopped by
//! constraint validation shows (HTML §4.10.21.3 "report the problems with the constraints"). The bindings
//! pick the control, focus it and give the text (web_validity.js); this draws it over the page, below the
//! control or above it where there is no room.
//!
//! As in Chrome, it goes when the control loses the focus, leaves the page or becomes valid, or after five
//! seconds (longer for a long message, up to `MAX_SHOWN`), and follows the message when the control changes.

use super::*;
use crate::select_popup_engine::{viewport_place_of, viewport_rect_of};
use rustkit_css::Color;
use rustkit_layout::{BorderRadius, DisplayCommand, Rect};
use std::time::{Duration, Instant};

const FONT: &str = "system-ui";
const SIZE: f32 = 13.0;
const LINE: f32 = 18.0;
const PAD: f32 = 10.0;
const ICON: f32 = 18.0;
const ICON_GAP: f32 = 8.0;
const ARROW: f32 = 8.0;
const MAX_TEXT: f32 = 320.0;
const EDGE: f32 = 4.0;
/// The characters shown of a message, and of the hint below it.
const MAX_CHARS: usize = 500;
const MAX_SHOWN: Duration = Duration::from_secs(30);
const TEXT_COLOR: Color = Color { r: 32, g: 33, b: 36, a: 1.0 };
const HINT_COLOR: Color = Color { r: 95, g: 99, b: 104, a: 1.0 };
const ICON_COLOR: Color = Color { r: 232, g: 113, b: 10, a: 1.0 };
const LINE_COLOR: Color = Color { r: 190, g: 190, b: 190, a: 1.0 };

#[derive(Debug, Clone)]
pub(crate) struct ValidityBubble {
    pub(crate) node: usize,
    pub(crate) message: String,
    hint: String,
    until: Instant,
}

impl ValidityBubble {
    fn new(node: usize, message: String, hint: String, now: Instant) -> Self {
        let (message, hint) = (clip(message), clip(hint));
        let shown = Duration::from_millis(50 * (message.chars().count() + hint.chars().count()) as u64);
        Self { node, message, hint, until: now + shown.clamp(Duration::from_secs(5), MAX_SHOWN) }
    }
}

/// `text`, cut to [`MAX_CHARS`] with an ellipsis.
fn clip(mut text: String) -> String {
    if let Some((end, _)) = text.char_indices().nth(MAX_CHARS) {
        text.truncate(end);
        text.push('…');
    }
    text
}

/// `text` in lines no wider than `width` where a space allows it; a line break in the text stays.
fn wrap(text: &str, width: f32, measure: &impl Fn(&str) -> f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && measure(&longer) > width {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = longer;
            }
        }
        lines.push(line);
    }
    lines
}

/// The bubble for a control at `anchor`, inside `visible` (both in document coordinates, or both in the window's).
fn commands(bubble: &ValidityBubble, anchor: Rect, visible: Rect, measure: &impl Fn(&str) -> f32) -> Vec<DisplayCommand> {
    let room = (visible.width - 2.0 * (EDGE + PAD) - ICON - ICON_GAP).clamp(40.0, MAX_TEXT);
    let mut lines: Vec<(String, Color)> =
        wrap(&bubble.message, room, measure).into_iter().map(|line| (line, TEXT_COLOR)).collect();
    if !bubble.hint.is_empty() {
        lines.extend(wrap(&bubble.hint, room, measure).into_iter().map(|line| (line, HINT_COLOR)));
    }
    let text = lines.iter().map(|(line, _)| measure(line)).fold(0.0, f32::max).ceil();
    let (width, height) = (text + ICON + ICON_GAP + 2.0 * PAD, lines.len() as f32 * LINE + 2.0 * PAD);
    let right = visible.x + visible.width;
    let x = (anchor.x + anchor.width / 2.0 - width / 2.0).min(right - width - EDGE).max(visible.x + EDGE);
    let below = anchor.y + anchor.height + ARROW;
    let above = anchor.y - ARROW - height;
    let under = below + height <= visible.y + visible.height || above < visible.y;
    let rect = Rect::new(x, if under { below } else { above }, width, height);
    let tip = (anchor.x + anchor.width / 2.0).clamp(x + 2.0 * ARROW, (x + width - 2.0 * ARROW).max(x + 2.0 * ARROW));
    // The arrow's point and base; the base overlaps the box so no line shows between them.
    let arrow = |grow: f32| {
        let (point, base) = if under { (rect.y - ARROW - grow, rect.y + 1.0) } else { (rect.y + height + ARROW + grow, rect.y + height - 1.0) };
        vec![(tip - ARROW - grow, base), (tip, point), (tip + ARROW + grow, base)]
    };
    let radius = BorderRadius::uniform(4.0);
    let outline = Rect::new(rect.x - 1.0, rect.y - 1.0, rect.width + 2.0, rect.height + 2.0);
    let icon = Rect::new(rect.x + PAD, rect.y + PAD, ICON, ICON);
    let label = |text: String, x: f32, y: f32, color: Color, weight: u16| DisplayCommand::Text {
        text,
        x,
        y: y + (LINE - SIZE * 1.2) / 2.0,
        color,
        font_size: SIZE,
        font_family: FONT.into(),
        font_weight: weight,
        font_style: 0,
        advances: None,
        ascent: None,
        run: None,
        faces: None,
        undilated: false,
    };
    let mut out = vec![
        DisplayCommand::PushStackingContext { z_index: i32::MAX, rect: outline },
        DisplayCommand::BoxShadow {
            offset_x: 0.0,
            offset_y: 2.0,
            blur_radius: 8.0,
            spread_radius: 0.0,
            color: Color::new(0, 0, 0, 0.25),
            rect,
            border_radius: radius,
            inset: false,
        },
        DisplayCommand::RoundedRect { color: LINE_COLOR, rect: outline, radius: BorderRadius::uniform(5.0) },
        DisplayCommand::FillPolygon { points: arrow(1.0), color: LINE_COLOR },
        DisplayCommand::RoundedRect { color: Color::WHITE, rect, radius },
        DisplayCommand::FillPolygon { points: arrow(0.0), color: Color::WHITE },
        DisplayCommand::RoundedRect { color: ICON_COLOR, rect: icon, radius: BorderRadius::uniform(3.0) },
        label("!".into(), icon.x + (ICON - measure("!")) / 2.0, icon.y, Color::WHITE, 700),
    ];
    for (i, (line, color)) in lines.into_iter().enumerate() {
        out.push(label(line, icon.x + ICON + ICON_GAP, rect.y + PAD + i as f32 * LINE, color, 400));
    }
    out.push(DisplayCommand::PopStackingContext);
    out
}

impl Engine {
    /// The bubble's commands at its control as laid out now; none when no bubble shows or the control has no box.
    pub(crate) fn validity_bubble_commands(view: &ViewState) -> Vec<DisplayCommand> {
        let bubble = view.lay.validity_bubble.borrow();
        let Some(bubble) = bubble.as_ref() else { return Vec::new() };
        let Some(layout) = view.layout.as_deref() else { return Vec::new() };
        let Some((_, at, fixed)) = viewport_place_of(layout, bubble.node, view.scroll_offset) else { return Vec::new() };
        let (sx, sy) = view.scroll_offset;
        let (w, h) = view.laid_with.as_ref().map_or((800.0, 600.0), |with| (with.size.0 as f32, with.size.1 as f32));
        let measure = |s: &str| {
            let weight = rustkit_css::FontWeight::NORMAL;
            rustkit_layout::measure_text_advanced(s, FONT, SIZE, weight, rustkit_css::FontStyle::Normal).width
        };
        if !fixed {
            return commands(bubble, Rect::new(at.x + sx, at.y + sy, at.width, at.height), Rect::new(sx, sy, w, h), &measure);
        }
        // Held to the window with its control, so a scroll of the page moves neither.
        let mut held = vec![DisplayCommand::PushViewportFixed];
        held.extend(commands(bubble, at, Rect::new(0.0, 0.0, w, h), &measure));
        held.push(DisplayCommand::PopViewportFixed);
        held
    }

    /// Show the message script asked for since the last task, if it did.
    pub(crate) fn follow_validity_report(&mut self, id: EngineViewId) {
        let Some(view) = self.views.get(&id) else { return };
        let Some(report) = view.live_bindings().and_then(|bindings| bindings.take_validity_report()) else { return };
        let bubble = ValidityBubble::new(report.node, report.message, report.hint, Instant::now());
        debug!(?id, node = bubble.node, "Showing a validation message");
        view.lay.validity_bubble.replace(Some(bubble));
        self.repaint_select_popup(id);
    }

    /// The bubble's part of a live turn: it follows what a click, a pick or script did to a control, and the loop
    /// wakes when its time is up, which an idle page has no other turn for.
    pub(crate) fn validity_bubble_turn(&mut self, id: EngineViewId, out: &mut LivePump) {
        let Some(view) = self.views.get(&id) else { return };
        if view.lay.validity_bubble.borrow().is_none() {
            return;
        }
        let changed = view.live_bindings().is_some_and(|bindings| bindings.take_controls_changed());
        self.update_validity_bubble(id, changed);
        let until = self.views.get(&id).and_then(|v| v.lay.validity_bubble.borrow().as_ref().map(|b| b.until));
        if let Some(until) = until {
            // Rounded up, so the turn it asks for finds the time over.
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u64 + 1;
            out.next_timer_ms = Some(out.next_timer_ms.map_or(left, |ms| ms.min(left)));
        }
    }

    /// Take the bubble down when its time is up or its control no longer has the focus or a box; after the
    /// control changed (`edited`), when it is valid, else show what is wrong with it now. `edited` runs script:
    /// never pass it inside a script turn.
    pub(crate) fn update_validity_bubble(&mut self, id: EngineViewId, edited: bool) {
        let Some(view) = self.views.get(&id) else { return };
        let Some((node, message, until)) =
            view.lay.validity_bubble.borrow().as_ref().map(|b| (b.node, b.message.clone(), b.until))
        else {
            return;
        };
        // A button and a custom element too, and a host whose own field has the focus.
        let focused = view.lay.focus_chain.borrow().contains(&node);
        let boxed = view.layout.as_deref().is_some_and(|root| viewport_rect_of(root, node, view.scroll_offset).is_some());
        let mut keep = focused && boxed && Instant::now() < until;
        if keep && edited {
            // Under the live stop, as the page's `pattern` runs. Stopped or threw: no message to show.
            let now = self.run_listeners(id, node, "input", String::new(), |bindings| bindings.validation_message(node));
            let now = clip(now);
            keep = !now.is_empty();
            if keep && now == message {
                return;
            }
            let Some(view) = self.views.get(&id) else { return };
            if let Some(bubble) = view.lay.validity_bubble.borrow_mut().as_mut().filter(|_| keep) {
                bubble.message = now;
                bubble.hint.clear();
            }
        } else if keep {
            return;
        }
        let Some(view) = self.views.get(&id) else { return };
        if !keep {
            view.lay.validity_bubble.take();
        }
        self.repaint_select_popup(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(s: &str) -> f32 {
        s.chars().count() as f32 * 7.0
    }

    fn boxes(message: &str, anchor: Rect) -> (Rect, Vec<String>) {
        let bubble = ValidityBubble::new(1, message.into(), String::new(), Instant::now());
        let list = commands(&bubble, anchor, Rect::new(0.0, 1000.0, 400.0, 300.0), &measure);
        let rect = list
            .iter()
            .find_map(|c| match c {
                DisplayCommand::RoundedRect { color: Color::WHITE, rect, .. } => Some(*rect),
                _ => None,
            })
            .expect("a box");
        let lines = list
            .iter()
            .filter_map(|c| match c {
                DisplayCommand::Text { text, .. } if text != "!" => Some(text.clone()),
                _ => None,
            })
            .collect();
        (rect, lines)
    }

    #[test]
    fn it_goes_below_the_control_or_above_when_there_is_no_room_and_stays_in_view() {
        let (rect, _) = boxes("Please fill out this field.", Rect::new(100.0, 1050.0, 150.0, 20.0));
        assert_eq!(rect.y, 1078.0);
        let (rect, _) = boxes("Please fill out this field.", Rect::new(100.0, 1270.0, 150.0, 20.0));
        assert_eq!(rect.y + rect.height, 1262.0);
        for x in [0.0, 380.0] {
            let (rect, _) = boxes("Please fill out this field.", Rect::new(x, 1050.0, 20.0, 20.0));
            assert!(rect.x >= 4.0 && rect.x + rect.width <= 396.0, "{rect:?}");
        }
    }

    #[test]
    fn a_long_message_wraps_and_keeps_its_own_line_breaks() {
        let (_, lines) = boxes("one\ntwo", Rect::new(0.0, 1000.0, 50.0, 20.0));
        assert_eq!(lines, ["one", "two"]);
        let long = "Please lengthen this text to 5 characters or more (you are currently using 3 characters).";
        let (rect, lines) = boxes(long, Rect::new(0.0, 1000.0, 50.0, 20.0));
        assert!(lines.len() > 1 && rect.width <= 392.0, "{rect:?} {lines:?}");
        assert_eq!(lines.join(" "), long);
    }

    #[test]
    fn a_longer_message_stays_longer() {
        let now = Instant::now();
        let shown = |n: usize| ValidityBubble::new(1, "x".repeat(n), String::new(), now).until - now;
        assert_eq!(shown(10), Duration::from_secs(5));
        assert_eq!(shown(200), Duration::from_secs(10));
    }

    #[test]
    fn a_message_of_any_length_is_cut_and_its_time_has_an_end() {
        let now = Instant::now();
        let bubble = ValidityBubble::new(1, "é".repeat(100_000), "y\n".repeat(100_000), now);
        assert_eq!(bubble.message, format!("{}…", "é".repeat(500)));
        assert_eq!(bubble.hint.chars().count(), 501);
        assert_eq!(bubble.until - now, Duration::from_secs(30));
        assert_eq!(clip("x".repeat(500)), "x".repeat(500));
    }
}
