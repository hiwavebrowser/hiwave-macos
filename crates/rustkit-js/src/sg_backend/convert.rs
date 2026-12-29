//! Value conversions, error formatting, host clock, and pure-Rust byte/blob storage for the Striped Gorilla backend.

use crate::limits::ExecutionDeadline;
use crate::types::{JsError, JsValue};
use sg_bytecode::CompileError;
use sg_store::HeapStore;
use sg_vm::{Class, Halt, Local, Scope, Side, TagForm, Vm, Zone};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Canvas pixels on their way between the embedder and script (`__rk.pixelsOut`, `__rk.pixelsIn`).
#[derive(Clone, Default)]
pub struct PixelSlot(Rc<RefCell<Option<Vec<u8>>>>);

impl PixelSlot {
    pub fn put(&self, bytes: Vec<u8>) {
        *self.0.borrow_mut() = Some(bytes);
    }

    pub fn take(&self) -> Option<Vec<u8>> {
        self.0.borrow_mut().take()
    }
}

pub(crate) fn map_compile_err(err: CompileError) -> JsError {
    match err {
        CompileError::Syntax(msg) => JsError::ParseError(format!("SyntaxError: {msg}")),
        CompileError::TooDeep => JsError::ExecutionError("RangeError: Maximum call stack size exceeded".into()),
        CompileError::Unsupported(what) => JsError::ExecutionError(format!("Unsupported: {what}")),
        CompileError::TooLarge => JsError::ExecutionError("RangeError: Script too large".into()),
    }
}

/// Bytes waiting for script to take them via `__rk.takeBytes(key)`.
pub(crate) type Stash = Rc<RefCell<HashMap<u64, Vec<u8>>>>;

pub(crate) const MAX_BLOB_STORE_BYTES: usize = 256 * 1024 * 1024;

pub(crate) struct BlobRecord {
    pub(crate) realm: usize,
    pub(crate) origin: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) mime: String,
}

pub(crate) struct BlobStore {
    pub(crate) records: HashMap<String, BlobRecord>,
    pub(crate) origins: HashMap<usize, String>,
    pub(crate) total_bytes: usize,
    pub(crate) limit: Option<usize>,
    pub(crate) random: Option<fn(usize) -> Option<Vec<u8>>>,
    last: u64,
}

impl Default for BlobStore {
    fn default() -> Self {
        BlobStore {
            records: HashMap::new(),
            origins: HashMap::new(),
            total_bytes: 0,
            limit: None,
            random: None,
            last: 0,
        }
    }
}

impl BlobStore {
    pub(crate) fn set_origin(&mut self, realm: usize, origin: String) {
        self.origins.insert(realm, origin);
    }

    pub(crate) fn origin_of(&self, realm: usize) -> &str {
        self.origins.get(&realm).map_or("null", String::as_str)
    }

    fn reaches(&self, realm: usize, rec: &BlobRecord) -> bool {
        rec.realm == realm || (rec.origin != "null" && rec.origin == self.origin_of(realm))
    }

    pub(crate) fn get(&self, realm: usize, url: &str) -> Option<&BlobRecord> {
        self.records.get(url).filter(|rec| self.reaches(realm, rec))
    }

    pub(crate) fn make(&mut self, realm: usize, blob: Option<(Vec<u8>, String)>) -> (String, bool) {
        let origin = self.origin_of(realm).to_owned();
        let Some(name) = self
            .random
            .and_then(|r| r(16))
            .filter(|b| b.len() == 16)
            .map(|b| uuid_v4(&b))
        else {
            self.last += 1;
            return (format!("blob:{origin}/{}", self.last), blob.is_none());
        };
        let url = format!("blob:{origin}/{name}");
        let Some((bytes, mime)) = blob else {
            return (url, true);
        };
        if self.records.contains_key(&url)
            || bytes.len() > self.limit.unwrap_or(MAX_BLOB_STORE_BYTES).saturating_sub(self.total_bytes)
        {
            return (url, false);
        }
        self.total_bytes += bytes.len();
        self.records.insert(url.clone(), BlobRecord { realm, origin, bytes, mime });
        (url, true)
    }

    pub(crate) fn revoke(&mut self, realm: usize, url: &str) {
        if self.get(realm, url).is_some() {
            if let Some(rec) = self.records.remove(url) {
                self.total_bytes = self.total_bytes.saturating_sub(rec.bytes.len());
            }
        }
    }

    pub(crate) fn drop_realm(&mut self, realm: usize) {
        self.origins.remove(&realm);
        let mut freed = 0usize;
        self.records.retain(|_, rec| {
            if rec.realm == realm {
                freed += rec.bytes.len();
                false
            } else {
                true
            }
        });
        self.total_bytes = self.total_bytes.saturating_sub(freed);
    }
}

pub(crate) type Blobs = Rc<RefCell<BlobStore>>;

fn uuid_v4(random: &[u8]) -> String {
    let mut b = [0u8; 16];
    b.copy_from_slice(random);
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    let hex = |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02x}")).collect::<String>();
    format!("{}-{}-{}-{}-{}", hex(0..4), hex(4..6), hex(6..8), hex(8..10), hex(10..16))
}

static LOCALE_GEN: AtomicU64 = AtomicU64::new(0);

fn locale_cell() -> &'static RwLock<String> {
    static LOCALE: OnceLock<RwLock<String>> = OnceLock::new();
    LOCALE.get_or_init(|| RwLock::new(String::from("en-US")))
}

pub(crate) fn set_default_locale(tag: &str) -> bool {
    let Some(canon) = sg_intl::retag(TagForm::Canonical, tag) else {
        return false;
    };
    let mut guard = locale_cell().write().unwrap_or_else(|e| e.into_inner());
    *guard = canon;
    LOCALE_GEN.fetch_add(1, Ordering::Release);
    true
}

pub(crate) fn locale_generation() -> u64 {
    LOCALE_GEN.load(Ordering::Acquire)
}

/// Resolves the process's IANA timezone name from `TZ` or `/etc/localtime`, falling back to `"UTC"`.
fn process_timezone() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim().trim_start_matches(':');
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    #[cfg(unix)]
    if let Ok(link) = std::fs::read_link("/etc/localtime") {
        if let Some(s) = link.to_str() {
            if let Some((_, zone)) = s.split_once("zoneinfo/") {
                if !zone.is_empty() {
                    return zone.to_owned();
                }
            }
        }
    }
    "UTC".to_owned()
}

/// System wall clock, host locale, and rejection-tracking toggle for `Date.now()` / `Intl` / Promises.
pub(crate) struct SystemClock {
    locale: String,
    timezone: String,
    pub(crate) tracks_rejections: Rc<Cell<bool>>,
}

impl SystemClock {
    pub(crate) fn current(tracks_rejections: Rc<Cell<bool>>) -> (u64, Self) {
        let generation = locale_generation();
        let locale = locale_cell().read().unwrap_or_else(|e| e.into_inner()).clone();
        let timezone = process_timezone();
        (generation, Self { locale, timezone, tracks_rejections })
    }
}

#[cfg(unix)]
fn unix_utc_offset_ms(at_ms: i64) -> Option<i32> {
    extern "C" {
        fn tzset();
    }
    static TZ_INIT: std::sync::Once = std::sync::Once::new();
    TZ_INIT.call_once(|| {
        // SAFETY: POSIX `tzset` initializes process timezone state from `TZ` once per process.
        unsafe { tzset() };
    });
    let secs = at_ms.div_euclid(1000);
    let t = libc::time_t::try_from(secs).ok()?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: `localtime_r` writes into our valid stack `tm` and returns null on failure.
    let ptr = unsafe { libc::localtime_r(&t, tm.as_mut_ptr()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: `localtime_r` succeeded, so `tm` is initialized.
    let tm = unsafe { tm.assume_init() };
    i32::try_from(tm.tm_gmtoff.checked_mul(1000)?).ok()
}

#[cfg(unix)]
fn unix_zone(tz_name: &str, at: i64, side: Side) -> Option<Zone> {
    let offset = match side {
        Side::Utc => unix_utc_offset_ms(at)?,
        Side::Local => {
            let day = 86_400_000i64;
            let before = i64::from(unix_utc_offset_ms(at.saturating_sub(day))?);
            let after = i64::from(unix_utc_offset_ms(at.saturating_add(day))?);
            let chosen = if before == after
                || i64::from(unix_utc_offset_ms(at.saturating_sub(before))?) == before
                || i64::from(unix_utc_offset_ms(at.saturating_sub(after))?) != after
            {
                before
            } else {
                after
            };
            chosen as i32
        }
    };
    Some(Zone {
        offset,
        name: tz_name.into(),
        from: at,
        until: at.saturating_add(1),
    })
}

impl sg_vm::Host for SystemClock {
    fn tracks_rejections(&self) -> bool {
        self.tracks_rejections.get()
    }

    fn now(&self) -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |since| since.as_millis() as f64)
    }

    fn zone(&self, at: i64, side: Side) -> Option<Zone> {
        #[cfg(unix)]
        if let Some(z) = unix_zone(&self.timezone, at, side) {
            return Some(z);
        }
        if let Some(z) = sg_builtins::tzdb_zone(&self.timezone, at, side) {
            return Some(z);
        }
        Some(Zone { offset: 0, name: "Coordinated Universal Time".into(), from: i64::MIN, until: i64::MAX })
    }

    fn locale(&self) -> Option<&str> {
        Some(&self.locale)
    }

    fn time_zone_id(&self) -> Option<&str> {
        Some(&self.timezone)
    }
}

pub(crate) fn from_sg_value(cx: &Scope<'_, HeapStore>, value: Local) -> JsValue {
    match cx.type_of(value) {
        "undefined" => JsValue::Undefined,
        "boolean" => JsValue::Boolean(cx.to_boolean(value)),
        "number" => JsValue::Number(cx.to_number(value).unwrap_or(f64::NAN)),
        "string" => JsValue::String(String::from_utf16_lossy(&cx.units(value))),
        "function" => JsValue::Function,
        _ if cx.is_object(value) && cx.class(value) == Class::Array => JsValue::Array,
        "object" if !cx.is_object(value) => JsValue::Null,
        _ => JsValue::Object,
    }
}

pub(crate) fn to_sg_value<'s>(cx: &'s Scope<'_, HeapStore>, value: JsValue) -> Result<Local<'s>, Halt> {
    Ok(match value {
        JsValue::Null => cx.null(),
        JsValue::Boolean(b) => cx.boolean(b),
        JsValue::Number(n) => cx.number(n),
        JsValue::String(s) => cx.string(&s)?,
        JsValue::Undefined | JsValue::Object | JsValue::Array | JsValue::Function => cx.undefined(),
    })
}

pub(crate) fn format_halt(vm: &Vm<HeapStore>, halt: Halt) -> String {
    match halt {
        Halt::Throw => {
            let cx = vm.scope();
            match cx.caught() {
                Ok(err) => match cx.to_units(err) {
                    Ok(u) => String::from_utf16_lossy(&u),
                    Err(e) => {
                        let name = cx
                            .get_named(err, "name")
                            .ok()
                            .and_then(|v| cx.to_units(v).ok())
                            .map(|u| String::from_utf16_lossy(&u))
                            .unwrap_or_default();
                        let msg = cx
                            .get_named(err, "message")
                            .ok()
                            .and_then(|v| cx.to_units(v).ok())
                            .map(|u| String::from_utf16_lossy(&u))
                            .unwrap_or_default();
                        if !name.is_empty() || !msg.is_empty() {
                            format!("{name}: {msg}")
                        } else {
                            format!("Uncaught exception (type={}, toString={e:?})", cx.type_of(err))
                        }
                    }
                },
                Err(e) => format!("Uncaught exception (caught={e:?})"),
            }
        }
        Halt::Interrupted => "Script execution interrupted".to_owned(),
        Halt::Unsupported(what) => format!("Unsupported: {what}"),
    }
}

pub(crate) struct JobBudget {
    pub(crate) limit: u64,
    pub(crate) timeout: Option<std::time::Duration>,
}

impl JobBudget {
    pub(crate) fn drain(&self, vm: &Vm<HeapStore>, deadline: &ExecutionDeadline, explicit: bool) -> Result<(), String> {
        let timer = self.timeout.map(|limit| (std::time::Instant::now(), limit));
        let mut left = self.limit;
        let mut stopped = None;
        let result = vm.run_jobs_while(|| {
            if left == 0 {
                stopped = Some("Job queue iteration limit exceeded");
                return false;
            }
            if timer.is_some_and(|(start, limit)| start.elapsed() >= limit) {
                stopped = Some("Job queue execution timeout exceeded");
                return false;
            }
            left -= 1;
            true
        });
        let _ = vm.end_of_turn();
        vm.release_finalized();
        match result {
            Err(Halt::Interrupted) => {
                if let Some(reason) = stopped {
                    return Err(reason.into());
                }
                if deadline.hit.get() || deadline.interrupted() {
                    deadline.hit.set(true);
                    crate::limits::note_deadline_trip();
                    return Err("Script execution interrupted".into());
                }
                Err("RuntimeLimitError: Loop iteration limit exceeded".into())
            }
            // Only explicit drains report an ordinary job exception to their caller.
            Err(h) if explicit => Err(format_halt(vm, h)),
            _ => Ok(()),
        }
    }
}
