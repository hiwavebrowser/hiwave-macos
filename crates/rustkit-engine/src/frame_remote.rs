//! Frames whose document may not reach the page's: another origin's, and those with a `sandbox` attribute. Each has a
//! JS runtime of its own, so no object of the one is in the other's heap, and gets only what is named here
//! (docs/design/CROSS_ORIGIN_FRAMES.md). Off unless [`EngineConfig::cross_origin_frames`].

use super::*;
use std::time::{Duration, Instant};

/// Such frames in one page, the ones inside them counted too. Past it a frame stays blank, and the console says so.
pub(crate) const MAX_REMOTE_FRAMES: usize = 24;
/// What these frames have together of a turn that the page has used up: the shortest delay of a nested timer.
const FLOOR: Duration = Duration::from_millis(4);
/// The execution that is stopped at its time limit for the third time is the document's last.
const LAST_STOP: u32 = 3;

/// What a document may do by the `sandbox` attributes above it. The tokens not named here change nothing: what they
/// would allow is not allowed in any such frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sandbox {
    pub(crate) scripts: bool,
    pub(crate) same_origin: bool,
}

impl Sandbox {
    pub(crate) const NONE: Self = Self { scripts: true, same_origin: true };

    fn of(attribute: Option<&str>) -> Self {
        let Some(attribute) = attribute else { return Self::NONE };
        let allows = |name: &str| attribute.split_ascii_whitespace().any(|token| token.eq_ignore_ascii_case(name));
        Self { scripts: allows("allow-scripts"), same_origin: allows("allow-same-origin") }
    }

    /// Of a frame with these flags, in a document with the flags `above`.
    fn within(self, above: Self) -> Self {
        Self { scripts: self.scripts && above.scripts, same_origin: self.same_origin && above.same_origin }
    }
}

/// Who a frame's document is.
#[derive(Debug, Clone)]
pub(crate) struct Standing {
    pub(crate) origin: url::Origin,
    pub(crate) sandbox: Sandbox,
    /// It gets a runtime of its own.
    pub(crate) remote: bool,
}

/// The turns of a frame that has its own runtime.
#[derive(Debug, Default)]
pub(crate) struct RemoteFrame {
    /// Time that passed in turns it had no part in.
    owed_ms: u64,
    missed: u32,
}

/// A page's turn, for the frames that come after it.
pub(crate) struct PageTurn {
    pub(crate) elapsed_ms: u64,
    pub(crate) real_clock: bool,
    /// What the page's own documents took of it.
    pub(crate) took: Duration,
}

impl Engine {
    /// The origin of view `id`'s document: for a frame, what it was made with.
    pub(crate) fn document_origin(&self, id: EngineViewId) -> url::Origin {
        let view = self.views.get(&id);
        let given = view.and_then(|view| view.doc.origin.clone());
        given.or_else(|| view?.doc.url.as_ref().map(Url::origin)).unwrap_or_else(url::Origin::new_opaque)
    }

    /// The origins of view `id`'s document and of those above it, for the policies that ask them.
    pub(crate) fn origins_above(&self, id: EngineViewId) -> Vec<rustkit_net::Origin> {
        let of = |view: EngineViewId| match Url::parse(&self.document_origin(view).ascii_serialization()) {
            Ok(url) => rustkit_net::Origin::from_url(&url),
            Err(_) => rustkit_net::Origin::Opaque(String::new()),
        };
        self.views_above(id).into_iter().map(of).collect()
    }

    /// View `id` and the ones whose documents it is in, up to the page.
    fn views_above(&self, id: EngineViewId) -> Vec<EngineViewId> {
        let mut out = vec![id];
        while let Some(up) = out.last().and_then(|at| self.view_above(*at)) {
            out.push(up);
            if out.len() > MAX_FRAME_DEPTH + 1 {
                break;
            }
        }
        out
    }

    fn view_above(&self, id: EngineViewId) -> Option<EngineViewId> {
        self.views.iter().find(|(_, view)| view.frames.values().any(|frame| frame.view == id)).map(|(up, _)| *up)
    }

    /// A document with an origin like no other is no site's: `documents` are those of view `id` and above, the page's
    /// first.
    pub(crate) fn name_no_opaque(&self, id: EngineViewId, documents: &mut [Option<Url>]) {
        for (at, document) in self.views_above(id).into_iter().zip(documents.iter_mut().rev()) {
            let origin = self.views.get(&at).and_then(|view| view.doc.origin.as_ref());
            if origin.is_some_and(|origin| !origin.is_tuple()) && self.within_remote(at) {
                *document = None;
            }
        }
    }

    /// Whether view `id` is, or is in, a frame with a runtime of its own.
    pub(crate) fn within_remote(&self, id: EngineViewId) -> bool {
        self.views_above(id).into_iter().any(|at| self.has_own_runtime(at))
    }

    pub(crate) fn has_own_runtime(&self, id: EngineViewId) -> bool {
        self.views.get(&id).is_some_and(|view| view.remote.is_some())
    }

    /// The view at the top of those that share view `id`'s runtime.
    pub(crate) fn runtime_top(&self, id: EngineViewId) -> EngineViewId {
        let above = self.views_above(id);
        above.iter().copied().find(|at| self.has_own_runtime(*at)).or_else(|| above.last().copied()).unwrap_or(id)
    }

    /// Who the document at `target` is, in the frame of view `id` that `request` is of.
    pub(crate) fn standing(&self, id: EngineViewId, request: &rustkit_bindings::FrameRequest, target: &Url) -> Standing {
        let page = self.document_origin(id);
        let above = self.views.get(&id).map_or(Sandbox::NONE, |view| view.doc.sandbox);
        let sandbox = Sandbox::of(request.sandbox.as_deref()).within(above);
        let about = target.scheme() == "about";
        let origin = match (sandbox.same_origin, about) {
            // A blank document made in a sandboxed one is of it.
            (_, true) if request.sandbox.is_none() => page.clone(),
            (false, _) => url::Origin::new_opaque(),
            (true, true) => page.clone(),
            (true, false) => target.origin(),
        };
        let remote = self.config.cross_origin_frames && (request.sandbox.is_some() || origin != page);
        Standing { origin, sandbox, remote }
    }

    /// Whether the switch lets `target` load in a frame of any origin.
    pub(crate) fn loads_in_any_frame(&self, target: &Url) -> bool {
        self.config.cross_origin_frames && matches!(target.scheme(), "http" | "https" | "data" | "about")
    }

    /// The frames with a runtime of their own in the page of view `id`, outer ones first: the view each is in, its
    /// iframe and its own view.
    fn remote_frames(&self, id: EngineViewId) -> Vec<(EngineViewId, usize, EngineViewId)> {
        let (mut found, mut level) = (Vec::new(), vec![id]);
        while !level.is_empty() {
            let mut next = Vec::new();
            for up in level {
                let Some(view) = self.views.get(&up) else { continue };
                let mut frames: Vec<_> = view.frames.iter().map(|(node, frame)| (*node, frame.view)).collect();
                frames.sort_unstable_by_key(|(node, _)| *node);
                for (node, fid) in frames {
                    next.push(fid);
                    if self.has_own_runtime(fid) {
                        found.push((up, node, fid));
                    }
                }
            }
            level = next;
        }
        found
    }

    /// Whether the page view `id` is in may have another such frame.
    pub(crate) fn has_room_for_remote(&self, id: EngineViewId) -> bool {
        let top = self.views_above(id).pop().unwrap_or(id);
        self.remote_frames(top).len() < MAX_REMOTE_FRAMES
    }

    /// A runtime and bindings for the document of iframe `node` of view `id`. What they are given is all there is:
    /// no dialog, clipboard, pop-up or close right, no bridge to the app, no window of the page.
    pub(crate) fn remote_realm(
        &self,
        id: EngineViewId,
        node: usize,
        url: &Url,
        markup: &str,
        standing: &Standing,
    ) -> Option<(DomBindings, Rc<Document>, (f64, f64))> {
        let parent = self.views.get(&id)?.doc.live_bindings()?;
        // With no scripts, `<noscript>` is markup.
        let document = Rc::new(frame_load::frame_document(url, markup, standing.sandbox.scripts)?);
        let size = self.frame_viewport(id, node, parent);
        let name = self.node(id, node).and_then(|frame| frame.get_attribute("name").map(str::to_string)).unwrap_or_default();
        match self.remote_bindings(parent, url, document.clone(), size, standing, &name, self.view_above(id).is_none()) {
            Ok(child) => {
                parent.show_remote(node, &child).ok()?;
                Some((child, document, size))
            }
            Err(e) => {
                warn!(error = %e, "frames: a frame has no runtime");
                None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_bindings(
        &self,
        parent: &DomBindings,
        url: &Url,
        document: Rc<Document>,
        size: (f64, f64),
        standing: &Standing,
        name: &str,
        in_top: bool,
    ) -> Result<DomBindings, rustkit_bindings::BindingError> {
        let mut runtime = JsRuntime::with_config(rustkit_js::JsRuntimeConfig {
            max_job_iterations: microtask_job_cap(&self.config),
            timeout: Some(Duration::from_millis(self.config.script_budget_ms)),
            ..Default::default()
        })?;
        self.apply_host_reentry_limit(&mut runtime);
        let child = parent.new_remote(runtime, in_top)?;
        if let Some(filter) = &self.script_filter {
            child.set_script_filter(filter(url));
        }
        child.set_deterministic_clock(self.config.deterministic_page_clock);
        child.set_grid_frame_stamps(self.config.grid_frame_stamps);
        child.set_document(document)?;
        child.set_location(url)?;
        child.set_dimensions(size.0, size.1)?;
        if !standing.origin.is_tuple() {
            child.set_opaque_origin()?;
        } else if url.scheme() == "about" {
            child.inherit_origin_from(parent);
        }
        if !standing.sandbox.scripts {
            child.refuse_handlers()?;
        }
        child.name_window(name)?;
        child.set_module_base(url.as_str());
        child.enable_net_bridge_with(self.config.web_socket)?;
        child.enable_frames()?;
        if self.config.webassembly {
            child.enable_webassembly()?;
        }
        Ok(child)
    }

    /// The turns of the frames that have a runtime of their own, after those of the page `id`'s own documents. No
    /// script of the page is on the stack here, and none of one frame while another's runs.
    pub(crate) async fn pump_remote_frames(&mut self, id: EngineViewId, turn: PageTurn, out: &mut LivePump) {
        let mut frames = self.remote_frames(id);
        if frames.is_empty() {
            return;
        }
        // Whoever has waited longest is first.
        frames.sort_by_key(|(_, _, fid)| std::cmp::Reverse(self.views.get(fid).and_then(|v| v.remote.as_ref()).map_or(0, |r| r.missed)));
        let hidden = self.views.get(&id).is_some_and(|view| view.page_hidden);
        let mut left = Duration::from_millis(LIVE_FRAME_MS).saturating_sub(turn.took).max(FLOOR);
        for (up, node, fid) in frames {
            // One of the frames before it may have taken it out.
            let Some(remote) = self.views.get_mut(&fid).and_then(|view| view.remote.as_mut()) else { continue };
            if left.is_zero() {
                remote.owed_ms = remote.owed_ms.saturating_add(turn.elapsed_ms);
                remote.missed += 1;
                // A hidden page is not woken for its frames.
                if !hidden {
                    out.next_timer_ms = Some(0);
                }
                continue;
            }
            let elapsed_ms = turn.elapsed_ms.saturating_add(std::mem::take(remote).owed_ms);
            let started = Instant::now();
            let mut changed = self.advance_frame_load(up, node, fid).await;
            self.turn_frame_ms = (left.as_millis() as u64).clamp(1, LIVE_FRAME_MS);
            let pump = Box::pin(self.pump_live_on(fid, elapsed_ms, turn.real_clock)).await;
            self.turn_frame_ms = LIVE_FRAME_MS;
            left = left.saturating_sub(started.elapsed());
            self.retire_after_stops(id, fid);
            changed |= pump.relaid_out;
            out.in_flight += pump.in_flight;
            out.next_timer_ms = match (out.next_timer_ms, pump.next_timer_ms) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            if changed {
                out.relaid_out = true;
                self.paint_above(up);
            }
        }
    }

    /// A frame whose scripts do not end is as it was last painted from here on. The page goes on.
    fn retire_after_stops(&mut self, page: EngineViewId, fid: EngineViewId) {
        let stops = self.views.get(&fid).and_then(|view| view.doc.live_bindings()).map_or(0, DomBindings::stops);
        if stops < LAST_STOP {
            return;
        }
        for at in self.script_tree(fid) {
            if let Some(view) = self.views.get_mut(&at) {
                view.doc.media = media::MediaElements::default();
            }
        }
        self.retire_script(fid);
        let url = self.views.get(&fid).and_then(|view| view.doc.url.clone()).map_or_else(String::new, |url| url.to_string());
        if let Some((view, bindings)) = self.views.get(&page).and_then(|view| Some((view, view.doc.live_bindings()?))) {
            inspector_glue::console_error(bindings, &view.inspector, &format!("The frame at '{url}' was ended: its scripts ran too long."));
        }
    }

    /// A frame of view `id` changed: its document and those above it are painted again.
    fn paint_above(&mut self, id: EngineViewId) {
        for at in self.views_above(id) {
            if !matches!(self.repaint_over_layout(at), Ok(true)) {
                if let Err(e) = self.relayout_for(at, RelayoutCause::Timer) {
                    debug!(error = %e, "frames: the layout after a frame's turn failed");
                }
            }
        }
    }

    /// The image stores of view `id`'s frames that are not its own.
    pub(crate) fn frame_images(&self, id: EngineViewId) -> Vec<Arc<ImageManager>> {
        let own = self.images_of(id).manager.clone();
        let (mut found, mut views): (Vec<Arc<ImageManager>>, Vec<EngineViewId>) = (Vec::new(), vec![id]);
        while let Some(view) = views.pop().and_then(|at| self.views.get(&at)) {
            for frame in view.frames.values() {
                views.push(frame.view);
                let store = self.images_of(frame.view).manager.clone();
                if !Arc::ptr_eq(&store, &own) && !found.iter().any(|held| Arc::ptr_eq(held, &store)) {
                    found.push(store);
                }
            }
        }
        found
    }
}
