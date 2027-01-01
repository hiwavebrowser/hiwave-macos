//! Engine-agnostic public types, callback signatures, runtime configuration, and script thread helpers.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use thiserror::Error;

/// P4 work counters part 2: the garbage collector's work on one thread so far, wrapping (take the
/// difference of two readings with [`GcWork::since`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcWork {
    /// Values the collector allocated (`Gc`, ephemerons).
    pub allocations: u64,
    /// The bytes those allocations took (their boxes' sizes).
    pub allocated_bytes: u64,
    /// Collections run.
    pub collections: u64,
    /// The bytes each collection left alive, summed over the collections (the heap they marked).
    pub survivor_bytes: u64,
    /// The most bytes any one collection left alive since the thread started: a maximum, which
    /// [`GcWork::since`] keeps as it is rather than subtracting.
    pub peak_survivor_bytes: u64,
}

impl GcWork {
    /// What was added since `before` (an earlier reading on the same thread).
    #[must_use]
    pub fn since(&self, before: &Self) -> Self {
        Self {
            allocations: self.allocations.wrapping_sub(before.allocations),
            allocated_bytes: self.allocated_bytes.wrapping_sub(before.allocated_bytes),
            collections: self.collections.wrapping_sub(before.collections),
            survivor_bytes: self.survivor_bytes.wrapping_sub(before.survivor_bytes),
            peak_survivor_bytes: self.peak_survivor_bytes,
        }
    }
}

/// Errors that can occur in JS operations.
#[derive(Error, Debug)]
pub enum JsError {
    #[error("Execution error: {0}")]
    ExecutionError(String),

    #[error("Parse error: {0}")]
    ParseError(String),

    #[error("Type error: {0}")]
    TypeError(String),

    #[error("Engine not initialized")]
    NotInitialized,
}

/// Unique identifier for a timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TimerId(u64);

impl TimerId {
    pub(crate) fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        Self(COUNTER.fetch_add(1, Ordering::Relaxed))
    }

    pub fn raw(&self) -> u64 {
        self.0
    }
}

/// A JavaScript value.
#[derive(Debug, Clone)]
pub enum JsValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Object,
    Array,
    Function,
}

impl JsValue {
    pub fn is_truthy(&self) -> bool {
        match self {
            JsValue::Undefined | JsValue::Null => false,
            JsValue::Boolean(b) => *b,
            JsValue::Number(n) => *n != 0.0 && !n.is_nan(),
            JsValue::String(s) => !s.is_empty(),
            _ => true,
        }
    }
}

/// Console log levels.
#[derive(Debug, Clone, Copy)]
pub enum LogLevel {
    Log,
    Info,
    Warn,
    Error,
    Debug,
}

/// Where in a script something happened: the path the script was evaluated
/// under ([`crate::JsRuntime::evaluate_script_named`], a module's URL) and a
/// 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptPosition {
    pub path: String,
    pub line: u32,
    pub column: u32,
}

/// One of the page's frames on a stack: its position, and the function's
/// name only when error text is kept ([`crate::JsRuntime::set_error_reports`]; a
/// name is the page's text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFrame {
    pub function: Option<String>,
    pub at: ScriptPosition,
}

/// The stacks of a `console.error` call (with error reports on; empty
/// otherwise), innermost first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsoleStacks {
    /// The page's frames that made the call.
    pub caller: Vec<ScriptFrame>,
    /// The first error argument's own frames: where it was made (a page
    /// that catches an error and logs it, as frameworks do, logs this).
    pub error: Vec<ScriptFrame>,
}

/// Console output handler: the level, the arguments formatted and joined,
/// the calling script's position when the caller was in a named script,
/// and a `console.error`'s stacks.
pub type ConsoleHandler = Box<dyn Fn(LogLevel, &str, Option<&ScriptPosition>, &ConsoleStacks) + Send + Sync>;

/// Whether console calls reach the handler as they are made
/// ([`crate::JsRuntime::set_console_live`]).
pub type ConsoleLive = Box<dyn Fn() -> bool + Send + Sync>;

/// A page error for diagnostics: an exception no script caught (in a
/// script, a module, a listener or a timer) or a promise rejected with no
/// handler. By default it holds no text the page chose (see `diag`): the
/// thrown value's type, a standard error name, a message's length, and the
/// positions of the page's frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorReport {
    /// What was thrown: `error`, `string`, `number`, `bigint`, `boolean`,
    /// `symbol`, `null`, `undefined`, `object`, `array` or `function`.
    pub value: &'static str,
    /// An error's `name` when it is a standard one, else `Error`; `None`
    /// for a value that is not an error.
    pub name: Option<&'static str>,
    /// The message text: only with error text kept
    /// ([`crate::JsRuntime::set_error_reports`]). Never chosen by what the text
    /// says: an error that reached page script is the page's.
    pub message: Option<String>,
    /// The message's length in characters (an error's `message`, a thrown
    /// string).
    pub message_len: Option<usize>,
    /// The page's frames, innermost first: only positions in scripts the
    /// engine evaluated, never a function name.
    pub frames: Vec<ScriptPosition>,
    /// Each of `frames`' function names, in step with it, only with error
    /// text kept (else empty); `None` for top-level code or a function
    /// with no name.
    pub functions: Vec<Option<String>>,
    /// The first of `frames` is where it was thrown. Not so when the
    /// innermost page code is in no script of its own (`eval` code, an
    /// `on*` attribute's handler): it then has no position, and is never
    /// given its caller's.
    pub located: bool,
    /// A promise rejected with no handler.
    pub rejection: bool,
    /// A module that threw after a top-level `await` outlived the step that
    /// ran it: its path.
    pub module: Option<String>,
    /// The page cancelled the event fired for it (`error`: `window.onerror`
    /// returned true, or a listener called `preventDefault`;
    /// `unhandledrejection` likewise). A console
    /// shows no such error; a record of what a page threw still has it.
    pub canceled: bool,
}

/// Timer callback.
pub type TimerCallback = Box<dyn FnOnce() + Send + 'static>;

/// A Rust function callable from script. It sees its arguments as plain
/// values (objects arrive as the payload-less `Object`/`Array`/`Function`),
/// and whatever it returns other than a primitive reaches script as
/// `undefined`. That keeps every engine-managed value on the engine side: a host
/// function can capture Rust state freely but can never hold a JS object.
pub type HostFunction = Box<dyn Fn(&[JsValue]) -> JsValue>;

/// A function answering with a native handle's value
/// ([`crate::JsRuntime::register_handle_function`]); `None` answers `null`.
pub type HandleFunction = Box<dyn Fn(&[JsValue]) -> Option<Box<dyn std::any::Any>>>;

/// One group for a [`GroupFunction`]: the keys of the objects that go to a group's token, and
/// the Rust value the token's own handle owns (DOM-NODE-TABLE: a detached tree's root, its
/// wrapped nodes, and the root's pin).
pub struct HandleGroup {
    pub key: u32,
    pub members: Vec<u32>,
    pub payload: Box<dyn std::any::Any>,
}

/// The groups a [`crate::JsRuntime::register_group_function`] call moves.
pub type GroupFunction = Box<dyn Fn(&[JsValue]) -> Vec<HandleGroup>>;

/// A [`HostFunction`] that is also handed the page's frames that led to the call,
/// innermost first ([`crate::JsRuntime::register_host_function_with_stack`]).
pub type HostFunctionWithStack = Box<dyn Fn(&[JsValue], Vec<ScriptFrame>) -> JsValue>;

/// A [`HostFunction`] that is also told where in the page's script it was
/// called from ([`crate::JsRuntime::register_host_function_with_caller`]).
pub type HostFunctionWithCaller = Box<dyn Fn(&[JsValue], Option<ScriptPosition>) -> JsValue>;

/// Pending timer.
#[allow(dead_code)]
pub(crate) struct PendingTimer {
    pub(crate) callback: String, // JS code to execute
    pub(crate) delay: Duration,
    pub(crate) repeat: bool,
}

/// Default maximum number of loop iterations/pumps per `run_jobs` call.
pub const DEFAULT_MAX_JOB_ITERATIONS: u64 = 10_000;

/// A function the embedder keeps in a runtime ([`crate::JsRuntime::keep_function`]) and calls by handle. The
/// handle names the runtime that issued it; another runtime refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptFunction {
    pub(crate) runtime: u64,
    pub(crate) index: usize,
}

/// A process-wide id for each runtime, which its kept-function handles and realm ids carry.
pub(crate) fn next_runtime_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// JavaScript runtime configuration.
#[derive(Clone, Debug)]
pub struct JsRuntimeConfig {
    /// Enable strict mode.
    pub strict_mode: bool,
    /// Maximum execution time for script evaluation and job processing.
    pub timeout: Option<Duration>,
    /// Maximum number of job iterations per `run_jobs` call before halting runaway recursion.
    pub max_job_iterations: u64,
}

impl Default for JsRuntimeConfig {
    fn default() -> Self {
        Self {
            strict_mode: false,
            timeout: None,
            max_job_iterations: DEFAULT_MAX_JOB_ITERATIONS,
        }
    }
}

/// One global environment of a [`crate::JsRuntime`]: its own global object, its own
/// `Object`, `Array` and every other intrinsic. A runtime starts with one
/// ([`crate::JsRuntime::main_realm`]); a same-origin nested document gets another
/// ([`crate::JsRuntime::create_realm`]). Realms of one runtime share its heap, its
/// job queue and its limits, so their objects can hold each other and call
/// each other directly (HTML: one agent, several realms). The id names its
/// runtime too; for another runtime it stands for no realm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RealmId {
    runtime: u64,
    index: usize,
}

impl RealmId {
    /// The index that no realm has.
    pub(crate) const NONE: usize = usize::MAX;

    pub(crate) fn of(runtime: u64, index: usize) -> Self {
        RealmId { runtime, index }
    }

    /// The realm's index in `runtime`, [`Self::NONE`] if it is of another one.
    pub(crate) fn within(self, runtime: u64) -> usize {
        if self.runtime == runtime { self.index } else { Self::NONE }
    }
}

/// Native stack for a thread that runs page script: 16MB.
///
/// Set on the thread itself so a shipped binary does not depend on
/// `RUST_MIN_STACK` from the cargo config.
pub const SCRIPT_THREAD_STACK_SIZE: usize = 16 * 1024 * 1024;

/// Start a thread that will run page script, with
/// [`SCRIPT_THREAD_STACK_SIZE`] of stack.
///
/// Re-entering the VM on the native stack for host callbacks needs
/// a bigger stack than Rust's 2MB default for spawned threads.
pub fn spawn_script_thread<F, T>(name: &str, f: F) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new()
        .name(name.into())
        .stack_size(SCRIPT_THREAD_STACK_SIZE)
        .spawn(move || {
            crate::limits::set_thread_native_stack_budget(Some(crate::limits::native_stack_budget_for(SCRIPT_THREAD_STACK_SIZE)));
            f()
        })
}
