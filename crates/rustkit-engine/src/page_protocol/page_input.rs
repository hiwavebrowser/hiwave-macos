//! Whose the pointer and key input is: it belongs to the page it was made on, as in Chrome 148.

use super::{coalesce, EndpointSide, PageCmd, PageEvent, PageInput};
use crate::{ClickOutcome, Engine, EngineViewId};

pub(super) struct InputState {
    /// The navigation whose document input goes to. Input that waits when another document takes the
    /// view was made on the page before it and is dropped ([`EndpointSide::leave_input_behind`]).
    document: u64,
    /// The view is the app's own (its chrome, a panel). It shows only the app's documents, so it hears what
    /// was typed while it opened.
    pub(super) app_owned: bool,
    /// The primary button is down.
    button_down: bool,
    /// The primary button went down on the page before this one: its release is no click here.
    pressed_before: bool,
}

impl InputState {
    /// A view that has its document already is one the window shows.
    pub(super) fn of(engine: &Engine, view: EngineViewId) -> Self {
        let document = engine.view_control(view).map_or(0, |control| control.committed_nav());
        Self { document, app_owned: false, button_down: false, pressed_before: false }
    }

    pub(super) fn document(&self) -> u64 {
        self.document
    }

    pub(super) fn pressed(&mut self) {
        (self.button_down, self.pressed_before) = (true, false);
    }

    pub(super) fn release(&mut self, engine: &mut Engine, view: EngineViewId, x: f32, y: f32) -> ClickOutcome {
        self.button_down = false;
        if !std::mem::take(&mut self.pressed_before) {
            return engine.click_at_point(view, x, y);
        }
        engine.release_at_point(view, x, y);
        ClickOutcome::default()
    }
}

impl PageInput {
    /// Whether a person's pointer or keyboard (or an assistive client) made it on the page they saw; the
    /// rest are the window's own questions and notices.
    fn is_made_on_the_page(&self) -> bool {
        match self {
            PageInput::Accessibility(_)
            | PageInput::TextKey { .. }
            | PageInput::KeyUp { .. }
            | PageInput::DeadKey { .. }
            | PageInput::MouseDown { .. }
            | PageInput::SecondaryDown { .. }
            | PageInput::SecondaryUp { .. }
            | PageInput::MouseMove { .. }
            | PageInput::MouseLeave
            | PageInput::Click { .. }
            | PageInput::FocusAt { .. }
            | PageInput::Scroll { .. }
            | PageInput::ScrollAt { .. }
            | PageInput::FormSubmit { .. }
            | PageInput::CommandKey { .. }
            | PageInput::Ime(_)
            | PageInput::Edit(_) => true,
            PageInput::LinkAt { .. }
            | PageInput::TakeNavigation { .. }
            | PageInput::TakeOpenRequests { .. }
            | PageInput::TakeCloseRequest { .. }
            | PageInput::HasFocus { .. }
            | PageInput::HasTextFocus { .. }
            | PageInput::TabFocus { .. } => false,
        }
    }
}

impl EndpointSide {
    /// The view has a document the window has no frame of: what a person did meanwhile, they did on the
    /// page before. It is dropped here, and what follows too until the window gets the frame
    /// ([`Self::input_goes_to`]) or the load is over.
    pub(super) fn leave_input_behind(&mut self, engine: &Engine, load_over: bool) {
        let Some(document) = engine.view_control(self.view).map(|control| control.committed_nav()) else {
            return;
        };
        if load_over {
            self.input_goes_to(document);
        } else if document != self.input.document {
            self.drop_waiting_input();
        }
    }

    /// The window is about to show `document`: input is made on it from now on. Called before its first
    /// frame is sent, so what waits was made on the page before. Navigation ids grow, and a late frame
    /// of an older document changes nothing.
    pub(super) fn input_goes_to(&mut self, document: u64) {
        if document > self.input.document {
            self.drop_waiting_input();
            self.input.document = document;
        }
    }

    /// Drop the pointer and key input that waits; the rest keeps its order.
    fn drop_waiting_input(&mut self) {
        if self.input.app_owned {
            return;
        }
        while let Ok(cmd) = self.rx.try_recv() {
            self.deferred.push_back(cmd);
        }
        let mut dropped = 0usize;
        for cmd in std::mem::take(&mut self.deferred) {
            match cmd {
                PageCmd::Input(input) if input.is_made_on_the_page() => {
                    dropped += 1;
                    match input {
                        PageInput::MouseDown { .. } => self.input.button_down = true,
                        PageInput::Click { .. } => self.input.button_down = false,
                        PageInput::CommandKey { key, token, .. } => {
                            // The menu takes a chord the page does not claim; an edit belongs to the page before too.
                            let claimed = matches!(key.to_ascii_lowercase().as_str(), "v" | "x" | "z");
                            self.emit(PageEvent::KeyEquivalentDone { token, claimed });
                        }
                        _ => {}
                    }
                }
                other => self.deferred.push_back(other),
            }
        }
        self.input.pressed_before = self.input.button_down;
        if dropped > 0 {
            tracing::info!(dropped, "Input made on the page before this one dropped");
        }
    }

    /// [`coalesce`], which leaves out the presses and releases queued ahead of a navigation: the last of them still
    /// says whether the button is down when the next document comes.
    pub(super) fn coalesced(&mut self, batch: Vec<PageCmd>) -> Vec<PageCmd> {
        if let Some(leaving) = batch.iter().rposition(leaves_the_page) {
            let last = batch[..leaving].iter().rev().find_map(|cmd| match cmd {
                PageCmd::Input(PageInput::MouseDown { .. }) => Some(true),
                PageCmd::Input(PageInput::Click { .. }) => Some(false),
                _ => None,
            });
            self.input.button_down = last.unwrap_or(self.input.button_down);
        }
        coalesce(batch)
    }
}

/// Whether the view gets another document, or none, by `cmd`.
fn leaves_the_page(cmd: &PageCmd) -> bool {
    matches!(cmd, PageCmd::Navigate { .. } | PageCmd::LoadHtml { .. } | PageCmd::Reload { .. } | PageCmd::Close)
}

/// Pointer input queued ahead of a navigation is for a document the
/// user has left (Z row S2, reopened: a load held the thread for 11 s
/// while the pointer moved; the thirty moves, leaves, presses and
/// clicks waiting when the tab was closed were each a ~100 ms hover
/// restyle on the leaving page, every listener refused by the
/// navigation's interrupt word, and the new page loaded three seconds
/// late). A queued click is answered with nothing: the window does not
/// wait on it. Keys and scrolls are left alone; input marks stay for
/// the latency figure. What is behind the navigation waits:
/// [`EndpointSide::input_goes_to`] says whose it is.
pub(super) fn without_input_for_the_page_left(out: Vec<PageCmd>) -> Vec<PageCmd> {
    let Some(at) = out.iter().rposition(leaves_the_page) else {
        return out;
    };
    let mut kept = Vec::with_capacity(out.len());
    let mut dropped = 0usize;
    for (i, cmd) in out.into_iter().enumerate() {
        if i < at {
            match cmd {
                PageCmd::Input(PageInput::MouseMove { .. }
                    | PageInput::MouseLeave
                    | PageInput::MouseDown { .. }
                    | PageInput::SecondaryDown { .. }
                    | PageInput::SecondaryUp { .. },
                ) => {
                    dropped += 1;
                    continue;
                }
                PageCmd::Input(PageInput::Click { reply, .. }) => {
                    let _ = reply.send(crate::ClickOutcome::default());
                    dropped += 1;
                    continue;
                }
                _ => {}
            }
        }
        kept.push(cmd);
    }
    if dropped > 0 {
        tracing::info!(dropped, "Pointer input queued ahead of a navigation dropped: the page is being left");
    }
    kept
}
