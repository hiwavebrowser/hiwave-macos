//! Whether a document is still in its page: a script can hold a frame's window, its Storage or its document after
//! the iframe has left, and the engine hears of that only after the script.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// A document's place in the tree of a page's frames.
#[derive(Clone, Default)]
pub struct FramePlace(Rc<Place>);

#[derive(Default)]
struct Place {
    left: Cell<bool>,
    above: Option<FramePlace>,
}

impl FramePlace {
    /// The place of a frame in this document.
    pub(crate) fn inside(&self) -> Self {
        Self(Rc::new(Place { left: Cell::new(false), above: Some(self.clone()) }))
    }

    pub(crate) fn leave(&self) {
        self.0.left.set(true);
    }

    /// Its iframe, or that of a frame it is in, was taken out, or shows another document.
    pub fn left(&self) -> bool {
        let mut at = Some(self);
        while let Some(place) = at {
            if place.0.left.get() {
                return true;
            }
            at = place.0.above.as_ref();
        }
        false
    }
}

/// The places of a document's frames, by iframe, and of its spare.
#[derive(Default)]
pub(crate) struct FramePlaces {
    pub(crate) by_node: HashMap<usize, FramePlace>,
    pub(crate) spare: Option<FramePlace>,
}

/// What a document's bindings keep for it as a frame and for the frames in it.
#[derive(Default)]
pub(crate) struct Framing {
    pub(crate) place: FramePlace,
    pub(crate) places: Rc<RefCell<FramePlaces>>,
    /// The document has an origin like no other.
    pub(crate) opaque: Cell<bool>,
    /// The origins of the documents above it, nearest first, where a runtime between them keeps script from asking.
    pub(crate) origins_above: RefCell<Vec<String>>,
    /// The attributes of each iframe of the document as it was
    /// bound (the parser's), until that frame is first asked for: a markup
    /// frame is asked for at the engine's scan, after the page's first
    /// scripts, and its attributes as parsed count for that navigation.
    /// `None` (nothing kept) unless `enable_frames` ran.
    pub(crate) attributes_parsed: Rc<RefCell<Option<HashMap<usize, crate::dom::FrameAttributes>>>>,
}

impl FramePlaces {
    /// Iframe `node` shows the document at `place` now, in place of the one it had.
    pub(crate) fn show(&mut self, node: usize, place: FramePlace) {
        if let Some(old) = self.by_node.insert(node, place) {
            old.leave();
        }
    }

    pub(crate) fn take_out(&mut self, node: usize) {
        if let Some(place) = self.by_node.remove(&node) {
            place.leave();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_leaves_with_every_frame_it_is_in() {
        let page = FramePlace::default();
        let (frame, other) = (page.inside(), page.inside());
        let nested = frame.inside();
        let mut places = FramePlaces::default();
        places.show(1, frame.clone());
        places.show(2, other.clone());
        places.take_out(1);
        assert_eq!([&page, &frame, &nested, &other].map(FramePlace::left), [false, true, true, false]);
        places.show(2, page.inside());
        assert!(other.left(), "another document is in its iframe");
    }
}
