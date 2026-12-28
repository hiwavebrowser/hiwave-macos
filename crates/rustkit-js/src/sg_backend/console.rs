//! Full Console namespace methods (`assert`, `count`, `countReset`, `time`, `timeLog`, `timeEnd`, `table`, `dir`, `dirxml`, `trace`, `group`, `groupCollapsed`, `groupEnd`, `clear`) for the SG backend (`P2-4`).

use super::host::{emit_console, SgHostState};
use crate::types::LogLevel;
use sg_store::HeapStore;
use sg_vm::{Args, Halt, Local, Scope};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

const MAX_LABELS: usize = 1024;

#[derive(Default)]
pub(crate) struct SgConsoleState {
    counts: RefCell<HashMap<String, u64>>,
    timers: RefCell<HashMap<String, Instant>>,
}

fn label_arg(cx: &Scope<'_, HeapStore>, args: &Args<'_>) -> String {
    if args.is_empty() || cx.is_undefined(args.get(0)) {
        return "default".to_owned();
    }
    cx.to_units(args.get(0))
        .map(|u| String::from_utf16_lossy(&u))
        .unwrap_or_else(|_| "default".to_owned())
}

fn join_args(cx: &Scope<'_, HeapStore>, args: &Args<'_>, from: usize) -> String {
    let mut parts = Vec::with_capacity(args.len().saturating_sub(from));
    for i in from..args.len() {
        let s = cx.to_units(args.get(i)).map(|u| String::from_utf16_lossy(&u)).unwrap_or_default();
        parts.push(s);
    }
    parts.join(" ")
}

pub(crate) fn c_assert<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if !args.is_empty() && cx.to_boolean(args.get(0)) {
        return Ok(cx.undefined());
    }
    let rest = join_args(cx, &args, 1);
    let msg = if rest.is_empty() {
        "Assertion failed".to_owned()
    } else {
        format!("Assertion failed: {rest}")
    };
    emit_console(cx, LogLevel::Error, msg);
    Ok(cx.undefined())
}

pub(crate) fn c_table<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let msg = if args.is_empty() {
        String::new()
    } else {
        cx.to_units(args.get(0)).map(|u| String::from_utf16_lossy(&u)).unwrap_or_default()
    };
    emit_console(cx, LogLevel::Log, msg);
    Ok(cx.undefined())
}

pub(crate) fn c_dir<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    c_table(cx, args)
}

pub(crate) fn c_dirxml<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    emit_console(cx, LogLevel::Log, join_args(cx, &args, 0));
    Ok(cx.undefined())
}

pub(crate) fn c_trace<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    emit_console(cx, LogLevel::Log, join_args(cx, &args, 0));
    Ok(cx.undefined())
}

pub(crate) fn c_group<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    if !args.is_empty() {
        emit_console(cx, LogLevel::Log, join_args(cx, &args, 0));
    }
    Ok(cx.undefined())
}

pub(crate) fn c_noop<'s>(cx: &'s Scope<'_, HeapStore>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    Ok(cx.undefined())
}

pub(crate) fn c_count<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let label = label_arg(cx, &args);
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let n = {
        let mut counts = state.console_state.counts.borrow_mut();
        if counts.len() >= MAX_LABELS && !counts.contains_key(&label) {
            return Ok(cx.undefined());
        }
        let n = counts.entry(label.clone()).or_insert(0);
        *n += 1;
        *n
    };
    emit_console(cx, LogLevel::Info, format!("{label}: {n}"));
    Ok(cx.undefined())
}

pub(crate) fn c_count_reset<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let label = label_arg(cx, &args);
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let found = if let Some(n) = state.console_state.counts.borrow_mut().get_mut(&label) {
        *n = 0;
        true
    } else {
        false
    };
    if !found {
        emit_console(cx, LogLevel::Warn, format!("Count for '{label}' does not exist"));
    }
    Ok(cx.undefined())
}

pub(crate) fn c_time<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let label = label_arg(cx, &args);
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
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
        emit_console(cx, LogLevel::Warn, format!("Timer '{label}' already exists"));
    }
    Ok(cx.undefined())
}

pub(crate) fn c_time_log<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let label = label_arg(cx, &args);
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let started = state.console_state.timers.borrow().get(&label).copied();
    match started {
        Some(start) => {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let extra = join_args(cx, &args, 1);
            let msg = if extra.is_empty() {
                format!("{label}: {ms:.3} ms")
            } else {
                format!("{label}: {ms:.3} ms {extra}")
            };
            emit_console(cx, LogLevel::Info, msg);
        }
        None => emit_console(cx, LogLevel::Warn, format!("Timer '{label}' does not exist")),
    }
    Ok(cx.undefined())
}

pub(crate) fn c_time_end<'s>(cx: &'s Scope<'_, HeapStore>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let label = label_arg(cx, &args);
    let Some(state) = cx.host_state::<SgHostState>() else { return Ok(cx.undefined()) };
    let started = state.console_state.timers.borrow_mut().remove(&label);
    match started {
        Some(start) => {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            emit_console(cx, LogLevel::Info, format!("{label}: {ms:.3} ms"));
        }
        None => emit_console(cx, LogLevel::Warn, format!("Timer '{label}' does not exist")),
    }
    Ok(cx.undefined())
}
