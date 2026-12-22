//! A frame goes somewhere by itself: a link or a form in it, its script's `location`, or a link, a form
//! or `window.open` anywhere in the page aimed at it. The request is the parent's to load
//! (`drive_frames`); what it carries (a POST's body, who asked) waits with the parent until then.
//! What happens is Chrome 148's (tools/parity_oracle/frame_nav_cases.json).
//!
//! Not here: a frame's navigation makes no entry in the tab's history, so Back does not undo it.

use super::*;

/// A frame's navigation on its way to `drive_frames`.
pub(crate) struct FrameNav {
    url: Url,
    post: Option<ArmedPost>,
    /// The document that asked, its policy, and whether the user acted in it.
    from: Option<(Url, ReferrerPolicy, bool)>,
}

/// Another document of the frame tree that a target names.
pub(crate) enum FrameTarget {
    View(EngineViewId),
    Frame(EngineViewId, usize),
}

impl Engine {
    /// The top page of the tree view `id` is in.
    pub(crate) fn tree_root(&self, id: EngineViewId) -> EngineViewId {
        let mut at = id;
        while let Some((up, _)) = self.frame_parent(at) {
            at = up;
        }
        at
    }

    /// The other document of the tree that `target` names, for a link or a form in view `id`: `None` for
    /// the document itself, a new tab, or a name nobody has.
    pub(crate) fn frame_target(&self, id: EngineViewId, target: &str) -> Option<FrameTarget> {
        let target = target.trim();
        match target.to_ascii_lowercase().as_str() {
            "" | "_self" | "_blank" => None,
            "_parent" => self.frame_parent(id).map(|(up, _)| FrameTarget::View(up)),
            "_top" => Some(self.tree_root(id)).filter(|root| *root != id).map(FrameTarget::View),
            _ => {
                // Below the document first, then anywhere in the page.
                let mut tree = self.frame_tree(id);
                tree.extend(self.frame_tree(self.tree_root(id)));
                tree.into_iter().find_map(|at| {
                    let view = self.views.get(&at)?;
                    Some(FrameTarget::Frame(at, view.live_bindings()?.frame_named(target)?))
                })
            }
        }
    }

    /// Send another document of the tree to `url`, asked for by view `id`; a POST armed on `id` goes along.
    pub(crate) fn send_to_target(&self, id: EngineViewId, to: FrameTarget, url: &str) {
        let post = self.views.get(&id).and_then(|v| v.armed_post.borrow_mut().take());
        match to {
            FrameTarget::Frame(up, node) => self.request_frame_nav(id, up, node, url, post),
            FrameTarget::View(view) => match self.frame_parent(view) {
                Some((up, node)) => self.request_frame_nav(id, up, node, url, post),
                None => {
                    let Some(page) = self.views.get(&view) else { return };
                    *page.armed_post.borrow_mut() = post.map(|post| ArmedPost { after_nav: page.navs_begun, ..post });
                    if let Some(bindings) = page.live_bindings() {
                        bindings.navigate_to(url);
                    }
                }
            },
        }
        script_net::poke_live_turn();
    }

    /// The frame `node` of view `id` goes to `url`, which its own document asked for.
    pub(crate) fn navigate_frame(&mut self, id: EngineViewId, node: usize, url: &str) {
        let Some(frame) = self.frame_view(id, node) else { return };
        let post = self.views.get(&frame).and_then(|v| v.armed_post.borrow_mut().take());
        self.request_frame_nav(frame, id, node, url, post);
        script_net::poke_live_turn();
    }

    fn request_frame_nav(&self, from: EngineViewId, up: EngineViewId, node: usize, url: &str, post: Option<ArmedPost>) {
        let (Some(view), Ok(parsed)) = (self.views.get(&up), Url::parse(url)) else { return };
        let referrer = self.subresource_referrer(from);
        let asked = self.views.get(&from).map(|asked| {
            // The policy of the link itself, when it has one, came with the request.
            let own = asked.nav_initiator.borrow_mut().take().filter(|i| i.url == parsed).map(|i| i.policy);
            (own.unwrap_or(referrer.policy), asked.bindings.as_ref().is_some_and(|b| b.has_transient_activation()))
        });
        let from = referrer.url.zip(asked).map(|(url, (policy, user))| (url, policy, user));
        if view.live_bindings().is_some_and(|bindings| bindings.request_frame(node, url)) {
            view.frame_navs.borrow_mut().insert(node, FrameNav { url: parsed, post, from });
        }
    }

    /// What script in the frames of view `id` asked for since the last turn (`location`, `link.click()`,
    /// `form.submit()`).
    pub(crate) fn take_frame_navigations(&mut self, id: EngineViewId) {
        let asked: Vec<(usize, EngineViewId)> = self.views.get(&id).map_or_else(Vec::new, |view| {
            let wants = |f: &EngineViewId| self.views.get(f).and_then(|v| v.live_bindings()).is_some_and(|b| b.wants_to_navigate());
            view.frames.iter().filter(|(_, f)| wants(&f.view)).map(|(node, f)| (*node, f.view)).collect()
        });
        for (node, frame) in asked {
            if let Some((url, _)) = self.take_script_navigation_with_replace(frame) {
                self.navigate_frame(id, node, &url);
            }
        }
    }

    /// The request for iframe `node`'s document at `url`: as its page's subresource, or as the navigation
    /// that was asked for.
    pub(crate) fn frame_request(&self, id: EngineViewId, node: usize, url: Url) -> Request {
        let nav = self.views.get(&id).and_then(|v| v.frame_navs.borrow_mut().remove(&node)).filter(|nav| nav.url == url);
        let Some(FrameNav { post, from, .. }) = nav else {
            return self.subresource_referrer(id).get_for(url, RequestDestination::Iframe);
        };
        let mut request = match post.filter(|post| post.url == url) {
            Some(post) => {
                let mut request = Request::post(url.clone(), bytes::Bytes::from(post.body));
                if let Ok(value) = http::HeaderValue::from_str(&post.content_type) {
                    request = request.header(http::header::CONTENT_TYPE, value);
                }
                if let Ok(value) = http::HeaderValue::from_str(&post_origin(post.policy, &post.from, &url)) {
                    request = request.header(http::header::ORIGIN, value);
                }
                request
            }
            None => Request::get(url),
        }
        .destination(RequestDestination::Iframe);
        if let Some((from, policy, user)) = from {
            request.user_activation = user;
            request = request.referrer(from).referrer_policy(policy);
        }
        request
    }

    /// Whether view `id`'s frames hold its `load`: one not asked for yet, on its way, or still loading.
    pub(crate) fn frames_hold_load(&self, id: EngineViewId) -> bool {
        if !self.config.nested_contexts {
            return false;
        }
        let Some(view) = self.views.get(&id) else { return false };
        let framing = view.frames_nav != view.nav_id
            && view.document.as_ref().is_some_and(|d| !d.get_elements_by_tag_name("iframe").is_empty());
        framing
            || !view.frame_docs.is_empty()
            || view.live_bindings().is_some_and(|b| b.has_frame_requests())
            || view.frames.values().any(|f| self.views.get(&f.view).is_some_and(|v| v.frame_load.is_some()))
    }

    /// The URL whose origin view `id`'s document has: its own, or for `about:blank` and `srcdoc` that of
    /// the nearest document above it with one.
    pub(crate) fn origin_url(&self, id: EngineViewId) -> Option<Url> {
        self.frame_ancestry_urls(id).into_iter().flatten().find(|u| u.scheme() != "about")
    }
}
