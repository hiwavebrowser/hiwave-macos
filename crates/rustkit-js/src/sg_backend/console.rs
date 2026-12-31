//! Full WHATWG Console namespace, side-effect-free value formatting, live delivery with rate cap,
//! bounded pending queue, redaction, and shape handler for the Striped Gorilla backend.

use super::events::{describe_value, error_frames, page_frames, redacted_value};
use super::host::SgHostState;
use crate::types::{ConsoleHandler, ConsoleLive, ConsoleStacks, LogLevel, ScriptPosition};
use sg_store::HeapStore;
use sg_vm::{Args, Class, Halt, Local, Scope};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_LABELS: usize = 1024;
const MAX_CONSOLE_PENDING: usize = 1024;
const MAX_CONSOLE_LIVE: u32 = 200;
const MAX_ARGS: usize = 256;
const MAX_CHARS: usize = 16 * 1024;

type ConsoleCall = (LogLevel, String, Option<String>, Option<ScriptPosition>, ConsoleStacks);

#[derive(Default)]
pub(crate) struct SgConsoleState {
    capturing: Cell<bool>,
    redacted: Cell<bool>,
    handler: RefCell<Option<Arc<ConsoleHandler>>>,
    shape_handler: RefCell<Option<Arc<ConsoleHandler>>>,
    live: RefCell<Option<Arc<ConsoleLive>>>,
    live_window: Cell<(Option<Instant>, u32)>,
    capped: Cell<bool>,
    dropped: Cell<u64>,
    held: RefCell<Option<Arc<AtomicUsize>>>,
    pending: RefCell<VecDeque<ConsoleCall>>,
    counts: RefCell<HashMap<String, u64>>,
    timers: RefCell<HashMap<String, Instant>>,
}

impl SgConsoleState {
    pub(crate) fn set_handler(&self, handler: Arc<ConsoleHandler>) {
        *self.handler.borrow_mut() = Some(handler);
        self.capturing.set(true);
    }

    pub(crate) fn set_shape_handler(&self, handler: Arc<ConsoleHandler>) {
        *self.shape_handler.borrow_mut() = Some(handler);
    }

    pub(crate) fn set_live(&self, live: Option<Arc<ConsoleLive>>) {
        *self.live.borrow_mut() = live;
    }

    pub(crate) fn set_redaction(&self, on: bool) {
        self.redacted.set(on);
    }

    pub(crate) fn set_held_counter(&self, counter: Option<Arc<AtomicUsize>>) {
        if let Some(ref c) = counter {
            c.store(self.pending.borrow().len(), Ordering::Relaxed);
        }
        *self.held.borrow_mut() = counter;
    }

    fn note_held(&self, n: usize) {
        if let Some(held) = self.held.borrow().as_ref() {
            held.store(n, Ordering::Relaxed);
        }
    }

    fn live_slot(&self) -> bool {
        let now = Instant::now();
        let (start, n) = match self.live_window.get() {
            (Some(start), n) if now.saturating_duration_since(start) < Duration::from_secs(1) => (start, n),
            _ => (now, 0),
        };
        let ok = n < MAX_CONSOLE_LIVE;
        self.live_window.set((Some(start), n + u32::from(ok)));
        ok
    }

    fn take_counted(&self) -> (u64, Vec<ConsoleCall>, bool) {
        let calls = self.pending.borrow_mut().drain(..).collect();
        self.note_held(0);
        (self.dropped.replace(0), calls, self.capped.replace(false))
    }

    pub(crate) fn flush(&self) {
        let Some(handler) = self.handler.borrow().clone() else {
            return;
        };
        let shapes = self.shape_handler.borrow().clone();
        let (dropped, calls, capped) = self.take_counted();
        if dropped == 0 && calls.is_empty() {
            return;
        }
        deliver_console(&handler, shapes.as_ref(), dropped, calls, capped);
    }

    pub(crate) fn record(
        &self,
        level: LogLevel,
        msg: String,
        shape: Option<String>,
        at: Option<ScriptPosition>,
        stacks: ConsoleStacks,
    ) {
        if !self.capturing.get() {
            return;
        }
        let call = (level, msg, shape, at, stacks);
        let wanted_live = self.live.borrow().as_ref().is_some_and(|pred| pred());
        if wanted_live && self.live_slot() {
            let handler = self.handler.borrow().clone();
            let shapes = self.shape_handler.borrow().clone();
            if let Some(handler) = handler {
                let (dropped, mut calls, capped) = self.take_counted();
                calls.push(call);
                deliver_console(&handler, shapes.as_ref(), dropped, calls, capped);
                return;
            }
        }
        self.capped.set(wanted_live);
        let mut pending = self.pending.borrow_mut();
        if pending.len() >= MAX_CONSOLE_PENDING {
            pending.pop_front();
            self.dropped.set(self.dropped.get() + 1);
        }
        pending.push_back(call);
        self.note_held(pending.len());
    }

    pub(crate) fn emit_values(&self, cx: &Scope<'_, HeapStore>, args: &Args<'_>, level: LogLevel, values: &[Local<'_>]) {
        if !self.capturing.get() {
            return;
        }
        let msg = if self.redacted.get() {
            join_locals(values, |v| redacted_value(cx, v))
        } else {
            join_locals(values, |v| describe_value(cx, v))
        };
        let shape = self
            .shape_handler
            .borrow()
            .is_some()
            .then(|| join_locals(values, |v| redacted_value(cx, v)));
        let at = caller_position(args, false);
        self.record(level, msg, shape, at, stacks_of(cx, level, values));
    }

    pub(crate) fn emit_prefixed(
        &self,
        cx: &Scope<'_, HeapStore>,
        args: &Args<'_>,
        level: LogLevel,
        head: &str,
        head_redacted: Option<&str>,
        rest: &[Local<'_>],
    ) {
        if !self.capturing.get() {
            return;
        }
        let format_line = |prefix: &str, mut describe: Box<dyn FnMut(Local<'_>) -> String + '_>| {
            let mut line = String::from(prefix);
            for arg in rest.iter().take(MAX_ARGS.saturating_sub(1)) {
                line.push(' ');
                line.push_str(&describe(*arg));
                if line.len() >= MAX_CHARS {
                    line.truncate(line.floor_char_boundary(MAX_CHARS));
                    break;
                }
            }
            line
        };
        let msg = if self.redacted.get() {
            let p = head_redacted.unwrap_or(head);
            format_line(p, Box::new(|v| redacted_value(cx, v)))
        } else {
            format_line(head, Box::new(|v| describe_value(cx, v)))
        };
        let shape = self.shape_handler.borrow().is_some().then(|| {
            let p = head_redacted.unwrap_or(head);
            format_line(p, Box::new(|v| redacted_value(cx, v)))
        });
        let at = caller_position(args, false);
        self.record(level, msg, shape, at, stacks_of(cx, level, rest));
    }
}

/// The stacks of a `console.error`, while somebody reads the page's errors: where it was called, and where the first
/// error among its arguments was made.
fn stacks_of(cx: &Scope<'_, HeapStore>, level: LogLevel, values: &[Local<'_>]) -> ConsoleStacks {
    let Some(state) = cx.host_state::<SgHostState>().filter(|state| matches!(level, LogLevel::Error) && state.diag.error_reports_on.get()) else {
        return ConsoleStacks::default();
    };
    let names = state.diag.keep_text.get();
    let error = values.iter().take(MAX_ARGS).find(|v| cx.is_object(**v) && cx.class(**v) == Class::Error);
    ConsoleStacks {
        caller: page_frames(&cx.vm().current_frames(), names).0,
        error: error.map(|error| error_frames(cx, *error, names, true).0).unwrap_or_default(),
    }
}

fn deliver_console(
    handler: &ConsoleHandler,
    shapes: Option<&Arc<ConsoleHandler>>,
    dropped: u64,
    calls: Vec<ConsoleCall>,
    capped: bool,
) {
    if dropped > 0 {
        let cause = if capped { "; console rate cap" } else { "" };
        let line = format!("{dropped} console calls dropped (more than {MAX_CONSOLE_PENDING} held{cause})");
        let none = ConsoleStacks::default();
        handler(LogLevel::Warn, &line, None, &none);
        if let Some(shapes) = shapes {
            shapes(LogLevel::Warn, &line, None, &none);
        }
    }
    for (level, msg, shape, at, stack) in calls {
        handler(level, &msg, at.as_ref(), &stack);
        if let (Some(shapes), Some(shape)) = (shapes, shape) {
            shapes(level, &shape, at.as_ref(), &stack);
        }
    }
}

fn join_locals(values: &[Local<'_>], mut describe: impl FnMut(Local<'_>) -> String) -> String {
    let mut line = String::new();
    for (i, arg) in values.iter().take(MAX_ARGS).enumerate() {
        if i > 0 {
            line.push(' ');
        }
        line.push_str(&describe(*arg));
        if line.len() >= MAX_CHARS {
            line.truncate(line.floor_char_boundary(MAX_CHARS));
            break;
        }
    }
    line
}

/// Innermost script call site for `console.*` (or embedder queries when `skip_unnamed` is true).
/// Never climbs past anonymous page code (`eval`, `new Function`) when `skip_unnamed` is false.
pub(crate) fn caller_position(args: &Args<'_>, skip_unnamed: bool) -> Option<ScriptPosition> {
    let mut depth = 0;
    while let Some(origin) = args.frame_script_origin(depth) {
        let is_named_page = origin.withheld.is_some() && !origin.name.is_empty();
        if is_named_page {
            let pos = args.frame_position(depth)?;
            return Some(ScriptPosition {
                path: origin.name.to_string(),
                line: pos.line,
                column: pos.column,
            });
        }
        if !skip_unnamed {
            return None;
        }
        depth += 1;
    }
    None
}

fn collect_args<'s>(args: &Args<'s>, from: usize) -> Vec<Local<'s>> {
    (from..args.len()).map(|i| args.get(i)).collect()
}

fn label_arg(cx: &Scope<'_, HeapStore>, args: &Args<'_>) -> String {
    if args.is_empty() || cx.is_undefined(args.get(0)) {
        return "default".to_owned();
    }
    describe_value(cx, args.get(0))
}

pub(crate) fn console_log_level<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>, level: LogLevel) -> Result<Local<'s>, Halt> {
    if let Some(state) = cx.host_state::<SgHostState>() {
        let vals = collect_args(&args, 0);
        state.console_state.emit_values(cx, &args, level, &vals);
    }
    Ok(cx.undefined())
}

pub(crate) fn c_assert<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if !args.is_empty() && cx.to_boolean(args.get(0)) {
        return Ok(cx.undefined());
    }
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    if args.len() > 1 && cx.is_string(args.get(1)) {
        let first = String::from_utf16_lossy(&cx.units(args.get(1)));
        let head = format!("Assertion failed: {first}");
        let head_redacted = format!("<string len={}>", head.chars().count());
        let rest = collect_args(&args, 2);
        state.console_state.emit_prefixed(cx, &args, LogLevel::Error, &head, Some(&head_redacted), &rest);
    } else {
        let rest = collect_args(&args, 1);
        let head_redacted = format!("<string len={}>", "Assertion failed".len());
        state
            .console_state
            .emit_prefixed(cx, &args, LogLevel::Error, "Assertion failed", Some(&head_redacted), &rest);
    }
    Ok(cx.undefined())
}

pub(crate) fn c_table<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if let Some(state) = cx.host_state::<SgHostState>() {
        let vals: Vec<_> = (0..args.len().min(1)).map(|i| args.get(i)).collect();
        state.console_state.emit_values(cx, &args, LogLevel::Log, &vals);
    }
    Ok(cx.undefined())
}

pub(crate) fn c_dir<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    c_table(cx, args)
}

pub(crate) fn c_dirxml<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    console_log_level(cx, args, LogLevel::Log)
}

pub(crate) fn c_trace<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    console_log_level(cx, args, LogLevel::Log)
}

pub(crate) fn c_group<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if !args.is_empty() {
        return console_log_level(cx, args, LogLevel::Log);
    }
    Ok(cx.undefined())
}

pub(crate) fn c_noop<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Ok(cx.undefined())
}

pub(crate) fn c_count<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    if !state.console_state.capturing.get() {
        return Ok(cx.undefined());
    }
    let label = label_arg(cx, &args);
    let n = {
        let mut counts = state.console_state.counts.borrow_mut();
        if counts.len() >= MAX_LABELS && !counts.contains_key(&label) {
            return Ok(cx.undefined());
        }
        let n = counts.entry(label.clone()).or_insert(0);
        *n += 1;
        *n
    };
    let head = format!("{label}: {n}");
    let head_redacted = format!("<string len={}>", head.chars().count());
    state.console_state.emit_prefixed(cx, &args, LogLevel::Info, &head, Some(&head_redacted), &[]);
    Ok(cx.undefined())
}

pub(crate) fn c_count_reset<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    if !state.console_state.capturing.get() {
        return Ok(cx.undefined());
    }
    let label = label_arg(cx, &args);
    let found = if let Some(n) = state.console_state.counts.borrow_mut().get_mut(&label) {
        *n = 0;
        true
    } else {
        false
    };
    if !found {
        let head = format!("Count for '{label}' does not exist");
        let head_redacted = format!("<string len={}>", head.chars().count());
        state.console_state.emit_prefixed(cx, &args, LogLevel::Warn, &head, Some(&head_redacted), &[]);
    }
    Ok(cx.undefined())
}

pub(crate) fn c_time<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    if !state.console_state.capturing.get() {
        return Ok(cx.undefined());
    }
    let label = label_arg(cx, &args);
    let dup = {
        let mut timers = state.console_state.timers.borrow_mut();
        if timers.contains_key(&label) {
            true
        } else {
            if timers.len() < MAX_LABELS {
                timers.insert(label.clone(), Instant::now());
            }
            false
        }
    };
    if dup {
        let head = format!("Timer '{label}' already exists");
        let head_redacted = format!("<string len={}>", head.chars().count());
        state.console_state.emit_prefixed(cx, &args, LogLevel::Warn, &head, Some(&head_redacted), &[]);
    }
    Ok(cx.undefined())
}

pub(crate) fn c_time_log<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    if !state.console_state.capturing.get() {
        return Ok(cx.undefined());
    }
    let label = label_arg(cx, &args);
    let started = state.console_state.timers.borrow().get(&label).copied();
    match started {
        Some(start) => {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let head = format!("{label}: {ms:.3}ms");
            let head_redacted = format!("<string len={}>", head.chars().count());
            let rest = collect_args(&args, 1);
            state.console_state.emit_prefixed(cx, &args, LogLevel::Info, &head, Some(&head_redacted), &rest);
        }
        None => {
            let head = format!("Timer '{label}' does not exist");
            let head_redacted = format!("<string len={}>", head.chars().count());
            state.console_state.emit_prefixed(cx, &args, LogLevel::Warn, &head, Some(&head_redacted), &[]);
        }
    }
    Ok(cx.undefined())
}

pub(crate) fn c_time_end<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    if !state.console_state.capturing.get() {
        return Ok(cx.undefined());
    }
    let label = label_arg(cx, &args);
    let started = state.console_state.timers.borrow_mut().remove(&label);
    match started {
        Some(start) => {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let head = format!("{label}: {ms:.3}ms");
            let head_redacted = format!("<string len={}>", head.chars().count());
            state.console_state.emit_prefixed(cx, &args, LogLevel::Info, &head, Some(&head_redacted), &[]);
        }
        None => {
            let head = format!("Timer '{label}' does not exist");
            let head_redacted = format!("<string len={}>", head.chars().count());
            state.console_state.emit_prefixed(cx, &args, LogLevel::Warn, &head, Some(&head_redacted), &[]);
        }
    }
    Ok(cx.undefined())
}
