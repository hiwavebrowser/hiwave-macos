//! The person's own load does not wait for the page it leaves.
//!
//! A load first stops the page's script and is then queued on the page's
//! thread. Native code that is running (a long layout, a synchronous request)
//! does not see that stop. When the page has not begun the load after
//! [`LEAVE_AFTER`] and is still in the same piece of work, the view gets a new
//! page thread and the load is sent there. The old thread ends on its own, and
//! what it had queued is stale by then.
//!
//! Only for loads the person started. A new thread knows nothing of the page
//! that started one: not its site, nor the form it posts.

use super::*;

/// Chrome 148 leaves a stuck page for another site in 0.1 to 0.2 s.
const LEAVE_AFTER: Duration = Duration::from_millis(200);

/// A load not begun by then never will be, and a page still stuck then has
/// failed ([`RustKitView::recover`]).
const LEAVE_WITHIN: Duration = Duration::from_secs(60);

pub(super) enum Load {
    Url(Url),
    Html { html: String, internal_page: bool },
}

#[derive(Default)]
pub(super) struct Leaving {
    /// The next load is the person's own.
    own: Cell<bool>,
    /// The page's thread holds a form the next load may post.
    pub(super) posts: Cell<bool>,
    /// The person's load the page has not begun yet, and since when.
    load: RefCell<Option<(Instant, Load)>>,
}

impl RustKitView {
    /// Whether the next load here is the person's own (the address bar, a
    /// tab, Back, Reload) and not the page's.
    pub fn set_own_load(&self, own: bool) {
        self.leaving.own.set(own);
    }

    /// A load was queued on the page's thread.
    pub(super) fn expect_page(&self, load: impl FnOnce() -> Load) {
        let own = self.leaving.own.take() & !self.leaving.posts.take();
        *self.leaving.load.borrow_mut() = own.then(|| (Instant::now(), load()));
    }

    /// Give the person's load a new page thread if the page is stuck. How
    /// long until this is to be asked again, while the load waits.
    pub(super) fn leave_stuck_page(&self) -> Option<Duration> {
        let thread = self.content.as_ref()?;
        let (asked, load) = self.leaving.load.take()?;
        let waited = asked.elapsed();
        if thread.has_begun(self.accepted_nav.get()) || waited >= LEAVE_WITHIN {
            return None;
        }
        if waited < LEAVE_AFTER || !thread.ignores(LEAVE_AFTER) {
            *self.leaving.load.borrow_mut() = Some((asked, load));
            return Some(LEAVE_AFTER.checked_sub(waited).unwrap_or(LEAVE_AFTER));
        }
        let loading = *self.loading.borrow();
        if !self.restart_page(PageFailure::Hung) {
            return None;
        }
        match load {
            Load::Url(url) => {
                thread.navigate(url);
            }
            Load::Html { html, internal_page: true } => {
                let _ = thread.load_internal_page(&html);
            }
            Load::Html { html, internal_page: false } => {
                let _ = thread.load_html(&html);
            }
        }
        self.accepted_nav.set(thread.last_nav_id());
        // The load goes on: it has not ended with the thread.
        *self.loading.borrow_mut() = loading;
        if loading {
            self.chrome_updates.borrow_mut().loading = None;
        }
        self.live_clock.set(Instant::now());
        None
    }
}
