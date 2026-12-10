//! BroadcastChannel's host side (HTML §9.6): one hub for the process, so a
//! message reaches every same-key channel of every page and frame, whichever
//! view it belongs to.
//!
//! A channel's key is chosen by the page side (web_broadcast.js): the storage
//! partition (the top-level origin), the origin and the channel's name. A
//! post appends `(channel, data, origin)` to the inbox of every OTHER open
//! channel with the sender's key, in channel creation order, and wakes the
//! live loop. Each realm drains its own inbox from the timer pump
//! (`__rk.broadcastPump`), so a message is always a task of the receiving
//! page, never a call inside the sender's script. `data` is a structured
//! clone's string (structured_clone.js): no object crosses realms.
//!
//! A realm's channels leave the hub when its bindings drop (a navigation,
//! a closed tab or frame): [`Guard`].

use rustkit_js::{JsRuntime, JsValue};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::rc::Rc;
use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock};

/// One realm's undelivered messages: `(channel id, data, origin)`.
type Inbox = Arc<Mutex<VecDeque<(u64, String, String)>>>;

/// At most this many messages wait in one realm's inbox; later ones are
/// dropped (a page that never yields cannot grow another page's memory).
const MAX_INBOX: usize = 4096;
/// At most this many messages a realm's pump delivers in one turn; the
/// rest wait, in order, for the next turns.
const MAX_ITEMS_PER_POLL: usize = 256;

struct Channel {
    key: String,
    inbox: Inbox,
}

#[derive(Default)]
struct Hub {
    next_id: u64,
    /// Open channels by id: ids grow, so this order is creation order.
    channels: BTreeMap<u64, Channel>,
}

fn hub() -> &'static Mutex<Hub> {
    static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
    HUB.get_or_init(|| Mutex::new(Hub { next_id: 1, ..Hub::default() }))
}

type Wake = Arc<dyn Fn() + Send + Sync>;

fn wake_slot() -> &'static Mutex<Option<Wake>> {
    static WAKE: OnceLock<Mutex<Option<Wake>>> = OnceLock::new();
    WAKE.get_or_init(|| Mutex::new(None))
}

/// What wakes the live loop after a post (the engine sets its live wake
/// here). Without one, tests run the receiving pages' turns themselves.
pub fn set_wake(wake: Wake) {
    *wake_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(wake);
}

fn wake() {
    let wake = wake_slot().lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(wake) = wake {
        wake();
    }
}

/// One realm's channels and inbox.
struct Registry {
    inbox: Inbox,
    open: RefCell<HashSet<u64>>,
}

impl Registry {
    fn close_all(&self) {
        let ids: Vec<u64> = self.open.borrow_mut().drain().collect();
        if ids.is_empty() {
            return;
        }
        let mut h = hub().lock().unwrap_or_else(|e| e.into_inner());
        for id in ids {
            h.channels.remove(&id);
        }
        drop(h);
        self.inbox.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Takes the realm's channels out of the hub when the realm's bindings go
/// away (the JS context may keep the host functions alive past the page).
pub struct Guard(Rc<Registry>);

impl Guard {
    /// Messages waiting for this realm's pump.
    pub fn pending(&self) -> usize {
        self.0.inbox.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.close_all();
    }
}

/// Tests: how many open channels' keys mention `needle` (an origin).
#[cfg(test)]
pub(crate) fn open_channels_with(needle: &str) -> usize {
    hub().lock().unwrap_or_else(|e| e.into_inner()).channels.values().filter(|c| c.key.contains(needle)).count()
}

fn arg_str(args: &[JsValue], i: usize) -> String {
    match args.get(i) {
        Some(JsValue::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn arg_id(args: &[JsValue], i: usize) -> u64 {
    match args.get(i) {
        Some(JsValue::Number(n)) if *n >= 1.0 => *n as u64,
        _ => 0,
    }
}

/// Install `__rustkit_bc_*` on a realm's runtime.
pub fn install(runtime: &mut JsRuntime) -> Result<Guard, rustkit_js::JsError> {
    let reg = Rc::new(Registry { inbox: Arc::new(Mutex::new(VecDeque::new())), open: RefCell::new(HashSet::new()) });

    // open(key) -> channel id
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_bc_open",
        1,
        Box::new(move |args| {
            let key = arg_str(args, 0);
            let mut h = hub().lock().unwrap_or_else(|e| e.into_inner());
            let id = h.next_id;
            h.next_id += 1;
            h.channels.insert(id, Channel { key, inbox: r.inbox.clone() });
            r.open.borrow_mut().insert(id);
            JsValue::Number(id as f64)
        }),
    )?;

    // post(id, data, origin): every other open channel with the sender's key.
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_bc_post",
        3,
        Box::new(move |args| {
            let (id, data, origin) = (arg_id(args, 0), arg_str(args, 1), arg_str(args, 2));
            if !r.open.borrow().contains(&id) {
                return JsValue::Undefined;
            }
            let mut delivered = false;
            {
                let h = hub().lock().unwrap_or_else(|e| e.into_inner());
                let Some(key) = h.channels.get(&id).map(|c| c.key.clone()) else {
                    return JsValue::Undefined;
                };
                for (&to, ch) in h.channels.iter() {
                    if to == id || ch.key != key {
                        continue;
                    }
                    let mut q = ch.inbox.lock().unwrap_or_else(|e| e.into_inner());
                    if q.len() < MAX_INBOX {
                        q.push_back((to, data.clone(), origin.clone()));
                        delivered = true;
                    }
                }
            }
            if delivered {
                wake();
            }
            JsValue::Undefined
        }),
    )?;

    // close(id)
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_bc_close",
        1,
        Box::new(move |args| {
            let id = arg_id(args, 0);
            if r.open.borrow_mut().remove(&id) {
                hub().lock().unwrap_or_else(|e| e.into_inner()).channels.remove(&id);
                // What was queued for it is not delivered (HTML: a closed channel gets no message).
                r.inbox.lock().unwrap_or_else(|e| e.into_inner()).retain(|(to, _, _)| *to != id);
            }
            JsValue::Undefined
        }),
    )?;

    // poll() -> JSON [[id, data, origin], ...], at most MAX_ITEMS_PER_POLL
    let r = reg.clone();
    runtime.register_host_function(
        "__rustkit_bc_poll",
        0,
        Box::new(move |_| {
            let mut q = r.inbox.lock().unwrap_or_else(|e| e.into_inner());
            if q.is_empty() {
                return JsValue::String("[]".into());
            }
            let n = q.len().min(MAX_ITEMS_PER_POLL);
            let items: Vec<Value> = q.drain(..n).map(|(id, d, o)| json!([id, d, o])).collect();
            JsValue::String(Value::Array(items).to_string())
        }),
    )?;

    Ok(Guard(reg))
}
