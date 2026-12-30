//! MULTI-VIEW-TABS, VT1 (`docs/plans/VIEW-PER-TAB.md`): one live content
//! view per tab, behind `HIWAVE_VIEW_PER_TAB=1`.
//!
//! Until this, the app had one content view for every tab: selecting a tab
//! navigated that view to the tab's URL (`ShowSelectedTab` ->
//! `navigate_content`), so every switch reloaded the page and lost its
//! scroll, form values and script state, and a tab opened by `window.open`
//! unloaded its opener.
//!
//! [`TabViews`] owns the content views. With the flag on, each tab that has
//! been shown gets its own view the first time it is selected; selecting it
//! again shows that view and hides the one before it, and nothing reloads.
//! A view is dropped when its tab closes. With the flag off it keeps the
//! single shared view and the old behaviour: every switch asks for a load.
//!
//! Not in VT1: background throttling inside the engine (VT2), memory
//! accounting (VT3), the live-tab cap and discard (VT4), the opener proxy
//! (VT5).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hiwave_core::types::TabId;

use crate::webview_rustkit::ChromeUpdates;
use crate::UnifiedContentWebView;

/// `HIWAVE_VIEW_PER_TAB=1` (or true/on/yes). Off by default until VT7.
pub(crate) fn view_per_tab_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        matches!(
            std::env::var("HIWAVE_VIEW_PER_TAB").ok().as_deref(),
            Some("1" | "true" | "on" | "yes")
        )
    })
}

/// How often a background tab's inline page (`HIWAVE_CONTENT_THREAD=0`) gets
/// a live turn from the window loop. A content-thread page runs its own
/// loop; VT2 throttles it inside the engine.
pub(crate) const BACKGROUND_TURN: Duration = Duration::from_secs(1);

/// What selecting a tab did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Activation {
    /// The tab was already the shown one.
    Unchanged,
    /// The tab's view is now the shown one. `load`: it has no document of
    /// its own yet (a new view, or the shared view with the flag off), so
    /// the caller loads the tab's URL into it.
    Shown { load: bool },
}

/// MULTI-VIEW-TABS section 4.4: a tab's find bar. Open while the tab has
/// one; what it searched for and where it is ("2 of 3"). Kept with the tab:
/// switching away and back shows it again, and another tab's search does
/// not touch it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FindState {
    pub(crate) query: String,
    pub(crate) case_sensitive: bool,
    /// Matches on the page, and the current one (-1: none).
    pub(crate) count: i64,
    pub(crate) index: i64,
}

/// Default maximum live content views kept simultaneously under `HIWAVE_VIEW_PER_TAB=1`
/// (active tab + 7 most recently used background tabs). Older background tabs are
/// discarded cleanly and reload on next selection to cap memory and thread count.
pub(crate) const DEFAULT_MAX_LIVE_TABS: usize = 8;

fn configured_max_live_tabs() -> usize {
    static MAX_LIVE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MAX_LIVE.get_or_init(|| {
        std::env::var("HIWAVE_MAX_LIVE_TABS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .map(|n| n.max(1))
            .unwrap_or(DEFAULT_MAX_LIVE_TABS)
    })
}

struct Live {
    content: Arc<UnifiedContentWebView>,
    /// Built, never loaded: the first show loads the tab's URL.
    fresh: bool,
    /// The last live turn the window loop gave it in the background.
    last_turn: Option<Instant>,
    /// Monotonic activation sequence for LRU discard when live tabs exceed cap.
    last_used: u64,
}

/// The content views, one per live tab (flag on) or one for all (flag off).
pub(crate) struct TabViews {
    per_tab: bool,
    max_live: usize,
    use_tick: u64,
    live: HashMap<TabId, Live>,
    active: Option<TabId>,
    /// The shown view. Flag off it is the only one. Flag on it is the
    /// active tab's, or the first view until a tab adopts it.
    current: Arc<UnifiedContentWebView>,
    /// Each tab's find bar (section 4.4), and the searches whose answer the
    /// page has not given yet.
    find: HashMap<TabId, FindState>,
    finding: Vec<(TabId, FindState, tokio::sync::oneshot::Receiver<Result<String, String>>)>,
    /// WINDOW-OPEN: forms' POSTs to new tabs, each owned by the tab made for it and waiting for
    /// that tab's first load ([`Self::note_open_request`], [`Self::arm_open_post_for`]).
    /// With each, the page that opened the tab; a tab opened without a POST waits here too.
    open_posts: Vec<(TabId, String, Option<rustkit_engine::OpenPost>, Option<url::Url>)>,
}

impl TabViews {
    /// `content` is the view the app built at startup. It shows `active`
    /// (the restored tab), which the app loads itself.
    pub(crate) fn new(per_tab: bool, active: Option<TabId>, content: Arc<UnifiedContentWebView>) -> Self {
        let mut live = HashMap::new();
        let mut use_tick = 0u64;
        if per_tab {
            if let Some(tab) = active {
                use_tick += 1;
                live.insert(tab, Live { content: Arc::clone(&content), fresh: false, last_turn: None, last_used: use_tick });
            }
        }
        Self {
            per_tab,
            max_live: configured_max_live_tabs(),
            use_tick,
            live,
            active,
            current: content,
            find: HashMap::new(),
            finding: Vec::new(),
            open_posts: Vec::new(),
        }
    }

    /// Search the shown tab's page (`direction`: reset, next or prev). An
    /// empty query closes the tab's find bar and clears the page's marks.
    /// The answer is read by [`Self::poll_finds`].
    pub(crate) fn find(&mut self, query: &str, case_sensitive: bool, direction: &str) {
        let (Some(tab), UnifiedContentWebView::RustKit(view)) = (self.active, &*self.current) else {
            return;
        };
        let payload = serde_json::json!({
            "query": query,
            "case_sensitive": case_sensitive,
            "direction": direction,
        });
        // The answer is "count:index": no quoting to undo.
        let script = format!(
            "{}\n(() => {{ const r = window.__hiwaveFind && window.__hiwaveFind.run({payload}); \
             return r ? r.count + ':' + r.index : '0:-1'; }})()",
            crate::FIND_IN_PAGE_HELPER
        );
        let wanted = FindState { query: query.to_string(), case_sensitive, count: 0, index: -1 };
        let answer = view.eval_answer(&script);
        self.finding.push((tab, wanted, answer));
    }

    /// The tabs whose page answered a search since the last call; their
    /// [`Self::find_state`] is current.
    pub(crate) fn poll_finds(&mut self) -> Vec<TabId> {
        let mut answered = Vec::new();
        let mut waiting = Vec::new();
        for (tab, mut state, mut answer) in std::mem::take(&mut self.finding) {
            let raw = match answer.try_recv() {
                Ok(Ok(raw)) => raw,
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    waiting.push((tab, state, answer));
                    continue;
                }
                // The page failed or went: the bar shows no matches.
                _ => String::from("0:-1"),
            };
            let raw = raw.strip_prefix("String(").and_then(|r| r.strip_suffix(')')).unwrap_or(&raw);
            let mut parts = raw.trim_matches('"').split(':').map(|n| n.trim().parse::<i64>().ok());
            state.count = parts.next().flatten().unwrap_or(0);
            state.index = parts.next().flatten().unwrap_or(-1);
            if !self.live.contains_key(&tab) && self.per_tab {
                continue;
            }
            if state.query.is_empty() {
                self.find.remove(&tab);
            } else {
                self.find.insert(tab, state);
            }
            answered.push(tab);
        }
        self.finding = waiting;
        answered
    }

    /// `tab`'s find bar, `None` when closed.
    pub(crate) fn find_state(&self, tab: TabId) -> Option<&FindState> {
        self.find.get(&tab)
    }

    /// Mute or unmute `tab`'s page, shown or not (section 4.3). Whether
    /// the tab has a page to tell.
    pub(crate) fn set_muted(&self, tab: TabId, muted: bool) -> bool {
        let content = if self.per_tab {
            self.live.get(&tab).map(|live| &live.content)
        } else {
            (self.active == Some(tab)).then_some(&self.current)
        };
        let Some(UnifiedContentWebView::RustKit(view)) = content.map(|c| &**c) else {
            return false;
        };
        let _ = view.wry_evaluate_script(&mute_script(muted));
        true
    }

    pub(crate) fn per_tab(&self) -> bool {
        self.per_tab
    }

    pub(crate) fn active_tab(&self) -> Option<TabId> {
        self.active
    }

    /// The view on screen.
    pub(crate) fn active_content(&self) -> Arc<UnifiedContentWebView> {
        Arc::clone(&self.current)
    }

    /// How many tabs hold a view of their own (flag on).
    pub(crate) fn live_count(&self) -> usize {
        self.live.len()
    }

    /// Show `tab`. With the flag on, a tab with no view gets one from `make`
    /// (`None` when it cannot be built: the shown view is handed to the tab
    /// instead, as before). The new view is shown before the old one is
    /// hidden, so the window never shows neither.
    pub(crate) fn activate(
        &mut self,
        tab: TabId,
        make: impl FnOnce() -> Option<Arc<UnifiedContentWebView>>,
    ) -> Activation {
        if self.active == Some(tab) {
            return Activation::Unchanged;
        }
        if !self.per_tab {
            self.active = Some(tab);
            return Activation::Shown { load: true };
        }
        let previous = self.active;
        self.use_tick = self.use_tick.saturating_add(1);
        let tick = self.use_tick;
        // The startup view before any tab owned it (no restored tab).
        if previous.is_none() && !self.live.values().any(|l| Arc::ptr_eq(&l.content, &self.current)) {
            self.live.insert(tab, Live { content: Arc::clone(&self.current), fresh: true, last_turn: None, last_used: tick });
            self.active = Some(tab);
            return Activation::Shown { load: true };
        }
        let (content, load) = match self.live.get_mut(&tab) {
            Some(live) => {
                live.last_used = tick;
                (Arc::clone(&live.content), live.fresh)
            }
            None => match make() {
                Some(content) => {
                    self.live.insert(tab, Live { content: Arc::clone(&content), fresh: true, last_turn: None, last_used: tick });
                    (content, true)
                }
                None => {
                    // No new view: the old tab gives up its view and is
                    // loaded again when it is next shown (the old way).
                    if let Some(old) = previous.and_then(|old| self.live.remove(&old)) {
                        self.live.insert(tab, Live { content: old.content, fresh: true, last_turn: None, last_used: tick });
                    }
                    self.active = Some(tab);
                    return Activation::Shown { load: true };
                }
            },
        };
        show(&content, true);
        if let Some(old) = previous.and_then(|old| self.live.get(&old)) {
            if !Arc::ptr_eq(&old.content, &content) {
                show(&old.content, false);
            }
        }
        self.current = content;
        self.active = Some(tab);
        self.discard_over_cap();
        Activation::Shown { load }
    }

    /// Discard the least-recently-used background tab views when `live.len() > max_live`.
    /// Never discards the active tab; discarded tabs reload cleanly on next activation.
    fn discard_over_cap(&mut self) {
        let active = self.active;
        while self.live.len() > self.max_live {
            let Some(victim) = self
                .live
                .iter()
                .filter(|(tab, _)| Some(**tab) != active)
                .min_by_key(|(_, live)| live.last_used)
                .map(|(tab, _)| *tab)
            else {
                break;
            };
            self.live.remove(&victim);
            self.find.remove(&victim);
        }
    }

    /// WINDOW-OPEN: `opener`'s page asked for a tab (`open`), and `tab` is the one the app made
    /// for it, if any. A form's POST to a new tab belongs to that tab, in both modes: the opener's
    /// view forgets it, and it waits here, keyed by the tab id, for that tab's first load
    /// ([`Self::arm_open_post_for`]), whichever view makes it and however late (a tab switch can
    /// come first, #2170 R2). It is sent once, by that tab only, and dropped when the tab's first
    /// load is another URL or the tab closes first ([`Self::retain`]). With no tab made (a
    /// `hiwave:` or `file:` action, or the tab's creation failed) it is dropped, so no later load
    /// of the URL resends it (#1850 R2 6293641798).
    pub(crate) fn note_open_request(
        &mut self,
        opener: &crate::webview_rustkit::RustKitView,
        open: &rustkit_engine::OpenRequest,
        tab: Option<TabId>,
    ) {
        if open.post.is_some() {
            opener.disarm_open_post(&open.url);
        }
        let Some(tab) = tab else {
            return;
        };
        self.open_posts.retain(|(owner, ..)| *owner != tab);
        self.open_posts.push((tab, open.url.clone(), open.post.clone(), open.from.clone()));
    }

    /// The shown view, `tab`'s, is about to load `url`. A POST waiting for `tab` is taken: its first load is the one it was made for, which sends it with its body when the
    /// URL is the form's. Another tab loading that URL sends a GET.
    pub(crate) fn arm_open_post_for(&mut self, tab: Option<TabId>, url: &str) {
        let Some(tab) = tab else {
            return;
        };
        let Some(at) = self.open_posts.iter().position(|(owner, ..)| *owner == tab) else {
            return;
        };
        let (_, waiting, post, from) = self.open_posts.remove(at);
        if waiting != url {
            return;
        }
        let UnifiedContentWebView::RustKit(view) = &*self.current;
        view.arm_opener(&waiting, from);
        if let Some(post) = post {
            view.arm_open_post(&waiting, post);
        }
    }

    /// POSTs waiting for a tab's view (tests).
    #[cfg(test)]
    pub(crate) fn parked_posts(&self) -> usize {
        self.open_posts.iter().filter(|(_, _, post, _)| post.is_some()).count()
    }

    /// The tab's view has a document now: showing it again loads nothing.
    pub(crate) fn mark_loaded(&mut self, tab: TabId) {
        if let Some(live) = self.live.get_mut(&tab) {
            live.fresh = false;
        }
    }

    /// Whether the tab's view still waits for its first load, clearing it.
    /// Flag off every shown tab is loaded again.
    pub(crate) fn take_fresh(&mut self, tab: TabId) -> bool {
        if !self.per_tab {
            return true;
        }
        match self.live.get_mut(&tab) {
            Some(live) => std::mem::replace(&mut live.fresh, false),
            None => true,
        }
    }

    /// Drop the views of tabs that are gone (`open` says which still are).
    /// The shown view is kept even if its tab is gone, until another tab is
    /// shown. Returns the tabs whose views were dropped.
    pub(crate) fn retain(&mut self, open: impl Fn(TabId) -> bool) -> Vec<TabId> {
        let active = self.active;
        let gone: Vec<TabId> = self
            .live
            .keys()
            .copied()
            .filter(|tab| Some(*tab) != active && !open(*tab))
            .collect();
        for tab in &gone {
            self.live.remove(tab);
            self.find.remove(tab);
        }
        // A POST waiting for a tab closed before it loaded goes with the tab.
        self.open_posts.retain(|(owner, ..)| Some(*owner) == active || open(*owner));
        gone
    }

    /// Clear the active tab when no open tabs remain (closing the last tab): drop every
    /// closed tab view (including the previously active one) and blank `self.current`
    /// so its DOM, JS heap, media players, and GPU textures release immediately.
    pub(crate) fn clear_active(&mut self, open: impl Fn(TabId) -> bool) -> Vec<TabId> {
        use crate::content_webview_trait::ContentWebViewOps;
        self.active = None;
        let gone = self.retain(open);
        self.current.unload_to_blank();
        gone
    }

    /// Drop closed tab views before switching to `next`, including a closed previous
    /// active tab so its memory is released before `activate` allocates a new view.
    pub(crate) fn retain_before_activate(
        &mut self,
        next: TabId,
        open: impl Fn(TabId) -> bool,
    ) -> Vec<TabId> {
        let gone: Vec<TabId> = self
            .live
            .keys()
            .copied()
            .filter(|tab| *tab != next && !open(*tab))
            .collect();
        for tab in &gone {
            if self.active == Some(*tab) {
                self.active = None;
            }
            self.live.remove(tab);
            self.find.remove(tab);
        }
        self.open_posts
            .retain(|(owner, ..)| *owner == next || open(*owner));
        gone
    }

    /// Drop the POSTs of tabs that are gone (`open` says which still are). With one shared view
    /// this is all `retain` has to do.
    pub(crate) fn retain_posts(&mut self, open: impl Fn(TabId) -> bool) {
        self.open_posts.retain(|(owner, ..)| open(*owner));
    }

    /// The live views that are not shown.
    pub(crate) fn background(&self) -> Vec<(TabId, Arc<UnifiedContentWebView>)> {
        self.live
            .iter()
            .filter(|(tab, _)| Some(**tab) != self.active)
            .map(|(tab, live)| (*tab, Arc::clone(&live.content)))
            .collect()
    }

    /// Whether `tab`'s background inline page is due a live turn at `now`
    /// (once per [`BACKGROUND_TURN`]); recording the turn when it is.
    pub(crate) fn background_turn_due(&mut self, tab: TabId, now: Instant) -> bool {
        let Some(live) = self.live.get_mut(&tab) else { return false };
        if live.last_turn.is_some_and(|at| now.duration_since(at) < BACKGROUND_TURN) {
            return false;
        }
        live.last_turn = Some(now);
        true
    }

    /// What every view's page reported since the last call, each with the
    /// tab it belongs to. Flag off, the one view's reports go to the shown
    /// tab. Tests: the event loop takes each view's reports itself, from
    /// [`Self::background`] and the shown view, with the same pairing.
    #[cfg(test)]
    pub(crate) fn take_updates(&self) -> Vec<(TabId, ChromeUpdates)> {
        let mut out = Vec::new();
        let mut take = |tab: TabId, content: &UnifiedContentWebView| {
            if let UnifiedContentWebView::RustKit(view) = content {
                let updates = view.take_chrome_updates();
                if updates != ChromeUpdates::default() {
                    out.push((tab, updates));
                }
            }
        };
        if self.per_tab {
            for (tab, live) in &self.live {
                take(*tab, &live.content);
            }
        } else if let Some(tab) = self.active {
            take(tab, &self.current);
        }
        out
    }
}

fn show(content: &UnifiedContentWebView, shown: bool) {
    let UnifiedContentWebView::RustKit(view) = content;
    view.set_tab_shown(shown);
}

/// Mute or unmute every media element on the page.
pub(crate) fn mute_script(muted: bool) -> String {
    format!("document.querySelectorAll('video, audio').forEach(el => el.muted = {muted});")
}

/// A page's report applied to its own tab: the title (when not blank) and
/// the committed URL. Returns whether the tab changed. The address bar and
/// window title follow only when `tab` is the active one; the caller does
/// that.
pub(crate) fn apply_page_update(state: &mut crate::AppState, tab: TabId, updates: &ChromeUpdates) -> bool {
    let mut changed = false;
    if let Some(title) = updates.title.as_deref() {
        changed |= state.set_tab_title(tab, title);
    }
    if let Some(url) = updates.url.as_deref().and_then(|u| url::Url::parse(u).ok()) {
        if state.shell.get_tab(tab).is_some_and(|info| info.url != url) {
            if let Err(e) = state.shell.update_tab_url(tab, url) {
                tracing::error!("Failed to update tab URL: {}", e);
            } else {
                changed = true;
            }
            if let Err(e) = state.touch_tab(tab) {
                tracing::error!("Failed to record tab visit: {}", e);
            }
        }
    }
    if changed {
        if let Err(e) = state.save_workspace_state() {
            tracing::error!("Failed to persist workspace state: {}", e);
        }
    }
    changed
}
