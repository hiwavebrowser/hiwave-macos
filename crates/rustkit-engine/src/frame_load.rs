//! How an iframe's document loads: its response is fetched off the page's turn, its scripts and sheets
//! too, and its scripts run once they are in, in a page's order. The page goes on meanwhile; the iframe
//! hears `load` when its document has fired its own.
//!
//! The expected answers are Chrome 148's (tools/parity_oracle/frame_env_cases.json).

use super::*;
use frame_checks::{FrameAnswer, FrameAsk, FrameDocument, FrameResponse};
use frame_remote::Standing;
use std::future::Future;

/// How long one turn waits for a frame's fetches before it goes on without them.
const FRAME_SLICE: std::time::Duration = std::time::Duration::from_millis(2);

type Answer = Result<FrameResponse, NetError>;

/// The document of an iframe on its way.
pub(crate) struct FrameFetch {
    request: rustkit_bindings::FrameRequest,
    target: Url,
    answer: script_net::LiveFuture<Answer>,
}

/// A frame's document on its way to `load`.
pub(crate) struct FrameLoad {
    /// Its scripts, while any is out; `None` once they ran.
    feed: Option<ScriptFeed>,
    /// The sheets its scripts and its `load` wait for.
    sheets: Vec<SheetRequest>,
    /// Past this, a sheet or an image still out no longer holds the scripts or the `load`.
    until: tokio::time::Instant,
    /// The page's request: how the iframe hears `load`.
    initial: bool,
    quiet: bool,
}

/// What a new frame's document comes from.
pub(crate) enum FrameSource {
    /// `about:`, with its page's policies, and the markup of an `about:srcdoc`.
    Blank(Url, Option<String>),
    Fetched(Box<FrameDocument>),
}

pub(crate) fn frame_document(url: &Url, markup: &str, scripting: bool) -> Option<Document> {
    if url.as_str() == "about:srcdoc" {
        return Some(Document::parse_srcdoc(markup, scripting));
    }
    Document::parse_html_scripted(markup, scripting).ok()
}

async fn fetch_document(loader: Arc<ResourceLoader>, request: Request, ask: FrameAsk) -> Answer {
    let work = async { Ok(FrameResponse::read(loader.fetch(request).await?, ask).await) };
    tokio::time::timeout(LIVE_REQUEST_TIMEOUT, work).await.unwrap_or(Err(NetError::Timeout(LIVE_REQUEST_TIMEOUT)))
}

impl Engine {
    /// Ask for the document of iframe `request.node` of view `id`. What the frame shows stays until the answer is in.
    pub(crate) fn fetch_frame_document(
        &mut self,
        id: EngineViewId,
        request: rustkit_bindings::FrameRequest,
        target: Url,
        frame_src: &Option<Arc<rustkit_net::FrameSrc>>,
    ) {
        let any = self.loads_in_any_frame(&target).then(|| self.origins_above(id));
        let ask = FrameAsk { page: self.document_origin(id), any };
        let asked = frame_checks::document_request(&self.subresource_referrer(id), &request, &target, frame_src);
        let answer: script_net::LiveFuture<Answer> = match script_net::spawn_on_net(fetch_document(self.loader.clone(), asked, ask)) {
            Ok(spawned) => Box::pin(async move {
                spawned.await.unwrap_or_else(|| Err(NetError::RequestFailed("the frame's fetch ended early".into())))
            }),
            Err(work) => Box::pin(work),
        };
        if let Some(view) = self.views.get_mut(&id) {
            view.frame_docs.push(FrameFetch { request, target, answer });
        }
    }

    /// Iframe `node` of view `id` is asked for again, or has left: what is on its way for it is let go.
    pub(crate) fn forget_frame_document(&mut self, id: EngineViewId, node: usize) {
        if let Some(view) = self.views.get_mut(&id) {
            view.frame_docs.retain(|fetch| fetch.request.node != node);
        }
    }

    /// The iframe documents that arrived since the last turn, made. Whether a frame changed.
    pub(crate) async fn take_frame_documents(&mut self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get_mut(&id).filter(|v| !v.frame_docs.is_empty()) else { return false };
        let mut out = std::mem::take(&mut view.frame_docs);
        let mut arrived = Vec::new();
        let mut pause = std::pin::pin!(tokio::time::sleep(FRAME_SLICE));
        std::future::poll_fn(|cx| {
            let mut i = 0;
            while i < out.len() {
                match out[i].answer.as_mut().poll(cx) {
                    std::task::Poll::Ready(answer) => {
                        let FrameFetch { request, target, .. } = out.remove(i);
                        arrived.push((request, target, answer));
                    }
                    std::task::Poll::Pending => i += 1,
                }
            }
            if !arrived.is_empty() {
                return std::task::Poll::Ready(());
            }
            pause.as_mut().poll(cx)
        })
        .await;
        if let Some(view) = self.views.get_mut(&id) {
            view.frame_docs = out;
        }
        let above = self.origins_above(id);
        let mut changed = false;
        for (request, target, answer) in arrived {
            changed |= match self.frame_answer(answer, &target, &above) {
                FrameAnswer::Document(document) => self.make_frame(id, request, FrameSource::Fetched(document)).await,
                FrameAnswer::Kept => false,
                FrameAnswer::Blank(why) => self.leave_frame_blank(id, request.node, why),
            };
        }
        changed
    }

    fn frame_parent(&self, id: EngineViewId) -> Option<&DomBindings> {
        self.views.get(&id).and_then(|v| v.doc.live_bindings())
    }

    fn end_frame_realm(&self, id: EngineViewId, child: DomBindings) {
        if let Some(parent) = self.frame_parent(id) {
            parent.drop_child(child);
        }
    }

    /// The realm and document of a new frame, attached to its iframe, and the frame's size.
    fn frame_realm(&self, id: EngineViewId, node: usize, url: &Url, markup: &str) -> Option<(DomBindings, Rc<Document>, (f64, f64))> {
        // With the engine's scripting setting, as the top-level load
        // parses (HTML §13.2.3.5: `<noscript>` content is text).
        let document = Rc::new(frame_document(url, markup, self.config.javascript_enabled)?);
        let parent = self.frame_parent(id)?;
        let child = parent.new_child().ok()?;
        let size = self.frame_viewport(id, node, parent);
        // A frame's own frames are browsing contexts too (with nested
        // contexts on, as the top page's are): a frame made inside a
        // frame gets a window, as in Chrome (JetStream's `magicframe`).
        let bound = child
            .set_document(document.clone())
            .and_then(|_| child.set_location(url))
            .and_then(|_| child.set_dimensions(size.0, size.1))
            .and_then(|_| child.enable_net_bridge_with(self.config.web_socket))
            .and_then(|_| if self.config.nested_contexts { child.enable_frames() } else { Ok(()) })
            // A frame's realm has WebAssembly too, with the flag on.
            .and_then(|_| if self.config.webassembly { child.enable_webassembly() } else { Ok(()) });
        if bound.is_ok() && url.scheme() == "about" {
            child.inherit_origin_from(parent);
        }
        if bound.is_ok() && matches!(parent.attach_frame(node, &child), Ok(true)) {
            return Some((child, document, size));
        }
        parent.drop_child(child);
        None
    }

    /// The spare the page half attached inside the insertion (JETSTREAM-IFRAME-SYNC), adopted instead of making a
    /// child: it is already bound to its about:blank document and is the frame's window.
    fn adopted_spare(&self, id: EngineViewId, node: usize) -> Option<(DomBindings, Rc<Document>, (f64, f64))> {
        let parent = self.frame_parent(id)?;
        let child = parent.take_spare()?;
        let (width, height) = self.frame_viewport(id, node, parent);
        match child.document().filter(|_| parent.frame_holds_window(node) && child.set_dimensions(width, height).is_ok()) {
            Some(document) => Some((child, document, (width, height))),
            None => {
                parent.drop_child(child);
                None
            }
        }
    }

    /// Make the document of iframe `request.node` of view `id`, in place of the one it shows, and start its
    /// load. A frame with nothing to wait for has fired its `load` when this returns. Whether a frame changed.
    pub(crate) async fn make_frame(&mut self, id: EngineViewId, request: rustkit_bindings::FrameRequest, source: FrameSource) -> bool {
        let node = request.node;
        let dropped = self.drop_frame(id, node);
        // The child is told its size and pixel ratio below.
        self.enter_scale(id);
        let (target, fetched, srcdoc) = match source {
            FrameSource::Blank(url, markup) => (url, None, markup),
            FrameSource::Fetched(document) => (document.url.clone(), Some(document), None),
        };
        let standing = self.standing(id, &request, &target);
        if standing.remote && !self.has_room_for_remote(id) {
            let why = "the limit of frames of other sites in a page";
            return self.leave_frame_blank(id, node, Some((target, why))) | dropped;
        }
        // An adopted spare's document was never parsed from a response: it is the blank document plus what
        // script wrote into it since the insertion, and `document.write` already ran those scripts.
        let adopted = request.prebuilt && fetched.is_none() && self.frame_parent(id).is_some_and(DomBindings::has_spare);
        let fetched_markup = fetched.as_ref().map(|document| document.markup.as_str());
        let markup = fetched_markup.or(srcdoc.as_deref()).unwrap_or("<html><head></head><body></body></html>");
        let made = match (adopted, standing.remote) {
            (true, _) => self.adopted_spare(id, node),
            (false, true) => self.remote_realm(id, node, &target, markup, &standing),
            (false, false) => self.frame_realm(id, node, &target, markup),
        };
        let Some((child, document, (width, height))) = made else { return dropped };
        // VT2: a frame made while its page is hidden starts hidden, with no event, before its
        // first script runs.
        let hidden = self.views.get(&id).is_some_and(|v| v.page_hidden);
        if hidden {
            let _ = child.set_page_hidden(true, false);
        }
        self.give_body_margins(id, node, &child);
        // The frame's own page state, offscreen, at its viewport.
        let bounds = Bounds { x: 0, y: 0, width: width as u32, height: height as u32 };
        let Ok(fid) = self.insert_offscreen_view(bounds) else {
            self.end_frame_realm(id, child);
            return dropped;
        };
        let frame_site = rustkit_http::fetch_site::framed_site(self.cache_site(id).as_deref(), &target);
        if let Some(frame) = self.views.get_mut(&fid) {
            frame.remote = standing.remote.then(Default::default);
            frame.doc.origin = Some(standing.origin.clone());
            frame.doc.sandbox = standing.sandbox;
        }
        self.furnish_frame(id, fid, &child, &frame_site);
        let storage = if adopted {
            self.views.get_mut(&id).and_then(|page| page.doc.spare_storage.take())
        } else {
            self.share_site_data(id, &child, &target)
        };
        if let Some((storage, frame)) = storage.zip(self.views.get(&fid)) {
            storage.belongs_to(frame.storage_key());
        }
        if fetched.is_some() || srcdoc.is_some() {
            let _ = child.set_ready_state("loading");
            self.tell_referrer(id, &request, &target, &child);
        }
        self.install_frame(id, fid, &request, child, document, &target, fetched, frame_site, bounds, &standing);
        self.start_frame_load(fid, &request, adopted).await;
        // One with its own runtime goes on in its own turn.
        if !standing.remote {
            self.advance_frame_load(id, node, fid).await;
        }
        true
    }

    /// The iframe's margins are its document's body's (HTML §15.3.6): Blink gives the body the
    /// attributes, and so does this, before the document's own scripts.
    fn give_body_margins(&self, id: EngineViewId, node: usize, child: &DomBindings) {
        for name in ["marginwidth", "marginheight"] {
            let margin = self.node(id, node).and_then(|owner| owner.get_attribute(name).and_then(parse_html_non_negative_integer));
            if let Some(margin) = margin {
                let _ = child.evaluate(&format!(
                    "document.body && !document.body.hasAttribute('{name}') && document.body.setAttribute('{name}', '{margin}')"
                ));
            }
        }
    }

    /// `document.referrer` of a fetched document: what its request said.
    fn tell_referrer(&self, id: EngineViewId, request: &rustkit_bindings::FrameRequest, target: &Url, child: &DomBindings) {
        let asked = frame_checks::document_request(&self.subresource_referrer(id), request, target, &None);
        let sent = asked.referrer.as_ref().and_then(|from| asked.referrer_policy.compute_referrer(from, target));
        if let Some(sent) = sent {
            let _ = child.set_document_referrer(&sent);
        }
    }

    /// What a top-level page's bindings are given at load, for a frame's: the engine's selector matcher (without it
    /// script's `querySelector` fell back to the bindings' own, which does not look inside a shadow tree), canvas and
    /// media, the microtask cap, and the page's interrupt word, so a stop reaches a script running in a frame.
    fn furnish_frame(&mut self, id: EngineViewId, fid: EngineViewId, child: &DomBindings, frame_site: &Option<String>) {
        let remote = self.has_own_runtime(fid);
        child.set_canvas_text_measurer(Some(canvas_paint::text_measurer()));
        child.set_media_can_play(Some(Box::new(media::can_play_type)));
        child.set_media_playback(self.media_backend.is_some());
        // The images its canvases draw: what the frame's own image loads
        // put in its page's store, as for a top-level page.
        let images = self.images_of(id).for_frame(&self.lctx.image_manager, frame_site);
        child.set_canvas_image_loader(Some(canvas_paint::image_loader(
            &images,
            self.lctx.canvas_svgs.clone(),
            self.views.get(&fid).map(|view| view.lay.clone()),
        )));
        if let Some(frame) = self.views.get(&fid) {
            *frame.lay.images.borrow_mut() = Some(images);
        }
        self.configure_script_access(fid, child);
        if let Some(control) = self.views.get(&id).map(|view| view.control.clone()) {
            child.set_view_control(Some(control));
        }
        let Some(frame) = self.views.get(&fid) else { return };
        if remote {
            // Its edits have no clipboard but their own.
            child.share_edit_states(frame.lay.edit_states.clone());
            inspector_glue::attach(child, &frame.inspector, fid.raw());
        } else {
            self.attach_editing(fid, child);
        }
    }

    /// The new frame's view has its document, and the page its frame: in the tree before the frame's first request, as
    /// who asks is worked out from the documents above it.
    #[allow(clippy::too_many_arguments)]
    fn install_frame(
        &mut self,
        id: EngineViewId,
        fid: EngineViewId,
        request: &rustkit_bindings::FrameRequest,
        child: DomBindings,
        document: Rc<Document>,
        target: &Url,
        fetched: Option<Box<FrameDocument>>,
        frame_site: Option<String>,
        bounds: Bounds,
        standing: &Standing,
    ) {
        // `data:` has no policies of its own either.
        let local = fetched.is_none() || target.scheme() == "data";
        let (base, creator) = match fetched {
            Some(_) => (None, None),
            None => (
                self.views.get(&id).and_then(|v| v.base_url()),
                self.frame_ancestry_urls(id).into_iter().flatten().find(|u| u.scheme() != "about"),
            ),
        };
        if let Some(base) = &base {
            let _ = child.set_inherited_base(base);
        }
        let frame_src = match &fetched {
            Some(document) if !local => document.frame_src.clone(),
            // Its creator's policies.
            _ => self.frame_src(id),
        };
        let referrer_policy = match &fetched {
            Some(document) => document.headers.get("referrer-policy").and_then(|value| ReferrerPolicy::parse_header(value.to_str().ok()?)),
            None => Some(self.subresource_referrer(id).policy),
        };
        let Some(page) = self.views.get(&id) else { return };
        let (scale, hidden, policy) = ((page.zoom, page.backing), page.page_hidden, page.doc.script_policy.clone());
        let control = page.control.clone();
        let sizes = Rc::new(page.script_sizes.for_frame(&page.inspector));
        if let Some(frame) = self.views.get_mut(&fid) {
            frame.doc.script_sizes = sizes;
            frame.framed = true;
            frame.framed_in = Some(frame_site);
            frame.canvases = Some(child.canvas_source());
            frame.blob_urls = Some(child.blob_urls());
            frame.doc.url = Some(target.clone());
            frame.doc.inherited_base = base;
            frame.doc.creator_url = creator;
            frame.doc.document = Some(document);
            frame.doc.frame_src = Some(frame_src);
            frame.doc.header_referrer_policy = referrer_policy;
            frame.announced_viewport = Some((bounds.width, bounds.height));
            ((frame.zoom, frame.backing), frame.bounds_are_css) = (scale, true);
            frame.page_hidden = hidden;
            // Not yet scanned for its markup frames: the first turn of
            // this view scans (`drive_frames` scans when the two differ),
            // so a frame's own `<iframe>` in its markup is requested.
            frame.frames_nav = frame.nav_id.wrapping_add(1);
            // The frame's first layout starts its animations: at the timeline's time now,
            // not at the tree clock's zero, before the frame was made (TIMELINE2).
            frame.doc.lay.animations.borrow_mut().clock_ms = child.animation_clock_ms();
            frame.doc.bindings = Some(child);
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.frames.insert(request.node, FrameState { view: fid, scroll_index: Default::default() });
            view.frames_sized_at = None;
        }
        // A fetched document asks for things as itself: its own URL and policies, as a page does. An `about:` one
        // has its page's.
        let policy = match (&fetched, policy) {
            (Some(document), above) => Some(self.frame_policy(fid, target, &document.headers, above.filter(|_| local), standing)),
            (None, Some(above)) if standing.remote => Some(self.frame_policy(fid, target, &http::HeaderMap::new(), Some(above), standing)),
            (None, above) => above,
        };
        let Some(frame) = self.views.get_mut(&fid) else { return };
        frame.doc.script_policy = policy.clone();
        if let (Some(policy), Some(frame)) = (policy, self.views.get(&fid)) {
            if let Some(child) = frame.doc.live_bindings() {
                self.answer_sync_requests(child, policy, frame.inspector.clone(), control);
            }
        }
    }

    /// `above`: the policy of the document the frame is in, when this one has that one's rules.
    fn frame_policy(&self, fid: EngineViewId, url: &Url, headers: &http::HeaderMap, above: Option<Arc<FetchPolicy>>, standing: &Standing) -> Arc<FetchPolicy> {
        let asks = self.subresource_referrer(fid);
        let csp: Vec<String> = headers
            .get_all("content-security-policy")
            .iter()
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
            .collect();
        let document = self.views.get(&fid).and_then(|frame| frame.doc.document.as_deref());
        let connect_src = above.map_or_else(|| web_sockets::connect_src(&csp, document), |above| above.connect_src().clone());
        let url = asks.url.as_ref().unwrap_or(url).clone();
        let mut policy = FetchPolicy::for_page(url, None)
            .with_cache_site(asks.site)
            .held_to(asks.document)
            .with_cookie_site(asks.cookie_site)
            .with_connect_src(connect_src);
        if !standing.origin.is_tuple() {
            policy = policy.with_opaque_origin();
        }
        policy.set_referrer_policy(asks.policy);
        Arc::new(policy)
    }

    /// SYNC-XHR: a document's synchronous requests go through its own policy, the loader and its
    /// Inspector, answered while its script waits.
    pub(crate) fn answer_sync_requests(&self, bindings: &DomBindings, policy: Arc<FetchPolicy>, inspector: Arc<Inspector>, control: Arc<rustkit_js::ViewControl>) {
        let loader = self.loader.clone();
        bindings.set_sync_net_handler(Some(Rc::new(move |request| {
            script_net::execute_sync(policy.clone(), loader.clone(), request, inspector.clone(), || control.stops_all())
        })));
    }

    /// The new frame's sheets and scripts start together. None is waited for: a sheet lands on a turn of the frame, as
    /// a page's late sheet does.
    async fn start_frame_load(&mut self, fid: EngineViewId, request: &rustkit_bindings::FrameRequest, adopted: bool) {
        let until = self.subresource_deadline();
        let sheets = if self.config.post_load_requests_live {
            self.start_frame_sheets(fid, until)
        } else {
            // No turn collects a sheet that comes later.
            match self.load_external_stylesheets_slotted(fid).await {
                Ok((links, fetched, late)) => {
                    if let Some(frame) = self.views.get_mut(&fid) {
                        frame.sheet_links = links;
                        frame.fetched_sheets = fetched;
                        frame.live_sheets = late;
                        frame.rebuild_link_sheets();
                    }
                }
                Err(e) => debug!(error = %e, "frames: the frame's stylesheets were not loaded before its scripts"),
            }
            Vec::new()
        };
        let Some(frame) = self.views.get(&fid) else { return };
        let (url, policy) = (frame.doc.inherited_base.clone().or_else(|| frame.doc.url.clone()), frame.doc.script_policy.clone());
        // `document.write` ran an adopted spare's scripts.
        let runs = !adopted && frame.doc.sandbox.scripts;
        let feed = url.filter(|_| runs).and_then(|url| self.fetch_page_scripts(fid, &url, policy));
        if let Some(feed) = &feed {
            self.name_frame_modules(fid, feed);
        }
        if let Some(frame) = self.views.get_mut(&fid) {
            frame.frame_load = Some(FrameLoad { feed, sheets, until, initial: request.initial, quiet: request.quiet });
        }
    }

    /// Ask for the frame's linked sheets; the ones its scripts wait for.
    fn start_frame_sheets(&mut self, fid: EngineViewId, until: tokio::time::Instant) -> Vec<SheetRequest> {
        let Some(frame) = self.views.get(&fid) else { return Vec::new() };
        let Some(document) = frame.doc.document.as_deref() else { return Vec::new() };
        let links = self.discover_stylesheet_links(document, frame.base_url().as_ref());
        let (seen, blocking, others) = Self::partition_stylesheet_links(document, &links, self.view_viewport(fid));
        let referrer = self.subresource_referrer(fid);
        let asked = blocking.iter().cloned().chain(others).collect();
        let live = self.spawn_nonblocking_stylesheets(fid, asked, &referrer, until, &frame.inspector, frame.doc.url.as_ref());
        if let Some(frame) = self.views.get_mut(&fid) {
            frame.sheet_urls_seen = seen;
            frame.sheet_links = links;
            frame.live_sheets = live;
            frame.rebuild_link_sheets();
        }
        blocking
    }

    /// The frame's own import maps and integrity rules, before any of its modules.
    fn name_frame_modules(&self, fid: EngineViewId, feed: &ScriptFeed) {
        let Some(frame) = self.views.get(&fid) else { return };
        let (Some(child), Some(url), Some(document)) = (frame.doc.live_bindings(), &frame.doc.url, &frame.doc.document) else { return };
        // The module base is the runtime's: the frame's for its own, then the page's again.
        child.set_module_base(url.as_str());
        document.traverse(|node| {
            let is_script = node.tag_name().is_some_and(|tag| tag.eq_ignore_ascii_case("script"));
            if is_script && node.get_attribute("src").is_none() && rustkit_dom::script_kind::is_import_map(node) {
                if let Err(e) = child.add_import_map(&node.text_content()) {
                    debug!(error = %e, "frames: an import map is not usable");
                }
            }
        });
        for (url, integrity) in feed.rules.elements() {
            child.name_module(url, integrity.as_deref());
        }
        if let Some(top) = self.top_url(fid) {
            child.set_module_base(top.as_str());
        }
    }

    /// The URL of the first document of view `id`'s runtime.
    fn top_url(&self, id: EngineViewId) -> Option<Url> {
        self.views.get(&self.runtime_top(id))?.doc.url.clone()
    }

    /// Take each frame of view `id` that is loading a step further. Whether one changed.
    pub(crate) async fn advance_frame_loads(&mut self, id: EngineViewId) -> bool {
        let loading: Vec<(usize, EngineViewId)> = self.views.get(&id).map_or_else(Vec::new, |view| {
            view.frames.iter().filter(|(_, f)| self.frame_is_loading(f.view) && !self.has_own_runtime(f.view)).map(|(node, f)| (*node, f.view)).collect()
        });
        let mut changed = false;
        for (node, fid) in loading {
            changed |= self.advance_frame_load(id, node, fid).await;
        }
        changed
    }

    fn frame_is_loading(&self, fid: EngineViewId) -> bool {
        self.views.get(&fid).is_some_and(|v| v.frame_load.is_some())
    }

    /// How many loads of view `id`'s frames are out: their documents, then what each waits for before its `load`.
    pub(crate) fn frame_loads_out(&self, id: EngineViewId) -> usize {
        self.views.get(&id).map_or(0, |view| view.frame_docs.len() + view.frames.values().filter(|f| self.frame_is_loading(f.view)).count())
    }

    /// The load of view `id`'s frame `node` (view `fid`): its scripts once they and the sheets are in,
    /// then its `load` once its images are, then the iframe's.
    pub(crate) async fn advance_frame_load(&mut self, id: EngineViewId, node: usize, fid: EngineViewId) -> bool {
        let Some(mut load) = self.views.get_mut(&fid).and_then(|v| v.frame_load.take()) else { return false };
        let late = tokio::time::Instant::now() >= load.until;
        let mut changed = false;
        if let Some(mut feed) = load.feed.take() {
            let fetched = feed.all_in(tokio::time::sleep(FRAME_SLICE)).await;
            let sheets_out = self.views.get(&fid).is_some_and(|v| load.sheets.iter().any(|sheet| !v.fetched_sheets.contains_key(sheet)));
            if !fetched || (sheets_out && !late) {
                load.feed = Some(feed);
                if let Some(view) = self.views.get_mut(&fid) {
                    view.frame_load = Some(load);
                }
                return false;
            }
            self.first_frame_layout(fid);
            self.run_frame_scripts(fid, &mut feed).await;
            // What the frame shows, and the images its `load` waits for.
            if let Err(e) = self.flush_script_dom_writes(fid, None) {
                debug!(error = %e, "frames: the layout after a frame's scripts failed");
            }
            self.start_frame_images(fid);
            changed = true;
        } else if self.views.get(&fid).is_some_and(|v| v.layout.is_none()) {
            // An adopted spare: its first layout is what script wrote.
            self.first_frame_layout(fid);
            changed = true;
        }
        // Its images, and its own frames' loads, come before its `load`.
        let waits = self.frame_loads_out(fid) > 0
            || self.views.get(&fid).is_some_and(|v| {
                let unscanned = v.frames_nav != v.nav_id;
                let framing = unscanned && v.document.as_ref().is_some_and(|d| !d.get_elements_by_tag_name("iframe").is_empty());
                !v.live_images.is_empty() || framing
            });
        if waits && !late {
            if let Some(view) = self.views.get_mut(&fid) {
                view.frame_load = Some(load);
            }
            return changed;
        }
        self.settle_image_events(fid);
        self.frame_step(fid, "event:load", |child| {
            child.set_ready_state("complete")?;
            child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "load")
        });
        // The initial about:blank of a frame nothing listened to at
        // its insertion: Chrome fired that `load` inside the insertion,
        // so a handler set since must not hear it now.
        let shown = self.views.get(&fid).and_then(|v| v.doc.bindings.as_ref()).is_some_and(|child| !child.place().left());
        if let (false, true, Some(parent)) = (load.quiet, shown, self.frame_parent(id)) {
            let _ = parent.frame_loaded(node, load.initial);
        }
        true
    }

    fn first_frame_layout(&mut self, fid: EngineViewId) {
        if let Err(e) = self.relayout_for(fid, RelayoutCause::InitialLoad) {
            debug!(error = %e, "frames: the frame's first layout failed");
        }
    }

    fn start_frame_images(&mut self, fid: EngineViewId) {
        match self.plan_image_loads(fid, true) {
            Ok(Some(plan)) if !plan.is_empty() => {
                let started = Self::start_planned_images(plan);
                if let Some(view) = self.views.get_mut(&fid) {
                    view.live_images.extend(started);
                }
            }
            Ok(_) => {}
            Err(e) => debug!(error = %e, "frames: the frame's images did not start"),
        }
    }

    /// Run the frame's scripts, all fetched: the classic ones in document order, then `defer` and module
    /// scripts, DOMContentLoaded, then `async`. A frame's `async` scripts run last here, where Chrome runs
    /// each as it arrives.
    async fn run_frame_scripts(&mut self, fid: EngineViewId, feed: &mut ScriptFeed) {
        let mut order: Vec<usize> = (0..feed.entries.len()).collect();
        order.sort_by_key(|&position| feed.entries[position].2);
        let (mut parsed, mut contents, mut external) = (false, false, 0);
        for position in order {
            let pass = feed.entries[position].2;
            if pass >= 1 && !std::mem::replace(&mut parsed, true) {
                self.frame_step(fid, "event:readystatechange", |child| child.set_ready_state("interactive"));
            }
            if pass >= 2 && !std::mem::replace(&mut contents, true) {
                self.frame_contents_loaded(fid);
            }
            let Some((label, node, result, is_module, facts)) = feed.take(position) else { continue };
            let inline = label.starts_with("inline#");
            let text = match result {
                Ok((_, text)) if self.frame_admits(fid, &label, text.len()) => text,
                refused => {
                    debug!(source = %label, refused = ?refused.err(), "frames: a frame's script did not run");
                    if !inline {
                        self.frame_step(fid, "event:error", |child| child.fire_script_event(node, "error"));
                    }
                    continue;
                }
            };
            if is_module {
                self.run_frame_module(fid, feed, (&label, node, &text), &facts).await;
                continue;
            }
            let Some(frame) = self.views.get(&fid) else { return };
            let Some(url) = frame.doc.url.clone() else { return };
            // The names its positions carry, as a page's scripts have; the URL it was served from is what
            // its `error` events may name.
            let name = if inline { format!("frame-{label}") } else { external += 1; format!("frame-script#{external}") };
            frame.inspector.alias_script(&name, if inline { url.as_str() } else { &label });
            self.frame_step(fid, &label, |child| {
                child.register_script(&name, if inline { url.as_str() } else { &label }, !inline && facts.without_detail);
                let _ = child.set_current_script(Some(node));
                let ran = child.evaluate_named(&text, &name).map(|_| ());
                let _ = child.set_current_script(None);
                ran
            });
            if !inline {
                self.frame_step(fid, "event:load", |child| child.fire_script_event(node, "load"));
            }
        }
        if !parsed {
            self.frame_step(fid, "event:readystatechange", |child| child.set_ready_state("interactive"));
        }
        if !contents {
            self.frame_contents_loaded(fid);
        }
    }

    /// Whether the page's limits let the frame run a script of `bytes`.
    fn frame_admits(&self, fid: EngineViewId, label: &str, bytes: usize) -> bool {
        let Some(frame) = self.views.get(&fid) else { return false };
        let Some(child) = frame.doc.live_bindings() else { return false };
        // The name an inline script of a frame has in its errors too.
        let place = if label.starts_with("inline#") { format!("frame-{label}") } else { label.to_string() };
        frame.doc.script_sizes.admit(bytes, &place, child, &frame.inspector).is_ok()
    }

    fn frame_contents_loaded(&mut self, fid: EngineViewId) {
        self.frame_step(fid, "event:DOMContentLoaded", |child| {
            child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Document, "DOMContentLoaded")?;
            child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "DOMContentLoaded")
        });
    }

    /// One module script of a frame, with its imports: prefetched with the frame's scripts, or asked for
    /// now by the frame's module rules.
    async fn run_frame_module(&mut self, fid: EngineViewId, feed: &mut ScriptFeed, (label, node, text): (&str, usize, &str), facts: &ScriptFetched) {
        let loader = self.loader.clone();
        let top = self.top_url(fid);
        let Some(view) = self.views.get(&fid) else { return };
        let (Some(child), Some(document)) = (view.doc.live_bindings(), view.doc.url.clone()) else { return };
        if child.place().left() {
            return;
        }
        let (policy, inspector) = (view.doc.script_policy.clone(), view.inspector.clone());
        let url = match label.strip_prefix("inline#") {
            Some(position) => format!("{document}#inline-module-{position}"),
            None => label.to_string(),
        };
        match facts.requested {
            Some(_) => child.register_script(&url, &url, facts.without_detail),
            None => child.register_script(&url, document.as_str(), false),
        }
        // The base is the runtime's: the frame's while its graph loads, then the page's again.
        child.set_module_base(document.as_str());
        let armed = arm_live_turn(&self.config, child);
        let asked = facts.requested.as_ref().map_or(url.as_str(), Url::as_str);
        let begun = child.begin_module_served(asked, &url, text);
        let mut stopped = end_live_turn(&self.config, armed, child, label);
        let mut event = "error";
        match begun {
            Ok(handle) => {
                if let Some(policy) = &policy {
                    let deadline = tokio::time::Instant::now() + SCRIPT_NETWORK_CAP;
                    let mut count = 0;
                    script_net::pump_modules(child, policy, &loader, deadline, &document, &mut count, &inspector, Some(&feed.prefetch)).await;
                }
                let armed = arm_live_turn(&self.config, child);
                let state = child.poll_module(&handle);
                stopped = stopped.or(end_live_turn(&self.config, armed, child, label));
                match state {
                    rustkit_js::ModuleState::Failed(why) => debug!(module = %label, %why, "frames: a frame's module did not run"),
                    rustkit_js::ModuleState::Loading => {}
                    _ => event = "load",
                }
            }
            Err(why) => debug!(module = %label, %why, "frames: a frame's module did not parse"),
        }
        if let Some(top) = top {
            child.set_module_base(top.as_str());
        }
        child.flush_console();
        if let Some(view) = self.views.get_mut(&fid) {
            view.doc.script_log.extend(stopped);
        }
        if facts.requested.is_some() || event == "error" {
            self.frame_step(fid, &format!("event:{event}"), |child| child.fire_script_event(node, event));
        }
    }

    /// One turn of script in frame `fid`, under the live turn's limits, with what it threw on record. Nothing runs in
    /// a document whose iframe has left.
    fn frame_step(&mut self, fid: EngineViewId, source: &str, step: impl FnOnce(&DomBindings) -> Result<(), rustkit_bindings::BindingError>) {
        let config = &self.config;
        let Some(view) = self.views.get_mut(&fid) else { return };
        let retired = view.doc.script_retired;
        let Some(child) = view.doc.bindings.as_ref().filter(|child| !retired && !child.place().left()) else { return };
        let armed = arm_live_turn(config, child);
        let ran = step(child);
        let stopped = end_live_turn(config, armed, child, source);
        if let (Err(e), None) = (ran, &stopped) {
            let record = ScriptRecord { source: source.to_string(), bytes: 0, elapsed_ms: 0, outcome: ScriptOutcome::Threw(e.to_string()) };
            inspector_glue::log_script(&mut view.doc.script_log, &view.inspector, record);
        }
        view.doc.script_log.extend(stopped);
        inspector_glue::drain_reports(child, &view.inspector, &mut view.doc.script_log, source, 0);
    }
}
