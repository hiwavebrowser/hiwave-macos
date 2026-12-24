//! How an iframe's document loads: its response is fetched off the page's turn, its scripts and sheets
//! too, and its scripts run once they are in, in a page's order. The page goes on meanwhile; the iframe
//! hears `load` when its document has fired its own.
//!
//! What a frame's document has of its page's: the cookie jar, the site data of its own origin under the
//! page's site (docs/design/SITE_STORAGE.md), the referrer. The expected answers are Chrome 148's
//! (tools/parity_oracle/frame_env_cases.json).

use super::*;
use std::future::Future;

/// What came back for an iframe's URL.
pub(crate) enum FrameAnswer {
    /// The document's markup, its URL after redirects, and its response's headers.
    Document(String, Url, Box<http::HeaderMap>),
    /// No document we show: another origin's, or no response.
    Blank,
    /// Not a document (Chrome downloads it): the frame keeps what it shows and hears nothing.
    Kept,
}

/// Fetch an iframe's document for the page at `from`. Its URL is the response's, after redirects; it is
/// same-origin only when every URL of the chain is the page's origin (one that left and came back is not).
/// `media`: whether a page can play any.
pub(crate) async fn fetch_document(loader: Arc<ResourceLoader>, request: Request, from: Option<Url>, media: bool) -> FrameAnswer {
    let ours = |url: &Url| from.as_ref().is_some_and(|page| page.origin() == url.origin());
    match loader.fetch(request).await {
        Ok(response) if response.redirect_chain.iter().any(|(url, _)| !ours(url)) || !ours(&response.url) => FrameAnswer::Blank,
        Ok(response) => {
            let (url, headers, status) = (response.url.clone(), Box::new(response.headers.clone()), response.status);
            // No content: a blank document, whatever type it names.
            if matches!(status.as_u16(), 204 | 205) {
                return FrameAnswer::Document(String::new(), url, headers);
            }
            let body = response.bytes().await.unwrap_or_default();
            let kind = DocumentType::of(&headers, &body, |t| media && !media::can_play_type(t).is_empty());
            // An error status shows its page, as at the top level.
            if kind == DocumentType::File && status.is_success() {
                return FrameAnswer::Kept;
            }
            let text = if kind.needs_text() { kind.text(&headers, &body) } else { String::new() };
            FrameAnswer::Document(kind.markup(text, &url), url, headers)
        }
        Err(_) => FrameAnswer::Blank,
    }
}

/// A frame's document on its way to `load`.
pub(crate) struct FrameLoad {
    /// Its scripts, while any is out; `None` once they ran.
    feed: Option<ScriptFeed>,
    /// Past this, a sheet or an image still out no longer holds the scripts or the `load`.
    until: tokio::time::Instant,
    /// The page's request: how the iframe hears `load`.
    initial: bool,
    quiet: bool,
}

impl Engine {
    /// The iframe shows no document of ours (another origin's, a sandboxed one, no response): no window,
    /// one `load`. Whether it showed one before.
    pub(crate) fn leave_frame_blank(&mut self, id: EngineViewId, request: &rustkit_bindings::FrameRequest) -> bool {
        let dropped = self.drop_frame(id, request.node);
        if let Some(parent) = self.views.get(&id).and_then(|v| v.doc.live_bindings()) {
            if dropped {
                let _ = parent.detach_frame(request.node);
            }
            let _ = parent.frame_loaded(request.node, false);
        }
        dropped
    }

    /// The iframe documents that arrived since the last turn, made. Whether a frame changed.
    pub(crate) async fn take_frame_documents(&mut self, id: EngineViewId, policy: &Option<Arc<FetchPolicy>>) -> bool {
        let Some(view) = self.views.get_mut(&id).filter(|v| !v.frame_docs.is_empty()) else { return false };
        let mut out = std::mem::take(&mut view.frame_docs);
        let mut arrived = Vec::new();
        let pause = tokio::time::sleep(FRAME_SLICE);
        tokio::pin!(pause);
        std::future::poll_fn(|cx| {
            let mut i = 0;
            while i < out.len() {
                match out[i].2.as_mut().poll(cx) {
                    std::task::Poll::Ready(answer) => {
                        let (_, request, _) = out.remove(i);
                        arrived.push((request, answer));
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
        let mut changed = false;
        for (request, answer) in arrived {
            changed |= match answer {
                Some(FrameAnswer::Document(markup, url, headers)) => {
                    let from = self.views.get(&id).and_then(|v| v.doc.url.clone());
                    self.make_frame(id, request, url, markup, from, Some(headers), policy.clone()).await
                }
                Some(FrameAnswer::Kept) => false,
                Some(FrameAnswer::Blank) | None => self.leave_frame_blank(id, &request),
            };
        }
        changed
    }

    /// Make the document of iframe `request.node` of view `id` from its markup, in place of the one it
    /// shows, and start its load. `from`: the page that asked, for a document that was fetched. A frame
    /// with nothing to wait for has fired its `load` when this returns. `headers`: its response's; `policy`: the
    /// page's request policy, which a document with no response of its own (`about:`) has too.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn make_frame(
        &mut self,
        id: EngineViewId,
        request: rustkit_bindings::FrameRequest,
        target: Url,
        markup: String,
        from: Option<Url>,
        headers: Option<Box<http::HeaderMap>>,
        policy: Option<Arc<FetchPolicy>>,
    ) -> bool {
        let dropped = self.drop_frame(id, request.node);
        let blank = target.scheme() == "about";
        fn parent_of(engine: &Engine, id: EngineViewId) -> Option<&DomBindings> {
            engine.views.get(&id).and_then(|v| v.doc.live_bindings())
        }
        // A spare the page half attached inside the insertion
        // (JETSTREAM-IFRAME-SYNC): adopt it instead of making a child. It
        // is already bound to its about:blank document and is the frame's
        // window; what is left is its size, and the view below.
        let adopted = if request.prebuilt && blank {
            parent_of(self, id).and_then(|parent| parent.take_spare().map(|child| (child, self.frame_viewport(id, request.node, parent))))
        } else {
            None
        };
        // An adopted spare's document was never parsed from a response:
        // it is the blank document plus what script wrote into it since
        // the insertion, and `document.write` already ran those scripts.
        let was_adopted = adopted.is_some();
        let (child, document, width, height) = if let Some((child, (width, height))) = adopted {
            let document = child.document();
            let held = parent_of(self, id).is_some_and(|parent| parent.frame_holds_window(request.node));
            let Some(document) = document.filter(|_| held && child.set_dimensions(width, height).is_ok()) else {
                if let Some(parent) = parent_of(self, id) {
                    parent.drop_child(child);
                }
                return dropped;
            };
            (child, document, width, height)
        } else {
            // With the engine's scripting setting, as the top-level load
            // parses (HTML §13.2.3.5: `<noscript>` content is text).
            let Ok(document) = Document::parse_html_scripted(&markup, self.config.javascript_enabled) else {
                self.leave_frame_blank(id, &request);
                return dropped;
            };
            let document = Rc::new(document);
            let Some((child, (width, height))) = parent_of(self, id).and_then(|parent| {
                let child = parent.new_child().ok()?;
                Some((child, self.frame_viewport(id, request.node, parent)))
            }) else {
                return dropped;
            };
            // A frame's own frames are browsing contexts too (with nested
            // contexts on, as the top page's are): a frame made inside a
            // frame gets a window, as in Chrome (JetStream's `magicframe`).
            let bound = child
                .set_document(document.clone())
                .and_then(|_| child.set_location(&target))
                .and_then(|_| child.set_dimensions(width, height))
                .and_then(|_| child.enable_net_bridge())
                .and_then(|_| if self.config.nested_contexts { child.enable_frames() } else { Ok(()) })
                // A frame's realm has WebAssembly too, with the flag on.
                .and_then(|_| if self.config.webassembly { child.enable_webassembly() } else { Ok(()) });
            if bound.is_ok() && blank {
                if let Some(parent) = parent_of(self, id) {
                    child.inherit_origin_from(parent);
                }
            }
            let attached = bound.is_ok()
                && parent_of(self, id).is_some_and(|parent| matches!(parent.attach_frame(request.node, &child), Ok(true)));
            if !attached {
                if let Some(parent) = parent_of(self, id) {
                    parent.drop_child(child);
                }
                return dropped;
            }
            (child, document, width, height)
        };
        let base = if blank { self.views.get(&id).and_then(|v| v.base_url()) } else { None };
        // The iframe's margins are its document's body's (HTML §15.3.6): Blink gives the body the
        // attributes, and so does this, before the document's own scripts.
        for name in ["marginwidth", "marginheight"] {
            let margin = self.node(id, request.node).and_then(|owner| owner.get_attribute(name).and_then(parse_html_non_negative_integer));
            if let Some(margin) = margin {
                let _ = child.evaluate(&format!(
                    "document.body && !document.body.hasAttribute('{name}') && document.body.setAttribute('{name}', '{margin}')"
                ));
            }
        }
        // The frame's own page state, offscreen, at its viewport.
        let bounds = Bounds { x: 0, y: 0, width: width as u32, height: height as u32 };
        let Ok(fid) = self.insert_offscreen_view(bounds) else {
            if let Some(parent) = parent_of(self, id) {
                parent.drop_child(child);
            }
            return dropped;
        };
        self.furnish_frame(id, fid, &child);
        self.share_site_data(id, Some(fid), &child, &target);
        if !blank {
            let _ = child.set_ready_state("loading");
        }
        if let Some(from) = &from {
            // A `srcdoc` document's referrer is its page, by the page's own policy.
            let to = if blank { from } else { &target };
            let sent = self.subresource_referrer(id).policy.compute_referrer(from, to);
            if let Some(sent) = sent {
                let _ = child.set_document_referrer(&sent);
            }
        }
        let creator_url = match blank {
            true => self.frame_ancestry_urls(id).into_iter().flatten().find(|u| u.scheme() != "about"),
            false => None,
        };
        if let Some(frame) = self.views.get_mut(&fid) {
            frame.framed = true;
            frame.canvases = Some(child.canvas_source());
            frame.doc.url = Some(target.clone());
            frame.doc.inherited_base = base.clone();
            frame.doc.creator_url = creator_url;
            frame.doc.document = Some(document.clone());
            frame.doc.header_referrer_policy = headers
                .as_ref()
                .and_then(|h| h.get("referrer-policy")?.to_str().ok())
                .and_then(ReferrerPolicy::parse_header);
            frame.announced_viewport = Some((bounds.width, bounds.height));
            // Not yet scanned for its markup frames: the first turn of
            // this view scans (`drive_frames` scans when the two differ),
            // so a frame's own `<iframe>` in its markup is requested.
            frame.frames_nav = frame.nav_id.wrapping_add(1);
            // The frame's first layout starts its animations: at the timeline's time now,
            // not at the tree clock's zero, before the frame was made (TIMELINE2).
            frame.doc.lay.animations.borrow_mut().clock_ms = child.animation_clock_ms();
            frame.doc.bindings = Some(child);
        }
        // In the tree before its first request: who asks is worked out from the documents above it.
        if let Some(view) = self.views.get_mut(&id) {
            view.frames.insert(request.node, FrameState { view: fid, url: target.clone(), scroll_index: Default::default(), painted: None });
            view.frames_sized_at = None;
        }
        // A fetched document asks for things as itself: its own URL and referrer policy, as a page does.
        let policy = match blank {
            true => policy,
            false => {
                let asks = self.subresource_referrer(fid);
                let own = FetchPolicy::for_page(target.clone(), None).held_to(asks.document);
                own.set_referrer_policy(asks.policy);
                Some(Arc::new(own))
            }
        };
        if let Some(frame) = self.views.get_mut(&fid) {
            frame.doc.script_policy = policy.clone();
        }
        if let (Some(frame), Some(policy)) = (self.views.get(&fid), policy.clone()) {
            if let Some(child) = frame.doc.live_bindings() {
                self.answer_sync_requests(child, policy, frame.inspector.clone());
            }
        }
        // Its sheets and scripts start together. None is waited for here: a sheet lands on a turn of the
        // frame, as a page's late sheet does.
        let until = self.subresource_deadline();
        match self.start_external_stylesheets(fid, until) {
            Ok((links, late)) => {
                if let Some(frame) = self.views.get_mut(&fid) {
                    frame.sheet_links = links;
                    frame.live_sheets = late;
                    frame.rebuild_link_sheets();
                }
            }
            // The live turn's link check asks for them again.
            Err(e) => debug!(error = %e, "frames: the frame's stylesheets did not start"),
        }
        let feed = if was_adopted { None } else { self.fetch_page_scripts(fid, base.as_ref().unwrap_or(&target), policy) };
        if let Some(frame) = self.views.get_mut(&fid) {
            frame.frame_load = Some(FrameLoad { feed, until, initial: request.initial, quiet: request.quiet });
        }
        self.advance_frame_load(id, request.node, fid).await;
        true
    }

    /// SYNC-XHR: a document's synchronous requests go through its own policy, the loader and its
    /// Inspector, answered while its script waits.
    pub(crate) fn answer_sync_requests(&self, bindings: &DomBindings, policy: Arc<FetchPolicy>, inspector: Arc<Inspector>) {
        let loader = self.loader.clone();
        bindings.set_sync_net_handler(Some(Rc::new(move |request| {
            script_net::execute_sync(policy.clone(), loader.clone(), request, inspector.clone())
        })));
    }

    /// What a top-level page's bindings are given at load, for a frame's: the selector matcher (without
    /// it script's `querySelector` fell back to the bindings' own, which does not look inside a shadow
    /// tree), canvas and media, the microtask cap, and the page's interrupt word, so a stop reaches a
    /// script running in a frame.
    fn furnish_frame(&mut self, id: EngineViewId, fid: EngineViewId, child: &DomBindings) {
        child.set_canvas_text_measurer(Some(canvas_paint::text_measurer()));
        child.set_media_can_play(Some(Box::new(media::can_play_type)));
        child.set_media_playback(self.media_backend.is_some());
        // The images its canvases draw: what the frame's own image loads
        // put in the engine's image store, as for a top-level page.
        child.set_canvas_image_loader(Some(canvas_paint::image_loader(self.lctx.image_manager.clone(), self.lctx.canvas_svgs.clone())));
        child.set_armed_max_job_iterations(armed_microtask_job_cap(&self.config));
        let lay = self.views.get(&fid).map(|view| view.lay.clone());
        child.set_selector_matcher(Rc::new(move |node, selector, checked| {
            let _focus = lay
                .as_ref()
                .filter(|_| selector.contains(":focus"))
                .map(|lay| WalkFocusScope::enter(lay.focus_chain.borrow().clone(), lay.focus_visible.get()));
            SelectorMatcher.node_matches(node, selector, checked)
        }));
        if let Some(control) = self.views.get(&id).map(|view| view.control.clone()) {
            child.set_view_control(Some(control));
        }
        self.attach_editing(fid, child);
    }

    /// The frame's cookies and site data. `about:blank` has its page's, whose origin it has. `fid`: the
    /// frame's view; `None` for a spare, which script can use before it has one (its writes are then the
    /// page's own, until the frame is adopted and gets its own part in the events).
    pub(crate) fn share_site_data(&self, id: EngineViewId, fid: Option<EngineViewId>, child: &DomBindings, target: &Url) {
        let ancestry = self.frame_ancestry_urls(id);
        let Some(top) = ancestry.last().cloned().flatten() else { return };
        let url = match target.scheme() {
            "about" => match ancestry.into_iter().flatten().find(|u| u.scheme() != "about") {
                Some(url) => url,
                None => return,
            },
            _ => target.clone(),
        };
        if let Some(jar) = self.loader.cookie_jar() {
            let (read, read_url, write_url) = (jar.clone(), url.clone(), url.clone());
            let set = child.set_cookie_access(
                Box::new(move || read.header_for(&read_url, true).unwrap_or_default()),
                Box::new(move |value| jar.set(&write_url, value, rustkit_http::CookieSource::Script)),
            );
            if let Err(e) = set {
                debug!(error = %e, "frames: the frame has no document.cookie");
            }
        }
        // `sessionStorage` is the tab's: the top page's key. The events are the document's own.
        let mut root = id;
        while let Some(up) = self.views.iter().find(|(_, v)| v.frames.values().any(|f| f.view == root)).map(|(up, _)| *up) {
            root = up;
        }
        let key = |view: EngineViewId| self.views.get(&view).map(|v| v.storage_key());
        let keys = key(root).zip(key(fid.unwrap_or(id)));
        if let (Some((tab, own)), Some(partition)) = (keys, rustkit_storage::Partition::new(&top, &url)) {
            if fid.is_some() {
                web_storage::show_in(own, tab, &partition);
            }
            let page_url = target.to_string();
            let set = child.set_web_storage(Box::new(move |area, op, key, value| {
                storage_call((tab, own), &partition, &page_url, area, op, key, value)
            }));
            if let Err(e) = set {
                debug!(error = %e, "frames: the frame has no site data");
            }
        }
    }

    /// Take each frame of view `id` that is loading a step further. Whether one changed.
    pub(crate) async fn advance_frame_loads(&mut self, id: EngineViewId) -> bool {
        let loading: Vec<(usize, EngineViewId)> = self.views.get(&id).map_or_else(Vec::new, |view| {
            let loads = |f: &EngineViewId| self.views.get(f).is_some_and(|v| v.frame_load.is_some());
            view.frames.iter().filter(|(_, f)| loads(&f.view)).map(|(node, f)| (*node, f.view)).collect()
        });
        let mut changed = false;
        for (node, fid) in loading {
            changed |= self.advance_frame_load(id, node, fid).await;
        }
        changed
    }

    /// The load of view `id`'s frame `node` (view `fid`): its scripts once they and the sheets are in,
    /// then its `load` once its images are, then the iframe's.
    async fn advance_frame_load(&mut self, id: EngineViewId, node: usize, fid: EngineViewId) -> bool {
        let Some(mut load) = self.views.get_mut(&fid).and_then(|v| v.frame_load.take()) else { return false };
        let late = tokio::time::Instant::now() >= load.until;
        let mut changed = false;
        if let Some(mut feed) = load.feed.take() {
            let pause = tokio::time::sleep(FRAME_SLICE);
            let fetched = {
                tokio::pin!(pause);
                std::future::poll_fn(|cx| {
                    if feed.poll_driver(cx) {
                        return std::task::Poll::Ready(true);
                    }
                    pause.as_mut().poll(cx).map(|()| false)
                })
                .await
            };
            let sheets_out = self.views.get(&fid).is_some_and(|v| !v.live_sheets.is_empty());
            if !fetched || (sheets_out && !late) {
                load.feed = Some(feed);
                if let Some(view) = self.views.get_mut(&fid) {
                    view.frame_load = Some(load);
                }
                return false;
            }
            if let Err(e) = self.relayout_for(fid, RelayoutCause::InitialLoad) {
                debug!(error = %e, "frames: the frame's first layout failed");
            }
            self.run_frame_scripts(fid, &mut feed).await;
            // What the frame shows, and the images its `load` waits for.
            if let Err(e) = self.flush_script_dom_writes(fid, None) {
                debug!(error = %e, "frames: the layout after a frame's scripts failed");
            }
            match self.plan_image_loads(fid, true) {
                Ok(Some(plan)) if !plan.is_empty() => {
                    if let Some(view) = self.views.get_mut(&fid) {
                        view.live_images.extend(Self::start_planned_images(plan));
                    }
                }
                Ok(_) => {}
                Err(e) => debug!(error = %e, "frames: the frame's images did not start"),
            }
            changed = true;
        } else if self.views.get(&fid).is_some_and(|v| v.layout.is_none()) {
            // An adopted spare: its first layout is what script wrote.
            if let Err(e) = self.relayout_for(fid, RelayoutCause::InitialLoad) {
                debug!(error = %e, "frames: the frame's first layout failed");
            }
            changed = true;
        }
        // Its images, and its own frames' loads, come before its `load`.
        let waits = self.views.get(&fid).is_some_and(|v| {
            !v.live_images.is_empty() || self.frames_hold_load(fid)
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
        if !load.quiet {
            if let Some(parent) = self.views.get(&id).and_then(|v| v.doc.live_bindings()) {
                let _ = parent.frame_loaded(node, load.initial);
            }
        }
        true
    }

    /// Run the frame's scripts, all fetched: the classic ones in document order, then `defer` and module
    /// scripts, DOMContentLoaded, then `async`. A frame's `async` scripts run last here, where Chrome runs
    /// each as it arrives.
    async fn run_frame_scripts(&mut self, fid: EngineViewId, feed: &mut ScriptFeed) {
        let mut order: Vec<usize> = (0..feed.entries.len()).collect();
        order.sort_by_key(|&position| feed.entries[position].2);
        let mut parsed = false;
        let mut contents = false;
        let mut external = 0;
        for position in order {
            let pass = feed.entries[position].2;
            if pass >= 1 && !std::mem::replace(&mut parsed, true) {
                self.frame_step(fid, "event:readystatechange", |child| child.set_ready_state("interactive"));
            }
            if pass >= 2 && !std::mem::replace(&mut contents, true) {
                self.frame_contents_loaded(fid);
            }
            let Some((label, node, result, is_module, facts)) = feed.take(position) else { continue };
            let text = match result {
                Ok((_, text)) => text,
                Err(outcome) => {
                    debug!(source = %label, ?outcome, "frames: a frame's script did not run");
                    self.frame_step(fid, "event:error", |child| child.fire_script_event(node, "error"));
                    continue;
                }
            };
            let Some(url) = self.views.get(&fid).and_then(|v| v.doc.url.clone()) else { return };
            if is_module {
                self.run_frame_module(fid, feed, &url, (&label, node, &text), facts.without_detail).await;
                continue;
            }
            // The names its positions carry, as a page's scripts have; the URL it was served from is what
            // its `error` events may name.
            let inline = label.starts_with("inline#");
            let name = if inline { format!("frame-{label}") } else { external += 1; format!("frame-script#{external}") };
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

    fn frame_contents_loaded(&mut self, fid: EngineViewId) {
        self.frame_step(fid, "event:DOMContentLoaded", |child| {
            child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Document, "DOMContentLoaded")?;
            child.fire_lifecycle_event(rustkit_bindings::LifecycleTarget::Window, "DOMContentLoaded")
        });
    }

    /// One module script of a frame, with its imports: prefetched with the frame's scripts, or asked for
    /// now by the page's module rules.
    async fn run_frame_module(
        &mut self,
        fid: EngineViewId,
        feed: &mut ScriptFeed,
        document: &Url,
        (label, node, text): (&str, usize, &str),
        without_detail: bool,
    ) {
        let loader = self.loader.clone();
        let Some(view) = self.views.get(&fid) else { return };
        let (Some(child), inspector) = (view.doc.live_bindings(), view.inspector.clone()) else { return };
        let policy = view.doc.script_policy.clone();
        let (url, page) = match label.strip_prefix("inline#") {
            Some(n) => (format!("{document}#inline-module-{n}"), true),
            None => (label.to_string(), false),
        };
        child.register_script(&url, if page { document.as_str() } else { &url }, !page && without_detail);
        // The base is the runtime's: the frame's while its graph loads, then the page's again.
        let base = view_top_url(self, fid);
        child.set_module_base(document.as_str());
        let event = match child.begin_module(&url, text) {
            Ok(handle) => {
                if let Some(policy) = &policy {
                    let deadline = tokio::time::Instant::now() + SCRIPT_NETWORK_CAP;
                    let mut count = 0;
                    script_net::pump_modules(child, policy, &loader, deadline, document, &mut count, &inspector, Some(&feed.prefetch)).await;
                }
                match child.poll_module(&handle) {
                    rustkit_js::ModuleState::Failed(why) => {
                        debug!(module = %url, %why, "frames: a frame's module did not run");
                        "error"
                    }
                    rustkit_js::ModuleState::Loading => "error",
                    _ => "load",
                }
            }
            Err(why) => {
                debug!(module = %url, %why, "frames: a frame's module did not parse");
                "error"
            }
        };
        if let Some(base) = base {
            child.set_module_base(base.as_str());
        }
        let _ = child.fire_script_event(node, event);
    }

    /// One turn of script in frame `fid`, under the live turn's limits, with what it threw on record.
    fn frame_step(&mut self, fid: EngineViewId, source: &str, step: impl FnOnce(&DomBindings) -> Result<(), rustkit_bindings::BindingError>) {
        let config = &self.config;
        let Some(view) = self.views.get_mut(&fid) else { return };
        let Some(child) = view.doc.bindings.as_ref().filter(|_| !view.doc.script_retired) else { return };
        let armed = arm_live_turn(config, child);
        let ran = step(child);
        let stopped = end_live_turn(config, armed, child, source);
        if let (Err(e), None) = (&ran, &stopped) {
            let record = ScriptRecord { source: source.to_string(), bytes: 0, elapsed_ms: 0, outcome: ScriptOutcome::Threw(e.to_string()) };
            inspector_glue::log_script(&mut view.doc.script_log, &view.inspector, record);
        }
        view.doc.script_log.extend(stopped);
        inspector_glue::drain_reports(child, &view.inspector, &mut view.doc.script_log, source, 0);
    }
}

/// How long one turn waits for a frame's fetches before it goes on without them.
const FRAME_SLICE: std::time::Duration = std::time::Duration::from_millis(2);

/// The URL of the page at the top of `fid`'s tree.
fn view_top_url(engine: &Engine, fid: EngineViewId) -> Option<Url> {
    engine.frame_ancestry_urls(fid).last().cloned().flatten()
}
