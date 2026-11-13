//! Dedicated workers (STR-4). A worker is one OS thread with a JsRuntime of
//! its own: a Boa context cannot move between threads, and a worker must not
//! share the page's objects anyway. The page and the worker talk through
//! channels carrying strings; the page side (web_worker.js) drains the
//! worker's channel on the timer pump, so every page callback still runs on
//! the page thread.
//!
//! `terminate()` stops a worker that never returns through the view-control
//! interrupt word the page's own watchdog uses: Boa reads it at every call
//! and loop back-edge, so a `while (true) {}` ends. The same happens to every
//! worker of a page when its bindings are dropped (a navigation).

use rustkit_js::{JsRuntime, JsValue, ViewControl, Watchdog};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

const PRELUDE: &str = include_str!("worker_prelude.js");
const STRUCTURED_CLONE: &str = include_str!("structured_clone.js");

/// A worker's turn is bounded by the interrupt word, not by a budget.
const TURN_BUDGET: Duration = Duration::from_secs(60 * 60 * 24);

/// At most this many workers a page may have at once.
const MAX_WORKERS: usize = 64;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Names of workers whose threads have returned (tests read it).
#[cfg(test)]
pub(crate) static ENDED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// What the page sends a worker, on one channel so a worker that waits for one kind of answer
/// (`importScripts`) keeps the rest in order.
enum ToWorker {
    Message(String),
    /// The answer to `importScripts`.
    Reply(String),
    /// A network answer for the worker's own `fetch` / XHR bridge, as JSON.
    Net(String),
}

enum FromWorker {
    Message(String),
    /// The requests the worker's own network bridge queued, as a JSON array: the page performs them
    /// under its fetch policy and the shield, and answers with `Net`.
    Net(String),
    /// An uncaught error, as JSON `{m, f, l, c}`.
    Error(String),
    /// `importScripts`: the worker waits for the page's answer.
    Fetch { rid: u64, urls: String },
}

struct Handle {
    to: Sender<ToWorker>,
    from: Receiver<FromWorker>,
    control: Arc<ViewControl>,
    thread: JoinHandle<()>,
}

/// One page's workers. The host functions share it; the page's bindings
/// hold a [`Guard`], whose drop stops every worker (the JS context may keep
/// the host functions, and so this, alive past the page).
#[derive(Default)]
struct Registry {
    workers: RefCell<HashMap<u64, Handle>>,
    /// Terminated workers whose threads have not ended yet.
    ending: RefCell<Vec<JoinHandle<()>>>,
    /// When a message last crossed (either way): a worker that is talking is polled faster.
    active: Cell<Option<std::time::Instant>>,
}

/// How soon the live loop should look again while a worker runs and its page has no timer: quickly
/// while messages are crossing, slowly otherwise (an idle worker costs a wakeup every 25 ms).
const WAKE_BUSY_MS: f64 = 4.0;
const WAKE_IDLE_MS: f64 = 25.0;
const BUSY_FOR: Duration = Duration::from_millis(250);

impl Registry {
    /// Milliseconds until the page should pump its workers, or -1 with none running.
    fn wake_hint(&self) -> f64 {
        if self.workers.borrow().values().all(|h| h.thread.is_finished()) {
            return -1.0;
        }
        match self.active.get() {
            Some(at) if at.elapsed() < BUSY_FOR => WAKE_BUSY_MS,
            _ => WAKE_IDLE_MS,
        }
    }

    fn touch(&self) {
        self.active.set(Some(std::time::Instant::now()));
    }

    fn running(&self) -> usize {
        self.ending.borrow_mut().retain(|t| !t.is_finished());
        self.ending.borrow().len() + self.workers.borrow().values().filter(|h| !h.thread.is_finished()).count()
    }
}

impl Registry {
    fn stop_all(&self) {
        for (_, h) in self.workers.borrow_mut().drain() {
            h.control.stop_all();
            // `to` drops here, waking a worker that waits for a message. The
            // thread is not joined: the page must not wait on script.
            self.ending.borrow_mut().push(h.thread);
        }
    }
}

/// Stops the page's workers when the page's bindings go away.
pub struct Guard(Rc<Registry>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.stop_all();
    }
}

fn arg_str(args: &[JsValue], i: usize) -> String {
    match args.get(i) {
        Some(JsValue::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn arg_id(args: &[JsValue]) -> u64 {
    match args.first() {
        Some(JsValue::Number(n)) if *n >= 0.0 => *n as u64,
        _ => 0,
    }
}

fn item(m: FromWorker) -> Value {
    match m {
        FromWorker::Message(d) => json!({"k": "m", "d": d}),
        FromWorker::Net(q) => json!({"k": "n", "q": q}),
        FromWorker::Error(m) => json!({"k": "e", "m": m}),
        FromWorker::Fetch { rid, urls } => json!({"k": "f", "r": rid, "u": urls}),
    }
}

/// Install `__rustkit_worker_*` on the page runtime.
pub fn install(runtime: &mut JsRuntime) -> Result<Guard, rustkit_js::JsError> {
    let reg = Rc::new(Registry::default());

    // spawn(source, name, locationJson) -> id, 0 when refused
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_worker_spawn",
        3,
        Box::new(move |args| {
            if r.workers.borrow().len() >= MAX_WORKERS {
                return JsValue::Number(0.0);
            }
            let (source, name, loc) = (arg_str(args, 0), arg_str(args, 1), arg_str(args, 2));
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let (to, rx) = channel::<ToWorker>();
            let (tx, from) = channel();
            let control = Watchdog::shared().view_control();
            let c = control.clone();
            let thread = std::thread::Builder::new().name(format!("worker-{id}")).spawn(move || {
                #[cfg(test)]
                let label = name.clone();
                worker_main(source, name, loc, rx, tx, c);
                #[cfg(test)]
                ENDED.lock().unwrap_or_else(|e| e.into_inner()).push(label);
            });
            let Ok(thread) = thread else {
                return JsValue::Number(0.0);
            };
            r.touch();
            r.workers.borrow_mut().insert(id, Handle { to, from, control, thread });
            JsValue::Number(id as f64)
        }),
    )?;
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_worker_post",
        2,
        Box::new(move |args| {
            let (id, json) = (arg_id(args), arg_str(args, 1));
            if let Some(h) = r.workers.borrow().get(&id) {
                let _ = h.to.send(ToWorker::Message(json));
                r.touch();
            }
            JsValue::Undefined
        }),
    )?;
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_worker_net_reply",
        2,
        Box::new(move |args| {
            let (id, json) = (arg_id(args), arg_str(args, 1));
            if let Some(h) = r.workers.borrow().get(&id) {
                let _ = h.to.send(ToWorker::Net(json));
            }
            JsValue::Undefined
        }),
    )?;
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_worker_reply",
        3,
        Box::new(move |args| {
            let (id, json) = (arg_id(args), arg_str(args, 2));
            if let Some(h) = r.workers.borrow().get(&id) {
                let _ = h.to.send(ToWorker::Reply(json));
            }
            JsValue::Undefined
        }),
    )?;
    // poll(id) -> JSON array of {k:"m",d}|{k:"e",m}|{k:"f",r,u}, ended by
    // {k:"x"} once the worker has returned and been drained; "null" for an
    // unknown id.
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_worker_poll",
        1,
        Box::new(move |args| {
            let id = arg_id(args);
            let mut items = Vec::new();
            let finished = {
                let w = r.workers.borrow();
                let Some(h) = w.get(&id) else {
                    return JsValue::String("null".into());
                };
                // Read "finished" before draining, so nothing sent just
                // before the end is missed.
                let done = h.thread.is_finished();
                while let Ok(m) = h.from.try_recv() {
                    items.push(item(m));
                }
                if !items.is_empty() {
                    r.touch();
                }
                done
            };
            if finished {
                if let Some(h) = r.workers.borrow_mut().remove(&id) {
                    let _ = h.thread.join();
                }
                items.push(json!({"k": "x"}));
            }
            JsValue::String(Value::Array(items).to_string())
        }),
    )?;
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_worker_terminate",
        1,
        Box::new(move |args| {
            let id = arg_id(args);
            let removed = r.workers.borrow_mut().remove(&id);
            if let Some(h) = removed {
                h.control.stop_all();
                drop(h.to); // a worker waiting for a message wakes and ends
                r.ending.borrow_mut().push(h.thread);
            }
            JsValue::Undefined
        }),
    )?;
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_worker_wake",
        0,
        Box::new(move |_| JsValue::Number(r.wake_hint())),
    )?;
    runtime.register_host_function(
        "__rustkit_worker_running",
        0,
        {
            let r = reg.clone();
            Box::new(move |_| JsValue::Number(r.running() as f64))
        },
    )?;
    Ok(Guard(reg))
}

fn worker_main(
    source: String,
    name: String,
    location: String,
    rx: Receiver<ToWorker>,
    out: Sender<FromWorker>,
    control: Arc<ViewControl>,
) {
    let Ok(mut rt) = JsRuntime::new() else {
        let _ = out.send(FromWorker::Error("the worker's runtime failed to start".into()));
        return;
    };
    rt.set_view_control(Some(control.clone()));
    let stamp = Watchdog::shared().thread_stamp();
    let closed = Rc::new(Cell::new(false));
    // What arrived while `importScripts` waited for its answer.
    let rx = Rc::new(rx);
    let pending: Rc<RefCell<VecDeque<ToWorker>>> = Rc::default();
    {
        let tx = out.clone();
        let _ = rt.register_host_function(
            "__rk_worker_out",
            1,
            Box::new(move |args| {
                let _ = tx.send(FromWorker::Message(arg_str(args, 0)));
                JsValue::Undefined
            }),
        );
        let tx = out.clone();
        let _ = rt.register_host_function(
            "__rk_worker_error",
            1,
            Box::new(move |args| {
                let _ = tx.send(FromWorker::Error(arg_str(args, 0)));
                JsValue::Undefined
            }),
        );
        // importScripts: ask the page, then wait for its answer (or the end).
        let (tx, ctl, rx, pending) = (out.clone(), control.clone(), rx.clone(), pending.clone());
        let rid_counter = Cell::new(0u64);
        let _ = rt.register_host_function(
            "__rk_worker_fetch",
            1,
            Box::new(move |args| {
                let rid = rid_counter.get() + 1;
                rid_counter.set(rid);
                let _ = tx.send(FromWorker::Fetch { rid, urls: arg_str(args, 0) });
                loop {
                    if ctl.stops_all() {
                        return JsValue::String(String::new());
                    }
                    match rx.recv_timeout(Duration::from_millis(10)) {
                        Ok(ToWorker::Reply(r)) => return JsValue::String(r),
                        Ok(other) => pending.borrow_mut().push_back(other),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(_) => return JsValue::String(String::new()),
                    }
                }
            }),
        );
        let closed = closed.clone();
        let _ = rt.register_host_function(
            "__rk_worker_close",
            0,
            Box::new(move |_| {
                closed.set(true);
                JsValue::Undefined
            }),
        );
    }
    let quoted = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    let report = |e: String, control: &ViewControl| {
        if !control.stops_all() {
            let _ = out.send(FromWorker::Error(json!({"m": e, "f": "", "l": 0, "c": 0}).to_string()));
        }
    };

    rt.begin_turn(&stamp, TURN_BUDGET);
    let started = rt.evaluate_script(STRUCTURED_CLONE).is_ok()
        && rt.evaluate_script(PRELUDE).is_ok()
        && rt
            .evaluate_script(&format!("__rk_worker_setup({}, {})", quoted(&name), quoted(&location)))
            .is_ok();
    if started {
        // fetch, XMLHttpRequest, Headers, Request, Response, URL, Blob, streams and the text codecs:
        // the page's own scripts over a bridge of the worker's own, whose requests go to the page.
        install_network(&mut rt);
        if let Err(e) = rt.evaluate_script(&format!("__rk_worker_run({})", quoted(&source))) {
            report(e.to_string(), &control);
        }
        let _ = rt.run_jobs();
        forward_net(&mut rt, &out);
    } else {
        report("the worker scope failed to start".into(), &control);
    }
    rt.end_turn(&stamp);

    while started && !closed.get() && !control.stops_all() {
        // Sleep until a message arrives or the next timer is due.
        let wait = match rt.evaluate_script("__rk_worker_next()") {
            Ok(JsValue::Number(n)) if n >= 0.0 => Some(n as u64),
            _ => None,
        };
        let queued = pending.borrow_mut().pop_front();
        let message = match (queued, wait) {
            (Some(m), _) => Some(m),
            (None, None) => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => break,
            },
            (None, Some(0)) => None,
            (None, Some(ms)) => match rx.recv_timeout(Duration::from_millis(ms)) {
                Ok(m) => Some(m),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            },
        };
        rt.begin_turn(&stamp, TURN_BUDGET);
        let call = match message {
            Some(ToWorker::Message(json)) => Some(format!("__rk_worker_dispatch({})", quoted(&json))),
            Some(ToWorker::Net(json)) => Some(format!("__rustkit_net.deliver({})", quoted(&json))),
            Some(ToWorker::Reply(_)) | None => None,
        };
        if let Some(call) = call {
            if let Err(e) = rt.evaluate_script(&call) {
                report(e.to_string(), &control);
            }
            let _ = rt.run_jobs();
        }
        if !closed.get() {
            if let Err(e) = rt.evaluate_script("__rk_worker_run_due()") {
                report(e.to_string(), &control);
            }
            let _ = rt.run_jobs();
        }
        forward_net(&mut rt, &out);
        rt.end_turn(&stamp);
    }
}

/// Install the page's network surfaces in a worker's runtime. The scripts expect a `window`: it is
/// the worker's global for the length of the install and gone after (a worker has no `window`).
fn install_network(rt: &mut JsRuntime) {
    let _ = rt.evaluate_script("globalThis.window = globalThis;");
    let _ = rt.evaluate_with_host(include_str!("web_encoding.js"));
    // URL: the parser is a host function, registered with the script.
    let _ = crate::web_url::install(rt);
    for source in [
        include_str!("web_blob.js"),
        include_str!("web_streams.js"),
        include_str!("web_net_bridge.js"),
        include_str!("web_xhr.js"),
        include_str!("web_fetch.js"),
    ] {
        let _ = rt.evaluate_with_host(source);
    }
    let _ = rt.evaluate_script("delete globalThis.window;");
}

/// Send the page what the worker's bridge has queued since the last look.
fn forward_net(rt: &mut JsRuntime, out: &Sender<FromWorker>) {
    if let Ok(JsValue::String(queued)) =
        rt.evaluate_script("typeof __rustkit_net === 'object' ? __rustkit_net.take() : '[]'")
    {
        if queued != "[]" {
            let _ = out.send(FromWorker::Net(queued));
        }
    }
}
