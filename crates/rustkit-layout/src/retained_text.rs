//! Reuse single-line text from the last display list. The DOM node is
//! only a lookup hint. The old command supplies the strings and font
//! fields to compare, and each slot keeps the remaining inputs.

use super::{style_spacing_px, ComputedStyle, DisplayCommand, DisplayList, GlyphRun, LayoutBox};
use rustkit_css::{FontStretch, FontStyle, LineHeight, TextTransform};
use std::sync::{Arc, Weak};

// Bound the extra index on very long documents. On 64-bit targets
// 65,536 slots at 40 bytes each use 2.5 MiB per published list.
const MAX_SLOTS: usize = 65_536;

#[derive(Clone, Default)]
pub(super) struct RetainedText {
    source: Option<(std::thread::ThreadId, u64)>,
    slots: Vec<Slot>,
    // Present only while emitting the replacement. Never chain lists.
    previous: Option<Arc<DisplayList>>,
    cursor: usize,
    reused: usize,
}

impl std::fmt::Debug for RetainedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

#[derive(Clone)]
struct Slot {
    index: usize,
    node: usize,
    // Reject entries replaced by a different run after list construction.
    run: Weak<GlyphRun>,
    height: LineHeight,
    half_leading: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Key {
    node: usize,
    x: f32,
    top: f32,
    height: LineHeight,
}

impl DisplayList {
    /// While expanding resources, report each input command's output
    /// position in order. A single SVG can shift thousands of later lines.
    pub fn text_relocations(&mut self) -> impl FnMut(usize, usize) + '_ {
        let mut slots = self.retained_text.slots.iter_mut().peekable();
        move |before, after| {
            if let Some(slot) = slots.next_if(|s| s.index == before) {
                slot.index = after;
            }
        }
    }
}

impl RetainedText {
    pub(super) fn begin(&mut self, previous: Option<Arc<DisplayList>>) {
        self.source = Some((
            std::thread::current().id(),
            rustkit_text::webfonts::generation(),
        ));
        if let Some(old) = previous {
            if old.retained_text.source == self.source && !old.retained_text.slots.is_empty() {
                self.previous = Some(old);
            }
        }
    }

    pub(super) fn finish(&mut self) {
        self.previous = None;
        if let Some((_, generation)) = self.source {
            if generation != rustkit_text::webfonts::generation() {
                self.slots.clear();
            }
            tracing::debug!(
                retained = self.reused,
                recorded = self.slots.len(),
                cursor = self.cursor,
                "Text command reuse"
            );
        }
    }

    pub(super) fn slot(&self, b: &LayoutBox, raw: &str, size: f32) -> Option<Key> {
        let (_, generation) = self.source?;
        if self.slots.len() >= MAX_SLOTS {
            return None;
        }
        let s = &b.style;
        let d = s.text_decoration_line;
        if s.text_transform != TextTransform::None
            || s.font_stretch != FontStretch::Normal
            || d.underline
            || d.overline
            || d.line_through
            || s.background_clip == rustkit_css::BackgroundClip::Text
            || style_spacing_px(s, size) != (0.0, 0.0)
            || generation != rustkit_text::webfonts::generation()
        {
            return None;
        }
        let content = b.dimensions.content;
        let (x, top) = match b.text_lines.as_deref() {
            None => (content.x, content.y),
            Some([line])
                if !raw.is_empty()
                    && line.text == raw
                    && line.justify_space == 0.0
                    && b.text_line_pitch.is_none_or(f32::is_finite) =>
            {
                // The first fragment has no vertical pitch contribution.
                let rect = line.fragment_rect(0, content.x, content.y, 0.0, 0.0);
                (rect.x, rect.y)
            }
            _ => return None,
        };
        Some(Key {
            node: b.text_sources.first()?.node,
            x,
            top,
            height: s.line_height,
        })
    }

    pub(super) fn replay(
        &mut self,
        key: Key,
        raw: &str,
        style: &ComputedStyle,
        size: f32,
        commands: &mut Vec<DisplayCommand>,
    ) -> bool {
        let Some(old) = self.previous.as_ref() else {
            return false;
        };
        // Skip a short removed range, or leave the cursor in place for
        // an insertion. Never scan the rest of a page per missing line.
        let remaining = &old.retained_text.slots[self.cursor..];
        let Some(at) = remaining.iter().take(32).position(|s| s.node == key.node) else {
            return false;
        };
        let slot = &remaining[at];
        self.cursor += at + 1;
        let Some(cmd) = old.commands.get(slot.index) else {
            return false;
        };
        let DisplayCommand::Text {
            text,
            font_family,
            font_size,
            font_weight,
            font_style,
            run: Some(run),
            ..
        } = cmd
        else {
            return false;
        };
        let slant = match style.font_style {
            FontStyle::Normal => 0,
            FontStyle::Italic => 1,
            FontStyle::Oblique => 2,
        };
        if slot.run.as_ptr() != Arc::as_ptr(run)
            || slot.height != key.height
            || *font_size != size
            || *font_weight != style.font_weight.0
            || *font_style != slant
            || *font_family != style.font_family
            || text != raw
        {
            return false;
        }
        self.slots.push(Slot {
            index: commands.len(),
            ..slot.clone()
        });
        let mut next = cmd.clone();
        if let DisplayCommand::Text {
            x,
            y,
            color,
            undilated,
            ..
        } = &mut next
        {
            *x = key.x;
            *y = key.top + slot.half_leading;
            *color = style.color;
            *undilated = !style.text_dilated();
        }
        commands.push(next);
        self.reused += 1;
        true
    }

    pub(super) fn record(&mut self, key: Key, half_leading: f32, commands: &[DisplayCommand]) {
        if let Some(DisplayCommand::Text { run, .. }) = commands.last() {
            self.slots.push(Slot {
                index: commands.len() - 1,
                node: key.node,
                run: run.as_ref().map(Arc::downgrade).unwrap_or_default(),
                height: key.height,
                half_leading,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoxType, Color, Float, Length, Position, Rect, TextLine, TextSource};

    fn line(node: usize, content: &str) -> LayoutBox {
        let mut style = ComputedStyle::new();
        style.font_family = "Arial".into();
        style.font_size = Length::Px(16.0);
        let mut b = LayoutBox::new(BoxType::Text(content.into()), style);
        b.node_id = Some(node);
        b.text_sources.push(TextSource {
            node,
            at: 0,
            skip: 0,
            len: content.chars().count(),
            collapsible: true,
        });
        b.dimensions.content = Rect::new(4.0, 6.0, 120.0, 20.0);
        b
    }

    fn block(children: Vec<LayoutBox>) -> LayoutBox {
        let mut b = LayoutBox::new(BoxType::Block, ComputedStyle::new());
        b.dimensions.content = Rect::new(0.0, 0.0, 400.0, 200.0);
        b.children = children;
        b
    }

    fn paint(root: &LayoutBox, old: Option<Arc<DisplayList>>) -> DisplayList {
        crate::begin_paint_pass(853);
        let list = DisplayList::build_replacing(root, Default::default(), None, old);
        assert_eq!(list.commands, DisplayList::build(root).commands);
        assert!(list.retained_text.previous.is_none());
        list
    }

    #[test]
    fn consecutive_edits_reuse_moved_and_recoloured_lines_after_resource_expansion() {
        let mut root = block(vec![line(1, "one"), line(2, "two"), line(3, "three")]);
        let mut old = paint(&root, None);
        // A resource ahead of the text now takes two extra commands.
        {
            let n = old.commands.len();
            let mut relocate = old.text_relocations();
            for i in 0..n {
                relocate(i, i + 2);
            }
        }
        old.commands.splice(
            0..0,
            [
                DisplayCommand::PushClip(Rect::default()),
                DisplayCommand::PopClip,
            ],
        );
        let old = Arc::new(old);
        let original = old.commands.clone();
        root.children.remove(0);
        root.children.insert(0, line(4, "new"));
        root.children[1].style.color = Color::from_rgb(80, 25, 140);
        root.children[1].dimensions.content.y = 43.75;
        root.children[1].text_lines = Some(vec![TextLine {
            text: "two".into(),
            width: 50.0,
            x_offset: 23.0,
            justify_space: 0.0,
        }]);
        let next = paint(&root, Some(old.clone()));
        assert_eq!(old.commands, original);
        // Some platform shapers don't provide glyph runs. Verification
        // mode also bypasses whole-command reuse to check the line cache.
        let supported = cfg!(any(windows, target_os = "macos"))
            && crate::text::pass_memo_mode() == crate::text::PassMemoMode::On;
        if supported {
            assert_eq!(next.retained_text.reused, 2);
        }
        let third = paint(&root, Some(Arc::new(next)));
        if supported {
            assert_eq!(third.retained_text.reused, 3);
        }
    }

    #[test]
    fn stale_text_or_font_inputs_and_interactive_paint_use_fresh_commands() {
        let root = block(vec![line(7, "sample")]);
        let old = Arc::new(paint(&root, None));
        let edits: &[fn(&mut LayoutBox)] = &[
            |b| *b = line(7, "edited"),
            |b| b.style.font_size = Length::Px(18.0),
            |b| b.style.font_weight = rustkit_css::FontWeight(700),
            |b| b.style.line_height = LineHeight::Px(30.0),
            |b| b.style.font_style = FontStyle::Italic,
            |b| b.style.font_family = "Georgia".into(),
            |b| b.style.letter_spacing = Length::Px(2.0),
            |b| b.style.text_decoration_line.underline = true,
            |b| b.style.text_transform = TextTransform::Uppercase,
            |b| {
                b.text_lines = Some(vec![TextLine {
                    text: "sample".into(),
                    width: 80.0,
                    x_offset: 0.0,
                    justify_space: 1.0,
                }])
            },
        ];
        for edit in edits {
            let mut changed = root.clone();
            edit(&mut changed.children[0]);
            assert_eq!(paint(&changed, Some(old.clone())).retained_text.reused, 0);
        }
        let selection = std::collections::HashMap::from([(7, (0, 2))]);
        let selected =
            DisplayList::build_replacing(&root, selection.clone(), Some((7, 1)), Some(old.clone()));
        assert_eq!(selected.retained_text.reused, 0);
        assert_eq!(
            selected.commands,
            DisplayList::build_with_selection(&root, selection, Some((7, 1))).commands
        );
        let mut invalid = (*old).clone();
        if let Some((_, generation)) = invalid.retained_text.source.as_mut() {
            *generation ^= 1;
        }
        assert_eq!(
            paint(&root, Some(Arc::new(invalid))).retained_text.reused,
            0
        );
    }

    #[test]
    fn direct_flow_paints_lifted_boxes_once_and_hit_testing_keeps_the_same_order() {
        let mut lifted = block(vec![line(3, "lifted")]);
        lifted.position = Position::Absolute;
        lifted.z_index = 1;
        let mut faded = block(vec![line(4, "faded")]);
        faded.style.opacity = 0.5;
        let mut root = block(vec![block(vec![
            line(1, "one"),
            lifted,
            faded,
            line(2, "two"),
        ])]);
        let fast = DisplayList::build(&root);
        assert!(root.children[0].stack_order.0.borrow().is_none());
        assert_eq!(root.hit_test(10.0, 10.0).unwrap().node_id, Some(3));
        // An empty float forces the full order, without adding paint.
        let mut float = block(Vec::new());
        float.float = Float::Left;
        root.children[0].children.push(float);
        root.forget_hit_overflow();
        let full = DisplayList::build(&root);
        assert_eq!(fast.commands, full.commands);
        assert_eq!(root.hit_test(10.0, 10.0).unwrap().node_id, Some(3));
    }
}
