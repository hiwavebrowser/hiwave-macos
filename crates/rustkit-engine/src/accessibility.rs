//! CH3.A8: a view's accessibility tree and what an assistive client asks
//! of it. Red-test stage: the protocol is wired, the tree holds only the
//! document and an action does nothing.

use super::*;
use rustkit_a11y::{AxAction, AxNode, AxRect, AxSnapshot, Role};

/// What a snapshot was built from. The same key, the same tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessibilityKey {
    nav: u64,
    frame: u64,
}

impl Engine {
    pub fn accessibility_key(&self, id: EngineViewId) -> Option<AccessibilityKey> {
        let view = self.views.get(&id)?;
        Some(AccessibilityKey { nav: view.nav_id, frame: view.frame_generation })
    }

    pub fn accessibility_snapshot(&self, id: EngineViewId) -> Option<AxSnapshot> {
        let view = self.views.get(&id)?;
        let document = view.document.clone()?;
        let mut top = AxNode::new(document.root().id.raw() as u64, Role::Document);
        if let Some((w, h)) = self.view_viewport(id) {
            top.rect = AxRect::new(0.0, 0.0, w, h);
        }
        Some(AxSnapshot::new(vec![top]))
    }

    pub fn accessibility_action(&mut self, id: EngineViewId, _action: AxAction) -> ClickOutcome {
        ClickOutcome { focused: self.focused_tag(id), navigate: None }
    }
}
