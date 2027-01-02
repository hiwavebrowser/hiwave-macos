//! The content thread (threads plan M4, second PR).
//!
//! `HIWAVE_CONTENT_THREAD=1` runs the page on one dedicated thread. The
//! window sends [`PageCmd`] and presents [`PageEvent`]s; it does not wait
//! for a load, a script or a fetch. The flag is off unless that variable
//! is set, so the same-thread drain stays the default until a Mac has
//! accepted the threaded window.
//!
//! The engine is constructed on the content thread. The presenter is not:
//! a page engine publishes [`crate::FrameCommit`]s and the window draws
//! them. Each content view gets its own thread (`ContentThread::spawn` per
//! tab), so the window draws frames built on several threads. Anything a
//! frame's drawing reads from thread-local state goes in the commit: the
//! `@font-face` set it was built with (`FrameCommit::web_fonts`, E56) is
//! installed on the window thread before it is drawn.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustkit_js::ViewControl;
use rustkit_media::page_sound::PageSound;
use rustkit_viewhost::Bounds;
use tokio::sync::oneshot;
use url::Url;

use crate::nav_cancel::NavCanceller;
use crate::page_health::{PageFailure, Progress};
use crate::page_protocol::{adopt, Silence};
#[cfg(test)]
use crate::page_protocol::{coalesce, runs_mid_load};
use crate::devtools_service::{
    ask_console as devtools_ask_console, ask_network as devtools_ask_network, watch as devtools_watch, DevtoolsCount, DevtoolsCounters,
};
use crate::inspector::Inspector;
use crate::{DevtoolsAnswer, DevtoolsQuery, EngineBuilder, PageCmd, PageEvent, PageInput};

/// `HIWAVE_CONTENT_THREAD=1` (or true/on/yes). Anything else, including an
/// unset variable, leaves the page on the window thread.
pub fn content_thread_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        matches!(
            std::env::var("HIWAVE_CONTENT_THREAD").ok().as_deref(),
            Some("1" | "true" | "on" | "yes")
        )
    })
}

/// The least and the most `HIWAVE_CONTENT_STACK_MB` may ask for.
const CONTENT_STACK_MB: (u64, u64) = (8, 512);

// A script's budget is at most half of the stack, whichever size is asked for.
const _: () = {
    let (least, most) = (CONTENT_STACK_MB.0 as usize * 1024 * 1024, CONTENT_STACK_MB.1 as usize * 1024 * 1024);
    assert!(2 * rustkit_js::native_stack_budget_for(least) <= least && 2 * rustkit_js::native_stack_budget_for(most) <= most);
};

/// Native stack requested for the content thread.
///
/// `HIWAVE_CONTENT_STACK_MB`, default 64, clamped to 8..=512. A requested
/// size is not a measurement of how deep a host re-entry can go.
///
/// A 4,000-deep `__rk_reenter` climb on this stack used 25,864,544 bytes in
/// a debug build (6,466 bytes/frame, 38.5% of 64 MiB) and 4,355,104 bytes in
/// release (1,089 bytes/frame, 6.5%). The host re-entry cap stays 1,024.
/// That cap also binds the flag-off page, which still runs on the window
/// thread's stack, and 1,024 debug frames are already about 6.6 MiB.
pub fn content_stack_bytes() -> usize {
    let mb = std::env::var("HIWAVE_CONTENT_STACK_MB")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(64);
    (mb.clamp(CONTENT_STACK_MB.0, CONTENT_STACK_MB.1) as usize).saturating_mul(1024 * 1024)
}

#[derive(Debug)]
pub enum ContentThreadError {
    Spawn(String),
    Engine(String),
}

#[derive(Clone)]
struct Boot {
    control: Arc<ViewControl>,
    canceller: NavCanceller,
    /// The view's Inspector, for reads the page need not answer.
    inspector: Arc<Inspector>,
    devtools_counters: Arc<DevtoolsCounters>,
    thread: std::thread::ThreadId,
}

/// The window's handle on the content thread.
///
/// Dropping it signals Stop and Close and returns. It does not join the
/// thread: a caller that is the window must not wait out page work.
pub struct ContentThread {
    cmd: CmdSender,
    events: RefCell<Receiver<PageEvent>>,
    boot_rx: Mutex<Option<Receiver<Result<Boot, String>>>>,
    boot: Mutex<Option<Result<Boot, String>>>,
    nav_seq: Arc<AtomicU64>,
    join: Mutex<Option<JoinHandle<()>>>,
    /// The running thread's state; a new one after [`Self::restart`].
    state: RefCell<Arc<ThreadState>>,
    /// What a replacement thread's engine is built from.
    builder: EngineBuilder,
    stack_bytes: usize,
    /// CH3.A8: the page's accessibility generation (the endpoint moves it).
    accessibility_generation: Arc<AtomicU64>,
}

/// What the window reads about the thread without asking it.
#[derive(Default)]
struct ThreadState {
    exited: AtomicBool,
    /// It ended in a panic.
    crashed: AtomicBool,
    progress: Arc<Progress>,
}

/// One started thread: its ends of the channels.
struct Started {
    tx: Sender<PageCmd>,
    wake: Arc<tokio::sync::Notify>,
    sound: Arc<PageSound>,
    events: Receiver<PageEvent>,
    boot: Receiver<Result<Boot, String>>,
    join: JoinHandle<()>,
    state: Arc<ThreadState>,
}

/// The window's end of the page's command channel. Every command also
/// wakes the content thread, which otherwise sleeps until its page's next
/// timer (up to 50 ms) before it looks at the channel again (CH3.A9: the
/// RustKit chrome's Cmd+T waited out that sleep).
///
/// Every clone sends to the thread that runs now: [`ContentThread::restart`]
/// puts the new thread's channel in.
#[derive(Clone)]
struct CmdSender {
    to: Arc<Mutex<(Sender<PageCmd>, Arc<tokio::sync::Notify>, Arc<PageSound>)>>,
}

impl CmdSender {
    fn send(&self, cmd: PageCmd) -> Result<(), mpsc::SendError<PageCmd>> {
        let to = self.to.lock().unwrap_or_else(|e| e.into_inner());
        match cmd.silence() {
            Silence::No => {}
            Silence::IfHeld => to.2.stop_if_held(),
            Silence::Now => to.2.stop(),
        }
        let sent = to.0.send(cmd);
        // A permit is kept when the thread is not waiting yet, so a
        // command sent during a turn still ends the sleep after it.
        to.1.notify_one();
        sent
    }
}

/// A content thread's page as the view host's accessibility source
/// ([`ContentThread::accessibility_source`]).
pub struct PageAccessibility {
    cmd: CmdSender,
    generation: Arc<AtomicU64>,
    cached: Mutex<Option<(u64, Option<Arc<rustkit_a11y::AxSnapshot>>)>>,
}

impl rustkit_viewhost::AccessibilitySource for PageAccessibility {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Returns the cached snapshot in O(1) when its generation is current;
    /// otherwise waits at most `wait` for the content thread to answer with
    /// exponential backoff instead of busy-sleeping at a fixed 200 us rate.
    fn build(&self, wait: Duration) -> Option<Arc<rustkit_a11y::AxSnapshot>> {
        let gen_now = self.generation.load(Ordering::Acquire);
        if let Ok(guard) = self.cached.lock() {
            if let Some((cached_gen, snapshot)) = guard.as_ref() {
                if *cached_gen == gen_now {
                    return snapshot.clone();
                }
            }
        }
        let (reply, mut rx) = oneshot::channel();
        self.cmd.send(PageCmd::AccessibilityNow { reply }).ok()?;
        let deadline = Instant::now() + wait;
        let mut step = Duration::from_micros(50);
        loop {
            match rx.try_recv() {
                Ok(tree) => {
                    if let Ok(mut guard) = self.cached.lock() {
                        *guard = Some((gen_now, tree.clone()));
                    }
                    return tree;
                }
                Err(oneshot::error::TryRecvError::Closed) => return None,
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            std::thread::sleep(step.min(deadline - now));
            step = (step * 2).min(Duration::from_millis(1));
        }
    }
}

impl ContentThread {
    pub fn spawn(builder: EngineBuilder, bounds: Bounds) -> Result<Self, ContentThreadError> {
        Self::spawn_with_stack(builder, bounds, content_stack_bytes())
    }

    pub fn spawn_with_stack(
        builder: EngineBuilder,
        bounds: Bounds,
        stack_bytes: usize,
    ) -> Result<Self, ContentThreadError> {
        // pthread on Linux accepts a 1-byte request and the thread then
        // aborts the process. Refuse anything under the usual minimum
        // before spawn, and still surface a real spawn error.
        if stack_bytes < 16 * 1024 {
            return Err(ContentThreadError::Spawn(format!(
                "stack of {stack_bytes} bytes is below the 16 KiB minimum"
            )));
        }
        let nav_seq = Arc::new(AtomicU64::new(0));
        let accessibility_generation = Arc::new(AtomicU64::new(1));
        let started = Self::start(&builder, bounds, stack_bytes, &nav_seq, &accessibility_generation)?;
        Ok(Self {
            cmd: CmdSender { to: Arc::new(Mutex::new((started.tx, started.wake, started.sound))) },
            events: RefCell::new(started.events),
            boot_rx: Mutex::new(Some(started.boot)),
            boot: Mutex::new(None),
            nav_seq,
            join: Mutex::new(Some(started.join)),
            state: RefCell::new(started.state),
            builder,
            stack_bytes,
            accessibility_generation,
        })
    }

    fn start(
        builder: &EngineBuilder,
        bounds: Bounds,
        stack_bytes: usize,
        nav_seq: &Arc<AtomicU64>,
        accessibility_generation: &Arc<AtomicU64>,
    ) -> Result<Started, ContentThreadError> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let cmd_wake = Arc::new(tokio::sync::Notify::new());
        let cmd_wake_for_thread = Arc::clone(&cmd_wake);
        let sound = Arc::<PageSound>::default();
        let sound_for_thread = Arc::clone(&sound);
        let (ev_tx, ev_rx) = mpsc::channel();
        let (boot_tx, boot_rx) = mpsc::channel();
        let nav_for_thread = Arc::clone(nav_seq);
        let generation_for_thread = Arc::clone(accessibility_generation);
        let state = Arc::new(ThreadState::default());
        let state_for_thread = Arc::clone(&state);
        let builder = builder.clone();
        #[cfg(test)]
        let idle_wait = crate::page_protocol::IDLE_WAIT.get();
        let join = std::thread::Builder::new()
            .name("page".into())
            .stack_size(stack_bytes)
            .spawn(move || {
                #[cfg(test)]
                crate::page_protocol::IDLE_WAIT.set(idle_wait);
                // Half the stack is the native-recursion budget (JSON, parser, proxy chains).
                rustkit_js::set_thread_native_stack_budget(Some(rustkit_js::native_stack_budget_for(stack_bytes)));
                let progress = Arc::clone(&state_for_thread.progress);
                progress.moved();
                let built = || -> Result<(), String> {
                    let mut engine = builder
                        .build_page(nav_for_thread)
                        .map_err(|e| e.to_string())?;
                    engine.page_sound = sound_for_thread;
                    let view = engine.create_page_view(bounds).map_err(|e| e.to_string())?;
                    let control = engine
                        .view_control(view)
                        .ok_or_else(|| "view has no control".to_string())?;
                    let canceller = engine
                        .nav_canceller(view)
                        .ok_or_else(|| "view has no canceller".to_string())?;
                    let inspector = engine
                        .inspector(view)
                        .ok_or_else(|| "view has no inspector".to_string())?;
                    let mut endpoint = adopt(engine, view, cmd_rx, ev_tx);
                    endpoint.set_settle_keys(true);
                    endpoint.set_wake_window(true);
                    endpoint.set_progress(Arc::clone(&progress));
                    endpoint.enable_dialogs();
                    endpoint.set_command_wake(cmd_wake_for_thread);
                    endpoint.set_accessibility_generation(generation_for_thread);
                    let _ = boot_tx.send(Ok(Boot {
                        control,
                        canceller,
                        inspector,
                        devtools_counters: endpoint.devtools_counters(),
                        thread: std::thread::current().id(),
                    }));
                    let (parked, unparked) = (Arc::clone(&progress), Arc::clone(&progress));
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .on_thread_park(move || parked.idle(true))
                        .on_thread_unpark(move || unparked.idle(false))
                        .build()
                        .map_err(|e| e.to_string())?;
                    #[cfg(target_os = "macos")]
                    {
                        struct AutoreleaseFuture<F>(F);
                        impl<F: std::future::Future> std::future::Future for AutoreleaseFuture<F> {
                            type Output = F::Output;
                            fn poll(
                                self: std::pin::Pin<&mut Self>,
                                cx: &mut std::task::Context<'_>,
                            ) -> std::task::Poll<Self::Output> {
                                // SAFETY: structural pinning of the single inner future field.
                                let inner = unsafe { self.map_unchecked_mut(|s| &mut s.0) };
                                objc::rc::autoreleasepool(|| inner.poll(cx))
                            }
                        }
                        runtime.block_on(AutoreleaseFuture(endpoint.run()));
                    }
                    #[cfg(not(target_os = "macos"))]
                    runtime.block_on(endpoint.run());
                    Ok(())
                };
                // A panic in page code ends this page, not the browser: the
                // window sees `crashed` and starts the view's next thread.
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(built)) {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        let _ = boot_tx.send(Err(error));
                    }
                    Err(payload) => {
                        // Its drop may panic too; the thread must still report.
                        std::mem::forget(payload);
                        tracing::error!("The page thread panicked");
                        state_for_thread.crashed.store(true, Ordering::Release);
                    }
                }
                state_for_thread.exited.store(true, Ordering::Release);
                crate::script_net::poke_live_turn();
            })
            .map_err(|e| ContentThreadError::Spawn(e.to_string()))?;
        Ok(Started { tx: cmd_tx, wake: cmd_wake, sound, events: ev_rx, boot: boot_rx, join, state })
    }

    /// Why this page will not answer any more, if so: its thread panicked,
    /// or has been busy in one piece of work for longer than any script
    /// budget allows ([`crate::page_health::hang_limit`]).
    pub fn failure(&self) -> Option<PageFailure> {
        let state = self.state.borrow();
        if state.crashed.load(Ordering::Acquire) {
            return Some(PageFailure::Crashed);
        }
        let running = !state.exited.load(Ordering::Acquire);
        (running && state.progress.stuck_for() >= crate::page_health::hang_limit()).then_some(PageFailure::Hung)
    }

    /// Give this view a new thread with an empty page, in place of one that
    /// has failed. A thread cannot be killed: a hung one is told to stop and
    /// left behind, and ends if it ever comes back. Navigation ids go on, so
    /// what the old page had queued is stale.
    pub fn restart(&self, bounds: Bounds) -> Result<(), ContentThreadError> {
        self.shutdown();
        let started = Self::start(&self.builder, bounds, self.stack_bytes, &self.nav_seq, &self.accessibility_generation)?;
        *self.cmd.to.lock().unwrap_or_else(|e| e.into_inner()) = (started.tx, started.wake, started.sound);
        *self.events.borrow_mut() = started.events;
        *self.boot.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.boot_rx.lock().unwrap_or_else(|e| e.into_inner()) = Some(started.boot);
        *self.join.lock().unwrap_or_else(|e| e.into_inner()) = Some(started.join);
        *self.state.borrow_mut() = started.state;
        self.accessibility_generation.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    pub fn stack_bytes(&self) -> usize {
        self.stack_bytes
    }

    pub fn exited(&self) -> bool {
        self.state.borrow().exited.load(Ordering::Acquire)
    }

    /// The thread the page was constructed on, once that construction has
    /// finished. Never blocks.
    pub fn page_thread(&self) -> Option<std::thread::ThreadId> {
        self.boot()
            .and_then(|boot| boot.ok())
            .map(|boot| boot.thread)
    }

    fn boot(&self) -> Option<Result<Boot, String>> {
        let mut cached = self.boot.lock().unwrap_or_else(|e| e.into_inner());
        if cached.is_none() {
            let rx = self.boot_rx.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(rx) = rx.as_ref() {
                if let Ok(message) = rx.try_recv() {
                    *cached = Some(message);
                }
            }
        }
        cached.clone()
    }

    /// The navigation whose document the page has now; 0 before the first.
    pub fn committed_nav(&self) -> u64 {
        match self.boot() {
            Some(Ok(boot)) => boot.control.committed_nav(),
            _ => 0,
        }
    }

    /// The newest navigation that did not keep the picture of the page before it.
    pub fn cleared_nav(&self) -> u64 {
        match self.boot() {
            Some(Ok(boot)) => boot.control.cleared_nav(),
            _ => 0,
        }
    }

    fn signal_stop(&self) {
        if let Some(Ok(boot)) = self.boot() {
            boot.control.stop_all();
            boot.canceller.cancel_current();
        }
    }

    /// Allocate the next navigation id, cancel the one before it, and stop
    /// a script that is running now. The command is queued after those
    /// signals. Returns without waiting for the load.
    pub fn navigate_by(&self, url: Url, by: crate::LoadBy) -> u64 {
        let nav_id = self.nav_seq.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(Ok(boot)) = self.boot() {
            if nav_id > 1 {
                boot.canceller.cancel_nav(nav_id - 1);
            }
            boot.control.stop_all();
        }
        let _ = self.cmd.send(PageCmd::Navigate { url, nav_id, by });
        nav_id
    }

    /// [`Self::navigate_by`] the user.
    #[cfg(test)]
    pub fn navigate(&self, url: Url) -> u64 {
        self.navigate_by(url, crate::LoadBy::User)
    }

    /// Interrupt a running script and cancel the load, then queue Stop.
    /// Returns without waiting for the page to drain the command.
    pub fn stop(&self) {
        self.signal_stop();
        let (reply, _rx) = oneshot::channel();
        let _ = self.cmd.send(PageCmd::Stop { reply });
    }

    /// Signal interrupt and cancel, queue Close, and return. Does not join.
    pub fn shutdown(&self) {
        self.signal_stop();
        let _ = self.cmd.send(PageCmd::Close);
    }

    pub fn poll(&self) -> Vec<PageEvent> {
        let mut out = Vec::new();
        let events = self.events.borrow();
        while let Ok(event) = events.try_recv() {
            out.push(event);
        }
        out
    }

    pub fn eval(&self, script: &str) -> oneshot::Receiver<Result<String, String>> {
        let (reply, rx) = oneshot::channel();
        let _ = self.cmd.send(PageCmd::Eval {
            script: script.to_string(),
            reply,
        });
        rx
    }

    #[cfg(test)]
    pub(crate) fn sound(&self) -> Arc<PageSound> {
        Arc::clone(&self.cmd.to.lock().unwrap().2)
    }

    /// Mute the page with `script`: silent at once, however busy the page is.
    pub fn mute(&self, script: &str) {
        self.enqueue(PageCmd::Mute { script: script.to_string() });
    }

    /// The Inspector console's input line: cancelled, not run, if the page
    /// reaches it at or past `deadline` (T6c).
    pub fn devtools_eval(&self, script: &str, deadline: Instant) -> oneshot::Receiver<Result<String, String>> {
        let (reply, rx) = oneshot::channel();
        let _ = self.cmd.send(PageCmd::DevtoolsEval {
            script: script.to_string(),
            deadline,
            reply,
        });
        rx
    }

    /// The newest navigation id this handle allocated (by `navigate`,
    /// `load_html` or a reload). Only the window allocates ids, so right
    /// after one of those calls this is the id it used.
    pub fn last_nav_id(&self) -> u64 {
        self.nav_seq.load(Ordering::Acquire)
    }

    pub fn load_html(&self, html: &str) -> oneshot::Receiver<Result<(), String>> {
        self.load_html_doc(html, false)
    }

    /// [`Self::load_html`] for one of the app's own pages shown in this web
    /// view: see [`crate::Engine::load_internal_page_as`].
    pub fn load_internal_page(&self, html: &str) -> oneshot::Receiver<Result<(), String>> {
        self.load_html_doc(html, true)
    }

    /// Answer the internal page's read of navigation `nav_id`
    /// ([`PageEvent::InternalRead`]).
    pub fn answer_internal_read(&self, nav_id: u64, response_json: String) {
        let _ = self.cmd.send(PageCmd::AnswerInternalRead { nav_id, response_json });
    }

    fn load_html_doc(&self, html: &str, internal_page: bool) -> oneshot::Receiver<Result<(), String>> {
        let (reply, rx) = oneshot::channel();
        // Allocated here, not when the page later runs the command. A
        // navigation queued behind this one then has the newer id, and a
        // default document that lost the race does not replace it.
        let nav_id = self.nav_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let newest = self.nav_seq.load(Ordering::Acquire);
        if newest == nav_id {
            if let Some(Ok(boot)) = self.boot() {
                if nav_id > 1 {
                    boot.canceller.cancel_nav(nav_id - 1);
                }
            }
        }
        let _ = self.cmd.send(PageCmd::LoadHtml {
            html: html.to_string(),
            nav_id,
            internal_page,
            reply,
        });
        rx
    }

    pub fn resize(&self, bounds: Bounds, scale: f64) {
        let (reply, _rx) = oneshot::channel();
        let _ = self.cmd.send(PageCmd::Resize {
            bounds,
            scale,
            reply,
        });
    }

    pub fn sync_zoom(&self) {
        let _ = self.cmd.send(PageCmd::SyncZoom);
    }

    pub fn input(&self, input: PageInput) {
        let _ = self.cmd.send(PageCmd::Input(input));
    }

    /// CH3.A7: the app owns this view (see [`crate::Engine::set_app_owned`]).
    /// Queued like any command, so it applies to every document loaded
    /// after it.
    pub fn set_app_owned(&self, owned: bool) {
        let _ = self.cmd.send(PageCmd::SetAppOwned { owned });
    }

    pub fn set_host_reentry(&self, limit: usize) {
        let _ = self.cmd.send(PageCmd::SetHostReentry { limit });
    }

    pub fn install_probe(&self) -> oneshot::Receiver<Result<(), String>> {
        let (reply, rx) = oneshot::channel();
        let _ = self.cmd.send(PageCmd::InstallReentryProbe { reply });
        rx
    }

    pub fn scroll(&self, dx: f32, dy: f32) {
        let (reply, _rx) = oneshot::channel();
        self.input(PageInput::Scroll { dx, dy, reply });
    }

    /// Queue a command. Does not signal cancel and does not wait.
    pub fn enqueue(&self, cmd: PageCmd) {
        let _ = self.cmd.send(cmd);
    }

    /// CH3.A8: the page as the window's accessibility glue asks it: its
    /// accessibility generation, and its tree as it is now
    /// ([`PageCmd::AccessibilityNow`]). It outlives this borrow: the glue
    /// keeps it for the view's questions.
    pub fn accessibility_source(&self) -> PageAccessibility {
        PageAccessibility {
            cmd: self.cmd.clone(),
            generation: Arc::clone(&self.accessibility_generation),
            cached: Mutex::new(None),
        }
    }

    /// Ask a developer-tools question. Console reads are answered by the
    /// devtools thread from the view's Inspector, without the page (T6a);
    /// the rest are page commands. Before the page has booted every
    /// question is a page command, answered once it runs.
    pub fn devtools_ask(&self, query: DevtoolsQuery) -> oneshot::Receiver<DevtoolsAnswer> {
        if let (DevtoolsQuery::Console { since }, Some(Ok(boot))) = (&query, self.boot()) {
            return devtools_ask_console(boot.inspector, *since, Some(boot.devtools_counters));
        }
        if let (DevtoolsQuery::Network, Some(Ok(boot))) = (&query, self.boot()) {
            return devtools_ask_network(boot.inspector);
        }
        // An open panel is woken when the view records, not on a clock (T6b).
        if let (DevtoolsQuery::Attach(on), Some(Ok(boot))) = (&query, self.boot()) {
            devtools_watch(&boot.inspector, &boot.devtools_counters, *on);
        }
        let (reply, rx) = oneshot::channel();
        let _ = self.cmd.send(PageCmd::Devtools { query, reply });
        rx
    }

    /// The view's Inspector, once the page has booted. Read its
    /// [`Inspector::watermark`] to know whether there is anything new.
    pub fn devtools_inspector(&self) -> Option<Arc<Inspector>> {
        self.boot().and_then(|boot| boot.ok()).map(|boot| boot.inspector)
    }

    /// What devtools has cost the page so far; zero before it has booted.
    pub fn devtools_counters(&self) -> DevtoolsCount {
        self.boot()
            .and_then(|boot| boot.ok())
            .map(|boot| boot.devtools_counters.read())
            .unwrap_or_default()
    }
}

impl Drop for ContentThread {
    fn drop(&mut self) {
        self.shutdown();
        // Detach. Joining here would wait out whatever the page is doing.
        let _ = self.join.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

/// Events whose navigation is older than `accepted` are a late result.
#[cfg(test)]
pub fn reject_stale(events: Vec<PageEvent>, accepted: u64) -> Vec<PageEvent> {
    events
        .into_iter()
        .filter(|event| match event {
            PageEvent::Title { nav_id, .. }
            | PageEvent::Url { nav_id, .. }
            | PageEvent::LoadState { nav_id, .. }
            | PageEvent::NavigateRequested { nav_id, .. } => *nav_id == 0 || *nav_id >= accepted,
            PageEvent::Commit(commit) => {
                commit.nav_generation == 0 || commit.nav_generation >= accepted
            }
            _ => true,
        })
        .collect()
}

#[cfg(test)]
fn wait_recv<T>(rx: &mut oneshot::Receiver<T>, budget: Duration) -> Option<T> {
    let deadline = Instant::now() + budget;
    loop {
        match rx.try_recv() {
            Ok(value) => return Some(value),
            Err(oneshot::error::TryRecvError::Closed) => return None,
            Err(oneshot::error::TryRecvError::Empty) => {
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{reject_stale, wait_recv, *};
    use crate::{EngineBuilder, LoadState, PageCmd, PageInput};

    fn page() -> ContentThread {
        ContentThread::spawn(
            EngineBuilder::new()
                .script_budget_ms(5_000)
                .interrupt_scripts_at_budget(true),
            Bounds {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
        )
        .expect("content thread spawns")
    }

    #[test]
    fn a_too_small_stack_fails_the_spawn() {
        let error = ContentThread::spawn_with_stack(
            EngineBuilder::new(),
            Bounds {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            1,
        );
        assert!(error.is_err(), "spawn reported success for a 1-byte stack");
    }

    #[test]
    fn the_page_is_built_on_the_content_thread_and_events_stay_ordered() {
        let page = page();
        let caller = std::thread::current().id();
        let mut loaded = page.load_html("<p id=\"t\">hi</p>");
        let mut text = page.eval("document.getElementById('t').textContent");
        let load = wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply");
        assert!(load.is_ok(), "{load:?}");
        let text = wait_recv(&mut text, Duration::from_secs(10))
            .expect("eval reply")
            .expect("eval");
        assert!(text.contains("hi"), "{text}");
        let owner = page.page_thread().expect("boot");
        assert_ne!(owner, caller, "the page ran on the caller");
        let _ = page.poll();
    }

    /// CH3.A9: a command ends the page thread's idle wait; it does not lie there until the page's next
    /// timer. The wait is an hour here, so an answer says that the command ended it, however slow the
    /// machine is. Each is sent as the last is answered, when the thread goes idle.
    #[test]
    fn a_command_ends_the_threads_idle_wait() {
        crate::page_protocol::IDLE_WAIT.set(Some(Duration::from_secs(3_600)));
        let page = page();
        crate::page_protocol::IDLE_WAIT.set(None);
        let mut loaded = page.load_html("<p>x</p>");
        let loaded = wait_recv(&mut loaded, Duration::from_secs(60));
        assert!(loaded.expect("the load waited for the idle wait to end").is_ok());
        for n in 0..10 {
            let mut answer = page.eval(&format!("'answer {n}'"));
            let answer = wait_recv(&mut answer, Duration::from_secs(60));
            let answer = answer.unwrap_or_else(|| panic!("command {n} waited for the idle wait to end")).expect("eval");
            assert!(answer.contains(&format!("answer {n}")), "{answer}");
            // Past the turn after the answer: the thread waits now.
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn load_html_runs_the_documents_inline_scripts() {
        // Red on develop ff6ad36a (dev-tools lane, 2026-10-25): the app
        // loads New Tab, About and the report page (Chart.js inline) with
        // `load_html`, which reaches `Engine::load_html_as`. That set up the
        // bindings and laid out but ran no `<script>`.
        let page = page();
        let mut loaded = page.load_html(
            "<p id=\"t\">before</p><script>document.getElementById('t').textContent = 'ran';</script>",
        );
        let load = wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply");
        assert!(load.is_ok(), "{load:?}");
        let mut text = page.eval("document.getElementById('t').textContent");
        let text = wait_recv(&mut text, Duration::from_secs(10))
            .expect("eval reply")
            .expect("eval");
        assert!(text.contains("ran"), "the inline script did not run: {text}");
    }

    #[test]
    fn load_html_fires_domcontentloaded_and_load_after_its_scripts() {
        // The report page draws its charts from a `DOMContentLoaded`
        // listener, so the lifecycle events matter as much as the scripts.
        let page = page();
        let mut loaded = page.load_html(
            "<p id=\"t\"></p><script>\
             var seen = [document.readyState];\
             document.addEventListener('DOMContentLoaded', function () { seen.push('dcl:' + document.readyState); });\
             window.addEventListener('load', function () { seen.push('load:' + document.readyState); });\
             </script><script>seen.push('second');</script>",
        );
        let load = wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply");
        assert!(load.is_ok(), "{load:?}");
        let mut seen = page.eval("seen.join(',')");
        let seen = wait_recv(&mut seen, Duration::from_secs(10))
            .expect("eval reply")
            .expect("eval");
        assert!(
            seen.contains("loading,second,dcl:interactive,load:complete"),
            "scripts in order, then DOMContentLoaded, then load: {seen}"
        );
    }

    #[test]
    fn about_page_script_runs_and_sets_the_version_line() {
        // about.html (New Tab / About in RustKit content mode) exposes
        // `hiwaveAbout.setVersion`, which the shell calls with the version.
        let page = page();
        let mut loaded = page.load_html(include_str!("../../hiwave-app/src/ui/about.html"));
        let load = wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply");
        assert!(load.is_ok(), "{load:?}");
        let mut version = page.eval(
            "window.hiwaveAbout.setVersion('v9.8.7'); document.getElementById('versionBadge').textContent",
        );
        let version = wait_recv(&mut version, Duration::from_secs(10))
            .expect("eval reply")
            .expect("the about page's script defined hiwaveAbout");
        assert!(version.contains("v9.8.7"), "version line: {version}");
    }

    #[test]
    fn report_page_runs_inline_chart_js_and_its_dom_content_loaded_listener() {
        // Prometheus's #799 nit 1: the report page as the shell loads it
        // (`load_report_page`): Chart.js (200 KB) inlined in a `<script>`,
        // then the page's script, which does its work from DOMContentLoaded.
        let html = include_str!("../../hiwave-app/src/ui/report.html").replace(
            "<!-- Chart.js is injected by Rust before page load -->",
            &format!("<script>{}</script>", include_str!("../../hiwave-app/src/ui/chart.umd.min.js")),
        );
        let page = page();
        let mut loaded = page.load_html(&html);
        let load = wait_recv(&mut loaded, Duration::from_secs(20)).expect("load reply");
        assert!(load.is_ok(), "{load:?}");
        // CH3.A7: the content view is not app-owned, so the page has no
        // `window.ipc`: its DOMContentLoaded `loadReport` fails at once and
        // says so (before, it waited forever on an IPC nothing read).
        let mut seen = page.eval(
            "typeof Chart + ',' + typeof loadReport + ',' + document.getElementById('loading').style.display \
             + ',' + /Failed to load analytics data/.test(document.getElementById('error-container').textContent)",
        );
        let seen = wait_recv(&mut seen, Duration::from_secs(10))
            .expect("eval reply")
            .expect("eval");
        assert!(seen.contains("function,function,none,true"), "Chart.js, the page script, DOMContentLoaded: {seen}");
    }

    /// No call the window makes waits for the page thread: each returns while the page is held, and only
    /// this test lets the page go. (Each used to have a 50 ms limit, which a loaded machine can miss.)
    #[test]
    fn the_windows_calls_return_while_the_page_is_held() {
        let page = page();
        let mut loaded = page.load_html("<p id=\"t\">x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(60)).unwrap().is_ok());
        let (held, is_held) = mpsc::channel();
        let (let_go, release) = mpsc::channel();
        let gave_up = Arc::new(AtomicBool::new(false));
        page.enqueue(PageCmd::HoldUntil { held, release, gave_up: gave_up.clone() });
        is_held.recv_timeout(Duration::from_secs(60)).expect("the page is held");
        let waited = |call: &str| {
            assert!(!gave_up.load(std::sync::atomic::Ordering::SeqCst), "{call} waited for the page");
        };
        let _eval = page.eval("1");
        waited("eval");
        let _load = page.load_html("<p>y</p>");
        waited("load_html");
        let first = page.navigate(Url::parse("data:text/html,1").unwrap());
        let second = page.navigate(Url::parse("data:text/html,2").unwrap());
        assert!(second > first);
        waited("navigate");
        page.stop();
        waited("stop");
        page.shutdown();
        waited("shutdown");
        assert!(!page.exited(), "the page ended while it was held");
        drop(let_go);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !page.exited() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(page.exited(), "the page never ended after shutdown");
    }

    #[test]
    fn stop_during_a_script_returns_and_a_later_eval_runs() {
        let page = page();
        let mut loaded = page.load_html("<p id=\"t\">x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10))
            .unwrap()
            .is_ok());
        let mut spinning = page.eval("while (true) { document.getElementById('t'); }");
        std::thread::sleep(Duration::from_millis(30));
        page.stop();
        let stopped = wait_recv(&mut spinning, Duration::from_secs(5));
        assert!(stopped.is_some(), "the spin never unwound");
        let mut after = page.eval("1 + 1");
        let value = wait_recv(&mut after, Duration::from_secs(5))
            .expect("runtime recovered")
            .expect("eval");
        assert!(value.contains('2'), "{value}");
    }

    #[test]
    fn a_navigation_that_fails_leaves_the_page_on_screen_running() {
        // Independent R1 on #730, BLOCKER: `navigate` raises ALL so the old
        // document's script stops, and only a commit lowered it. A fetch
        // that never commits (refused here) left the page on screen dead.
        let page = page();
        let mut loaded = page.load_html("<p id=\"t\">x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let nav_id = page.navigate(Url::parse("http://127.0.0.1:1/").unwrap());
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut failed = false;
        while Instant::now() < deadline && !failed {
            failed = page.poll().into_iter().any(|e| {
                matches!(e, PageEvent::LoadState { state: LoadState::Failed { .. }, nav_id: n } if n == nav_id)
            });
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(failed, "the window never heard that navigation {nav_id} failed");
        let mut after = page.eval("document.getElementById('t').textContent + (1 + 1)");
        let value = wait_recv(&mut after, Duration::from_secs(5))
            .expect("eval reply")
            .expect("the old document's script is still stopped after the failed navigation");
        assert!(value.contains("x2"), "{value}");
    }

    fn ask_devtools(page: &ContentThread, query: crate::DevtoolsQuery) -> crate::DevtoolsAnswer {
        let (reply, mut rx) = oneshot::channel();
        page.enqueue(PageCmd::Devtools { query, reply });
        wait_recv(&mut rx, Duration::from_secs(5)).expect("the page answered the Inspector")
    }

    fn find_by_id(node: &crate::DevtoolsNode, id: &str) -> Option<usize> {
        if node.id.as_deref() == Some(id) {
            return Some(node.node_id);
        }
        node.children.iter().find_map(|child| find_by_id(child, id))
    }

    #[test]
    fn the_inspector_is_answered_on_the_content_thread() {
        // #764 re-cut: the Inspector queried the engine on the window
        // thread, which has no engine once the page runs on its own thread
        // (the shipped default). Every question goes through the protocol.
        use crate::{DevtoolsAnswer, DevtoolsQuery};
        let page = page();
        let mut loaded = page.load_html(
            "<body style='margin:0'><div id=box class='a b' style='width:100px;height:50px;padding:5px'>hi</div></body>",
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        assert_eq!(ask_devtools(&page, DevtoolsQuery::Attach(true)), DevtoolsAnswer::Done);
        let DevtoolsAnswer::Tree(Some(tree)) = ask_devtools(&page, DevtoolsQuery::DomTree { root: None, reveal: None })
        else {
            panic!("no DOM tree");
        };
        let node = find_by_id(&tree, "box").expect("the tree has #box");
        let DevtoolsAnswer::Element(Some(element)) = ask_devtools(&page, DevtoolsQuery::Element(node)) else {
            panic!("no element details");
        };
        assert_eq!(element.tag, "div");
        assert_eq!(element.classes, vec!["a".to_string(), "b".to_string()]);
        let rect = element.rect.expect("the element has a box");
        assert_eq!((rect.width, rect.height), (110.0, 60.0));
        assert_eq!(
            ask_devtools(&page, DevtoolsQuery::NodeAt { x: 20.0, y: 20.0 }),
            DevtoolsAnswer::Node(Some(node))
        );
        let _ = page.poll();
        assert_eq!(ask_devtools(&page, DevtoolsQuery::Highlight(Some(node))), DevtoolsAnswer::Done);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut outlined = false;
        while Instant::now() < deadline && !outlined {
            outlined = page.poll().into_iter().any(|e| matches!(e, PageEvent::Commit(_)));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(outlined, "the outline was never drawn into a new frame");
        let mut logged = page.eval("console.log('from the page'); 1");
        assert!(wait_recv(&mut logged, Duration::from_secs(5)).is_some());
        let DevtoolsAnswer::Console(console) = ask_devtools(&page, DevtoolsQuery::Console { since: 0 }) else {
            panic!("no console");
        };
        // The Inspector records a value's shape, not the page's text
        // (inspector.rs): the line is there, as `<string len=13>`.
        assert!(
            console.entries.iter().any(|e| e.level == "log" && e.message == "<string len=13>"),
            "{:?}",
            console.entries
        );
    }

    #[test]
    fn an_open_panel_on_an_idle_page_costs_the_page_no_devtools_commands() {
        // T6a (T6-design.md): every console read the open panel made was a
        // page command, four a second on an idle page (#785's 250 ms
        // CONSOLE_POLL). The reads now come from the view's Inspector on
        // the devtools thread, and the console still updates.
        use crate::{DevtoolsAnswer, DevtoolsQuery};
        let page = page();
        let mut loaded = page.load_html("<p id=t>idle</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        assert_eq!(ask_devtools(&page, DevtoolsQuery::Attach(true)), DevtoolsAnswer::Done);
        let before = page.devtools_counters();
        let (mut since, mut lines) = (0, Vec::new());
        let start = Instant::now();
        let mut logged_late = false;
        while start.elapsed() < Duration::from_secs(2) {
            if !logged_late && start.elapsed() >= Duration::from_secs(1) {
                logged_late = true;
                let mut done = page.eval("console.log('late'); 1");
                assert!(wait_recv(&mut done, Duration::from_secs(5)).is_some());
            }
            // The panel's clock (devtools_panel.rs, CONSOLE_POLL).
            let mut rx = page.devtools_ask(DevtoolsQuery::Console { since });
            let Some(DevtoolsAnswer::Console(console)) = wait_recv(&mut rx, Duration::from_secs(5)) else {
                panic!("the console read was not answered");
            };
            since = console.next_seq;
            lines.extend(console.entries.into_iter().map(|e| e.message));
            std::thread::sleep(Duration::from_millis(250));
        }
        let cost = page.devtools_counters();
        assert_eq!(
            cost.page_commands - before.page_commands,
            0,
            "devtools page commands in 2 s on an idle page with the panel open"
        );
        assert!(lines.iter().any(|m| m == "<string len=4>"), "the late line never reached the panel: {lines:?}");
    }

    /// The panel's console read, through the routing the window uses.
    fn read_console(page: &ContentThread, since: u64, budget: Duration) -> Option<crate::DevtoolsConsole> {
        let mut rx = page.devtools_ask(crate::DevtoolsQuery::Console { since });
        match wait_recv(&mut rx, budget) {
            Some(crate::DevtoolsAnswer::Console(console)) => Some(console),
            _ => None,
        }
    }

    #[test]
    fn a_console_read_is_answered_while_the_page_thread_is_blocked() {
        // T6b (T6-design.md): the panel stays usable when the page is hung.
        // The page thread sits in a 3 s host-side wait; the console read
        // is answered from the view's Inspector meanwhile.
        use crate::{DevtoolsAnswer, DevtoolsQuery};
        let page = page();
        let mut loaded = page.load_html("<p>x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut attached = page.devtools_ask(DevtoolsQuery::Attach(true));
        assert_eq!(wait_recv(&mut attached, Duration::from_secs(5)), Some(DevtoolsAnswer::Done));
        let mut logged = page.eval("console.log('before'); 1");
        assert!(wait_recv(&mut logged, Duration::from_secs(5)).is_some());
        page.enqueue(PageCmd::Block(3_000));
        // Queued behind the block: no answer until it ends.
        let mut behind = page.eval("1");
        std::thread::sleep(Duration::from_millis(100));
        let asked = Instant::now();
        let console = read_console(&page, 0, Duration::from_secs(1)).expect("no console answer while the page was blocked");
        assert!(asked.elapsed() < Duration::from_secs(1), "the read waited for the page");
        assert!(
            matches!(behind.try_recv(), Err(oneshot::error::TryRecvError::Empty)),
            "the page was not in its block when the read was served"
        );
        assert!(
            console.entries.iter().any(|e| e.message == "<string len=6>"),
            "the line logged before the block is missing: {:?}",
            console.entries
        );
    }

    #[test]
    fn a_devtools_eval_reached_past_its_deadline_is_cancelled_not_run_late() {
        // T6c, R1 condition 5: the page is busy (a 1.5 s host-side block)
        // when the panel's console line arrives with a 300 ms deadline. The
        // page reaches it late and must not run it; one in time still runs.
        let page = page();
        let mut loaded = page.load_html("<p>x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        page.enqueue(PageCmd::Block(1_500));
        let mut late = page.devtools_eval("window.ranLate = 1; 'ran'", Instant::now() + Duration::from_millis(300));
        let answer = wait_recv(&mut late, Duration::from_secs(5)).expect("no answer to the late eval");
        assert_eq!(answer, Err(crate::EVAL_CANCELLED.to_string()));
        let mut check = page.devtools_eval("String(window.ranLate)", Instant::now() + Duration::from_secs(5));
        let ran = wait_recv(&mut check, Duration::from_secs(5)).expect("no answer").expect("eval");
        assert!(ran.contains("undefined"), "the cancelled eval ran anyway: {ran}");
    }

    /// The window asks right after it starts a thread, before that thread has run.
    #[test]
    fn a_thread_that_has_not_run_yet_has_not_failed() {
        for _ in 0..5 {
            let page = page();
            assert_eq!(page.failure(), None, "just started");
            page.restart(Bounds::new(0, 0, 300, 200)).expect("restart");
            assert_eq!(page.failure(), None, "just restarted");
        }
    }

    #[test]
    fn a_page_that_panics_is_replaced_and_its_view_loads_again() {
        let page = page();
        let mut loaded = page.load_html("<p>x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let old_nav = page.last_nav_id();
        assert_eq!(page.failure(), None);
        page.enqueue(PageCmd::Panic);
        let deadline = Instant::now() + Duration::from_secs(5);
        while page.failure().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(page.failure(), Some(PageFailure::Crashed));
        page.restart(Bounds::new(0, 0, 300, 200)).expect("restart");
        assert_eq!(page.failure(), None);
        let mut loaded = page.load_html("<title>back</title>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        assert!(page.last_nav_id() > old_nav, "navigation ids go on: the old page's are stale");
        let mut title = page.eval("document.title + innerWidth");
        let title = wait_recv(&mut title, Duration::from_secs(5)).expect("an answer").expect("eval");
        assert!(title.contains("back300"), "{title}");
    }

    #[test]
    fn a_page_stuck_in_native_code_is_seen_and_can_be_left_behind() {
        let page = page();
        let mut loaded = page.load_html("<p>x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let stuck = || page.state.borrow().progress.stuck_for();
        std::thread::sleep(Duration::from_millis(1_000));
        assert!(stuck() < Duration::from_millis(500), "an idle page is not stuck: {:?}", stuck());
        page.enqueue(PageCmd::Block(4_000));
        std::thread::sleep(Duration::from_millis(1_500));
        assert!(stuck() >= Duration::from_millis(1_000), "{:?}", stuck());
        let asked = Instant::now();
        page.restart(Bounds::new(0, 0, 300, 200)).expect("restart");
        let _ = page.load_html("<p>new</p>");
        let mut answer = page.eval("6 * 7");
        assert!(wait_recv(&mut answer, Duration::from_secs(10)).expect("an answer").expect("eval").contains("42"));
        assert!(asked.elapsed() < Duration::from_millis(2_400), "the new page did not wait for the old one");
    }

    #[test]
    fn a_page_thread_panic_holding_the_inspector_lock_does_not_blank_the_panel() {
        // T6 R1 condition 2: the page thread panics while it holds the
        // view's Inspector lock, with the panel open. The panel still reads
        // what was recorded, and is told the page crashed.
        use crate::{DevtoolsAnswer, DevtoolsQuery};
        let page = page();
        let mut loaded = page.load_html("<p>x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut attached = page.devtools_ask(DevtoolsQuery::Attach(true));
        assert_eq!(wait_recv(&mut attached, Duration::from_secs(5)), Some(DevtoolsAnswer::Done));
        let mut logged = page.eval("console.log('before'); 1");
        assert!(wait_recv(&mut logged, Duration::from_secs(5)).is_some());
        let inspector = page.devtools_inspector().expect("booted");
        assert!(!inspector.page_crashed());
        page.enqueue(PageCmd::PanicHoldingInspector);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !inspector.page_crashed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(inspector.page_crashed(), "the page thread never panicked");
        let console = read_console(&page, 0, Duration::from_secs(2)).expect("no console answer after the crash");
        assert!(console.page_crashed, "the answer does not say the page crashed");
        assert!(
            console.entries.iter().any(|e| e.message == "<string len=6>"),
            "the panel lost what was recorded before the crash: {:?}",
            console.entries
        );
    }

    #[test]
    fn an_open_panel_is_woken_when_the_view_records_and_not_otherwise() {
        // T6b: no CONSOLE_POLL. With the panel watching, an idle page posts
        // no window wakes; a console line posts one, and the next is not
        // posted until the panel has read.
        use crate::{DevtoolsAnswer, DevtoolsQuery};
        let page = page();
        let mut loaded = page.load_html("<p>idle</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut attached = page.devtools_ask(DevtoolsQuery::Attach(true));
        assert_eq!(wait_recv(&mut attached, Duration::from_secs(5)), Some(DevtoolsAnswer::Done));
        // What the page recorded before the panel opened: read it once.
        std::thread::sleep(Duration::from_millis(200));
        let inspector = page.devtools_inspector().expect("booted");
        let since = read_console(&page, 0, Duration::from_secs(5)).expect("first read").next_seq;
        std::thread::sleep(Duration::from_millis(200));
        let idle_from = page.devtools_counters();
        std::thread::sleep(Duration::from_secs(1));
        let idle = page.devtools_counters();
        assert_eq!(idle.window_wakes - idle_from.window_wakes, 0, "window wakes in 1 s on an idle page");
        assert_eq!(idle.page_commands - idle_from.page_commands, 0);
        // Three lines, no read: one wake.
        let mut done = page.eval("console.log('a'); console.log('b'); console.log('c'); 1");
        assert!(wait_recv(&mut done, Duration::from_secs(5)).is_some());
        let deadline = Instant::now() + Duration::from_secs(2);
        while page.devtools_counters().window_wakes == idle.window_wakes && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(200));
        let woken = page.devtools_counters();
        assert_eq!(woken.window_wakes - idle.window_wakes, 1, "one wake for unread lines");
        assert!(inspector.watermark() > since);
        // The panel reads (its answer wakes the window once more), then a
        // new line wakes it again.
        let console = read_console(&page, since, Duration::from_secs(5)).expect("read");
        assert_eq!(console.entries.len(), 3, "{:?}", console.entries);
        std::thread::sleep(Duration::from_millis(200));
        let read = page.devtools_counters();
        let mut done = page.eval("console.log('d'); 1");
        assert!(wait_recv(&mut done, Duration::from_secs(5)).is_some());
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(page.devtools_counters().window_wakes - read.window_wakes, 1, "a new line after a read wakes");
        assert_eq!(page.devtools_counters().page_commands, idle.page_commands, "no console read reached the page");
    }

    #[test]
    fn a_panel_attached_while_the_page_boots_is_still_watched() {
        // #803 review (2): before `boot()` returns the window cannot reach
        // the Inspector, so it made no watch, and an idle page never woke
        // the panel. The page now watches when it handles the attach.
        use crate::DevtoolsQuery;
        let page = page();
        let before_boot = page.boot().is_none();
        let _attached = page.devtools_ask(DevtoolsQuery::Attach(true));
        assert!(before_boot, "the page booted before the attach: this test checks nothing");
        let mut loaded = page.load_html("<p>idle</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        std::thread::sleep(Duration::from_millis(300));
        let since = read_console(&page, 0, Duration::from_secs(5)).expect("first read").next_seq;
        std::thread::sleep(Duration::from_millis(200));
        let from = page.devtools_counters().window_wakes;
        let mut done = page.eval("console.log('late'); 1");
        assert!(wait_recv(&mut done, Duration::from_secs(5)).is_some());
        let deadline = Instant::now() + Duration::from_secs(3);
        while page.devtools_counters().window_wakes == from && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(page.devtools_counters().window_wakes > from, "a line after boot never woke the panel");
        let console = read_console(&page, since, Duration::from_secs(5)).expect("read");
        assert!(console.entries.iter().any(|e| e.message == "<string len=4>"), "{:?}", console.entries);
    }

    #[test]
    fn with_the_ring_off_a_closed_panel_drops_its_session() {
        // #803 review nit: with the tab ring off nothing reads a closed
        // panel's records, so they are not kept for the life of the view.
        use crate::{DevtoolsAnswer, DevtoolsQuery};
        let page = page();
        let mut loaded = page.load_html("<p>one</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut attached = page.devtools_ask(DevtoolsQuery::Attach(true));
        assert_eq!(wait_recv(&mut attached, Duration::from_secs(5)), Some(DevtoolsAnswer::Done));
        let mut logged = page.eval("console.log('one'); 1");
        assert!(wait_recv(&mut logged, Duration::from_secs(5)).is_some());
        let inspector = page.devtools_inspector().expect("booted");
        assert!(!inspector.snapshot_since(0).records.is_empty());
        let mut detached = page.devtools_ask(DevtoolsQuery::Attach(false));
        assert_eq!(wait_recv(&mut detached, Duration::from_secs(5)), Some(DevtoolsAnswer::Done));
        assert!(inspector.snapshot_since(0).records.is_empty(), "the closed panel's records were kept");
    }

    /// A page with the tab ring on (`HIWAVE_DEVTOOLS_RING=1`).
    fn page_with_ring() -> ContentThread {
        let mut config = EngineBuilder::new()
            .script_budget_ms(5_000)
            .interrupt_scripts_at_budget(true)
            .config()
            .clone();
        config.inspector.buffer = true;
        ContentThread::spawn(
            EngineBuilder::new().with_config(config),
            Bounds {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
        )
        .expect("content thread spawns")
    }

    #[test]
    fn the_panel_reopens_with_history_marked_by_document() {
        // T6b: with the tab ring on, closing the panel does not forget, and
        // records carry their document, so a panel opened after a navigation
        // shows both pages' lines and can tell them apart.
        use crate::{DevtoolsAnswer, DevtoolsQuery};
        let page = page_with_ring();
        let mut attached = page.devtools_ask(DevtoolsQuery::Attach(true));
        let _ = wait_recv(&mut attached, Duration::from_secs(5));
        let mut loaded = page.load_html("<p>one</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut logged = page.eval("console.log('one'); 1");
        assert!(wait_recv(&mut logged, Duration::from_secs(5)).is_some());
        let mut detached = page.devtools_ask(DevtoolsQuery::Attach(false));
        assert_eq!(wait_recv(&mut detached, Duration::from_secs(5)), Some(DevtoolsAnswer::Done));
        let mut loaded = page.load_html("<p>two</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut logged = page.eval("console.log('second'); 1");
        assert!(wait_recv(&mut logged, Duration::from_secs(5)).is_some());
        let mut attached = page.devtools_ask(DevtoolsQuery::Attach(true));
        assert_eq!(wait_recv(&mut attached, Duration::from_secs(5)), Some(DevtoolsAnswer::Done));
        let console = read_console(&page, 0, Duration::from_secs(5)).expect("read");
        let doc_of = |len: usize| {
            let shape = format!("<string len={len}>");
            console.entries.iter().find(|e| e.message == shape).map(|e| e.doc)
        };
        let (first, second) = (doc_of(3), doc_of(6));
        assert!(first.is_some(), "the first page's line was forgotten: {:?}", console.entries);
        assert!(second.is_some(), "the second page's line is missing: {:?}", console.entries);
        assert!(second > first, "documents not told apart: {first:?} vs {second:?}");
    }

    /// Events until `nav_id` fails or `budget` runs out.
    fn events_until_failed(page: &ContentThread, nav_id: u64, budget: Duration) -> Vec<PageEvent> {
        let deadline = Instant::now() + budget;
        let mut events = Vec::new();
        while Instant::now() < deadline {
            events.extend(page.poll());
            let failed = events.iter().any(|e| {
                matches!(e, PageEvent::LoadState { state: LoadState::Failed { .. }, nav_id: n } if *n == nav_id)
            });
            if failed {
                std::thread::sleep(Duration::from_millis(100));
                events.extend(page.poll());
                return events;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        events
    }

    fn wait_complete(page: &ContentThread, nav_id: u64) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let done = page.poll().into_iter().any(|e| {
                matches!(e, PageEvent::LoadState { state: LoadState::Complete, nav_id: n } if n == nav_id)
            });
            if done {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("navigation {nav_id} never completed");
    }

    #[test]
    fn a_failed_navigation_puts_the_shown_documents_url_back() {
        // #730 follow-up (c): the address bar showed the URL that failed
        // over the document still on screen.
        let page = page();
        let shown = "data:text/html,<p id=t>shown</p>";
        let first = page.navigate(Url::parse(shown).unwrap());
        wait_complete(&page, first);
        let nav_id = page.navigate(Url::parse("http://127.0.0.1:1/").unwrap());
        let events = events_until_failed(&page, nav_id, Duration::from_secs(20));
        let last_url = events.iter().rev().find_map(|e| match e {
            PageEvent::Url { url, nav_id: n } if *n == nav_id => Some(url.to_string()),
            _ => None,
        });
        let shown_url = Url::parse(shown).unwrap().to_string();
        assert_eq!(
            last_url.as_deref(),
            Some(shown_url.as_str()),
            "the window was left showing the failed URL: {events:?}"
        );
    }

    /// A page at `/` whose timer makes a synchronous request to `/wait`, a page
    /// at `/next`, and the times `/wait` was asked and its connection closed.
    /// `/wait` answers after `wait_ms`, or never when the client goes first.
    fn serve_waiting_page(wait_ms: u64) -> (String, std::sync::Arc<Mutex<Vec<&'static str>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&log);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let seen = std::sync::Arc::clone(&seen);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let path = String::from_utf8_lossy(&buf[..n]).split_whitespace().nth(1).unwrap_or("").to_string();
                    let body = match path.as_str() {
                        "/wait" => {
                            seen.lock().unwrap().push("asked");
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(wait_ms)));
                            if matches!(stream.read(&mut buf), Ok(0)) {
                                seen.lock().unwrap().push("closed");
                                return;
                            }
                            "answer"
                        }
                        "/next" => "<title>next</title>",
                        _ => "<title>first</title><script>window.said='none';setTimeout(function(){\
                              var x=new XMLHttpRequest();x.open('GET','/wait',false);\
                              try{x.send();window.said=x.responseText;}catch(e){window.said='caught';}},50);</script>",
                    };
                    let _ = stream.write_all(
                        format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes(),
                    );
                });
            }
        });
        (base, log)
    }

    fn wait_logged(log: &Mutex<Vec<&'static str>>, what: &str, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if log.lock().unwrap().contains(&what) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_navigation_does_not_wait_for_the_pages_synchronous_request() {
        let (base, log) = serve_waiting_page(25_000);
        let page = page();
        // The load runs the page's timer, so the request holds the load too.
        page.navigate(Url::parse(&format!("{base}/")).unwrap());
        assert!(wait_logged(&log, "asked", Duration::from_secs(10)), "the page never asked");
        let asked = Instant::now();
        let next = page.navigate(Url::parse(&format!("{base}/next")).unwrap());
        wait_complete(&page, next);
        assert!(asked.elapsed() < Duration::from_secs(5), "the next page took {:?}", asked.elapsed());
        assert!(wait_logged(&log, "closed", Duration::from_secs(5)), "the request was left running");
    }

    #[test]
    fn stop_ends_a_synchronous_request_and_the_script_that_made_it() {
        let (base, log) = serve_waiting_page(25_000);
        let page = page();
        // The load runs the page's timer, so the request holds the load too.
        page.navigate(Url::parse(&format!("{base}/")).unwrap());
        assert!(wait_logged(&log, "asked", Duration::from_secs(10)), "the page never asked");
        page.stop();
        let mut said = page.eval("window.said");
        let said = wait_recv(&mut said, Duration::from_secs(5)).expect("the page answers after Stop").expect("eval");
        assert!(said.contains("none"), "the script went on: {said}");
        assert!(wait_logged(&log, "closed", Duration::from_secs(5)), "the request was left running");
    }

    /// The wait is not the script's time: an answer that takes longer than the
    /// budget still arrives.
    #[test]
    fn a_synchronous_request_slower_than_the_script_budget_is_answered() {
        let (base, log) = serve_waiting_page(1_500);
        let bounds = Bounds { x: 0, y: 0, width: 800, height: 600 };
        let builder = EngineBuilder::new().script_budget_ms(300).live_script_stop_ms(300).interrupt_scripts_at_budget(true);
        let page = ContentThread::spawn(builder, bounds).expect("content thread");
        let first = page.navigate(Url::parse(&format!("{base}/")).unwrap());
        wait_complete(&page, first);
        assert!(wait_logged(&log, "asked", Duration::from_secs(10)), "the page never asked");
        let mut said = page.eval("window.said");
        let said = wait_recv(&mut said, Duration::from_secs(10)).expect("answer").expect("eval");
        assert!(said.contains("answer"), "{said}");
    }

    #[test]
    fn a_failed_navigation_names_no_url_but_the_shown_documents() {
        let page = page();
        let shown = Url::parse("data:text/html,<p id=t>shown</p>").unwrap();
        let first = page.navigate(shown.clone());
        wait_complete(&page, first);
        let port = serve_empty("HTTP/1.1 500 Internal Server Error");
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let events = events_until_failed(&page, nav_id, Duration::from_secs(20));
        let named: Vec<&Url> = events
            .iter()
            .filter_map(|e| match e {
                PageEvent::Url { url, nav_id: n } if *n == nav_id => Some(url),
                _ => None,
            })
            .collect();
        assert!(!named.is_empty() && named.iter().all(|url| **url == shown), "{named:?}");
        assert_eq!(failed_count(&events), 1, "{events:?}");
    }

    /// A local server answering every request with `head` and an empty body.
    fn serve_empty(head: &'static str) -> u16 {
        use std::io::{Read, Write};
        let listener = crate::test_server::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(8) {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    format!("{head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes(),
                );
            }
        });
        port
    }

    fn events_for(page: &ContentThread, nav_id: u64, budget: Duration) -> Vec<PageEvent> {
        let deadline = Instant::now() + budget;
        let mut events = Vec::new();
        while Instant::now() < deadline {
            events.extend(page.poll().into_iter().filter(|e| match e {
                PageEvent::LoadState { nav_id: n, .. } | PageEvent::Url { nav_id: n, .. } => *n == nav_id,
                _ => false,
            }));
            std::thread::sleep(Duration::from_millis(20));
        }
        events
    }

    fn failed_count(events: &[PageEvent]) -> usize {
        events
            .iter()
            .filter(|e| matches!(e, PageEvent::LoadState { state: LoadState::Failed { .. }, .. }))
            .count()
    }

    #[test]
    fn a_204_navigation_leaves_the_page_as_it_is_and_reports_no_failure() {
        // #730 follow-up (e), Prometheus R1 NIT: an Ok load that commits
        // nothing was reported Failed. HTML aborts a 204/205 navigation; the
        // document on screen stays, running, and the load just ends.
        let port = serve_empty("HTTP/1.1 204 No Content");
        let page = page();
        let shown = "data:text/html,<p id=t>shown</p>";
        let first = page.navigate(Url::parse(shown).unwrap());
        wait_complete(&page, first);
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/ping")).unwrap());
        let events = events_for(&page, nav_id, Duration::from_secs(3));
        assert_eq!(failed_count(&events), 0, "a 204 was reported as a failure: {events:?}");
        assert!(
            events.iter().any(|e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, .. })),
            "the window was never told the 204 navigation ended: {events:?}"
        );
        let mut text = page.eval("document.getElementById('t') ? document.getElementById('t').textContent : 'replaced'");
        let text = wait_recv(&mut text, Duration::from_secs(5)).expect("eval reply").expect("eval");
        assert!(text.contains("shown"), "the 204 replaced the document on screen: {text}");
    }

    #[test]
    fn a_205_navigation_leaves_the_page_as_it_is_and_reports_no_failure() {
        // #730 follow-up (e) / #780: HTML aborts 204 *and* 205 the same way.
        // Only 204 was pinned; a wrong status match would wipe the shown
        // document or report Failed on Reset Content.
        let port = serve_empty("HTTP/1.1 205 Reset Content");
        let page = page();
        let shown = "data:text/html,<p id=t>shown</p>";
        let first = page.navigate(Url::parse(shown).unwrap());
        wait_complete(&page, first);
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/ping")).unwrap());
        let events = events_for(&page, nav_id, Duration::from_secs(3));
        assert_eq!(failed_count(&events), 0, "a 205 was reported as a failure: {events:?}");
        assert!(
            events.iter().any(|e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, .. })),
            "the window was never told the 205 navigation ended: {events:?}"
        );
        let mut text = page.eval("document.getElementById('t') ? document.getElementById('t').textContent : 'replaced'");
        let text = wait_recv(&mut text, Duration::from_secs(5)).expect("eval reply").expect("eval");
        assert!(text.contains("shown"), "the 205 replaced the document on screen: {text}");
    }

    /// Content-thread Stop cancels the in-flight load first (`signal_stop`),
    /// so the page reports `Failed { "cancelled" }` — not `"stopped"` (that
    /// string is for `Engine::stop` on a yielded load_tail). The shown
    /// document must stay and the held navigation must not Complete.
    #[test]
    fn stop_during_a_held_navigation_fails_as_cancelled_and_keeps_the_shown_page() {
        let (port, release, seen) = serve(|path, release_flag| {
            if path == "/slow" {
                let start = Instant::now();
                while !release_flag.load(Ordering::Acquire)
                    && start.elapsed() < Duration::from_secs(8)
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return (200, "text/html", b"<p id=t>slow</p>".to_vec());
            }
            (200, "text/html", b"<p id=t>shown</p>".to_vec())
        });
        let page = page();
        let first = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        wait_complete(&page, first);

        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/slow")).unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if seen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|p| p == "/slow")
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            seen.lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|p| p == "/slow"),
            "the held navigation never reached the server"
        );

        page.stop();
        release.store(true, Ordering::Release);

        let events = events_for(&page, nav_id, Duration::from_secs(3));
        assert_eq!(failed_count(&events), 1, "{events:?}");
        assert!(
            events.iter().any(|e| matches!(
                e,
                PageEvent::LoadState {
                    state: LoadState::Failed { error },
                    ..
                } if error == "cancelled"
            )),
            "content-thread Stop must fail the held load as cancelled: {events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, .. })),
            "the held navigation must not complete after Stop: {events:?}"
        );
        let mut text = page.eval(
            "document.getElementById('t') ? document.getElementById('t').textContent : 'gone'",
        );
        let text = wait_recv(&mut text, Duration::from_secs(5))
            .expect("eval reply")
            .expect("eval");
        assert!(
            text.contains("shown"),
            "Stop must leave the previous document on screen: {text}"
        );
    }

    #[test]
    fn stop_a_new_navigation_and_close_each_end_the_document_request() {
        type End = fn(&ContentThread);
        let ends: [(&str, End); 3] = [
            ("stop", |page| page.stop()),
            ("navigate", |page| drop(page.navigate(Url::parse("data:text/html,next").unwrap()))),
            ("close", |page| page.shutdown()),
        ];
        for (name, end) in ends {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let (tell, told) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                // Never answers: first the request, then the end of the connection.
                while std::io::Read::read(&mut socket, &mut [0u8; 4096]).is_ok_and(|n| n > 0) {
                    let _ = tell.send("asked");
                }
                let _ = tell.send("closed");
            });
            let page = page();
            page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
            assert_eq!(told.recv_timeout(Duration::from_secs(10)), Ok("asked"), "{name}");
            end(&page);
            let mut last = told.recv_timeout(Duration::from_secs(5));
            while last == Ok("asked") {
                last = told.recv_timeout(Duration::from_secs(5));
            }
            assert_eq!(last, Ok("closed"), "{name}: the request goes on");
        }
    }

    /// The time is simulated: the page's record is made older than the hang limit, again and again while it waits.
    #[test]
    fn a_page_that_waits_past_the_hang_limit_for_a_document_is_not_hung_and_stops() {
        let past = crate::page_health::hang_limit() + Duration::from_secs(10);
        let (port, release, seen) = serve(|path, release| {
            let until = Instant::now() + Duration::from_secs(20);
            while path == "/slow" && !release.load(Ordering::Acquire) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            (200, "text/html", b"<p id=t>shown</p>".to_vec())
        });
        let page = page();
        let first = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        wait_complete(&page, first);
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/slow")).unwrap());
        let end = Instant::now() + Duration::from_secs(5);
        while !seen.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == "/slow") {
            assert!(Instant::now() < end, "the document was never asked for");
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..20 {
            page.state.borrow().progress.age(past);
            // The page notes that it moves each time it looks for the answer.
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(page.failure(), None);
        }
        page.state.borrow().progress.age(past);
        page.stop();
        let events = events_for(&page, nav_id, Duration::from_secs(3));
        assert_eq!(failed_count(&events), 1, "{events:?}");
        let mut text = page.eval("document.getElementById('t').textContent");
        assert!(wait_recv(&mut text, Duration::from_secs(5)).expect("an answer").expect("eval").contains("shown"));

        // The same record does mean hung for a page that is busy.
        page.enqueue(PageCmd::Block(2_000));
        std::thread::sleep(Duration::from_millis(500));
        page.state.borrow().progress.age(past);
        assert_eq!(page.failure(), Some(PageFailure::Hung));
        release.store(true, Ordering::Release);
    }

    #[test]
    fn a_failed_navigation_is_reported_failed_once() {
        // #730 follow-up (e): an empty error response failed in the engine
        // (one Failed) and again in end_uncommitted_nav (a second).
        let port = serve_empty("HTTP/1.1 500 Internal Server Error");
        let page = page();
        let first = page.navigate(Url::parse("data:text/html,<p>shown</p>").unwrap());
        wait_complete(&page, first);
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let events = events_for(&page, nav_id, Duration::from_secs(3));
        assert_eq!(failed_count(&events), 1, "{events:?}");
    }

    /// The newest `Focused` report among the events seen within `budget`.
    fn last_focused(page: &ContentThread, budget: Duration) -> Option<bool> {
        let deadline = Instant::now() + budget;
        let mut last = None;
        while Instant::now() < deadline {
            for event in page.poll() {
                if let PageEvent::Focused(focused) = event {
                    last = Some(focused);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        last
    }

    #[test]
    fn the_window_hears_focus_a_script_moved_and_a_new_document_has_none() {
        // #730 delta R1 NIT: the window answers "is a field focused" from
        // the page's last Focused report. A script's `focus()` sent none, so
        // the first key after it went to the window, and a new document
        // kept the old document's answer.
        let page = page();
        let mut loaded = page.load_html("<input id=\"i\"><p>x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let _ = page.poll();
        let mut focused = page.eval("document.getElementById('i').focus(); 1");
        assert!(wait_recv(&mut focused, Duration::from_secs(5)).is_some());
        assert_eq!(
            last_focused(&page, Duration::from_millis(300)),
            Some(true),
            "a script focused the field and the window was not told"
        );
        let mut timer = page.eval("document.getElementById('i').blur(); setTimeout(function () { document.getElementById('i').focus(); }, 20); 1");
        assert!(wait_recv(&mut timer, Duration::from_secs(5)).is_some());
        assert_eq!(
            last_focused(&page, Duration::from_millis(500)),
            Some(true),
            "a timer focused the field and the window was not told"
        );
        let mut next = page.load_html("<p>next</p>");
        assert!(wait_recv(&mut next, Duration::from_secs(10)).unwrap().is_ok());
        assert_eq!(
            last_focused(&page, Duration::from_millis(300)),
            Some(false),
            "the new document has no focused field and the window was not told"
        );
    }

    /// The newest `TextFocused` report among the events seen within `budget`.
    fn last_text_focused(page: &ContentThread, budget: Duration) -> Option<bool> {
        let deadline = Instant::now() + budget;
        let mut last = None;
        while Instant::now() < deadline {
            for event in page.poll() {
                if let PageEvent::TextFocused(text) = event {
                    last = Some(text);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        last
    }

    #[test]
    fn the_window_hears_whether_the_focused_element_is_a_text_field() {
        // CH2.E1 R1: the window sends Cmd+A/C/V/X/Z and Cmd+arrows to the
        // page only for a focused text field, not a focused <select>.
        let page = page();
        let mut loaded = page.load_html("<input id=\"i\"><select id=\"s\"><option>a</option></select>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let _ = page.poll();
        let mut focused = page.eval("document.getElementById('i').focus(); 1");
        assert!(wait_recv(&mut focused, Duration::from_secs(5)).is_some());
        assert_eq!(last_text_focused(&page, Duration::from_millis(300)), Some(true), "input");
        let mut select = page.eval("document.getElementById('s').focus(); 1");
        assert!(wait_recv(&mut select, Duration::from_secs(5)).is_some());
        assert_eq!(last_text_focused(&page, Duration::from_millis(300)), Some(false), "select");
    }

    /// The `Ipc` payloads seen within `budget`.
    fn ipc_payloads(page: &ContentThread, budget: Duration) -> Vec<String> {
        let deadline = Instant::now() + budget;
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            for event in page.poll() {
                if let PageEvent::Ipc { payload, .. } = event {
                    seen.push(payload);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    /// CH3.A7: a web page on the content thread has no app bridge
    /// (Chromium 143: both `undefined`), and nothing it does reaches the
    /// window as IPC.
    #[test]
    fn a_web_page_on_the_content_thread_has_no_app_bridge() {
        let page = page();
        let mut loaded = page.load_html("<p>web</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let _ = page.poll();
        let mut probe = page.eval(
            "[typeof window.ipc, typeof window.hiwaveChrome, typeof __rk_ipc_post].join(',')",
        );
        let got = wait_recv(&mut probe, Duration::from_secs(5)).expect("eval answered");
        // The answer is the value's Debug form (`String("...")`).
        assert!(
            got.as_deref().is_ok_and(|v| v.contains("\"undefined,undefined,undefined\"")),
            "{got:?}"
        );
        let mut posted = page.eval(
            "try { window.ipc.postMessage('{\"cmd\":\"navigate\"}'); } catch (e) {} 1",
        );
        assert!(wait_recv(&mut posted, Duration::from_secs(5)).is_some());
        assert!(ipc_payloads(&page, Duration::from_millis(300)).is_empty());
    }

    #[test]
    fn the_window_is_sent_what_the_page_posts_on_window_ipc() {
        // CH2.E9: `window.ipc.postMessage` filled a queue only a poll of
        // the engine could read, and nothing polled it: the chrome's
        // messages from a RustKit view went nowhere. The chrome is an
        // app-owned view (CH3.A7): web content has no `window.ipc`.
        let page = page();
        page.set_app_owned(true);
        let mut loaded = page.load_html("<p>chrome</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let _ = page.poll();
        let mut posted = page.eval(r#"window.ipc.postMessage('{"cmd":"navigate","url":"https://example.com/"}'); 1"#);
        assert!(wait_recv(&mut posted, Duration::from_secs(5)).is_some());
        assert_eq!(
            ipc_payloads(&page, Duration::from_millis(300)),
            vec![r#"{"cmd":"navigate","url":"https://example.com/"}"#.to_string()],
            "a message from a script was not sent to the window"
        );
        let mut timer = page.eval("setTimeout(function () { window.ipc.postMessage('later'); }, 20); 1");
        assert!(wait_recv(&mut timer, Duration::from_secs(5)).is_some());
        assert_eq!(
            ipc_payloads(&page, Duration::from_millis(500)),
            vec!["later".to_string()],
            "a message from a timer was not sent to the window"
        );
    }

    #[test]
    fn a_superseded_navigation_drops_the_late_result() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if let Ok((sock, _)) = listener.accept() {
                let _ = release_rx.recv_timeout(Duration::from_secs(5));
                drop(sock);
            }
        });
        let page = page();
        let first = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        std::thread::sleep(Duration::from_millis(50));
        let second = page.navigate(Url::parse("data:text/html,<title>second</title>").unwrap());
        assert!(second > first);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut saw_second = false;
        let mut events = Vec::new();
        while Instant::now() < deadline && !saw_second {
            events.extend(page.poll());
            saw_second = reject_stale(events.clone(), second).iter().any(
                |event| matches!(event, PageEvent::Title { text, .. } if text.contains("second")),
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = release_tx.send(());
        assert!(
            saw_second,
            "the second document never committed: {events:?}"
        );
        let kept = reject_stale(events, second);
        assert!(
            kept.iter().all(|event| match event {
                PageEvent::LoadState {
                    state: LoadState::Complete,
                    nav_id,
                } => *nav_id == second,
                PageEvent::Title { text, .. } => text.contains("second"),
                _ => true,
            }),
            "a stale result survived: {kept:?}"
        );
    }

    #[test]
    fn timers_run_while_the_page_is_idle() {
        let page = page();
        let mut loaded = page.load_html("<p id=\"t\"></p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10))
            .unwrap()
            .is_ok());
        let mut arm = page.eval("setTimeout(function () { document.getElementById('t').textContent = 'tick'; }, 20); 'armed'");
        assert!(wait_recv(&mut arm, Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .contains("armed"));
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut text = String::new();
        while Instant::now() < deadline {
            let mut probe = page.eval("document.getElementById('t').textContent");
            if let Some(Ok(value)) = wait_recv(&mut probe, Duration::from_millis(200)) {
                text = value;
                if text.contains("tick") {
                    break;
                }
            }
        }
        assert!(
            text.contains("tick"),
            "the idle loop did not run the timer: {text}"
        );
    }

    #[test]
    fn shutdown_does_not_wait_for_a_spinning_script() {
        let page = page();
        let mut loaded = page.load_html("<p id=\"t\">x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10))
            .unwrap()
            .is_ok());
        let _spinning = page.eval("while (true) { document.getElementById('t'); }");
        std::thread::sleep(Duration::from_millis(30));
        page.shutdown();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !page.exited() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(page.exited(), "the page ignored the interrupt");
    }

    // A dialog blocks the page thread until the window answers it. This
    // checks ordering without a timing threshold or a busy loop in JS.
    #[test]
    fn window_receives_scroll_before_scroll_and_passive_wheel_script() {
        for listener in ["scroll", "wheel"] {
            let page = page();
            let mut loaded = page.load_html(&format!(
                "<body style='margin:0;height:4000px'><script>
                 addEventListener('{listener}', function () {{
                     confirm('paused');
                     document.body.style.background = 'red';
                 }}, {{passive:true,once:true}});
                 </script></body>"
            ));
            assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
            page.input(PageInput::ScrollAt {
                window: None, x: 40.0, y: 40.0, dx: 0.0, dy: -100.0, gesture: true, began: true,
            });
            let mut first = None;
            let mut answered = false;
            let deadline = Instant::now() + Duration::from_secs(5);
            'events: loop {
                for event in page.poll() {
                    match event {
                        PageEvent::Commit(frame) if frame.scroll_offset.1 == 100.0 => {
                            if let Some(generation) = first {
                                assert!(answered && frame.generation > generation,
                                    "{listener}: repeated the initial scroll commit");
                                break 'events;
                            }
                            first = Some(frame.generation);
                        }
                        PageEvent::Dialog { reply, .. } => {
                            reply.answer(crate::DialogAnswer::Accept);
                            assert!(first.is_some(), "{listener} held up the scroll frame");
                            answered = true;
                        }
                        _ => {}
                    }
                }
                assert!(Instant::now() < deadline, "{listener}: first={first:?}, answered={answered}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    fn window_page(body: &str) -> (ContentThread, crate::FrameCommit) {
        let page = page();
        let mut loaded = page.load_html(&format!(
            "<!doctype html><body style='margin:0;height:4000px'>{body}</body>"
        ));
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let frame = next_scroll_frame(&page, 0.0);
        (page, frame)
    }

    fn next_scroll_frame(page: &ContentThread, y: f32) -> crate::FrameCommit {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            for event in page.poll() {
                if let PageEvent::Commit(frame) = event {
                    if frame.scroll_offset.1 == y && frame.max_scroll_offset.1 > 0.0 {
                        return frame;
                    }
                }
            }
            assert!(Instant::now() < deadline, "no frame at {y}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn send_step(page: &ContentThread, window: crate::WheelStep, dy: f32, began: bool) {
        page.input(PageInput::ScrollAt {
            window: Some(window), x: 10.0, y: 10.0, dx: 0.0, dy, gesture: true, began,
        });
    }

    #[test]
    fn window_scroll_moves_during_a_page_stall_and_hit_tests_in_order() {
        let (page, mut frame) = window_page(
            "<div style='height:200px'></div><a href='https://example.org/target' style='display:block;height:50px'>link</a>
            <script>var wheelSum=0, scrolled=0;
            addEventListener('wheel',e=>wheelSum+=e.deltaY,{passive:true});
            addEventListener('scroll',()=>scrolled=scrollY);</script>"
        );
        let mut window = crate::WindowScroll::default();
        let mut blocked = page.eval("confirm('hold')");
        let deadline = Instant::now() + Duration::from_secs(5);
        let reply = 'wait: loop {
            for event in page.poll() {
                if let PageEvent::Dialog { reply, .. } = event {
                    break 'wait reply;
                }
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        };
        let list = frame.list.clone().unwrap();
        for i in 0..4 {
            let step = window.step(&mut frame, (10.0, 10.0), (0.0, -50.0), i == 0, None);
            assert!(step.moved());
            send_step(&page, step, -50.0, i == 0);
        }
        assert_eq!(frame.scroll_offset.1, 200.0);
        assert!(std::sync::Arc::ptr_eq(&list, frame.list.as_ref().unwrap()));
        let (answer, mut link) = tokio::sync::oneshot::channel();
        page.input(PageInput::LinkAt { x: 10.0, y: 10.0, reply: answer });
        let last = window.step(&mut frame, (10.0, 10.0), (0.0, -75.0), false, None);
        send_step(&page, last, -75.0, false);
        assert_eq!(frame.scroll_offset.1, 275.0);
        reply.answer(crate::DialogAnswer::Accept);
        wait_recv(&mut blocked, Duration::from_secs(5)).unwrap().unwrap();
        let hit = wait_recv(&mut link, Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(hit, "https://example.org/target");
        let mut caught = next_scroll_frame(&page, 275.0);
        window.reconcile(&mut caught);
        assert_eq!(caught.scroll_offset.1, 275.0);
        let mut probe = page.eval("[scrollY, wheelSum, scrolled].join(',')");
        let seen = wait_recv(&mut probe, Duration::from_secs(5)).unwrap().unwrap();
        assert!(seen.contains("275,275,275"), "{seen}");
    }

    #[test]
    fn window_scroll_respects_live_blocking_listeners_and_inner_regions() {
        let (page, mut frame) = window_page(
            "<div style='width:100px;height:80px;overflow:auto'><div style='height:400px'></div></div>"
        );
        let mut window = crate::WindowScroll::default();
        assert!(!window.step(&mut frame, (10.0, 10.0), (0.0, -20.0), true, None).moved());
        let mut outside = frame.clone();
        assert!(window.step(&mut outside, (300.0, 100.0), (0.0, -20.0), true, None).moved());
        let mut add = page.eval("addEventListener('wheel', e=>e.preventDefault(), {passive:false})");
        wait_recv(&mut add, Duration::from_secs(5)).unwrap().unwrap();
        let mut window = crate::WindowScroll::default();
        let step = window.step(&mut frame, (300.0, 100.0), (0.0, -20.0), true, None);
        assert!(!step.moved());
        send_step(&page, step, -20.0, true);
        let mut probe = page.eval("String(scrollY)");
        assert_eq!(wait_recv(&mut probe, Duration::from_secs(5)).unwrap().unwrap(), "String(\"0\")");
    }

    #[test]
    fn window_scroll_adopts_a_page_routed_start_and_ignores_older_offsets() {
        let (page, mut frame) = window_page(
            "<script>addEventListener('wheel',()=>{}, {passive:false})</script>"
        );
        let mut window = crate::WindowScroll::default();
        let start = window.step(&mut frame, (10.0, 10.0), (0.0, -20.0), true, None);
        assert!(!start.moved());
        send_step(&page, start, -20.0, true);
        let mut first = next_scroll_frame(&page, 20.0);
        window.reconcile(&mut first);
        let mut stale = first.clone();
        let next = window.step(&mut first, (10.0, 10.0), (0.0, -50.0), false, None);
        assert!(next.moved());
        window.reconcile(&mut stale);
        assert_eq!(stale.scroll_offset.1, 70.0);
        let mut newer_doc = stale.clone();
        newer_doc.nav_generation += 1;
        newer_doc.scroll_offset.1 = 0.0;
        window.reconcile(&mut newer_doc);
        assert_eq!(newer_doc.scroll_offset.1, 0.0);
    }

    /// Marks 16 ms apart, whatever this machine takes between them: a real gap over
    /// `WHEEL_GESTURE_HOLD` would end the gesture.
    fn wheel_clock() -> impl FnMut() -> Option<crate::InputMark> {
        let origin = Instant::now();
        let mut seq = 0;
        move || {
            seq += 1;
            let at = origin + Duration::from_millis(16 * seq);
            Some(crate::InputMark { at, seq, kind: crate::InputClass::Wheel })
        }
    }

    /// A page whose handlers take as long as the steps are apart (github.com) always has a newer
    /// step to answer. The window takes the gesture over once the page has let one step of it
    /// scroll, from where the steps still queued will leave the page.
    #[test]
    fn the_window_takes_over_from_a_page_that_is_steps_behind() {
        let (page, mut frame) = window_page(
            "<script>var heard=0; addEventListener('wheel',e=>heard+=e.deltaY,{passive:false})</script>"
        );
        let mut window = crate::WindowScroll::default();
        let mut at = wheel_clock();
        let first = window.step(&mut frame, (10.0, 10.0), (0.0, -20.0), true, at());
        let second = window.step(&mut frame, (10.0, 10.0), (0.0, -30.0), false, at());
        let third = window.step(&mut frame, (10.0, 10.0), (0.0, -40.0), false, at());
        assert!(!first.moved() && !second.moved() && !third.moved(), "nothing answered yet");
        send_step(&page, first, -20.0, true);
        let mut answered = next_scroll_frame(&page, 20.0);
        window.reconcile(&mut answered);
        // The second and third are still on their way to the page.
        let fourth = window.step(&mut answered, (10.0, 10.0), (0.0, -50.0), false, at());
        assert!(fourth.moved(), "the page let the gesture scroll");
        assert_eq!(answered.scroll_offset.1, 140.0);
        send_step(&page, second, -30.0, false);
        let mut late = next_scroll_frame(&page, 50.0);
        window.reconcile(&mut late);
        assert_eq!(late.scroll_offset.1, 140.0, "an older answer does not pull the window back");
        send_step(&page, third, -40.0, false);
        send_step(&page, fourth, -50.0, false);
        next_scroll_frame(&page, 140.0);
        let mut probe = page.eval("[scrollY, heard].join(',')");
        let seen = wait_recv(&mut probe, Duration::from_secs(5)).unwrap().unwrap();
        assert!(seen.contains("140,140"), "{seen}");
    }

    /// A swipe goes on past the end of the page and the page grows under it, as a feed that loads
    /// more does: the next step moves by its own delta, not by all that was swiped at the end.
    #[test]
    fn steps_past_the_end_are_not_made_up_for_when_the_page_grows() {
        let (page, mut frame) = window_page("");
        let mut window = crate::WindowScroll::default();
        let mut at = wheel_clock();
        let end = frame.max_scroll_offset.1;
        let first = window.step(&mut frame, (10.0, 10.0), (0.0, -end), true, at());
        send_step(&page, first, -end, true);
        let mut frame = next_scroll_frame(&page, end);
        window.reconcile(&mut frame);
        for i in 0..5 {
            let step = window.step(&mut frame, (10.0, 10.0), (0.0, -50.0), false, at());
            assert!(!step.moved(), "step {i} is at the end");
            send_step(&page, step, -50.0, false);
        }
        let mut grown = page.eval("document.body.style.height = '8000px'");
        assert!(wait_recv(&mut grown, Duration::from_secs(5)).unwrap().is_ok());
        while frame.max_scroll_offset.1 <= end {
            frame = next_scroll_frame(&page, end);
        }
        window.reconcile(&mut frame);
        window.step(&mut frame, (10.0, 10.0), (0.0, -50.0), false, at());
        assert_eq!(frame.scroll_offset.1, end + 50.0);
    }

    /// A page that cancels the gesture's first step keeps the gesture: nothing scrolled, so there is
    /// no answer to take over from, however many steps follow.
    #[test]
    fn the_window_does_not_take_a_gesture_the_page_cancelled() {
        let (page, mut frame) = window_page(
            "<script>addEventListener('wheel',e=>e.preventDefault(),{passive:false})</script>"
        );
        let mut window = crate::WindowScroll::default();
        let mut at = wheel_clock();
        for i in 0..4 {
            let step = window.step(&mut frame, (10.0, 10.0), (0.0, -20.0), i == 0, at());
            assert!(!step.moved(), "step {i}");
            send_step(&page, step, -20.0, i == 0);
            let mut probe = page.eval("String(scrollY)");
            assert_eq!(wait_recv(&mut probe, Duration::from_secs(5)).unwrap().unwrap(), "String(\"0\")");
            for event in page.poll() {
                if let PageEvent::Commit(commit) = event {
                    frame = commit;
                    window.reconcile(&mut frame);
                }
            }
        }
    }

    #[test]
    fn window_scroll_clamps_at_edges_reverses_and_respects_frame_boundaries() {
        let (_page, mut frame) = window_page("tall");
        let mut window = crate::WindowScroll::default();
        let origin = Instant::now();
        let mut pending = Vec::new();
        let max = frame.max_scroll_offset.1;
        for (i, (ms, dy)) in [(0, -10.0), (5, -max), (7, 35.0), (20, 10.0)].into_iter().enumerate() {
            let mark = crate::InputMark {
                seq: i as u64, at: origin + Duration::from_millis(ms), kind: crate::InputClass::Wheel,
            };
            let step = window.step(&mut frame, (5.0, 5.0), (0.0, dy), i == 0, Some(mark));
            assert!(step.moved());
            assert_eq!(frame.inputs.last(), Some(&mark));
            frame.presented();
            pending.push(PageCmd::Input(PageInput::ScrollAt {
                window: Some(step), x: 5.0, y: 5.0, dx: 0.0, dy, gesture: true, began: i == 0,
            }));
        }
        let positions: Vec<_> = crate::page_protocol::coalesce(pending).into_iter().map(|cmd| {
            let PageCmd::Input(PageInput::ScrollAt { window: Some(step), .. }) = cmd else { panic!() };
            step.position.unwrap().1
        }).collect();
        assert_eq!(positions, [10.0, max - 35.0, max - 45.0]);
        frame.max_scroll_offset.1 = 100.0;
        window.reconcile(&mut frame);
        assert_eq!(frame.scroll_offset.1, 100.0);
        frame.modal_popup = true;
        assert!(!window.step(&mut frame, (5.0, 5.0), (0.0, 20.0), true, None).moved());
    }

    #[test]
    fn window_scroll_script_override_wins_over_queued_absolute_steps() {
        let (page, mut frame) = window_page(
            "<script>addEventListener('scroll',()=>window.scrollTo(0, 350), {once:true})</script>"
        );
        let mut window = crate::WindowScroll::default();
        for i in 0..3 {
            let step = window.step(&mut frame, (10.0, 10.0), (0.0, -30.0), i == 0, None);
            send_step(&page, step, -30.0, i == 0);
        }
        let mut corrected = next_scroll_frame(&page, 350.0);
        window.reconcile(&mut corrected);
        assert_eq!(corrected.scroll_offset.1, 350.0);
        let mut probe = page.eval("String(scrollY)");
        assert_eq!(wait_recv(&mut probe, Duration::from_secs(5)).unwrap().unwrap(), "String(\"350\")");
    }

    #[test]
    fn a_scroll_commit_is_delivered() {
        let page = page();
        let mut loaded = page.load_html("<div style=\"height:4000px\">tall</div>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10))
            .unwrap()
            .is_ok());
        // Let the first layout commit land, then scroll.
        std::thread::sleep(Duration::from_millis(100));
        let _ = page.poll();
        page.scroll(0.0, -200.0);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut scrolled = false;
        while Instant::now() < deadline && !scrolled {
            for event in page.poll() {
                if let PageEvent::Commit(commit) = event {
                    if commit.scroll_offset.1 > 0.0 {
                        scrolled = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(scrolled, "no scroll commit arrived");
    }

    #[test]
    fn four_thousand_host_reentries_fit_the_configured_stack_and_the_limit_recovers() {
        let page = ContentThread::spawn_with_stack(
            EngineBuilder::new(),
            Bounds {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            content_stack_bytes(),
        )
        .expect("spawn");
        page.set_host_reentry(8_000);
        let mut loaded = page.load_html("<p id=\"t\"></p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10))
            .unwrap()
            .is_ok());
        let mut probe = page.install_probe();
        assert!(wait_recv(&mut probe, Duration::from_secs(5))
            .unwrap()
            .is_ok());
        let script = "function __rk_step(n) { if (n <= 0) return 0; return __rk_reenter(n - 1); } String(__rk_reenter(4000))";
        let mut climbed = page.eval(script);
        let value = wait_recv(&mut climbed, Duration::from_secs(30))
            .expect("climb reply")
            .expect("climb");
        assert!(value.contains('0'), "{value}");
        let used = rustkit_js::reentry_stack_used();
        let stack = page.stack_bytes();
        eprintln!(
            "host re-entry: {used} bytes for 4000 frames on a {stack} byte stack ({:.1} bytes/frame, {:.1}% of the stack)",
            used as f64 / 4000.0,
            (used as f64 / stack as f64) * 100.0
        );
        assert!(used > 0, "the probe did not record a stack");
        assert!(used < stack, "4000 frames used {used} of {stack}");

        page.set_host_reentry(8);
        let mut reloaded = page.load_html("<p id=\"t\"></p>");
        assert!(wait_recv(&mut reloaded, Duration::from_secs(10))
            .unwrap()
            .is_ok());
        let mut probe = page.install_probe();
        assert!(wait_recv(&mut probe, Duration::from_secs(5))
            .unwrap()
            .is_ok());
        let mut over = page.eval(script);
        let over = wait_recv(&mut over, Duration::from_secs(10)).expect("over-limit reply");
        assert!(
            over.is_err(),
            "a 4000 climb under a cap of 8 succeeded: {over:?}"
        );
        let mut recovered = page.eval("1 + 1");
        let recovered = wait_recv(&mut recovered, Duration::from_secs(5))
            .expect("recovery")
            .expect("eval");
        assert!(recovered.contains('2'), "{recovered}");
    }

    /// LAT15 / #1006: mid-load safe points may apply input/eval/render, never
    /// navigate/stop/close/live turns. The headless load_turns suite covers
    /// the yield loop; this pins the filter itself on default `--lib`.
    #[test]
    fn runs_mid_load_allows_input_and_refuses_navigation() {
        assert!(runs_mid_load(&PageCmd::Input(PageInput::MouseLeave)));
        assert!(runs_mid_load(&PageCmd::Render { every: false }));
        assert!(runs_mid_load(&PageCmd::Relayout));
        assert!(runs_mid_load(&PageCmd::SetVisible { visible: true }));
        assert!(runs_mid_load(&PageCmd::GrabKeyboard));
        assert!(runs_mid_load(&PageCmd::NoteInput {
            at: Instant::now(),
            seq: 1,
            kind: crate::InputClass::Move,
        }));

        let (eval_reply, _) = oneshot::channel();
        assert!(runs_mid_load(&PageCmd::Eval {
            script: "1".into(),
            reply: eval_reply,
        }));
        let (resize_reply, _) = oneshot::channel();
        assert!(runs_mid_load(&PageCmd::Resize {
            bounds: Bounds {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            scale: 1.0,
            reply: resize_reply,
        }));

        assert!(!runs_mid_load(&PageCmd::Navigate {
            url: Url::parse("https://example.test/").unwrap(),
            nav_id: 1,
            by: crate::LoadBy::User,
        }));
        assert!(!runs_mid_load(&PageCmd::Close));
        let (stop_reply, _) = oneshot::channel();
        assert!(!runs_mid_load(&PageCmd::Stop { reply: stop_reply }));
        let (reload_reply, _) = oneshot::channel();
        assert!(!runs_mid_load(&PageCmd::Reload {
            nav_id: 1,
            reply: reload_reply,
        }));
        let (html_reply, _) = oneshot::channel();
        assert!(!runs_mid_load(&PageCmd::LoadHtml {
            html: "<p>x</p>".into(),
            nav_id: 1,
            internal_page: false,
            reply: html_reply,
        }));
        let (live_reply, _) = oneshot::channel();
        assert!(!runs_mid_load(&PageCmd::PumpLive {
            elapsed_ms: 0,
            reply: live_reply,
        }));
        assert!(!runs_mid_load(&PageCmd::SetAppOwned { owned: true }));
        assert!(!runs_mid_load(&PageCmd::SetHostReentry { limit: 8 }));
        let (probe_reply, _) = oneshot::channel();
        assert!(!runs_mid_load(&PageCmd::InstallReentryProbe {
            reply: probe_reply,
        }));
    }

    #[test]
    fn coalesce_collapses_adjacent_resizes_and_keeps_the_click() {
        let (a, _) = oneshot::channel();
        let (b, _) = oneshot::channel();
        let (c, _) = oneshot::channel();
        let bounds = |height| Bounds {
            x: 0,
            y: 0,
            width: 100,
            height,
        };
        let batch = vec![
            PageCmd::Resize {
                bounds: bounds(10),
                scale: 1.0,
                reply: a,
            },
            PageCmd::Resize {
                bounds: bounds(20),
                scale: 1.0,
                reply: b,
            },
            PageCmd::Input(PageInput::MouseDown { x: 1.0, y: 2.0, clicks: 1, shift: false }),
            PageCmd::Resize {
                bounds: bounds(30),
                scale: 2.0,
                reply: c,
            },
        ];
        let out = coalesce(batch);
        assert_eq!(out.len(), 3, "the click was reordered or a resize survived");
        assert!(matches!(out[0], PageCmd::Resize { bounds, .. } if bounds.height == 20));
        assert!(matches!(
            out[1],
            PageCmd::Input(PageInput::MouseDown { .. })
        ));
        assert!(
            matches!(out[2], PageCmd::Resize { bounds, scale, .. } if bounds.height == 30 && scale == 2.0)
        );
    }

    /// Z row S2 (the owner's hand test 11-03, reddit): a navigation typed while
    /// the pointer moved waited 5.5 s behind eleven queued moves of the page
    /// being left, each a ~430 ms hover restyle there, and their 288
    /// listener calls were then cut by the navigation. Chromium dispatches
    /// one move per frame from the latest position (coalesced pointer
    /// events). A move replaces an earlier one when only input marks and
    /// renders sit between; a press, key or click is never passed. (A
    /// navigation is not passed either; since S2's reopening the moves
    /// ahead of one are dropped outright, the test below.)
    #[test]
    fn coalesce_keeps_only_the_latest_of_adjacent_moves() {
        let mv = |x: f32| PageCmd::Input(PageInput::MouseMove { x, y: 0.0 });
        let note = |seq| PageCmd::NoteInput { at: Instant::now(), seq, kind: crate::InputClass::Move };
        let batch = vec![
            note(1),
            mv(1.0),
            note(2),
            mv(2.0),
            PageCmd::Render { every: false },
            note(3),
            mv(3.0),
            PageCmd::Input(PageInput::MouseDown { x: 3.0, y: 0.0, clicks: 1, shift: false }),
        ];
        let out = coalesce(batch);
        let moves: Vec<f32> = out
            .iter()
            .filter_map(|c| match c {
                PageCmd::Input(PageInput::MouseMove { x, .. }) => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(moves, vec![3.0], "one move, from the latest position");
        assert_eq!(
            out.iter().filter(|c| matches!(c, PageCmd::NoteInput { .. })).count(),
            3,
            "every input mark is kept for the latency figure"
        );
        assert!(matches!(out.last(), Some(PageCmd::Input(PageInput::MouseDown { .. }))), "the press stays last");

        // A press between moves keeps both: the page hears where it went down.
        let batch = vec![mv(1.0), PageCmd::Input(PageInput::MouseDown { x: 1.0, y: 0.0, clicks: 1, shift: false }), mv(2.0)];
        let out = coalesce(batch);
        assert_eq!(out.len(), 3, "a move jumped the press");
        assert!(matches!(out[0], PageCmd::Input(PageInput::MouseMove { x, .. }) if x == 1.0));
        assert!(matches!(out[1], PageCmd::Input(PageInput::MouseDown { .. })));
    }

    /// SCROLL-LAG-2 A3 (the owner's frame log 12-10, autotrader): every trackpad
    /// wheel step was its own `ScrollAt`, ~31 ms of page work each at ~120
    /// a second, so input-to-present grew to 3.6 s. Steps that queued while
    /// the page was busy are one scroll, the deltas summed, at the latest
    /// pointer position. A step that begins a gesture is always its own,
    /// with the platform's delta: it latches the scroller and is the one
    /// wheel a page may cancel (WHL3), and Chromium never merges a `Began`
    /// event (R2 on #1866). A mouse wheel does not join a gesture, a press
    /// keeps both sides apart, and momentum steps (a gesture's, not
    /// beginning one) join. Run by the engine suite
    /// (`cargo test -p rustkit-engine --lib --features headless`).
    #[test]
    fn coalesce_merges_queued_wheel_steps_into_one_scroll() {
        let step = |dy: f32, gesture: bool, began: bool| {
            PageCmd::Input(PageInput::ScrollAt { window: None, x: 10.0, y: dy.abs(), dx: 1.0, dy, gesture, began })
        };
        let note = |seq| PageCmd::NoteInput { at: Instant::now(), seq, kind: crate::InputClass::Wheel };
        let scrolls = |out: &[PageCmd]| -> Vec<(f32, f32, f32, bool, bool)> {
            out.iter()
                .filter_map(|c| match c {
                    PageCmd::Input(PageInput::ScrollAt { y, dx, dy, gesture, began, .. }) => {
                        Some((*y, *dx, *dy, *gesture, *began))
                    }
                    _ => None,
                })
                .collect()
        };
        // A gesture's start and four more steps, marks and a render between.
        let batch = vec![
            note(1),
            step(-10.0, true, true),
            note(2),
            step(-20.0, true, false),
            PageCmd::Render { every: false },
            note(3),
            step(-30.0, true, false),
            step(-40.0, true, false),
            step(-50.0, true, false),
        ];
        let out = coalesce(batch);
        assert_eq!(
            scrolls(&out),
            vec![(10.0, 1.0, -10.0, true, true), (50.0, 4.0, -140.0, true, false)],
            "the gesture's start alone, then one scroll for the rest: deltas summed, the latest position"
        );
        assert_eq!(
            out.iter().filter(|c| matches!(c, PageCmd::NoteInput { .. })).count(),
            3,
            "every input mark is kept for the latency figure"
        );

        // A new gesture's start is its own scroll, and nothing after it
        // joins it; the steps after it join each other.
        let out = coalesce(vec![
            step(-10.0, true, false),
            step(-20.0, true, true),
            step(-30.0, true, false),
            step(-40.0, true, false),
        ]);
        assert_eq!(
            scrolls(&out),
            vec![(10.0, 1.0, -10.0, true, false), (20.0, 1.0, -20.0, true, true), (40.0, 2.0, -70.0, true, false)]
        );

        // A mouse wheel joins nothing and nothing joins it: the engine lets
        // the page cancel every one (WHL3 holds only a gesture), so each is
        // a first wheel, as a gesture's start is (R1 on #1866).
        let out = coalesce(vec![step(-10.0, true, false), step(-40.0, false, false), step(-40.0, false, false)]);
        assert_eq!(
            scrolls(&out),
            vec![(10.0, 1.0, -10.0, true, false), (40.0, 1.0, -40.0, false, false), (40.0, 1.0, -40.0, false, false)]
        );

        // Steps join only within one frame of input time, counted in 16.7 ms
        // frames from the batch's first wheel mark: steps 8 ms apart are
        // about one scroll a frame, not one in all, so a busy page still
        // hears about a wheel a frame (R1 on #1866).
        let start = Instant::now();
        let mark = |seq: u64, ms: u64| PageCmd::NoteInput {
            at: start + Duration::from_millis(ms),
            seq,
            kind: crate::InputClass::Wheel,
        };
        let mut batch = Vec::new();
        for i in 0..8u64 {
            batch.push(mark(i, i * 8));
            batch.push(step(-10.0, true, i == 0));
        }
        let out = coalesce(batch);
        assert_eq!(
            scrolls(&out).iter().map(|s| s.2).collect::<Vec<_>>(),
            vec![-10.0, -20.0, -20.0, -20.0, -10.0],
            "the start alone, then the steps a 16.7 ms frame at a time from the first mark: 8+16, 24+32, 40+48, 56 ms: {:?}",
            scrolls(&out)
        );

        // A press between two steps keeps both, in order.
        let press = PageCmd::Input(PageInput::MouseDown { x: 1.0, y: 0.0, clicks: 1, shift: false });
        let out = coalesce(vec![step(-10.0, true, false), press, step(-20.0, true, false)]);
        assert_eq!(out.len(), 3, "a step jumped the press");
        assert!(matches!(out[1], PageCmd::Input(PageInput::MouseDown { .. })));
    }

    /// INPUT-COALESCE (a release session 12-17, reddit then github: 222 moves at ~160 ms and
    /// 154 scrolls at ~140 ms, input-to-present p50 12.5 s). Real input is a move, a wheel step and
    /// a live turn in turn, not a run of one kind, and a move or a step only joined an adjacent one,
    /// so a queue like that merged nothing and every move was its own ~160 ms hover. A move replaces
    /// an earlier move that only marks, renders, live turns and wheel steps separate it from, and a
    /// wheel step joins an earlier one past moves and live turns; a press, key or click still stops
    /// both. The wheel's one-a-frame rule is unchanged: the same eight steps, 8 ms apart, give the
    /// same five scrolls with a move and a live turn between each as without.
    /// Run by the engine suite (`cargo test -p rustkit-engine --lib --features headless`).
    #[test]
    fn coalesce_merges_moves_and_wheel_steps_across_each_other_and_live_turns() {
        let mv = |x: f32| PageCmd::Input(PageInput::MouseMove { x, y: 0.0 });
        let pump = || PageCmd::PumpLive { elapsed_ms: 16, reply: oneshot::channel().0 };
        let step = |dy: f32, began: bool| {
            PageCmd::Input(PageInput::ScrollAt { window: None, x: 10.0, y: 1.0, dx: 0.0, dy, gesture: true, began })
        };
        let start = Instant::now();
        let mark = |seq: u64, ms: u64| PageCmd::NoteInput {
            at: start + Duration::from_millis(ms),
            seq,
            kind: crate::InputClass::Wheel,
        };
        let mut batch = Vec::new();
        for i in 0..8u64 {
            batch.push(mark(i, i * 8));
            batch.push(step(-10.0, i == 0));
            batch.push(mv(i as f32));
            batch.push(pump());
        }
        let out = coalesce(batch);
        let moves: Vec<f32> = out
            .iter()
            .filter_map(|c| match c {
                PageCmd::Input(PageInput::MouseMove { x, .. }) => Some(*x),
                _ => None,
            })
            .collect();
        let scrolls: Vec<f32> = out
            .iter()
            .filter_map(|c| match c {
                PageCmd::Input(PageInput::ScrollAt { dy, .. }) => Some(*dy),
                _ => None,
            })
            .collect();
        assert_eq!(moves, vec![7.0], "one move, from the latest position");
        let pumps = out.iter().filter(|c| matches!(c, PageCmd::PumpLive { .. })).count();
        assert_eq!(pumps, 1, "one live turn: the timers run once for the queue (a live turn avg 106 ms)");
        assert_eq!(scrolls, vec![-10.0, -20.0, -20.0, -20.0, -10.0], "the wheel's frame rule is as without moves");

        // A press between two moves still keeps both, past the live turns and wheel steps either side.
        let press = PageCmd::Input(PageInput::MouseDown { x: 1.0, y: 0.0, clicks: 1, shift: false });
        let out = coalesce(vec![mv(1.0), pump(), step(-5.0, false), press, pump(), mv(2.0)]);
        let kinds: Vec<&str> = out
            .iter()
            .map(|c| match c {
                PageCmd::Input(PageInput::MouseMove { .. }) => "move",
                PageCmd::Input(PageInput::ScrollAt { .. }) => "scroll",
                PageCmd::Input(PageInput::MouseDown { .. }) => "press",
                PageCmd::PumpLive { .. } => "pump",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, vec!["move", "pump", "scroll", "press", "pump", "move"], "nothing jumps the press");
    }

    /// SCROLL-LAG-2 A3, on the content thread: ten trackpad steps that
    /// arrive while a script holds the page are two scrolls, the gesture's
    /// start and the nine after it. The page hears two `wheel` events and
    /// ends where the ten deltas sum to.
    /// Chrome for Testing 148.0.7778.216, forty 10 px wheels sent at once
    /// to a page whose `scroll` listener spins 30 ms: 21 `wheel` events
    /// summing to 400, one `scroll`, scrollY 400; sent 8 ms apart, 27 and
    /// 14 (one `scroll` a frame), scrollY 400. Engine suite.
    #[test]
    fn wheel_steps_queued_behind_a_busy_page_are_one_scroll() {
        let page = page();
        let mut loaded = page.load_html(
            "<body style=\"margin:0;height:20000px\"><script>\
             window.wheels = 0; window.scrolls = 0; window.wheelSum = 0;\
             addEventListener('wheel', function (e) { wheels += 1; wheelSum += e.deltaY; }, { passive: true });\
             addEventListener('scroll', function () { scrolls += 1; });\
             </script></body>",
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply").is_ok());
        // Hold the page's thread while the steps queue.
        let mut busy = page.eval("var t = Date.now(); while (Date.now() - t < 300) {} 'held'");
        std::thread::sleep(Duration::from_millis(50));
        for i in 0..10 {
            page.input(PageInput::ScrollAt { window: None, x: 100.0, y: 100.0, dx: 0.0, dy: -20.0, gesture: true, began: i == 0 });
        }
        assert!(wait_recv(&mut busy, Duration::from_secs(10)).is_some(), "the held script never returned");
        let deadline = Instant::now() + Duration::from_secs(10);
        let seen = loop {
            let mut read = page.eval("[scrollY, wheels, scrolls, wheelSum].join(',')");
            let seen = wait_recv(&mut read, Duration::from_secs(10)).expect("eval reply").expect("eval");
            if seen.contains("200,") || Instant::now() >= deadline {
                break seen;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        // Let any `scroll` event still due for the frame fire, then read again.
        std::thread::sleep(Duration::from_millis(100));
        let mut read = page.eval("[scrollY, wheels, scrolls, wheelSum].join(',')");
        let after = wait_recv(&mut read, Duration::from_secs(10)).expect("eval reply").expect("eval");
        assert!(seen.contains("200,"), "the ten steps did not all scroll: {seen}");
        assert!(after.contains("200,2,"), "scrollY, wheels, scrolls, wheel deltaY sum: {after}");
        assert!(after.contains(",200\""), "the wheel deltas sum to the scroll: {after}");
        let scrolls: u32 = after.split(',').nth(2).and_then(|n| n.parse().ok()).unwrap_or(99);
        assert!(scrolls <= 2, "one `scroll` a scroll at most: {after}");
        let _ = page.poll();
    }

    /// R2 on #1866: a gesture's start latches what it scrolls, from its own
    /// delta. A vertical swipe that begins over a carousel that scrolls only
    /// sideways latches the window; later steps with 1 px of sideways
    /// jitter stay on it. Merged into the start, the summed delta (3, -40)
    /// would latch the carousel and the page would not scroll at all.
    /// Engine suite.
    #[test]
    fn wheel_steps_queued_after_a_gesture_start_stay_on_what_it_latched() {
        let page = page();
        let mut loaded = page.load_html(
            "<body style=\"margin:0;height:20000px\">\
             <div id=c style=\"width:400px;height:200px;overflow-x:auto;overflow-y:hidden\">\
             <div style=\"width:4000px;height:200px\"></div></div></body>",
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply").is_ok());
        let mut busy = page.eval("var t = Date.now(); while (Date.now() - t < 300) {} 'held'");
        std::thread::sleep(Duration::from_millis(50));
        page.input(PageInput::ScrollAt { window: None, x: 100.0, y: 100.0, dx: 0.0, dy: -10.0, gesture: true, began: true });
        for _ in 0..3 {
            page.input(PageInput::ScrollAt { window: None, x: 100.0, y: 100.0, dx: 1.0, dy: -10.0, gesture: true, began: false });
        }
        assert!(wait_recv(&mut busy, Duration::from_secs(10)).is_some(), "the held script never returned");
        std::thread::sleep(Duration::from_millis(100));
        let mut read = page.eval("[scrollY, document.getElementById('c').scrollLeft].join(',')");
        let seen = wait_recv(&mut read, Duration::from_secs(10)).expect("eval reply").expect("eval");
        assert!(seen.contains("\"40,0\""), "scrollY, the carousel's scrollLeft: {seen}");
        let _ = page.poll();
    }

    /// R1 on #1866, Chrome for Testing 148.0.7778.216: ten 20 px mouse
    /// wheels to a page whose listener cancels only the first end at
    /// scrollY 180, idle or behind a 300 ms script. Merged into the first,
    /// the cancelled wheel would take all ten with it (scrollY 0). Engine
    /// suite.
    #[test]
    fn a_page_that_cancels_the_first_mouse_wheel_keeps_the_rest() {
        let page = page();
        let mut loaded = page.load_html(
            "<body style=\"margin:0;height:20000px\"><script>\
             window.n = 0;\
             addEventListener('wheel', function (e) { n += 1; if (n == 1) e.preventDefault(); }, { passive: false });\
             </script></body>",
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply").is_ok());
        let mut busy = page.eval("var t = Date.now(); while (Date.now() - t < 300) {} 'held'");
        std::thread::sleep(Duration::from_millis(50));
        for _ in 0..10 {
            page.input(PageInput::ScrollAt { window: None, x: 100.0, y: 100.0, dx: 0.0, dy: -20.0, gesture: false, began: false });
        }
        assert!(wait_recv(&mut busy, Duration::from_secs(10)).is_some(), "the held script never returned");
        std::thread::sleep(Duration::from_millis(100));
        let mut read = page.eval("String(scrollY)");
        let seen = wait_recv(&mut read, Duration::from_secs(10)).expect("eval reply").expect("eval");
        assert!(seen.contains("\"180\""), "scrollY: {seen}");
        let _ = page.poll();
    }

    /// R1 on #1866 (`chrome_wheel_probe.mjs`, Chrome for Testing
    /// 148.0.7778.216): mouse wheels to a busy page. A carousel that
    /// cancels every wheel and steps once per event gets 21 of 40 wheels
    /// sent at once behind a 300 ms script (40 of 40 idle); a page that
    /// cancels every wheel ends at scrollY 0. Each mouse wheel is one the
    /// page may cancel, so none is merged: the carousel hears all forty.
    /// Engine suite.
    #[test]
    fn a_busy_carousel_hears_every_mouse_wheel_and_cancels_them_all() {
        let page = page();
        let mut loaded = page.load_html(
            "<body style=\"margin:0;height:20000px\"><script>\
             window.wheels = 0; window.idx = 0;\
             addEventListener('wheel', function (e) { wheels += 1; idx += Math.sign(e.deltaY); e.preventDefault(); }, { passive: false });\
             </script></body>",
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply").is_ok());
        let mut busy = page.eval("var t = Date.now(); while (Date.now() - t < 300) {} 'held'");
        std::thread::sleep(Duration::from_millis(50));
        for _ in 0..40 {
            page.input(PageInput::ScrollAt { window: None, x: 100.0, y: 100.0, dx: 0.0, dy: -20.0, gesture: false, began: false });
        }
        assert!(wait_recv(&mut busy, Duration::from_secs(10)).is_some(), "the held script never returned");
        std::thread::sleep(Duration::from_millis(100));
        let mut read = page.eval("[scrollY, wheels, idx].join(',')");
        let seen = wait_recv(&mut read, Duration::from_secs(10)).expect("eval reply").expect("eval");
        assert!(seen.contains("\"0,40,40\""), "scrollY, wheels heard (Chrome: 21 or more), carousel steps: {seen}");
        let _ = page.poll();
    }

    /// R1 on #1866: a carousel that steps once per `wheel` event, on a
    /// busy page. Chrome for Testing 148.0.7778.216 delivers 21 of 40
    /// wheels sent at once; merged into one, the carousel moved one step.
    /// Forty trackpad steps whose marks are 8 ms apart, queued behind a
    /// 400 ms script, are about one `wheel` a frame: at least 15. Engine
    /// suite.
    #[test]
    fn a_busy_page_hears_about_one_wheel_a_frame() {
        let page = page();
        let mut loaded = page.load_html(
            "<body style=\"margin:0;height:20000px\"><script>\
             window.steps = 0;\
             addEventListener('wheel', function () { steps += 1; }, { passive: true });\
             </script></body>",
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).expect("load reply").is_ok());
        let mut busy = page.eval("var t = Date.now(); while (Date.now() - t < 400) {} 'held'");
        std::thread::sleep(Duration::from_millis(50));
        let start = Instant::now();
        for i in 0..40u64 {
            page.enqueue(PageCmd::NoteInput {
                at: start + Duration::from_millis(i * 8),
                seq: 1000 + i,
                kind: crate::InputClass::Wheel,
            });
            page.input(PageInput::ScrollAt { window: None, x: 100.0, y: 100.0, dx: 0.0, dy: -10.0, gesture: true, began: i == 0 });
        }
        assert!(wait_recv(&mut busy, Duration::from_secs(10)).is_some(), "the held script never returned");
        std::thread::sleep(Duration::from_millis(100));
        let mut read = page.eval("[scrollY, steps].join(',')");
        let seen = wait_recv(&mut read, Duration::from_secs(10)).expect("eval reply").expect("eval");
        let parts: Vec<u32> = seen
            .trim_start_matches("String(\"")
            .trim_end_matches("\")")
            .split(',')
            .filter_map(|n| n.trim_matches('"').parse().ok())
            .collect();
        assert_eq!(parts.first(), Some(&400), "the forty steps all scrolled: {seen}");
        assert!(parts.get(1).is_some_and(|&n| (15..=40).contains(&n)), "wheel events heard: {seen}");
        let _ = page.poll();
    }

    /// Z row S2, reopened (the owner's hand test 11-04, reddit): a load held the
    /// page thread for 11 s while the pointer moved; the user closed the
    /// tab; the thread then dispatched thirty queued moves, leaves, presses
    /// and clicks to the document being left (a ~100 ms hover restyle each,
    /// every listener refused by the navigation's interrupt word and logged
    /// as a budget stop, 678 lines) before it loaded the new page, three
    /// seconds late. Pointer input queued ahead of a navigation is for a
    /// document the user has left: it is dropped, a queued click answered
    /// with nothing. Input marks stay for the latency figure, and input
    /// behind the navigation is kept.
    #[test]
    fn coalesce_drops_pointer_input_queued_ahead_of_a_navigation() {
        let mv = |x: f32| PageCmd::Input(PageInput::MouseMove { x, y: 0.0 });
        let note = |seq| PageCmd::NoteInput { at: Instant::now(), seq, kind: crate::InputClass::Move };
        let (click_reply, mut clicked) = oneshot::channel();
        let (html_reply, _) = oneshot::channel();
        let batch = vec![
            note(1),
            mv(1.0),
            PageCmd::Input(PageInput::MouseLeave),
            note(2),
            PageCmd::Input(PageInput::MouseDown { x: 2.0, y: 0.0, clicks: 1, shift: false }),
            mv(2.0),
            PageCmd::Input(PageInput::Click { x: 2.0, y: 0.0, reply: click_reply }),
            PageCmd::LoadHtml { html: "<p>next</p>".into(), nav_id: 9, internal_page: false, reply: html_reply },
            mv(3.0),
        ];
        let out = coalesce(batch);
        let kinds: Vec<&str> = out
            .iter()
            .map(|c| match c {
                PageCmd::NoteInput { .. } => "note",
                PageCmd::Input(PageInput::MouseMove { .. }) => "move",
                PageCmd::Input(PageInput::MouseLeave) => "leave",
                PageCmd::Input(PageInput::MouseDown { .. }) => "down",
                PageCmd::Input(PageInput::Click { .. }) => "click",
                PageCmd::LoadHtml { .. } => "load_html",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, vec!["note", "note", "load_html", "move"], "{kinds:?}");
        assert!(matches!(out[2], PageCmd::LoadHtml { nav_id: 9, .. }));
        assert!(matches!(out[3], PageCmd::Input(PageInput::MouseMove { x, .. }) if x == 3.0));
        let outcome = clicked.try_recv().expect("the dropped click is answered");
        assert!(outcome.navigate.is_none() && outcome.focused.is_none(), "{outcome:?}");

        // A navigation command is what the pointer input waits behind; a
        // Stop keeps the document and its input.
        let (stop_reply, _) = oneshot::channel();
        let out = coalesce(vec![mv(1.0), PageCmd::Stop { reply: stop_reply }]);
        assert_eq!(out.len(), 2, "a Stop dropped the move");
    }

    /// LEAVING-BETWEEN-COMMANDS: a navigation or a close that comes while the page works through a portion
    /// of commands is seen before the next of them, so the clicks and moves before it are not run on a page
    /// the user has left. Only one in the same portion was seen: eight pointer steps of 1.8 s each ran
    /// before a navigation on a heavy page.
    #[test]
    fn a_navigation_drops_the_pointer_input_left_of_the_portion_at_work() {
        click_left_behind(|page| drop(page.load_html("<p>next</p>")));
    }

    #[test]
    fn a_close_drops_the_pointer_input_left_of_the_portion_at_work() {
        click_left_behind(ContentThread::shutdown);
    }

    /// `leave` comes while the page works on a portion with a click still in it: that click does nothing.
    fn click_left_behind(leave: impl FnOnce(&ContentThread)) {
        let page = page();
        let mut loaded = page.load_html("<body style='margin:0'><a href='https://next.test/' style='display:block;height:100px'>next</a>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(60)).unwrap().is_ok());
        let hold = || {
            let ((held, is_held), (let_go, release)) = (mpsc::channel(), mpsc::channel());
            page.enqueue(PageCmd::HoldUntil { held, release, gave_up: Arc::default() });
            (is_held, let_go)
        };
        let on = |is_held: mpsc::Receiver<()>| is_held.recv_timeout(Duration::from_secs(60)).expect("the page is held");
        let click = || {
            let (reply, outcome) = oneshot::channel();
            page.enqueue(PageCmd::Input(PageInput::Click { x: 20.0, y: 20.0, reply }));
            outcome
        };
        // What waits behind the first hold is one portion: a click, the second hold, a click.
        let (first, go) = hold();
        on(first);
        let mut before = click();
        let (second, go_second) = hold();
        let mut after = click();
        drop(go);
        on(second);
        leave(&page);
        drop(go_second);
        let before = wait_recv(&mut before, Duration::from_secs(60)).expect("an answer");
        assert!(before.navigate.is_some(), "with nothing to leave for, a click counts");
        let after = wait_recv(&mut after, Duration::from_secs(60)).expect("an answer");
        assert!(after.navigate.is_none(), "the click ran on the page being left: {after:?}");
    }

    fn poll_until(page: &ContentThread, budget: Duration, mut done: impl FnMut(&[PageEvent]) -> bool) -> Vec<PageEvent> {
        let deadline = Instant::now() + budget;
        let mut events = Vec::new();
        while Instant::now() < deadline {
            events.extend(page.poll());
            if done(&events) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        events.extend(page.poll());
        events
    }

    fn solid_colors(commit: &crate::FrameCommit) -> Vec<(u8, u8, u8)> {
        let Some(list) = commit.list.as_ref() else {
            return Vec::new();
        };
        list.commands
            .iter()
            .filter_map(|cmd| match cmd {
                rustkit_layout::DisplayCommand::SolidColor(color, _) => Some((color.r, color.g, color.b)),
                _ => None,
            })
            .collect()
    }

    fn has_color(commit: &crate::FrameCommit, r: u8, g: u8, b: u8) -> bool {
        solid_colors(commit).contains(&(r, g, b))
    }

    /// One loopback server. `release` is the flag a held response waits on.
    /// Every request path is appended to the returned log.
    fn serve(
        handler: impl Fn(&str, &AtomicBool) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
    ) -> (u16, Arc<AtomicBool>, Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        use crate::test_server::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let release = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let release_for_server = Arc::clone(&release);
        let seen_for_server = Arc::clone(&seen);
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let release_for_server = Arc::clone(&release_for_server);
                let seen_for_server = Arc::clone(&seen_for_server);
                let handler = Arc::clone(&handler);
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 2048];
                    let header_end = loop {
                        if let Some(i) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    };
                    let head = String::from_utf8_lossy(&request[..header_end]);
                    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    seen_for_server.lock().unwrap_or_else(|e| e.into_inner()).push(path.clone());
                    let (status, content_type, body) = handler(&path, &release_for_server);
                    let status_text = if status == 200 { "200 OK" } else { "404 Not Found" };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status_text}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(&body);
                });
            }
        });
        (port, release, seen)
    }

    /// A checkbox in the corner, a link under it and a field, on a page that logs its input.
    const INPUT_PAGE: &str = "<body style='margin:0'><input type=checkbox id=c style='position:absolute;margin:0;left:0;top:0;width:100px;height:100px'>\
        <a href='/linked' style='position:absolute;left:0;top:100px;width:100px;height:100px'>link</a>\
        <input id=i autofocus style='position:absolute;left:0;top:200px;width:100px'>\
        <script>window.heard=[];['mousedown','mouseup','click','keydown','keyup','wheel','contextmenu']\
        .forEach(function(t){addEventListener(t,function(){heard.push(t)},true)});i.focus()</script></body>";

    /// The page shown at `/`, and `/next` (with a style sheet or without) asked for and held by the server until the flag is set.
    fn awaiting_the_next_page(sheet: bool) -> (ContentThread, u64, Arc<AtomicBool>) {
        let (port, release, seen) = serve(move |path, release| {
            let until = Instant::now() + Duration::from_secs(20);
            while path == "/next" && !release.load(Ordering::Acquire) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            match path {
                "/s.css" => (200, "text/css", b"body{color:blue}".to_vec()),
                "/next" if sheet => (200, "text/html", format!("<link rel=stylesheet href=/s.css>{INPUT_PAGE}").into_bytes()),
                _ => (200, "text/html", INPUT_PAGE.into()),
            }
        });
        let page = page();
        let first = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        wait_complete(&page, first);
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/next")).unwrap());
        let end = Instant::now() + Duration::from_secs(5);
        while !seen.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == "/next") {
            assert!(Instant::now() < end, "the next page was never asked for");
            std::thread::sleep(Duration::from_millis(5));
        }
        (page, nav_id, release)
    }

    fn click(page: &ContentThread, x: f32, y: f32) {
        page.input(PageInput::MouseMove { x, y });
        page.input(PageInput::MouseDown { x, y, clicks: 1, shift: false });
        page.input(PageInput::Click { x, y, reply: oneshot::channel().0 });
    }

    fn type_a(page: &ContentThread) {
        let key = || "a".to_string();
        page.input(PageInput::TextKey { key_code: 0x41, key: key(), ctrl: false, shift: false, alt: false, meta: false, reply: oneshot::channel().0 });
        page.input(PageInput::KeyUp { key_code: 0x41, key: key(), ctrl: false, shift: false, alt: false });
    }

    /// The page's path, what it heard, whether its box is checked, and its field's text.
    fn heard(page: &ContentThread) -> String {
        let mut read = page.eval("[location.pathname, heard.join(' '), c.checked, i.value].join('|')");
        wait_recv(&mut read, Duration::from_secs(5)).expect("an answer").expect("eval")
    }

    fn a_new_page_hears_only_the_input_made_on_it(sheet: bool) {
        let (page, nav_id, release) = awaiting_the_next_page(sheet);
        type_a(&page);
        click(&page, 10.0, 10.0);
        page.input(PageInput::ScrollAt { window: None, x: 10.0, y: 10.0, dx: 0.0, dy: -20.0, gesture: false, began: false });
        page.input(PageInput::SecondaryDown { x: 10.0, y: 10.0 });
        page.input(PageInput::SecondaryUp { x: 10.0, y: 10.0 });
        click(&page, 10.0, 110.0);
        release.store(true, Ordering::Release);
        let events = poll_until(&page, Duration::from_secs(10), |events| {
            events.iter().any(|e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, nav_id: n } if *n == nav_id))
        });
        let followed = events.iter().any(|e| matches!(e, PageEvent::NavigateRequested { .. }));
        assert_eq!((heard(&page).as_str(), followed), ("String(\"/next||false|\")", false));

        type_a(&page);
        click(&page, 10.0, 10.0);
        assert_eq!(heard(&page), "String(\"/next|keydown keyup mousedown mouseup click|true|a\")");
    }

    #[test]
    fn a_new_page_hears_only_the_input_made_on_it_without_a_sheet() {
        a_new_page_hears_only_the_input_made_on_it(false);
    }

    #[test]
    fn a_new_page_hears_only_the_input_made_on_it_with_a_sheet() {
        a_new_page_hears_only_the_input_made_on_it(true);
    }

    /// Chrome 148: the new page hears `mouseup` and no `click`.
    #[test]
    fn a_button_pressed_on_one_page_and_released_on_the_next_is_no_click() {
        let (page, nav_id, release) = awaiting_the_next_page(false);
        page.input(PageInput::MouseDown { x: 10.0, y: 10.0, clicks: 1, shift: false });
        release.store(true, Ordering::Release);
        wait_complete(&page, nav_id);
        page.input(PageInput::Click { x: 10.0, y: 10.0, reply: oneshot::channel().0 });
        assert_eq!(heard(&page), "String(\"/next|mouseup|false|\")");
        click(&page, 10.0, 10.0);
        assert_eq!(heard(&page), "String(\"/next|mouseup mousedown mouseup click|true|\")");
    }

    /// As above, with the press still queued when the window asks for the next page.
    #[test]
    fn a_button_pressed_just_before_a_navigation_and_released_on_the_next_page_is_no_click() {
        let (port, _release, _seen) = serve(|_, _| (200, "text/html\r\nCache-Control: no-store", INPUT_PAGE.into()));
        let url = |path: &str| Url::parse(&format!("http://127.0.0.1:{port}{path}")).unwrap();
        let page = page();
        let first = page.navigate(url("/"));
        wait_complete(&page, first);
        page.enqueue(PageCmd::Block(300));
        page.input(PageInput::MouseDown { x: 10.0, y: 10.0, clicks: 1, shift: false });
        let nav_id = page.navigate(url("/next"));
        wait_complete(&page, nav_id);
        page.input(PageInput::Click { x: 10.0, y: 10.0, reply: oneshot::channel().0 });
        assert_eq!(heard(&page), "String(\"/next|mouseup|false|\")");
        click(&page, 10.0, 10.0);
        assert_eq!(heard(&page), "String(\"/next|mouseup mousedown mouseup click|true|\")");
    }

    /// The app loads all five with `navigate_by`; a page's own request comes to the window first.
    #[test]
    fn a_page_hears_only_its_own_input_however_it_was_asked_for() {
        for way in ["address", "reload", "back", "forward", "script"] {
            let (port, release, seen) = serve(|_, release| {
                let until = Instant::now() + Duration::from_secs(20);
                while !release.load(Ordering::Acquire) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                (200, "text/html\r\nCache-Control: no-store", INPUT_PAGE.into())
            });
            let url = |path: &str| Url::parse(&format!("http://127.0.0.1:{port}{path}")).unwrap();
            let asked = || seen.lock().unwrap_or_else(|e| e.into_inner()).len();
            release.store(true, Ordering::Release);
            let page = page();
            let one = page.navigate(url("/one"));
            wait_complete(&page, one);
            let two = page.navigate(url("/two"));
            wait_complete(&page, two);
            if way == "forward" {
                let back = page.navigate_by(url("/one"), crate::LoadBy::Repeat(one));
                wait_complete(&page, back);
            }

            release.store(false, Ordering::Release);
            let before = asked();
            let (nav_id, path) = match way {
                "address" => (page.navigate(url("/three")), "/three"),
                "reload" => (page.navigate_by(url("/two"), crate::LoadBy::Repeat(two)), "/two"),
                "back" => (page.navigate_by(url("/one"), crate::LoadBy::Repeat(one)), "/one"),
                "forward" => (page.navigate_by(url("/two"), crate::LoadBy::Repeat(two)), "/two"),
                _ => {
                    let _ = page.eval("location.href = '/three'; 0");
                    let events = poll_until(&page, Duration::from_secs(5), |events| {
                        events.iter().any(|e| matches!(e, PageEvent::NavigateRequested { .. }))
                    });
                    let to = events.iter().find_map(|e| match e {
                        PageEvent::NavigateRequested { url, .. } => Url::parse(url).ok(),
                        _ => None,
                    });
                    (page.navigate_by(to.expect("the page asked to leave"), crate::LoadBy::Page), "/three")
                }
            };
            let end = Instant::now() + Duration::from_secs(5);
            while asked() == before {
                assert!(Instant::now() < end, "{way}: the page was never asked for");
                std::thread::sleep(Duration::from_millis(5));
            }
            type_a(&page);
            click(&page, 10.0, 10.0);
            release.store(true, Ordering::Release);
            wait_complete(&page, nav_id);
            assert_eq!(heard(&page), format!("String(\"{path}||false|\")"), "{way}");
        }
    }

    /// The click comes with the page's first frame, while a script of the page is still awaited.
    #[test]
    fn a_click_made_at_the_first_frame_of_a_page_counts() {
        let (port, release, _seen) = serve(|path, release| {
            let until = Instant::now() + Duration::from_secs(20);
            while path == "/late.js" && !release.load(Ordering::Acquire) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            match path {
                "/late.js" => (200, "text/javascript", b"window.late = true".to_vec()),
                _ => (200, "text/html", format!("{INPUT_PAGE}<script src=/late.js></script>").into_bytes()),
            }
        });
        let page = page();
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let shown = poll_until(&page, Duration::from_secs(10), |events| {
            events.iter().any(|e| matches!(e, PageEvent::Commit(commit) if commit.document == nav_id))
        });
        assert!(!shown.iter().any(|e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, .. })), "still loading");
        click(&page, 10.0, 10.0);
        release.store(true, Ordering::Release);
        wait_complete(&page, nav_id);
        assert!(heard(&page).contains("|true|"), "{}", heard(&page));
    }

    /// A linked sheet holds the first layout. A script that then runs past a frame must not let the load answer before that frame is sent.
    #[test]
    fn a_command_during_a_stylesheet_load_is_answered_after_the_first_frame() {
        let (port, _release, seen) = serve(|path, _| match path {
            "/s.css" => (200, "text/css", b"body{color:blue}".to_vec()),
            _ => (200, "text/html", format!("<link rel=stylesheet href=/s.css><script>var t=Date.now();while(Date.now()-t<80){{}}</script>{INPUT_PAGE}").into_bytes()),
        });
        let page = page();
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let end = Instant::now() + Duration::from_secs(5);
        while !seen.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == "/") {
            assert!(Instant::now() < end, "the page was never asked for");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut read = page.eval("location.pathname");
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        let answer = loop {
            events.extend(page.poll());
            if let Ok(answer) = read.try_recv() {
                events.extend(page.poll());
                break answer;
            }
            assert!(Instant::now() < deadline, "the load did not answer");
            std::thread::yield_now();
        };
        assert!(answer.is_ok(), "{answer:?}");
        assert!(
            events.iter().any(|e| matches!(e, PageEvent::Commit(commit) if commit.document == nav_id)),
            "the load answered before the window was sent the first frame"
        );
        wait_complete(&page, nav_id);
    }

    /// A panel of the app hears what is typed as soon as it is asked for; a web page hears what is typed once it is there.
    #[test]
    fn a_view_of_the_app_hears_what_was_typed_while_it_opened() {
        for (own, want) in [(true, "|keydown keyup|false|a\")"), (false, "||false|\")")] {
            let page = page();
            if own {
                page.set_app_owned(true);
            }
            let _ = page.load_html(INPUT_PAGE);
            type_a(&page);
            assert!(heard(&page).ends_with(want), "{own}: {}", heard(&page));
        }
    }

    /// A navigation that shows no new document leaves the page its input.
    #[test]
    fn input_made_during_a_navigation_without_a_document_stays_with_the_page() {
        let port = serve_empty("HTTP/1.1 204 No Content");
        let page = page();
        let first = page.navigate(Url::parse(&format!("data:text/html,{}", INPUT_PAGE.replace('#', "%23"))).unwrap());
        wait_complete(&page, first);
        let nav_id = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        click(&page, 10.0, 10.0);
        wait_complete(&page, nav_id);
        assert!(heard(&page).ends_with("|mousedown mouseup click|true|\")"), "{}", heard(&page));
    }

    #[test]
    fn script_navigation_is_reported_with_the_documents_nav_id() {
        let page = page();
        let mut loaded = page.load_html(
            r#"<a id="l" href="https://example.com/clicked">go</a><p id="t">x</p>"#,
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let events = poll_until(&page, Duration::from_secs(5), |events| {
            events.iter().any(|event| matches!(event, PageEvent::Commit(commit) if commit.nav_generation > 0))
        });
        let nav = events.iter().find_map(|event| match event {
            PageEvent::Commit(commit) if commit.nav_generation > 0 => Some(commit.nav_generation),
            _ => None,
        }).expect("document nav");

        let cases = [
            ("location.href = 'https://example.com/assigned'", "assigned", false),
            ("location.replace('https://example.com/replaced')", "replaced", true),
            ("document.getElementById('l').click()", "clicked", false),
        ];
        for (script, needle, replace) in cases {
            let _ = page.poll();
            let mut eval = page.eval(&format!("{script}; 'set'"));
            assert!(
                wait_recv(&mut eval, Duration::from_secs(5)).unwrap().unwrap().contains("set"),
                "{script}"
            );
            let events = poll_until(&page, Duration::from_secs(3), |events| {
                events.iter().any(|event| matches!(event, PageEvent::NavigateRequested { url, .. } if url.contains(needle)))
            });
            let found = events.iter().find_map(|event| match event {
                PageEvent::NavigateRequested {
                    url,
                    replace: flag,
                    nav_id,
                    from_user,
                    ..
                } if url.contains(needle) => Some((url.clone(), *flag, *nav_id, *from_user)),
                _ => None,
            });
            let Some((url, flag, nav_id, from_user)) = found else {
                panic!("{script} produced no navigation: {events:?}");
            };
            assert_eq!(flag, replace, "{url}");
            assert!(!from_user, "{url} was the user's click");
            assert_eq!(nav_id, nav, "{url} was not tagged with the document");
            // Id 0 is untagged and is kept. A request from this document is
            // stale once a newer navigation has been accepted.
            let dropped = reject_stale(
                vec![PageEvent::NavigateRequested {
                    url: url.clone(),
                    replace: flag,
                    nav_id: nav,
                    from_user: false,
                    initiator: String::new(),
                }],
                nav + 1,
            );
            assert!(dropped.is_empty(), "an older navigation request would be followed");
        }
    }

    #[test]
    fn a_queued_default_document_does_not_replace_a_newer_navigation() {
        let page = page();
        let mut loaded = page.load_html("<title>base</title><p id=\"t\">x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut spinning = page.eval("while (true) { document.getElementById('t'); }");
        std::thread::sleep(Duration::from_millis(40));
        let mut default_load = page.load_html("<title>default</title><p>new tab</p>");
        let restored = page.navigate(Url::parse("data:text/html,<title>restored</title>").unwrap());
        let _ = wait_recv(&mut spinning, Duration::from_secs(5));
        let _ = wait_recv(&mut default_load, Duration::from_secs(5));
        let events = poll_until(&page, Duration::from_secs(10), |events| {
            reject_stale(events.to_vec(), restored).iter().any(|event| {
                matches!(event, PageEvent::Title { text, .. } if text == "restored")
            })
        });
        std::thread::sleep(Duration::from_millis(200));
        let mut events = events;
        events.extend(page.poll());
        let kept = reject_stale(events, restored);
        assert!(
            kept.iter().any(|event| matches!(event, PageEvent::Title { text, .. } if text == "restored")),
            "the restore never committed: {kept:?}"
        );
        assert!(
            kept.iter().all(|event| match event {
                PageEvent::Title { text, .. } => text == "restored" || text == "base",
                _ => true,
            }),
            "the default document replaced the restore: {kept:?}"
        );
    }

    /// The titles the page reported, in order.
    fn titles(events: &[PageEvent]) -> Vec<String> {
        events
            .iter()
            .filter_map(|event| match event {
                PageEvent::Title { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// The tab's title follows the document's. The engine reported a title
    /// once, at load: a page that set `document.title` later (an unread
    /// count, a single-page app's route) kept its first title in the tab.
    /// Every change is reported, once per script turn however many writes
    /// the turn made, with the text `document.title` reads.
    #[test]
    fn a_title_script_changes_reaches_the_app_once_per_turn() {
        let page = page();
        let mut loaded = page.load_html("<title>  base \n title </title><p id=\"t\">x</p>");
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let mut events = poll_until(&page, Duration::from_secs(10), |events| !titles(events).is_empty());
        // (The load reports its title with the commit and again when it
        // finishes: let both arrive.)
        std::thread::sleep(Duration::from_millis(200));
        events.extend(page.poll());
        let at_load = titles(&events);
        assert!(
            !at_load.is_empty() && at_load.iter().all(|t| t == "base title"),
            "the title at load, as document.title reads it: {at_load:?}"
        );

        // Three writes in one turn: one report, of the last.
        let mut done = page.eval("document.title = 'one'; document.title = 'two'; document.title = '  three \\n four '; 0");
        assert!(wait_recv(&mut done, Duration::from_secs(10)).unwrap().is_ok());
        let events = poll_until(&page, Duration::from_secs(10), |events| titles(events).iter().any(|t| t == "three four"));
        assert_eq!(titles(&events), ["three four"]);

        // The element's text changed, not the property.
        let mut done = page.eval("document.querySelector('title').textContent = 'by element'; 0");
        assert!(wait_recv(&mut done, Duration::from_secs(10)).unwrap().is_ok());
        let events = poll_until(&page, Duration::from_secs(10), |events| !titles(events).is_empty());
        assert_eq!(titles(&events), ["by element"]);

        // From a timer, with no script call from the app.
        let mut done = page.eval("setTimeout(function () { document.title = 'later'; }, 30); 0");
        assert!(wait_recv(&mut done, Duration::from_secs(10)).unwrap().is_ok());
        let events = poll_until(&page, Duration::from_secs(10), |events| !titles(events).is_empty());
        assert_eq!(titles(&events), ["later"]);

        // A write that changes nothing reports nothing; removing the
        // element reports the empty title.
        let mut done = page.eval("document.title = 'later'; document.getElementById('t').textContent = 'y'; 0");
        assert!(wait_recv(&mut done, Duration::from_secs(10)).unwrap().is_ok());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(titles(&page.poll()), Vec::<String>::new());
        let mut done = page.eval("document.querySelector('title').remove(); 0");
        assert!(wait_recv(&mut done, Duration::from_secs(10)).unwrap().is_ok());
        let events = poll_until(&page, Duration::from_secs(10), |events| !titles(events).is_empty());
        assert_eq!(titles(&events), [""]);
    }

    #[test]
    fn the_first_commit_is_the_laid_out_frame() {
        let page = page();
        let mut loaded = page.load_html(
            r#"<html><body style="margin:0"><div style="height:30px;margin:6px 20px;background:#ff0000"></div></body></html>"#,
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let events = poll_until(&page, Duration::from_secs(5), |events| {
            events.iter().any(|event| matches!(event, PageEvent::Commit(_)))
        });
        let commits: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                PageEvent::Commit(commit) => Some(commit),
                _ => None,
            })
            .collect();
        assert!(!commits.is_empty(), "no frame was published: {events:?}");
        let first = commits[0];
        assert!(first.generation > 0, "generation {}", first.generation);
        assert!(first.nav_generation > 0, "nav {}", first.nav_generation);
        assert!(
            first.list.as_ref().is_some_and(|list| !list.commands.is_empty()),
            "the first frame had no display list"
        );
        assert!(
            has_color(first, 255, 0, 0),
            "the red band was not in the first frame: {:?}",
            solid_colors(first)
        );
    }

    #[test]
    fn a_frame_is_published_between_timer_tasks() {
        let page = page();
        let mut loaded = page.load_html(
            r#"<div id="t" style="width:80px;height:40px;background:#cccccc"></div>"#,
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let _ = poll_until(&page, Duration::from_secs(3), |events| {
            events.iter().any(|event| matches!(event, PageEvent::Commit(_)))
        });
        let _ = page.poll();
        let mut arm = page.eval(
            r#"setTimeout(function () {
                document.getElementById('t').style.background = '#00ff00';
                var end = Date.now() + 40;
                while (Date.now() < end) {}
            }, 0);
            setTimeout(function () {
                document.getElementById('t').style.background = '#0000ff';
            }, 0);
            'armed'"#,
        );
        assert!(wait_recv(&mut arm, Duration::from_secs(5)).unwrap().unwrap().contains("armed"));
        let mut saw_green = false;
        let mut blue_first = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !saw_green {
            for event in page.poll() {
                let PageEvent::Commit(commit) = event else { continue };
                let green = has_color(&commit, 0, 255, 0);
                let blue = has_color(&commit, 0, 0, 255);
                if blue && !saw_green {
                    blue_first = true;
                }
                if green {
                    saw_green = true;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(saw_green, "no frame was published between the timer tasks");
        assert!(!blue_first, "the later timer was painted before that frame");
    }

    /// The laid-out frame is published while the load is still waiting on a
    /// script, not only when the load returns.
    #[test]
    fn a_commit_is_published_while_the_load_is_still_waiting() {
        let (port, release, _seen) = serve(|path, release_flag| {
            if path == "/hold.js" {
                let start = Instant::now();
                while !release_flag.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(8) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return (200, "text/javascript", b"/* held */".to_vec());
            }
            (
                200,
                "text/html",
                br#"<html><body style="margin:0"><div style="height:30px;margin:6px 20px;background:#ff0000"></div><script src="/hold.js"></script></body></html>"#.to_vec(),
            )
        });
        let page = page();
        let _nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let events = poll_until(&page, Duration::from_secs(8), |events| {
            events.iter().any(|event| matches!(event, PageEvent::Commit(commit) if has_color(commit, 255, 0, 0)))
        });
        let commit = events.iter().find_map(|event| match event {
            PageEvent::Commit(commit) if has_color(commit, 255, 0, 0) => Some(commit),
            _ => None,
        });
        let Some(commit) = commit else {
            release.store(true, Ordering::Release);
            panic!("no laid-out frame while the load was waiting: {events:?}");
        };
        assert!(
            commit.list.as_ref().is_some_and(|list| !list.commands.is_empty()),
            "the frame during the load had no display list"
        );
        assert!(
            !events.iter().any(|event| {
                matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })
            }),
            "the frame arrived only when the load finished: {events:?}"
        );
        release.store(true, Ordering::Release);
        let finished = poll_until(&page, Duration::from_secs(8), |events| {
            events.iter().any(|event| {
                matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })
            })
        });
        assert!(
            finished.iter().any(|event| {
                matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })
            }),
            "the load never finished after the script was released"
        );
    }

    #[test]
    fn the_commit_carries_the_canvas_colour() {
        let page = page();
        let mut loaded = page.load_html(
            r#"<html><body style="margin:0;background:#112233"><p>x</p></body></html>"#,
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let events = poll_until(&page, Duration::from_secs(5), |events| {
            events.iter().any(|event| matches!(event, PageEvent::Commit(_)))
        });
        let commit = events.iter().find_map(|event| match event {
            PageEvent::Commit(commit) => Some(commit),
            _ => None,
        });
        let Some(commit) = commit else {
            panic!("no frame: {events:?}");
        };
        let canvas = commit.canvas;
        assert!((canvas[0] - 17.0 / 255.0).abs() < 0.02, "{canvas:?}");
        assert!((canvas[1] - 34.0 / 255.0).abs() < 0.02, "{canvas:?}");
        assert!((canvas[2] - 51.0 / 255.0).abs() < 0.02, "{canvas:?}");
        assert!((canvas[3] - 1.0).abs() < 0.02, "{canvas:?}");
    }

    /// No frame between two dark pages is white: the window clears to the
    /// commit's canvas colour before the page's list is drawn over it.
    #[test]
    fn no_frame_from_one_dark_page_to_the_next_has_a_white_canvas() {
        let page = page();
        let dark = "<!doctype html><style>html{background:#112233}body{color:#eee}</style><body><p>x</p>";
        let mut frames = Vec::new();
        for _ in 0..2 {
            let mut loaded = page.load_html(dark);
            assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
            let events = poll_until(&page, Duration::from_secs(5), |events| {
                events.iter().any(|event| matches!(event, PageEvent::Commit(_)))
            });
            frames.extend(events.iter().filter_map(|event| match event {
                PageEvent::Commit(commit) => Some((commit.list.is_some(), commit.canvas)),
                _ => None,
            }));
        }
        assert!(frames.len() >= 2, "{frames:?}");
        // The blank view before any page is the only white one.
        let first = frames.iter().position(|(list, _)| *list).expect("a painted frame");
        for (_, canvas) in &frames[first..] {
            assert!(canvas[0] < 0.1 && canvas[1] < 0.2 && canvas[2] < 0.3, "{frames:?}");
        }
    }

    /// The panel's network read, through the routing the window uses.
    fn read_network(page: &ContentThread, budget: Duration) -> Option<crate::DevtoolsNetwork> {
        let mut rx = page.devtools_ask(crate::DevtoolsQuery::Network);
        match wait_recv(&mut rx, budget) {
            Some(crate::DevtoolsAnswer::Network(network)) => Some(network),
            _ => None,
        }
    }

    #[test]
    fn a_fetch_response_is_recorded_while_the_page_thread_is_blocked() {
        // T7 acceptance (T7-design.md test 1): a fetch started before a
        // host-side block gets its response record while the page is still
        // blocked, read through the devtools service. On develop the request
        // is polled only by the page thread, so nothing is read or recorded
        // until the block ends.
        let (port, _release, _seen) = serve(|path, _release| {
            if path.starts_with("/slow") {
                std::thread::sleep(Duration::from_millis(200));
                return (200, "text/plain", b"ok".to_vec());
            }
            (200, "text/html", b"<p id=\"t\">ready</p>".to_vec())
        });
        let page = page();
        let _nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let loaded = poll_until(&page, Duration::from_secs(8), |events| {
            events.iter().any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. }))
        });
        assert!(
            loaded.iter().any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })),
            "the page never finished loading"
        );
        let mut attached = page.devtools_ask(crate::DevtoolsQuery::Attach(true));
        assert_eq!(wait_recv(&mut attached, Duration::from_secs(5)), Some(crate::DevtoolsAnswer::Done));
        let mut started = page.eval("fetch('/slow?token=SECRET'); 'started'");
        assert!(wait_recv(&mut started, Duration::from_secs(5)).unwrap().unwrap().contains("started"));
        let slow = |network: &crate::DevtoolsNetwork| {
            network.requests.iter().find(|r| r.url.ends_with("/slow")).cloned()
        };
        // The request record is made at request start, on the page.
        let deadline = Instant::now() + Duration::from_secs(2);
        let (start_doc, request) = loop {
            let network = read_network(&page, Duration::from_secs(1)).expect("no network answer");
            if let Some(request) = slow(&network) {
                break (network.doc, request);
            }
            assert!(Instant::now() < deadline, "the fetch never started: {network:?}");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(request.state, "pending", "the fetch ended before the block: {request:?}");
        assert!(!request.url.contains("SECRET"), "{request:?}");

        page.enqueue(PageCmd::Block(1_500));
        let mut behind = page.eval("1");
        let blocked_at = Instant::now();
        let mut answered = None;
        while blocked_at.elapsed() < Duration::from_millis(1_200) {
            let network = read_network(&page, Duration::from_millis(500)).expect("no network answer while blocked");
            if let Some(r) = slow(&network).filter(|r| r.state != "pending") {
                answered = Some((network.doc, r));
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            matches!(behind.try_recv(), Err(oneshot::error::TryRecvError::Empty)),
            "the page was not in its block when the record was read"
        );
        let (doc, response) = answered.expect("no response record while the page thread was blocked");
        assert_eq!(response.state, "response", "{response:?}");
        assert_eq!(response.status, Some(200));
        assert_eq!(doc, start_doc, "the record is not in the document the fetch started in");
        assert!(wait_recv(&mut behind, Duration::from_secs(5)).is_some());
    }

    /// A server whose `/hang` answers only when released (or after 10 s),
    /// and a loaded page from it with the panel attached.
    fn hanging_page() -> (ContentThread, u16, Arc<AtomicBool>) {
        let (port, release, _seen) = serve(|path, release| {
            if path.starts_with("/hang") {
                let until = Instant::now() + Duration::from_secs(10);
                while !release.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
                return (200, "text/plain", b"late".to_vec());
            }
            (200, "text/html", b"<p id=\"t\">ready</p>".to_vec())
        });
        let page = page();
        let _nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let loaded = poll_until(&page, Duration::from_secs(8), |events| {
            events.iter().any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. }))
        });
        assert!(loaded.iter().any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })));
        let mut attached = page.devtools_ask(crate::DevtoolsQuery::Attach(true));
        assert_eq!(wait_recv(&mut attached, Duration::from_secs(5)), Some(crate::DevtoolsAnswer::Done));
        let mut started = page.eval("fetch('/hang'); 'started'");
        assert!(wait_recv(&mut started, Duration::from_secs(5)).unwrap().unwrap().contains("started"));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !read_network(&page, Duration::from_secs(1))
            .is_some_and(|n| n.requests.iter().any(|r| r.url.ends_with("/hang")))
        {
            assert!(Instant::now() < deadline, "the fetch never started");
            std::thread::sleep(Duration::from_millis(5));
        }
        (page, port, release)
    }

    #[test]
    fn a_navigation_mid_flight_records_one_cancel_in_the_old_document() {
        // T7 test 2: the task is aborted; its guard records the cancel in
        // the document the request started in, never a response, and the
        // new document's list does not show it.
        let (page, port, release) = hanging_page();
        let old_doc = read_network(&page, Duration::from_secs(1)).unwrap().doc;
        let _nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/next.html")).unwrap());
        let loaded = poll_until(&page, Duration::from_secs(8), |events| {
            events.iter().any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. }))
        });
        assert!(loaded.iter().any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })));
        let inspector = page.devtools_inspector().unwrap();
        let hang_id = |records: &[crate::InspectorRecord]| {
            records.iter().find_map(|r| match &r.event {
                crate::InspectorEvent::Request { id, url, .. } if url.ends_with("/hang") => Some(*id),
                _ => None,
            })
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        let terminals = loop {
            let records = inspector.snapshot_since(0).records;
            let id = hang_id(&records).expect("the request record is gone");
            let terminals: Vec<_> = records
                .into_iter()
                .filter(|r| {
                    matches!(&r.event, crate::InspectorEvent::Response { id: i, .. } | crate::InspectorEvent::Failure { id: i, .. } if *i == id)
                })
                .collect();
            if !terminals.is_empty() || Instant::now() >= deadline {
                break terminals;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        // Let the server answer now: an aborted task writes nothing more.
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(terminals.len(), 1, "not exactly one terminal record: {terminals:?}");
        assert!(
            matches!(&terminals[0].event, crate::InspectorEvent::Failure { stage: crate::inspector::FailureStage::Cancelled, .. }),
            "{terminals:?}"
        );
        assert_eq!(terminals[0].doc, old_doc, "the cancel is not in the document the request started in");
        let records = inspector.snapshot_since(0).records;
        let id = hang_id(&records).unwrap();
        let after = records
            .iter()
            .filter(|r| matches!(&r.event, crate::InspectorEvent::Response { id: i, .. } | crate::InspectorEvent::Failure { id: i, .. } if *i == id))
            .count();
        assert_eq!(after, 1, "a record was written after the cancel");
        let network = read_network(&page, Duration::from_secs(1)).unwrap();
        assert_ne!(network.doc, old_doc);
        assert!(!network.requests.iter().any(|r| r.url.ends_with("/hang")), "the old page's request is listed: {network:?}");
    }

    #[test]
    fn a_navigation_mid_flight_closes_the_stream_the_server_sees() {
        // T7 test 2, the server's side (Prometheus nit, carried to T8): the
        // aborted task drops its connection, so the server reads EOF within
        // the T7a C4 bound (about 1 s) of the navigation.
        use std::io::{Read, Write};
        let listener = crate::test_server::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hang_seen = Arc::new(AtomicBool::new(false));
        let closed: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let (seen_for_server, closed_for_server) = (Arc::clone(&hang_seen), Arc::clone(&closed));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let (hang_seen, closed) = (Arc::clone(&seen_for_server), Arc::clone(&closed_for_server));
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 2048];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&request).to_string();
                    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    if path.starts_with("/hang") {
                        hang_seen.store(true, std::sync::atomic::Ordering::SeqCst);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(10)));
                        let until = Instant::now() + Duration::from_secs(10);
                        while Instant::now() < until {
                            match stream.read(&mut buf) {
                                Ok(0) => break,
                                Ok(_) => {}
                                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                                Err(_) => break,
                            }
                        }
                        if Instant::now() < until {
                            *closed.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
                        }
                        return;
                    }
                    let body = b"<p id=\"t\">ready</p>";
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(body);
                });
            }
        });
        let page = page();
        let complete = |events: &[PageEvent]| {
            events.iter().any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. }))
        };
        let _nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        assert!(complete(&poll_until(&page, Duration::from_secs(8), complete)));
        let mut started = page.eval("fetch('/hang'); 'started'");
        assert!(wait_recv(&mut started, Duration::from_secs(5)).unwrap().unwrap().contains("started"));
        let deadline = Instant::now() + Duration::from_secs(3);
        while !hang_seen.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the fetch never reached the server");
            std::thread::sleep(Duration::from_millis(5));
        }
        let navigated = Instant::now();
        let _nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/next.html")).unwrap());
        let deadline = navigated + Duration::from_secs(3);
        let closed_at = loop {
            if let Some(at) = *closed.lock().unwrap_or_else(|e| e.into_inner()) {
                break Some(at);
            }
            if Instant::now() >= deadline {
                break None;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let closed_at = closed_at.expect("the server never saw the stream close after the navigation");
        let after = closed_at.saturating_duration_since(navigated);
        assert!(after < Duration::from_secs(1), "the stream closed {after:?} after the navigation");
    }

    #[test]
    fn a_closed_view_frees_its_inspector_with_a_request_out() {
        // T7 test 3 (S5): the task holds the view's Inspector only until its
        // abort is processed. C4: within about a second of the close.
        let (page, _port, release) = hanging_page();
        let held = close_to_dead_inspector(page);
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(held < Duration::from_secs(1), "the closed view's Inspector was still held {held:?} after the close");
    }

    /// Drop `page` and time until its Inspector's last strong ref is gone
    /// (gives up at 5 s).
    fn close_to_dead_inspector(page: ContentThread) -> Duration {
        let weak = Arc::downgrade(&page.devtools_inspector().unwrap());
        let closed = Instant::now();
        drop(page);
        while weak.upgrade().is_some() && closed.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        closed.elapsed()
    }

    #[test]
    #[ignore = "receipt: C4 close latency over 10 runs, idle"]
    fn close_latency_receipt() {
        // T7a R1 delta (Atlas 6): the "beside a busy rustkit-net" figure is
        // dropped; nothing showed a body still in flight at the close.
        let mut idle = Vec::new();
        for _ in 0..10 {
            let (page, _port, release) = hanging_page();
            idle.push(close_to_dead_inspector(page));
            release.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        idle.sort();
        eprintln!(
            "C4 close->dead Weak idle: p50 {:.1} ms, max {:.1} ms, n {}",
            idle[idle.len() / 2].as_secs_f64() * 1e3,
            idle[idle.len() - 1].as_secs_f64() * 1e3,
            idle.len()
        );
    }

    #[test]
    #[ignore = "receipt: two heavy live pages loading at once in one process"]
    fn two_heavy_tabs_receipt() {
        // T7a D1: both views' script requests share the one rustkit-net
        // thread. Wall clock from navigate to load complete, each view, and
        // the script request records each made.
        let sites = ["https://www.cnn.com/", "https://www.yahoo.com/"];
        let started = Instant::now();
        let pages: Vec<_> = sites
            .iter()
            .map(|url| {
                let page = page();
                let mut attached = page.devtools_ask(crate::DevtoolsQuery::Attach(true));
                let _ = wait_recv(&mut attached, Duration::from_secs(5));
                let _nav = page.navigate(Url::parse(url).unwrap());
                page
            })
            .collect();
        let mut done: Vec<Option<Duration>> = vec![None; pages.len()];
        while done.iter().any(Option::is_none) && started.elapsed() < Duration::from_secs(90) {
            for (i, page) in pages.iter().enumerate() {
                if done[i].is_none()
                    && page
                        .poll()
                        .iter()
                        .any(|event| matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. }))
                {
                    done[i] = Some(started.elapsed());
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        for ((url, page), at) in sites.iter().zip(&pages).zip(&done) {
            let requests = read_network(page, Duration::from_secs(2)).map_or(0, |n| n.requests.len());
            eprintln!(
                "two tabs net_runtime: {url} load complete {} ({requests} network records listed)",
                at.map_or("not in 90 s".to_string(), |d| format!("{:.1} s", d.as_secs_f64()))
            );
        }
    }

    /// A plain `fetch` queued while a response is delivered, in the same
    /// turn as `location.href`, is handed to the network before the
    /// document can be replaced. That is h16's start beacon: not
    /// `sendBeacon` and not `keepalive`.
    #[test]
    fn a_fetch_queued_with_a_navigation_is_started_before_the_document_is_replaced() {
        let (port, _release, seen) = serve(|path, _release| {
            if path.starts_with("/tick") {
                return (200, "text/plain", b"go".to_vec());
            }
            if path.starts_with("/start") {
                return (200, "text/plain", b"started".to_vec());
            }
            (200, "text/html", b"<p id=\"t\">ready</p>".to_vec())
        });
        let page = page();
        let _nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap());
        let loaded = poll_until(&page, Duration::from_secs(8), |events| {
            events.iter().any(|event| {
                matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })
            })
        });
        assert!(
            loaded.iter().any(|event| {
                matches!(event, PageEvent::LoadState { state: LoadState::Complete, .. })
            }),
            "the page never finished loading"
        );
        let _ = page.poll();
        let mut armed = page.eval(
            "fetch('/tick').then(function (r) { return r.text(); }).then(function (reply) { \
                if (reply !== 'go') return; \
                fetch('/start'); \
                location.href = '/next.html'; \
             }); 'armed'",
        );
        assert!(wait_recv(&mut armed, Duration::from_secs(5)).unwrap().unwrap().contains("armed"));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut asked = false;
        while Instant::now() < deadline && !asked {
            for event in page.poll() {
                if let PageEvent::NavigateRequested { url, from_user, .. } = event {
                    if url.contains("next.html") {
                        assert!(!from_user, "a script navigation was the user's");
                        // Replace the document now, as the window does. A
                        // fetch that is still only queued dies with it.
                        let _ = page.navigate(
                            Url::parse(&format!("http://127.0.0.1:{port}/left.html")).unwrap(),
                        );
                        asked = true;
                        break;
                    }
                }
            }
            if !asked {
                std::thread::yield_now();
            }
        }
        assert!(asked, "the page never asked to navigate");
        std::thread::sleep(Duration::from_millis(100));
        let paths = seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(
            paths.iter().any(|path| path.starts_with("/start")),
            "the start fetch was not on the wire before the document was replaced: {paths:?}"
        );
    }

    #[test]
    fn a_user_click_keeps_its_origin() {
        let page = page();
        let mut loaded = page.load_html(
            r#"<a id="l" href="https://example.com/clicked" style="display:block;position:absolute;left:0;top:0;width:800px;height:600px">go</a>"#,
        );
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let _ = poll_until(&page, Duration::from_secs(3), |events| {
            events.iter().any(|event| matches!(event, PageEvent::Commit(_)))
        });
        let (reply, _rx) = tokio::sync::oneshot::channel();
        page.input(PageInput::Click {
            x: 20.0,
            y: 20.0,
            reply,
        });
        let events = poll_until(&page, Duration::from_secs(5), |events| {
            events
                .iter()
                .any(|event| matches!(event, PageEvent::NavigateRequested { url, .. } if url.contains("clicked")))
        });
        let found = events.iter().find_map(|event| match event {
            PageEvent::NavigateRequested { url, from_user, .. } if url.contains("clicked") => {
                Some(*from_user)
            }
            _ => None,
        });
        assert_eq!(found, Some(true), "the click was not the user's: {events:?}");
    }

    #[test]
    fn a_resize_during_a_timer_task_is_applied_at_the_next_yield() {
        let page = page();
        let mut loaded = page.load_html(r#"<div id="t" style="width:40px;height:40px;background:#cccccc"></div>"#);
        assert!(wait_recv(&mut loaded, Duration::from_secs(10)).unwrap().is_ok());
        let _ = poll_until(&page, Duration::from_secs(3), |events| {
            events.iter().any(|event| matches!(event, PageEvent::Commit(_)))
        });
        let mut arm = page.eval(
            r#"setTimeout(function () {
                var end = Date.now() + 40;
                while (Date.now() < end) {}
            }, 0);
            'armed'"#,
        );
        assert!(wait_recv(&mut arm, Duration::from_secs(5)).unwrap().unwrap().contains("armed"));
        std::thread::sleep(Duration::from_millis(10));
        page.resize(
            Bounds {
                x: 0,
                y: 0,
                width: 640,
                height: 480,
            },
            1.0,
        );
        let events = poll_until(&page, Duration::from_secs(3), |events| {
            events.iter().any(|event| {
                matches!(event, PageEvent::Commit(commit) if commit.laid_out_for.0 == 640)
            })
        });
        assert!(
            events.iter().any(|event| {
                matches!(event, PageEvent::Commit(commit) if commit.laid_out_for.0 == 640)
            }),
            "the resize was not laid out after the timer task yielded: {events:?}"
        );
    }

    #[test]
    fn native_stack_overflow_aborts_the_child_and_leaves_this_process() {
        if std::env::var_os("HIWAVE_OVERFLOW_CHILD").is_some() {
            let joined = std::thread::Builder::new()
                .name("overflow".into())
                .stack_size(128 * 1024)
                .spawn(|| smash(0))
                .expect("child thread")
                .join();
            // A caught panic is not the overflow we are looking for.
            let _ = joined;
            std::process::exit(0);
        }
        let status = std::process::Command::new(std::env::current_exe().expect("test exe"))
            .arg("content_thread::tests::native_stack_overflow_aborts_the_child_and_leaves_this_process")
            .arg("--exact")
            .env("HIWAVE_OVERFLOW_CHILD", "1")
            .env("RUST_BACKTRACE", "0")
            .status()
            .expect("child");
        assert!(!status.success(), "the overflowing child exited cleanly");
    }

    fn smash(depth: usize) -> usize {
        let frame = [0u8; 4096];
        let next = smash(depth + 1);
        next + frame[depth % frame.len()] as usize
    }
}
