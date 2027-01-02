//! Executable memory allocator (W^X, never RWX).
//!
//! This is the only module in the Striped Gorilla JIT that maps executable memory.
//! On macOS arm64 (Apple Silicon), it allocates `MAP_JIT` pages and toggles per-thread hardware
//! write protection via `pthread_jit_write_protect_np`, followed by `sys_icache_invalidate`.
//! An RAII [`WriteGuard`] ensures the thread is always returned to execute-only (RX) mode,
//! even if a panic unwinds while writing code.

use std::fmt;

/// Allocation / compilation failure from the JIT memory arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemError {
    UnsupportedTarget,
    OutOfMemory,
    EmptyCode,
}

impl fmt::Display for MemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MemError::UnsupportedTarget => write!(f, "JIT executable memory is not supported on this target"),
            MemError::OutOfMemory => write!(f, "failed to map executable JIT memory"),
            MemError::EmptyCode => write!(f, "cannot emit empty machine code buffer"),
        }
    }
}

impl std::error::Error for MemError {}

/// The most executable memory all arenas of the process may map together. Past it functions stay in the interpreter.
pub const MAX_MAPPED_BYTES: usize = 512 << 20;

/// The most that one arena maps unless it is given another limit. Tabs share the process, so no page may take all of
/// it, but a page of many large scripts should find room for all of its functions.
pub const MAX_ARENA_BYTES: usize = 192 << 20;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod platform {
    use super::{MemError, MAX_ARENA_BYTES, MAX_MAPPED_BYTES};
    use std::ptr;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Default chunk size (1 MiB, multiple of 16 KiB Apple Silicon page size).
    const CHUNK_SIZE: usize = 1 << 20;
    const PAGE: usize = 16 * 1024;
    /// Each function begins at a multiple of this, for optimal Apple Silicon fetch and decode.
    const ALIGN: usize = 16;

    /// The bytes that all chunks of the process have.
    static MAPPED: AtomicUsize = AtomicUsize::new(0);

    extern "C" {
        fn pthread_jit_write_protect_np(enabled: libc::c_int);
        fn sys_icache_invalidate(start: *mut libc::c_void, len: libc::size_t);
    }

    /// RAII guard that disables JIT write protection (enabling RW, disabling X) for the current
    /// thread on creation and restores RX (`enabled = 1`) on drop.
    struct WriteGuard;

    impl WriteGuard {
        #[inline]
        fn enter() -> Self {
            // SAFETY: `pthread_jit_write_protect_np(0)` is a thread-local macOS arm64 syscall/APRR
            // toggle allowing writes to `MAP_JIT` pages on this thread only.
            unsafe { pthread_jit_write_protect_np(0) };
            WriteGuard
        }
    }

    impl Drop for WriteGuard {
        #[inline]
        fn drop(&mut self) {
            // SAFETY: restores thread-local APRR protection to execute-only (RX) before any
            // generated code can be invoked.
            unsafe { pthread_jit_write_protect_np(1) };
        }
    }

    #[derive(Debug)]
    struct Chunk {
        base: *mut u8,
        len: usize,
    }

    /// Machine code in its place. The memory stays mapped as long as this lives, with or without the arena.
    #[derive(Clone, Debug)]
    pub(crate) struct Code {
        start: *const u8,
        _chunk: Rc<Chunk>,
    }

    impl Code {
        pub(crate) fn start(&self) -> *const u8 {
            self.start
        }
    }

    impl Chunk {
        /// A chunk for `min_bytes` or more, `room` at most.
        fn alloc(min_bytes: usize, room: usize) -> Result<Self, MemError> {
            let len = min_bytes.max(CHUNK_SIZE).checked_next_multiple_of(PAGE).filter(|len| *len <= room);
            let len = len.ok_or(MemError::OutOfMemory)?;
            // Relaxed: the count guards no other memory.
            MAPPED
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |all| {
                    all.checked_add(len).filter(|all| *all <= MAX_MAPPED_BYTES)
                })
                .map_err(|_| MemError::OutOfMemory)?;
            // SAFETY: anonymous `MAP_JIT` mapping with `PROT_READ | PROT_WRITE | PROT_EXEC` is the
            // documented macOS arm64 contract; hardware APRR enforces strict W^X at all times via
            // `pthread_jit_write_protect_np`.
            let ptr = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                    libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT,
                    -1,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED || ptr.is_null() {
                MAPPED.fetch_sub(len, Ordering::Relaxed);
                return Err(MemError::OutOfMemory);
            }
            Ok(Chunk { base: ptr.cast::<u8>(), len })
        }

        /// Where `bytes` more would begin and end after `used`, if they fit.
        fn place(&self, used: usize, bytes: usize) -> Option<(usize, usize)> {
            let start = used.checked_next_multiple_of(ALIGN)?;
            let end = start.checked_add(bytes)?;
            (end <= self.len).then_some((start, end))
        }
    }

    impl Drop for Chunk {
        fn drop(&mut self) {
            // SAFETY: `base` and `len` came directly from `libc::mmap` in `Chunk::alloc`, and this
            // chunk is unmapped once, when neither the arena nor any function in it is left.
            unsafe {
                libc::munmap(self.base.cast::<libc::c_void>(), self.len);
            }
            MAPPED.fetch_sub(self.len, Ordering::Relaxed);
        }
    }

    /// Bump-allocated W^X executable code arena owned by a single VM instance.
    pub struct JitArena {
        chunks: Vec<Rc<Chunk>>,
        /// How much of the last chunk is taken.
        used: usize,
        total_bytes: usize,
        limit: usize,
        refused: usize,
    }

    impl Default for JitArena {
        fn default() -> Self {
            Self::with_limit(MAX_ARENA_BYTES)
        }
    }

    impl JitArena {
        pub fn new() -> Self {
            Self::default()
        }

        /// An arena that maps `limit` bytes at most.
        pub fn with_limit(limit: usize) -> Self {
            Self { chunks: Vec::new(), used: 0, total_bytes: 0, limit, refused: 0 }
        }

        /// Total bytes of machine code emitted into this arena.
        pub fn emitted_bytes(&self) -> usize {
            self.total_bytes
        }

        /// How many functions got no memory.
        pub fn refused(&self) -> usize {
            self.refused
        }

        /// Writes `words` (AArch64 instructions) into W^X memory, restores RX protection,
        /// invalidates the instruction cache, and returns the code.
        pub(crate) fn emit(&mut self, words: &[u32]) -> Result<Code, MemError> {
            if words.is_empty() {
                return Err(MemError::EmptyCode);
            }
            let bytes = words.len().checked_mul(4).ok_or(MemError::OutOfMemory)?;
            let place = self.chunks.last().and_then(|chunk| chunk.place(self.used, bytes));
            let (offset, end) = match place {
                Some(place) => place,
                None => {
                    let mapped: usize = self.chunks.iter().map(|chunk| chunk.len).sum();
                    let chunk = Chunk::alloc(bytes, self.limit.saturating_sub(mapped));
                    self.chunks.push(Rc::new(chunk.inspect_err(|_| self.refused += 1)?));
                    (0, bytes)
                }
            };
            let chunk = self.chunks.last().ok_or(MemError::OutOfMemory)?;
            // SAFETY: `offset + bytes == end <= chunk.len` (`Chunk::place`, or a new chunk made for `bytes`),
            // `offset` is 16-byte aligned (and thus 4-byte aligned), and `WriteGuard` enables thread-local write
            // access to this `MAP_JIT` chunk only for the duration of the copy, restoring RX immediately on drop.
            let dst = unsafe { chunk.base.add(offset) };
            {
                let _guard = WriteGuard::enter();
                // SAFETY: `dst` is inside the owned `MAP_JIT` chunk, non-overlapping with `words`,
                // and properly aligned for `u32` copies.
                unsafe {
                    ptr::copy_nonoverlapping(words.as_ptr().cast::<u8>(), dst, bytes);
                }
            }
            // SAFETY: flush instruction cache for the newly written RX region before execution.
            unsafe {
                sys_icache_invalidate(dst.cast::<libc::c_void>(), bytes);
            }
            let code = Code { start: dst, _chunk: Rc::clone(chunk) };
            self.used = end;
            self.total_bytes += bytes;
            Ok(code)
        }
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
mod platform {
    use super::MemError;

    /// There is no machine code on this target.
    #[derive(Clone, Debug)]
    pub(crate) enum Code {}

    impl Code {
        pub(crate) fn start(&self) -> *const u8 {
            match *self {}
        }
    }

    #[derive(Default)]
    pub struct JitArena;

    impl JitArena {
        pub fn new() -> Self {
            Self
        }

        pub fn with_limit(_limit: usize) -> Self {
            Self
        }

        pub fn emitted_bytes(&self) -> usize {
            0
        }

        pub fn refused(&self) -> usize {
            0
        }

        pub(crate) fn emit(&mut self, _words: &[u32]) -> Result<Code, MemError> {
            Err(MemError::UnsupportedTarget)
        }
    }
}

pub(crate) use platform::Code;
pub use platform::JitArena;

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod tests {
    use super::*;

    #[test]
    fn an_arena_takes_its_share_and_leaves_the_rest() {
        const { assert!(MAX_ARENA_BYTES < MAX_MAPPED_BYTES) };
        // A mebibyte of `nop`: each has a chunk of its own.
        let words = vec![0xd503_201f_u32; (1 << 20) / 4];
        let mut arena = JitArena::new();
        let taken = std::iter::from_fn(|| arena.emit(&words).ok()).count();
        assert_eq!(taken, MAX_ARENA_BYTES >> 20);
        assert_eq!(arena.emit(&words[..1]).err(), Some(MemError::OutOfMemory));
        assert_eq!(arena.refused(), 2);
        assert!(JitArena::new().emit(&words).is_ok(), "another arena has room");
    }
}
