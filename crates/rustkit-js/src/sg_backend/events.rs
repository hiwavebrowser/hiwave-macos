//! Error and `unhandledrejection`/`rejectionhandled` event dispatch and diagnostics for the SG backend (`P0-3`).

use crate::limits::ExecutionDeadline;
use crate::types::{ErrorReport, ScriptPosition};
use sg_store::HeapStore;
use sg_vm::{Class, Halt, Kind, Local, Persistent, RealmId as SgRealmId, Scope, ScriptOrigin, ThrowFrame, ThrowSite, Vm};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

const MAX_SCRIPTS: usize = 4096;
const MAX_REPORTS: usize = 256;
const MAX_REJECTION_REPORTS: usize = 10_000;
const MAX_REPORTED_TEXTS: usize = 1024;
const MAX_UNSUPPORTED: usize = 64;
const MAX_REJECTION_ROUNDS: usize = 16;

struct ScriptEntry {
    realm: usize,
    url: String,
    muted: bool,
}

enum Told {
    Nothing,
    At { file: String, line: u32, column: u32 },
}

pub(crate) struct SgDiag {
    pub(crate) error_reports_on: Cell<bool>,
    pub(crate) keep_text: Cell<bool>,
    pub(crate) error_events: Cell<bool>,
    pub(crate) rejection_events: Cell<bool>,
    pub(crate) announcing_error: Cell<bool>,
    pub(crate) announcing_rejections: Cell<bool>,
    pub(crate) tracks_rejections: Rc<Cell<bool>>,
    scripts: RefCell<HashMap<String, Vec<ScriptEntry>>>,
    script_count: Cell<usize>,
    documents: RefCell<HashMap<usize, String>>,
    reports: RefCell<VecDeque<ErrorReport>>,
    rejection_reports: RefCell<VecDeque<ErrorReport>>,
    reported_texts: RefCell<VecDeque<String>>,
    unsupported: RefCell<Vec<(String, String, u64, Option<ScriptPosition>)>>,
    /// Maps `sg_vm::RealmId.0` -> `rustkit_js::RealmId.0`.
    pub(crate) realm_map: RefCell<HashMap<u16, usize>>,
    /// Maps `rustkit_js::RealmId.0` -> realm's pinned `__rk` host object.
    pub(crate) realm_hosts: RefCell<HashMap<usize, Persistent>>,
    pub(crate) current_realm: Cell<usize>,
}

impl SgDiag {
    pub(crate) fn new(tracks_rejections: Rc<Cell<bool>>) -> Self {
        Self {
            error_reports_on: Cell::new(false),
            keep_text: Cell::new(false),
            error_events: Cell::new(false),
            rejection_events: Cell::new(false),
            announcing_error: Cell::new(false),
            announcing_rejections: Cell::new(false),
            tracks_rejections,
            scripts: RefCell::default(),
            script_count: Cell::new(0),
            documents: RefCell::default(),
            reports: RefCell::default(),
            rejection_reports: RefCell::default(),
            reported_texts: RefCell::default(),
            unsupported: RefCell::default(),
            realm_map: RefCell::default(),
            realm_hosts: RefCell::default(),
            current_realm: Cell::new(0),
        }
    }

    pub(crate) fn sync_tracking(&self, vm: &Vm<HeapStore>) {
        let on = self.rejection_events.get() || self.error_reports_on.get();
        self.tracks_rejections.set(on);
        if !on {
            let _ = sg_builtins::clear_rejections(vm);
        }
    }

    pub(crate) fn set_error_reports(&self, vm: &Vm<HeapStore>, on: bool, keep_text: bool) {
        self.error_reports_on.set(on);
        self.keep_text.set(keep_text);
        self.sync_tracking(vm);
    }

    pub(crate) fn set_rejection_events(&self, vm: &Vm<HeapStore>, on: bool) {
        self.rejection_events.set(on);
        self.sync_tracking(vm);
    }

    pub(crate) fn set_error_events(&self, on: bool) {
        self.error_events.set(on);
    }

    pub(crate) fn register_script(&self, realm: usize, name: &str, url: &str, muted: bool) {
        let mut scripts = self.scripts.borrow_mut();
        if let Some(entry) = scripts.get_mut(name).and_then(|v| v.iter_mut().find(|e| e.realm == realm)) {
            entry.url = url.to_owned();
            entry.muted = muted;
            return;
        }
        if self.script_count.get() >= MAX_SCRIPTS {
            return;
        }
        self.script_count.set(self.script_count.get() + 1);
        scripts.entry(name.to_owned()).or_default().push(ScriptEntry {
            realm,
            url: url.to_owned(),
            muted,
        });
    }

    pub(crate) fn set_document_url(&self, realm: usize, url: &str) {
        self.documents.borrow_mut().insert(realm, url.to_owned());
    }

    pub(crate) fn drop_realm(&self, realm: usize, sg_id: SgRealmId) {
        self.realm_map.borrow_mut().remove(&(sg_id.index() as u16));
        self.realm_hosts.borrow_mut().remove(&realm);
        let mut scripts = self.scripts.borrow_mut();
        let mut dropped = 0usize;
        scripts.retain(|_, entries| {
            let before = entries.len();
            entries.retain(|e| e.realm != realm);
            dropped += before - entries.len();
            !entries.is_empty()
        });
        self.script_count.set(self.script_count.get().saturating_sub(dropped));
        self.documents.borrow_mut().remove(&realm);
    }

    pub(crate) fn script(&self, name: &str, realm: usize) -> Option<(String, bool)> {
        let scripts = self.scripts.borrow();
        let entry = scripts.get(name)?.iter().find(|e| e.realm == realm)?;
        Some((entry.url.clone(), entry.muted))
    }

    pub(crate) fn compiles_withheld(&self, name: &str, realm: usize) -> bool {
        self.script(name, realm).is_none_or(|(_, muted)| muted)
    }

    pub(crate) fn push_report(&self, report: ErrorReport) {
        if report.rejection {
            let mut reports = self.rejection_reports.borrow_mut();
            if reports.len() >= MAX_REJECTION_REPORTS {
                reports.pop_front();
            }
            reports.push_back(report);
            return;
        }
        let mut reports = self.reports.borrow_mut();
        if reports.len() >= MAX_REPORTS {
            reports.pop_front();
        }
        reports.push_back(report);
    }

    pub(crate) fn push_reported_text(&self, text: String) {
        let mut texts = self.reported_texts.borrow_mut();
        if texts.len() >= MAX_REPORTED_TEXTS {
            texts.pop_front();
        }
        texts.push_back(text);
    }

    pub(crate) fn record_unsupported(&self, interface: &str, member: &str, pos: Option<ScriptPosition>) {
        let mut list = self.unsupported.borrow_mut();
        if let Some(entry) = list.iter_mut().find(|(i, m, _, _)| i == interface && m == member) {
            entry.2 = entry.2.saturating_add(1);
            return;
        }
        if list.len() < MAX_UNSUPPORTED {
            list.push((interface.to_owned(), member.to_owned(), 1, pos));
        }
    }

    pub(crate) fn take_reports(&self) -> Vec<ErrorReport> {
        if !self.error_reports_on.get() {
            return Vec::new();
        }
        let mut out: Vec<ErrorReport> = self.reports.borrow_mut().drain(..).collect();
        out.extend(self.rejection_reports.borrow_mut().drain(..));
        out
    }

    pub(crate) fn take_reported_texts(&self) -> Vec<String> {
        self.reported_texts.borrow_mut().drain(..).collect()
    }

    pub(crate) fn take_unsupported(&self) -> Vec<(String, String, u64, Option<ScriptPosition>)> {
        self.unsupported.borrow_mut().drain(..).collect()
    }

    pub(crate) fn realm_index_for_sg(&self, sg_realm: u16) -> Option<usize> {
        self.realm_map.borrow().get(&sg_realm).copied()
    }

    fn told(&self, realm: usize, site: Option<&ThrowSite>, withheld: bool) -> Told {
        if withheld {
            return Told::Nothing;
        }
        let doc = || self.documents.borrow().get(&realm).cloned().unwrap_or_default();
        if let Some(site) = site {
            if !site.origin.name.is_empty() {
                if let Some((url, _)) = self.script(&site.origin.name, realm) {
                    return Told::At { file: url, line: site.line, column: site.column };
                }
            }
        }
        Told::At { file: doc(), line: 0, column: 0 }
    }

    /// Dispatches `host.fireError(err, msg, file, line, col)` in the currently entered realm.
    /// Returns `true` if a listener canceled the event (`fireError` returned `false`).
    pub(crate) fn announce_error(
        &self,
        cx: &Scope<'_, HeapStore>,
        host: Local,
        value: Local,
        realm: usize,
        site: Option<&ThrowSite>,
        withheld: bool,
        deadline: &ExecutionDeadline,
    ) -> bool {
        if !self.error_events.get() || self.announcing_error.get() || deadline.hit.get() {
            return false;
        }
        let Ok(fire) = cx.get_named(host, "fireError") else {
            return false;
        };
        if !cx.is_callable(fire) {
            return false;
        }
        let args = match self.told(realm, site, withheld) {
            Told::Nothing => {
                let Ok(msg) = cx.string("Script error.") else { return false };
                let Ok(empty) = cx.string("") else { return false };
                [cx.null(), msg, empty, cx.int(0), cx.int(0)]
            }
            Told::At { file, line, column } => {
                let text = format!("Uncaught {}", describe_value(cx, value));
                let Ok(msg) = cx.string(&text) else { return false };
                let Ok(file_val) = cx.string(&file) else { return false };
                [value, msg, file_val, cx.number(f64::from(line)), cx.number(f64::from(column))]
            }
        };
        self.announcing_error.set(true);
        let result = cx.call(fire, cx.undefined(), &args);
        self.announcing_error.set(false);
        match result {
            Ok(ans) => cx.kind(ans) == Kind::Bool && !cx.to_boolean(ans),
            Err(Halt::Interrupted) => {
                deadline.hit.set(true);
                false
            }
            Err(Halt::Throw) => {
                let _ = cx.caught();
                false
            }
            Err(_) => false,
        }
    }

    /// Handles `__rk.reportError(value, forThePage)` from listener/timer/reportError wrappers.
    pub(crate) fn handle_reported_error(
        &self,
        cx: &Scope<'_, HeapStore>,
        host: Local,
        value: Local,
        site: Option<&ThrowSite>,
        deadline: &ExecutionDeadline,
    ) {
        let realm = self.realm_index_for_sg(cx.active_realm_id()).unwrap_or(self.current_realm.get());
        let withheld = site.and_then(|s| s.origin.withheld);
        let frames = cx.vm().take_throw_frames();
        let report = build_report(cx, value, site, &frames, self, false, false);
        if let Some(withheld) = withheld {
            let canceled = self.announce_error(cx, host, value, realm, site, withheld, deadline);
            if canceled {
                if self.error_reports_on.get() {
                    self.push_report(ErrorReport { canceled: true, ..report });
                }
                return;
            }
        }
        self.push_reported_text(describe_value(cx, value));
        if self.error_reports_on.get() {
            self.push_report(report);
        }
    }
}

/// Formats a JS value concisely without running any page code (no `toString`, no getters, no Proxy traps).
pub(crate) fn describe_value(cx: &Scope<'_, HeapStore>, value: Local) -> String {
    match cx.kind(value) {
        Kind::Undefined | Kind::Hole => "undefined".to_owned(),
        Kind::Null => "null".to_owned(),
        Kind::Bool => if cx.to_boolean(value) { "true" } else { "false" }.to_owned(),
        Kind::String => String::from_utf16_lossy(&cx.units(value)),
        Kind::Int32 | Kind::Double | Kind::BigInt => cx
            .to_units(value)
            .map(|u| String::from_utf16_lossy(&u))
            .unwrap_or_else(|_| "NaN".to_owned()),
        Kind::Symbol => {
            let desc = cx.symbol_description(value).ok().filter(|d| cx.is_string(*d));
            match desc {
                Some(d) => format!("Symbol({})", String::from_utf16_lossy(&cx.units(d))),
                None => "Symbol()".to_owned(),
            }
        }
        Kind::Object => {
            if is_error_like(cx, value) {
                let name = read_data_string_prop(cx, value, "name").unwrap_or_else(|| "Error".to_owned());
                let msg = read_data_string_prop(cx, value, "message").unwrap_or_default();
                return match (name.is_empty(), msg.is_empty()) {
                    (false, false) => format!("{name}: {msg}"),
                    (false, true) => name,
                    (true, false) => msg,
                    (true, true) => "Error".to_owned(),
                };
            }
            if cx.class(value) == Class::Array {
                return "[object Array]".to_owned();
            }
            if cx.is_callable(value) {
                return "[object Function]".to_owned();
            }
            "[object Object]".to_owned()
        }
    }
}

/// Formats a JS value as its type/length shape only (no page text), running no page code.
pub(crate) fn redacted_value(cx: &Scope<'_, HeapStore>, value: Local) -> String {
    match cx.kind(value) {
        Kind::Undefined | Kind::Hole => "undefined".to_owned(),
        Kind::Null => "null".to_owned(),
        Kind::Bool => if cx.to_boolean(value) { "true" } else { "false" }.to_owned(),
        Kind::String => {
            let len = String::from_utf16_lossy(&cx.units(value)).chars().count();
            format!("<string len={len}>")
        }
        Kind::Int32 | Kind::Double => "<number>".to_owned(),
        Kind::BigInt => "<bigint>".to_owned(),
        Kind::Symbol => "<symbol>".to_owned(),
        Kind::Object => {
            if is_error_like(cx, value) {
                let raw_name = read_data_string_prop(cx, value, "name");
                let std_name = crate::standard_name(raw_name.as_deref());
                let len = read_data_string_prop(cx, value, "message").map_or(0, |m| m.chars().count());
                return format!("<{std_name} message len={len}>");
            }
            if cx.class(value) == Class::Array {
                return "[object Array]".to_owned();
            }
            if cx.is_callable(value) {
                return "[object Function]".to_owned();
            }
            "[object Object]".to_owned()
        }
    }
}

fn is_error_like(cx: &Scope<'_, HeapStore>, obj: Local) -> bool {
    if cx.class(obj) == Class::Proxy {
        return false;
    }
    if cx.class(obj) == Class::Error {
        return true;
    }
    let error_proto = cx.at(sg_vm::intrinsic::ERROR_PROTO);
    let mut cur = obj;
    for _ in 0..16 {
        if cx.class(cur) == Class::Proxy {
            return false;
        }
        let Ok(proto) = cx.proto(cur) else { return false };
        if !cx.is_object(proto) {
            return false;
        }
        if cx.same(proto, error_proto) {
            return true;
        }
        cur = proto;
    }
    false
}

/// Reads an own or inherited plain data property as a string without invoking getters or Proxy traps.
fn read_data_string_prop(cx: &Scope<'_, HeapStore>, obj: Local, prop: &str) -> Option<String> {
    let key = cx.key(prop).ok()?;
    let mut cur = obj;
    for _ in 0..16 {
        if cx.class(cur) == Class::Proxy {
            return None;
        }
        if let Ok(Some((attrs, val, _))) = cx.own(cur, key) {
            if !attrs.accessor() {
                return cx.is_string(val).then(|| String::from_utf16_lossy(&cx.units(val)));
            }
        }
        let proto = cx.proto(cur).ok()?;
        if !cx.is_object(proto) {
            return None;
        }
        cur = proto;
    }
    None
}

/// Formats an uncaught value with any named page stack frames for script evaluation error text.
pub(crate) fn format_error_with_frames(text: &str, throw_frames: &[ThrowFrame]) -> String {
    use std::fmt::Write;
    let mut out = text.to_owned();
    for frame in throw_frames {
        if frame.origin.withheld.is_none() || frame.origin.name.is_empty() {
            continue;
        }
        let fn_name = if frame.function.is_empty() { "<main>" } else { &frame.function };
        let _ = write!(out, "\n    at {fn_name} ({}:{}:{})", frame.origin.name, frame.line, frame.column);
    }
    out
}

/// Parses frames directly from an Error instance's internal `STACK` slot without running any JS getter.
fn frames_from_error_slot(cx: &Scope<'_, HeapStore>, value: Local) -> (Vec<ScriptPosition>, bool) {
    if !cx.is_object(value) || cx.class(value) != Class::Error {
        return (Vec::new(), false);
    }
    let Ok(slot) = cx.slot(value, 0) else {
        return (Vec::new(), false);
    };
    if !cx.is_string(slot) {
        return (Vec::new(), false);
    }
    let text = String::from_utf16_lossy(&cx.units(slot));
    let mut frames = Vec::new();
    let mut saw_first = false;
    let mut located = false;
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("at ") else {
            continue;
        };
        let loc = if let Some(open) = rest.rfind('(') {
            if rest.ends_with(')') {
                &rest[open + 1..rest.len() - 1]
            } else {
                rest
            }
        } else {
            rest
        };
        let Some((before_col, col_s)) = loc.rsplit_once(':') else {
            continue;
        };
        let Ok(column) = col_s.parse::<u32>() else {
            continue;
        };
        let Some((file, line_s)) = before_col.rsplit_once(':') else {
            continue;
        };
        let Ok(line_no) = line_s.parse::<u32>() else {
            continue;
        };
        let anonymous = file.is_empty() || file == "<anonymous>";
        if !saw_first {
            saw_first = true;
            located = !anonymous;
        }
        if !anonymous {
            frames.push(ScriptPosition {
                path: file.to_owned(),
                line: line_no,
                column,
            });
            if frames.len() >= 32 {
                break;
            }
        }
    }
    (frames, located)
}

pub(crate) fn build_report(
    cx: &Scope<'_, HeapStore>,
    value: Local,
    site: Option<&ThrowSite>,
    throw_frames: &[ThrowFrame],
    diag: &SgDiag,
    rejection: bool,
    canceled: bool,
) -> ErrorReport {
    let keep = diag.keep_text.get();
    let (val_kind, err_name, message, message_len) = match cx.kind(value) {
        Kind::Undefined => ("undefined", None, keep.then(|| "undefined".to_owned()), None),
        Kind::Null => ("null", None, keep.then(|| "null".to_owned()), None),
        Kind::Bool => ("boolean", None, keep.then(|| describe_value(cx, value)), None),
        Kind::Int32 | Kind::Double => ("number", None, keep.then(|| describe_value(cx, value)), None),
        Kind::BigInt => ("bigint", None, keep.then(|| describe_value(cx, value)), None),
        Kind::Symbol => ("symbol", None, keep.then(|| describe_value(cx, value)), None),
        Kind::String => {
            let s = String::from_utf16_lossy(&cx.units(value));
            let len = s.chars().count();
            ("string", None, keep.then_some(s), Some(len))
        }
        Kind::Object if is_error_like(cx, value) => {
            let raw_name = read_data_string_prop(cx, value, "name");
            let std_name = crate::standard_name(raw_name.as_deref());
            let (msg, len) = match read_data_string_prop(cx, value, "message") {
                Some(m) => {
                    let l = m.chars().count();
                    (keep.then_some(m), Some(l))
                }
                None => (None, None),
            };
            ("error", Some(std_name), msg, len)
        }
        Kind::Object if cx.is_callable(value) => ("function", None, None, None),
        Kind::Object if cx.class(value) == Class::Array => ("array", None, None, None),
        Kind::Object | Kind::Hole => ("object", None, None, None),
    };
    let (frames, located) = if !throw_frames.is_empty() {
        let mut page_frames = Vec::new();
        let mut saw_page = false;
        let mut is_located = false;
        for f in throw_frames {
            if f.origin.withheld.is_none() {
                continue;
            }
            if !saw_page {
                saw_page = true;
                is_located = !f.origin.name.is_empty();
            }
            if !f.origin.name.is_empty() {
                page_frames.push(ScriptPosition {
                    path: f.origin.name.to_string(),
                    line: f.line,
                    column: f.column,
                });
                if page_frames.len() >= 32 {
                    break;
                }
            }
        }
        (page_frames, is_located)
    } else {
        let (slot_frames, slot_located) = frames_from_error_slot(cx, value);
        if !slot_frames.is_empty() {
            (slot_frames, slot_located)
        } else {
            match site {
                Some(site) if !site.origin.name.is_empty() => (
                    vec![ScriptPosition {
                        path: site.origin.name.to_string(),
                        line: site.line,
                        column: site.column,
                    }],
                    true,
                ),
                _ => (Vec::new(), false),
            }
        }
    };
    ErrorReport {
        value: val_kind,
        name: err_name,
        message,
        message_len,
        frames,
        functions: Vec::new(),
        located,
        rejection,
        module: None,
        canceled,
    }
}

/// Calls `host.wakeSoon()` in the currently entered realm if present.
pub(crate) fn call_wake_soon(vm: &Vm<HeapStore>, host_handle: Persistent) {
    let cx = vm.scope();
    let Ok(host) = cx.pinned(host_handle) else { return };
    let Ok(wake) = cx.get_named(host, "wakeSoon") else { return };
    if cx.is_callable(wake) {
        let _ = cx.call(wake, cx.undefined(), &[]);
    }
}

/// Runs HTML "notify about rejected promises" using `sg_builtins`'s rejection queues.
pub(crate) fn notify_rejections(
    vm: &Vm<HeapStore>,
    diag: &SgDiag,
    realms: &[Option<SgRealmId>],
    current_realm: usize,
    jobs: &super::JobBudget,
    deadline: &ExecutionDeadline,
) {
    if !diag.rejection_events.get() || diag.announcing_rejections.get() || deadline.hit.get() {
        return;
    }
    if matches!(realms.get(current_realm), Some(None)) {
        return;
    }
    let _ = sg_builtins::end_of_turn(vm);
    if !sg_builtins::has_pending_rejections(vm).unwrap_or(false) {
        return;
    }
    diag.announcing_rejections.set(true);
    let mut rounds = 1usize;
    loop {
        if deadline.hit.get() {
            break;
        }
        let late = sg_builtins::late_handler_one(vm, |_cx, promise, reason, info| {
            if info.withheld == Some(false) {
                let _ = dispatch_rejection(vm, diag, realms, "rejectionhandled", promise, reason, info.realm, jobs, deadline);
            }
            Ok(())
        });
        match late {
            Ok(true) => continue,
            Err(Halt::Interrupted) => {
                deadline.hit.set(true);
                break;
            }
            _ => {}
        }
        let announced = sg_builtins::announce_one(vm, |cx, promise, reason, info| {
            let canceled = if info.withheld == Some(false) {
                dispatch_rejection(
                    vm,
                    diag,
                    realms,
                    "unhandledrejection",
                    promise,
                    reason,
                    info.realm,
                    jobs,
                    deadline,
                )
            } else {
                false
            };
            if diag.error_reports_on.get() {
                let report = build_report(cx, reason, None, &[], diag, true, canceled);
                diag.push_report(report);
            }
            Ok(())
        });
        match announced {
            Ok(true) => {}
            Ok(false) => {
                let _ = sg_builtins::end_of_turn(vm);
                if !sg_builtins::has_pending_rejections(vm).unwrap_or(false) || rounds >= MAX_REJECTION_ROUNDS {
                    break;
                }
                rounds += 1;
            }
            Err(Halt::Interrupted) => {
                deadline.hit.set(true);
                break;
            }
            Err(_) => break,
        }
    }
    if sg_builtins::has_pending_rejections(vm).unwrap_or(false) && diag.rejection_events.get() {
        if let Some(host_handle) = diag.realm_hosts.borrow().get(&current_realm).copied() {
            if let Some(sg_id) = realms.get(current_realm).copied().flatten() {
                vm.with_realm(sg_id, || call_wake_soon(vm, host_handle));
            }
        }
    }
    diag.announcing_rejections.set(false);
}

#[allow(clippy::too_many_arguments)]
fn dispatch_rejection(
    vm: &Vm<HeapStore>,
    diag: &SgDiag,
    realms: &[Option<SgRealmId>],
    kind: &str,
    promise: Local,
    reason: Local,
    sg_realm: u16,
    jobs: &super::JobBudget,
    deadline: &ExecutionDeadline,
) -> bool {
    let Some(realm_idx) = diag.realm_index_for_sg(sg_realm) else {
        return false;
    };
    let Some(sg_id) = realms.get(realm_idx).copied().flatten() else {
        return false;
    };
    let Some(host_handle) = diag.realm_hosts.borrow().get(&realm_idx).copied() else {
        return false;
    };
    let mut canceled = false;
    vm.with_realm(sg_id, || {
        let inner = vm.scope();
        let Ok(host) = inner.pinned(host_handle) else { return };
        let Ok(fire) = inner.get_named(host, "fireRejection") else { return };
        if !inner.is_callable(fire) {
            return;
        }
        let Ok(kind_val) = inner.string(kind) else { return };
        let res = inner.call(fire, inner.undefined(), &[kind_val, promise, reason]);
        match res {
            Ok(ans) => canceled = inner.kind(ans) == Kind::Bool && !inner.to_boolean(ans),
            Err(Halt::Interrupted) => deadline.hit.set(true),
            Err(Halt::Throw) => {
                let _ = inner.caught();
            }
            Err(_) => {}
        }
    });
    if !deadline.hit.get() {
        let _ = jobs.drain(vm, deadline, false);
    }
    canceled
}

/// Drains any still-unhandled rejections into `ErrorReport`s when `error_reports_on` is true and `rejection_events` is off.
pub(crate) fn drain_unannounced_rejection_reports(
    vm: &Vm<HeapStore>,
    diag: &SgDiag,
    _current_realm: usize,
) {
    if !diag.error_reports_on.get() || diag.rejection_events.get() {
        return;
    }
    let _ = sg_builtins::end_of_turn(vm);
    while let Ok(true) = sg_builtins::announce_one(vm, |cx, _promise, reason, _info| {
        let report = build_report(cx, reason, None, &[], diag, true, false);
        diag.push_report(report);
        Ok(())
    }) {}
}

/// Builds a `ScriptOrigin` for a dynamically compiled `eval` or `Function` call inheriting the caller's `withheld` flag.
pub(crate) fn dynamic_eval_origin(cx: &Scope<'_, HeapStore>) -> ScriptOrigin {
    ScriptOrigin {
        name: Rc::from(""),
        withheld: cx.current_origin().and_then(|o| o.withheld),
    }
}
