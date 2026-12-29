//! Native crashes on macOS: a bad memory access, a stack overflow, an abort, an Objective-C
//! exception nobody caught.
//!
//! The handler runs on a broken process, so it only does what is async-signal-safe: it reads
//! memory prepared by [`install`], walks the frame pointers inside this thread's stack, and calls
//! `open`, `write` and `close`. It takes no lock and does not allocate. Names for the addresses
//! are added at the next start ([`crate::Reports::open`]). Then it puts the previous handler back
//! and returns: the crash happens again and goes where it always went (Rust's stack overflow
//! message, the system's crash report).

use std::cell::UnsafeCell;
use std::ffi::CString;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicPtr, AtomicUsize, Ordering};

use libc::{c_int, c_void};

use crate::{frames, log_tail, store, time, Build};

const SIGNALS: [(c_int, &str); 6] = [
    (libc::SIGSEGV, "SIGSEGV (bad memory access or stack overflow)"),
    (libc::SIGBUS, "SIGBUS (bad memory access or stack overflow)"),
    (libc::SIGILL, "SIGILL (illegal instruction)"),
    (libc::SIGTRAP, "SIGTRAP (a failed check in native code)"),
    (libc::SIGFPE, "SIGFPE (arithmetic fault)"),
    (libc::SIGABRT, "SIGABRT (the process stopped itself)"),
];

/// Everything the handler needs that takes an allocation to make.
struct Prepared {
    /// `<dir>/crash-`; the handler adds the time and process id.
    path: CString,
    head: String,
}

static PREPARED: AtomicPtr<Prepared> = AtomicPtr::new(std::ptr::null_mut());

struct Previous(UnsafeCell<[MaybeUninit<libc::sigaction>; SIGNALS.len()]>);
// SAFETY: written once by `install` before `READY` is set, only read after.
unsafe impl Sync for Previous {}
static PREVIOUS: Previous = Previous(UnsafeCell::new([const { MaybeUninit::uninit() }; SIGNALS.len()]));

/// The exit code that ends a crashed process in place of its signal; 0, the default, for none.
static EXIT_CODE: AtomicI32 = AtomicI32::new(0);

pub(crate) fn exit_with(code: i32) {
    EXIT_CODE.store(code, Ordering::Release);
}

/// The thread writing a report, 0 for none, and whether it has finished.
static WRITING: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicBool = AtomicBool::new(false);

/// The last panic's report, its thread and its time: an abort right after it is the same crash.
static PANIC_PATH: AtomicPtr<CString> = AtomicPtr::new(std::ptr::null_mut());
static PANIC_THREAD: AtomicUsize = AtomicUsize::new(0);
static PANIC_AT: AtomicI64 = AtomicI64::new(0);

fn this_thread() -> usize {
    // SAFETY: reads the thread's own id.
    unsafe { libc::pthread_self() as usize }
}

pub(crate) fn install(dir: &Path, build: &Build) {
    if store::private_dir(dir).is_err() {
        return;
    }
    let mut prefix = dir.as_os_str().as_bytes().to_vec();
    prefix.extend_from_slice(b"/crash-");
    let Ok(path) = CString::new(prefix) else { return };
    let build = format!("{} ({})", build.version, build.commit.unwrap_or("no commit recorded"));
    let head = format!(
        "HiWave crash report\n\
         This file is only on this computer. HiWave never sends it anywhere.\n\
         It leaves out page content and web addresses (\u{2026} stands for a value left out).\n\n\
         HiWave:     {build}\n\
         System:     {} {} {}\n{}",
        std::env::consts::OS,
        frames::os_version(),
        std::env::consts::ARCH,
        frames::image_lines(),
    );
    // Kept for the process's life: the handler may run at any time.
    PREPARED.store(Box::into_raw(Box::new(Prepared { path, head })), Ordering::Release);
    // SAFETY: `on_signal` has the SA_SIGINFO signature, and each `sigaction` is fully set up
    // before the call. Every old action is stored before the first new one is set.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_signal as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        let previous = &mut *PREVIOUS.0.get();
        for (at, (signal, _)) in SIGNALS.iter().enumerate() {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(*signal, std::ptr::null(), &mut old);
            previous[at].write(old);
        }
        for (signal, _) in SIGNALS {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// A panic's report is at `path`: if the process now aborts, that is where to say so.
pub(crate) fn panic_reported(path: &Path) {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return };
    // The old value is leaked (at most `MAX_PER_RUN` paths): the handler may be reading it.
    PANIC_PATH.store(Box::into_raw(Box::new(path)), Ordering::Release);
    PANIC_THREAD.store(this_thread(), Ordering::Release);
    PANIC_AT.store(time::now(), Ordering::Release);
}

/// `write` calls on one descriptor; no buffer, no allocation.
struct Out(c_int);

impl Out {
    fn bytes(&self, mut b: &[u8]) {
        while !b.is_empty() {
            // SAFETY: writes from a live slice.
            let n = unsafe { libc::write(self.0, b.as_ptr().cast(), b.len()) };
            if n <= 0 {
                return;
            }
            b = &b[n as usize..];
        }
    }
    fn hex(&self, value: u64) {
        let mut buf = [0u8; 16];
        for (at, b) in buf.iter_mut().enumerate() {
            *b = b"0123456789abcdef"[(value >> (60 - 4 * at) & 15) as usize];
        }
        self.bytes(b"0x");
        self.bytes(&buf);
    }
    fn number(&self, value: i64, width: usize) {
        let mut digits = Digits::new();
        digits.push(value, width);
        self.bytes(digits.as_bytes());
    }
}

/// A decimal number in a fixed buffer.
struct Digits {
    buf: [u8; 64],
    len: usize,
}

impl Digits {
    fn new() -> Self {
        Digits { buf: [0; 64], len: 0 }
    }
    fn text(&mut self, b: &[u8]) {
        for b in b {
            if self.len < self.buf.len() {
                self.buf[self.len] = *b;
                self.len += 1;
            }
        }
    }
    fn push(&mut self, value: i64, width: usize) {
        let mut value = value.unsigned_abs();
        let mut rev = [b'0'; 20];
        let mut n = 0;
        while value > 0 || n < width.clamp(1, 20) {
            rev[n] = b'0' + (value % 10) as u8;
            value /= 10;
            n += 1;
        }
        for at in (0..n).rev() {
            self.text(&rev[at..=at]);
        }
    }
    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

extern "C" fn on_signal(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    let me = this_thread();
    match WRITING.compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            // SAFETY: the kernel passed both pointers for this signal.
            unsafe { report(signal, info, context) };
            DONE.store(true, Ordering::Release);
        }
        // Another thread crashed first: let it finish, then go down with it (at most 2 s).
        Err(first) if first != me => {
            for _ in 0..200 {
                if DONE.load(Ordering::Acquire) {
                    break;
                }
                let wait = libc::timespec { tv_sec: 0, tv_nsec: 10_000_000 };
                // SAFETY: async-signal-safe; no remainder is asked for.
                unsafe { libc::nanosleep(&wait, std::ptr::null_mut()) };
            }
        }
        Err(_) => {}
    }
    let code = EXIT_CODE.load(Ordering::Acquire);
    if code != 0 {
        // SAFETY: async-signal-safe, and it does not return.
        unsafe { libc::_exit(code) };
    }
    let Some(at) = SIGNALS.iter().position(|(s, _)| *s == signal) else { return };
    // SAFETY: `install` stored every previous action before this handler was set, and an action that
    // is neither default nor ignore is a function of the type its flags say.
    unsafe {
        let previous = (*PREVIOUS.0.get())[at].assume_init();
        // Rust's own handler, called here and not put back: it says so when a stack overflowed, and
        // otherwise returns to let the fault happen again, which a signal somebody sent does not.
        if previous.sa_sigaction != libc::SIG_DFL && previous.sa_sigaction != libc::SIG_IGN {
            if previous.sa_flags & libc::SA_SIGINFO != 0 {
                let handler: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) =
                    std::mem::transmute(previous.sa_sigaction);
                handler(signal, info, context);
            } else {
                let handler: extern "C" fn(c_int) = std::mem::transmute(previous.sa_sigaction);
                handler(signal);
            }
        }
        // The default action ends the process, for a fault and for a sent signal. It is blocked until
        // this returns.
        let default: libc::sigaction = std::mem::zeroed();
        libc::sigaction(signal, &default, std::ptr::null_mut());
        libc::raise(signal);
    }
}

/// The program counter, frame pointer and link register where the signal struck.
unsafe fn registers(context: *mut c_void) -> Option<(u64, u64, u64)> {
    let context = context.cast::<libc::ucontext_t>();
    if context.is_null() || (*context).uc_mcontext.is_null() {
        return None;
    }
    let state = &(*(*context).uc_mcontext).__ss;
    #[cfg(target_arch = "aarch64")]
    return Some((state.__pc, state.__fp, state.__lr));
    #[cfg(target_arch = "x86_64")]
    return Some((state.__rip, state.__rbp, 0));
}

/// An address without its pointer-authentication bits.
fn plain(addr: u64) -> u64 {
    if cfg!(target_arch = "aarch64") { addr & 0x0000_7fff_ffff_ffff } else { addr }
}

unsafe fn report(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    let now = libc::time(std::ptr::null_mut()) as i64;
    // An abort right after a panic on this thread: the panic's report has the story.
    let panic = PANIC_PATH.load(Ordering::Acquire);
    if !panic.is_null()
        && PANIC_THREAD.load(Ordering::Acquire) == this_thread()
        && now - PANIC_AT.load(Ordering::Acquire) <= 5
        && matches!(signal, libc::SIGABRT | libc::SIGTRAP | libc::SIGILL)
    {
        let fd = libc::open((*panic).as_ptr(), libc::O_WRONLY | libc::O_APPEND | libc::O_NOFOLLOW);
        if fd >= 0 {
            Out(fd).bytes(b"\nHiWave could not go on after this panic and quit.\n");
            libc::close(fd);
            return;
        }
    }
    let prepared = PREPARED.load(Ordering::Acquire);
    if prepared.is_null() {
        return;
    }
    let prepared = &*prepared;
    // `<dir>/crash-20261221-194207-<pid>-native.raw`
    let mut path = [0u8; libc::PATH_MAX as usize];
    let prefix = prepared.path.as_bytes();
    let [y, mo, d, h, mi, s] = time::civil(now);
    let mut name = Digits::new();
    for (value, width) in [(y, 4), (mo, 2), (d, 2)] {
        name.push(value, width);
    }
    name.text(b"-");
    for value in [h, mi, s] {
        name.push(value, 2);
    }
    name.text(b"-");
    name.push(i64::from(libc::getpid()), 1);
    name.text(b"-native.raw");
    if prefix.len() + name.len >= path.len() {
        return;
    }
    path[..prefix.len()].copy_from_slice(prefix);
    path[prefix.len()..prefix.len() + name.len].copy_from_slice(name.as_bytes());
    let fd = libc::open(
        path.as_ptr().cast(),
        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
        0o600 as libc::c_uint,
    );
    if fd < 0 {
        return;
    }
    let out = Out(fd);
    out.bytes(prepared.head.as_bytes());
    out.bytes(b"What:       a native crash, ");
    out.bytes(SIGNALS.iter().find(|(s, _)| *s == signal).map_or(b"unknown", |(_, name)| name.as_bytes()));
    out.bytes(b"\nWhen:       ");
    for (value, width, after) in [(y, 4, "-"), (mo, 2, "-"), (d, 2, " "), (h, 2, ":"), (mi, 2, ":"), (s, 2, " UTC\n")] {
        out.number(value, width);
        out.bytes(after.as_bytes());
    }
    if !info.is_null() && matches!(signal, libc::SIGSEGV | libc::SIGBUS) {
        out.bytes(b"Address:    ");
        out.hex((*info).si_addr() as u64);
        out.bytes(b"\n");
    }
    out.bytes(b"\nBacktrace\n");
    if let Some((pc, fp, lr)) = registers(context) {
        walk(&out, pc, fp, lr);
    }
    out.bytes(b"\nLast log lines\n");
    log_tail::for_each(|line| {
        out.bytes(line);
        out.bytes(b"\n");
    });
    libc::fsync(fd);
    libc::close(fd);
}

/// Print the frames from the frame-pointer chain, reading only inside this thread's own stack.
unsafe fn walk(out: &Out, pc: u64, fp: u64, lr: u64) {
    const MOST: i64 = 128;
    let frame = |n: i64, addr: u64| {
        out.bytes(b"#");
        out.number(n, 1);
        out.bytes(b"  ");
        out.hex(plain(addr));
        out.bytes(b"\n");
    };
    frame(0, pc);
    let top = libc::pthread_get_stackaddr_np(libc::pthread_self()) as u64;
    let bottom = top.saturating_sub(libc::pthread_get_stacksize_np(libc::pthread_self()) as u64);
    let inside = |fp: u64| fp % 8 == 0 && fp >= bottom && fp.checked_add(16).is_some_and(|end| end <= top);
    let mut n = 1;
    // A leaf function, or a jump to a bad address, has not saved its caller: it is in `lr` only.
    if lr != 0 && (!inside(fp) || plain(*((fp + 8) as *const u64)) != plain(lr)) {
        frame(n, lr);
        n += 1;
    }
    let mut fp = fp;
    while n < MOST && inside(fp) {
        let (next, ret) = (*(fp as *const u64), *((fp + 8) as *const u64));
        if plain(ret) == 0 {
            break;
        }
        frame(n, ret);
        n += 1;
        // Callers are higher up the stack; anything else is not a chain.
        if next <= fp {
            break;
        }
        fp = next;
    }
}
