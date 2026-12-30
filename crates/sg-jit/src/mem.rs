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

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod platform {
    use super::MemError;
    use std::ptr;

    /// Default chunk size (1 MiB, multiple of 16 KiB Apple Silicon page size).
    const CHUNK_SIZE: usize = 1 << 20;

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

    struct Chunk {
        base: *mut u8,
        len: usize,
        used: usize,
    }

    impl Chunk {
        fn alloc(min_bytes: usize) -> Result<Self, MemError> {
            let page = 16 * 1024;
            let len = min_bytes.max(CHUNK_SIZE).div_ceil(page) * page;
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
                return Err(MemError::OutOfMemory);
            }
            Ok(Chunk { base: ptr.cast::<u8>(), len, used: 0 })
        }
    }

    impl Drop for Chunk {
        fn drop(&mut self) {
            // SAFETY: `base` and `len` came directly from `libc::mmap` in `Chunk::alloc`, and this
            // chunk is unmapped once when the owning `JitArena` is dropped (no code runs after).
            unsafe {
                libc::munmap(self.base.cast::<libc::c_void>(), self.len);
            }
        }
    }

    /// Bump-allocated W^X executable code arena owned by a single VM instance.
    #[derive(Default)]
    pub struct JitArena {
        chunks: Vec<Chunk>,
        total_bytes: usize,
    }

    impl JitArena {
        pub fn new() -> Self {
            Self::default()
        }

        /// Total bytes of machine code emitted into this arena.
        pub fn emitted_bytes(&self) -> usize {
            self.total_bytes
        }

        /// Writes `words` (AArch64 instructions) into W^X memory, restores RX protection,
        /// invalidates the instruction cache, and returns the immutable entry pointer.
        pub fn emit(&mut self, words: &[u32]) -> Result<*const u8, MemError> {
            if words.is_empty() {
                return Err(MemError::EmptyCode);
            }
            let bytes = words.len().checked_mul(4).ok_or(MemError::OutOfMemory)?;
            // Align each function entry to 16 bytes for optimal Apple Silicon fetch/decode.
            let align_up = |n: usize| (n + 15) & !15;
            let need_new = self
                .chunks
                .last()
                .is_none_or(|c| align_up(c.used).saturating_add(bytes) > c.len);
            if need_new {
                self.chunks.push(Chunk::alloc(bytes)?);
            }
            let chunk = self.chunks.last_mut().expect("chunk just pushed");
            let offset = align_up(chunk.used);
            debug_assert!(offset + bytes <= chunk.len);
            // SAFETY: `offset + bytes <= chunk.len`, `offset` is 16-byte aligned (and thus 4-byte
            // aligned), and `WriteGuard` enables thread-local write access to this `MAP_JIT` chunk
            // only for the duration of the copy, restoring RX immediately on drop.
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
            chunk.used = offset + bytes;
            self.total_bytes += bytes;
            Ok(dst as *const u8)
        }
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
mod platform {
    use super::MemError;

    #[derive(Default)]
    pub struct JitArena;

    impl JitArena {
        pub fn new() -> Self {
            Self
        }

        pub fn emitted_bytes(&self) -> usize {
            0
        }

        pub fn emit(&mut self, _words: &[u32]) -> Result<*const u8, MemError> {
            Err(MemError::UnsupportedTarget)
        }
    }
}

pub use platform::JitArena;
