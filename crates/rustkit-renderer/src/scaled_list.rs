//! The device-px copy of a display list a scaled view draws from (`Renderer::set_scale`): every frame
//! on a Retina display. Each command is scaled the first time it is drawn and kept until the page
//! hands over another list, so a scroll frame scales only what it brings into view.

use rustkit_layout::{scale_command, DisplayCommand, DisplayList};
use std::ops::Range;
use std::sync::{Arc, Weak};

/// Past this many commands (the placeholders alone are tens of MB) a list is scaled frame by frame.
const MAX_KEPT: usize = 200_000;

#[derive(Default)]
pub(crate) struct ScaledList {
    /// Weak: a replaced list frees its text at once, and its address cannot come back as another's.
    list: Weak<DisplayList>,
    scale: f32,
    /// As long as the list, so a run of it is the same run here. A command not drawn yet is a
    /// placeholder.
    commands: Vec<DisplayCommand>,
    done: Vec<bool>,
}

impl ScaledList {
    /// Start over for `list` at `scale` unless it is the one held. False when it is not kept.
    pub(crate) fn hold(&mut self, list: &Arc<DisplayList>, scale: f32) -> bool {
        let len = list.commands.len();
        if len > MAX_KEPT {
            *self = Self::default();
            return false;
        }
        if self.list.as_ptr() != Arc::as_ptr(list) || self.scale != scale {
            self.list = Arc::downgrade(list);
            self.scale = scale;
            self.commands.clear();
            self.commands.resize(len, DisplayCommand::PopClip);
            self.done.clear();
            self.done.resize(len, false);
        }
        true
    }

    /// Scale what of `range` has not been yet; returns how many commands that was.
    pub(crate) fn fill(&mut self, from: &[DisplayCommand], range: Range<usize>) -> u64 {
        let mut scaled = 0;
        for i in range {
            if !self.done[i] {
                self.commands[i] = scale_command(&from[i], self.scale);
                self.done[i] = true;
                scaled += 1;
            }
        }
        scaled
    }

    pub(crate) fn run(&self, range: Range<usize>) -> &[DisplayCommand] {
        &self.commands[range]
    }
}

/// Where `part` lies in `list`, when it is a run of it.
pub(crate) fn run_of(list: &[DisplayCommand], part: &[DisplayCommand]) -> Option<Range<usize>> {
    let (list, part) = (list.as_ptr_range(), part.as_ptr_range());
    if part.start < list.start || part.end > list.end {
        return None;
    }
    let size = std::mem::size_of::<DisplayCommand>();
    let at = |p: *const DisplayCommand| (p as usize - list.start as usize) / size;
    Some(at(part.start)..at(part.end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustkit_css::Color;
    use rustkit_layout::Rect;

    fn list(n: usize) -> Arc<DisplayList> {
        let mut list = DisplayList::new();
        for i in 0..n {
            list.commands.push(DisplayCommand::SolidColor(Color::BLACK, Rect::new(0.0, i as f32, 1.0, 1.0)));
        }
        Arc::new(list)
    }

    #[test]
    fn a_command_is_scaled_once_for_a_list_and_a_scale() {
        let (page, mut kept) = (list(10), ScaledList::default());
        assert!(kept.hold(&page, 2.0));
        assert_eq!(kept.fill(&page.commands, 0..6), 6);
        assert_eq!(kept.run(3..4), [DisplayCommand::SolidColor(Color::BLACK, Rect::new(0.0, 6.0, 2.0, 2.0))]);
        // A scroll: the same list, two commands further.
        assert!(kept.hold(&page, 2.0));
        assert_eq!(kept.fill(&page.commands, 2..8), 2);
        assert_eq!(kept.fill(&page.commands, 0..8), 0);
        // Another scale, then another list of the same length: nothing is reused.
        kept.hold(&page, 3.0);
        assert_eq!(kept.fill(&page.commands, 0..8), 8);
        let next = list(10);
        kept.hold(&next, 3.0);
        assert_eq!(kept.fill(&next.commands, 0..8), 8);
    }

    #[test]
    fn a_part_is_found_only_in_its_own_list() {
        let (a, b) = (list(10), list(10));
        assert_eq!(run_of(&a.commands, &a.commands[2..5]), Some(2..5));
        assert_eq!(run_of(&a.commands, &a.commands[..]), Some(0..10));
        assert_eq!(run_of(&a.commands, &b.commands[2..5]), None);
    }
}
