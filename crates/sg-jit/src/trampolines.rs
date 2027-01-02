//! `extern "C"` slow-path trampolines bridged from ARM64 JIT code to safe [`JitHost`] methods.
//!
//! A host method may panic: it can run a function of the embedder. The panic must not unwind out of an `extern "C"`
//! function (that aborts) nor through machine code, which has no unwind tables. So [`enter`] catches it, keeps its
//! payload in the context and answers with whatever makes the machine code leave through its epilogue, frame after
//! frame, with [`EXIT_PANIC`]. [`crate::execute`] raises it again. `EXIT_PANIC` is not `EXIT_THROW`: no epilogue
//! looks for a handler, so the page's `catch` and `finally` do not see it.

use crate::{JitCtx, JitHelpers, JitHost, EXIT_INTERRUPTED, EXIT_PANIC, EXIT_STOPPED, EXIT_THROW};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// What `cmp_slow`, `for_in_next` and `iterator_step` answer when the frame has to be left: the kind of exit is then
/// read from the context.
const LEAVE: u32 = 2;

/// Runs `f`, or answers `on_panic` if it panicked, with the panic kept in the context.
#[inline(always)]
fn enter<H: JitHost, R>(ctx: *mut JitCtx, on_panic: R, f: impl FnOnce(&mut JitCtx, &H) -> R) -> R {
    // SAFETY: only machine code calls the trampolines, with the context `execute::<H>` gave it: a `JitCtx` on the
    // stack of that `execute`, which is still running and does not touch it meanwhile, so `&mut` is its only
    // reference. `host` was made there from a `&H` that outlives the call, for the same `H` (`make_helpers::<H>`).
    let host = unsafe { &*(*ctx).host.cast::<H>() };
    let ctx = unsafe { &mut *ctx };
    // `AssertUnwindSafe`: nobody looks at the host's state before the panic goes on from `execute`. By then the
    // borrows and guards of the Rust frames under this one are released, as in any unwinding, and the fields of the
    // context are plain numbers and pointers that are valid whatever was written last.
    match catch_unwind(AssertUnwindSafe(|| f(ctx, host))) {
        Ok(r) => r,
        Err(payload) => {
            // Machine code calls no helper after a panic, so nothing is dropped here (a payload's own `Drop` could
            // panic again, and here that would abort).
            ctx.panic = Some(payload);
            ctx.exit_kind = EXIT_PANIC;
            on_panic
        }
    }
}

/// A helper that answers 0 or the kind of exit.
#[inline(always)]
fn status<H: JitHost>(ctx: *mut JitCtx, pc: u32, f: impl FnOnce(&mut JitCtx, &H) -> u32) -> u32 {
    enter::<H, _>(ctx, EXIT_PANIC, |ctx, host| {
        let rc = f(ctx, host);
        sync_after_gc(ctx, host);
        if rc != 0 {
            ctx.exit_kind = rc;
            ctx.exit_pc = pc;
        }
        rc
    })
}

/// A helper that answers 0 or 1, 2 for a throw, 3 for an interrupt or 4 to stop.
#[inline(always)]
fn answer<H: JitHost>(ctx: *mut JitCtx, pc: u32, f: impl FnOnce(&mut JitCtx, &H) -> u32) -> u32 {
    enter::<H, _>(ctx, LEAVE, |ctx, host| {
        let rc = f(ctx, host);
        sync_after_gc(ctx, host);
        if rc >= LEAVE {
            ctx.exit_kind = match rc {
                LEAVE => EXIT_THROW,
                3 => EXIT_INTERRUPTED,
                _ => EXIT_STOPPED,
            };
            ctx.exit_pc = pc;
        }
        rc
    })
}

#[inline(always)]
fn sync_after_gc<H: JitHost>(ctx: &mut JitCtx, host: &H) {
    let (ns, ne) = host.jit_nursery_range();
    ctx.nursery_start = ns;
    ctx.nursery_end = ne;
    ctx.string_proto = host.jit_string_proto();
}

extern "C" fn h_refuel<H: JitHost>(ctx: *mut JitCtx, pc: u32) -> u32 {
    enter::<H, _>(ctx, EXIT_PANIC, |ctx, host| {
        let rc = host.jit_refuel();
        if rc != 0 {
            ctx.exit_kind = rc;
            ctx.exit_pc = pc;
        }
        rc
    })
}

extern "C" fn h_exec_op<H: JitHost>(ctx: *mut JitCtx, pc: u32) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_exec_op(ctx.frame(pc))
    })
}

extern "C" fn h_get_prop_slow<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, o: u32, name: u32, fb: u32) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_get_prop_slow(ctx.frame(pc), d as u8, o as u8, name as u16, fb as u16)
    })
}

extern "C" fn h_set_prop_slow<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    o: u32,
    name: u32,
    a: u32,
    fb: u32,
    strict: u32,
) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_set_prop_slow(
            ctx.frame(pc),
            o as u8,
            name as u16,
            a as u8,
            fb as u16,
            strict != 0,
        )
    })
}

extern "C" fn h_get_elem_slow<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, o: u32, k: u32, fb: u32) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_get_elem_slow(ctx.frame(pc), d as u8, o as u8, k as u8, fb as u16)
    })
}

extern "C" fn h_set_elem_slow<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    o: u32,
    k: u32,
    a: u32,
    fb: u32,
    strict: u32,
) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_set_elem_slow(
            ctx.frame(pc),
            o as u8,
            k as u8,
            a as u8,
            fb as u16,
            strict != 0,
        )
    })
}

extern "C" fn h_load_global<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, name: u32, or_undef: u32) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_load_global(ctx.frame(pc), d as u8, name as u16, or_undef != 0)
    })
}

extern "C" fn h_store_global<H: JitHost>(ctx: *mut JitCtx, pc: u32, name: u32, a: u32, strict: u32) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_store_global(ctx.frame(pc), name as u16, a as u8, strict != 0)
    })
}

extern "C" fn h_load_env<H: JitHost>(ctx: *mut JitCtx, d: u32, env: u32, depth: u32, slot: u32) -> u32 {
    enter::<H, _>(ctx, EXIT_PANIC, |ctx, host| {
        host.jit_load_env(ctx.frame_base, d as u8, env as u8, depth as u8, slot as u16);
        0
    })
}

extern "C" fn h_store_env<H: JitHost>(ctx: *mut JitCtx, env: u32, depth: u32, slot: u32, a: u32) -> u32 {
    enter::<H, _>(ctx, EXIT_PANIC, |ctx, host| {
        host.jit_store_env(ctx.frame_base, env as u8, depth as u8, slot as u16, a as u8);
        0
    })
}

/// What the two below answer when the slow path has to do it. 0 is done, and anything else a panic.
pub(crate) const ELEM_SLOW: u32 = 1;

extern "C" fn h_get_typed_elem<H: JitHost>(ctx: *mut JitCtx, d: u32, o: u32, k: u32) -> u32 {
    enter::<H, _>(ctx, EXIT_PANIC, |ctx, host| match host.jit_get_typed_elem(ctx.frame_base, d as u8, o as u8, k as u8) {
        true => 0,
        false => ELEM_SLOW,
    })
}

extern "C" fn h_set_typed_elem<H: JitHost>(ctx: *mut JitCtx, o: u32, k: u32, a: u32) -> u32 {
    enter::<H, _>(ctx, EXIT_PANIC, |ctx, host| match host.jit_set_typed_elem(ctx.frame_base, o as u8, k as u8, a as u8) {
        true => 0,
        false => ELEM_SLOW,
    })
}

const _: () = assert!(EXIT_PANIC != 0 && EXIT_PANIC != ELEM_SLOW);

extern "C" fn h_call_op<H: JitHost>(ctx: *mut JitCtx, pc: u32, d_w: u32, argc_kind: u32, fb: u32, _unused: u32) -> u32 {
    let d = (d_w & 0xFF) as u8;
    let w = ((d_w >> 8) & 0xFF) as u8;
    let argc = (argc_kind & 0xFF) as u8;
    let kind = ((argc_kind >> 8) & 0xFF) as u8;
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_call_op(ctx.frame(pc), d, w, argc, fb as u16, kind)
    })
}

extern "C" fn h_call_getter<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    d: u32,
    o: u32,
    getter_bits: u64,
) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_call_getter(ctx.frame(pc), d as u8, o as u8, getter_bits)
    })
}

extern "C" fn h_call_setter<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    o: u32,
    a: u32,
    setter_bits: u64,
) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_call_setter(ctx.frame(pc), o as u8, a as u8, setter_bits)
    })
}

extern "C" fn h_define_prop_slow<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    o: u32,
    name: u32,
    a: u32,
    fb: u32,
) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_define_prop_slow(ctx.frame(pc), o as u8, name as u16, a as u8, fb as u16)
    })
}

extern "C" fn h_new_object<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_new_object(ctx.frame_base, ctx.frame_top, d as u8)
    })
}

extern "C" fn h_new_array<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32) -> u32 {
    status::<H>(ctx, pc, |ctx, host| {
        host.jit_new_array(ctx.frame_base, ctx.frame_top, d as u8)
    })
}

extern "C" fn h_catch_throw<H: JitHost>(ctx: *mut JitCtx) -> u64 {
    enter::<H, _>(ctx, 0, |ctx, host| {
        let target_plus_one = host.jit_catch_throw(ctx.loaded_id, ctx.exit_pc, ctx.frame_base, ctx.frame_top);
        sync_after_gc(ctx, host);
        if target_plus_one != 0 {
            ctx.exit_kind = 0;
        }
        target_plus_one
    })
}

extern "C" fn h_load_const_atom<H: JitHost>(ctx: *mut JitCtx, k: u32) -> u64 {
    // The bits of an atom are never 0 (that is the number 0).
    enter::<H, _>(ctx, 0, |ctx, host| host.jit_load_const_atom(ctx.loaded_id, k as u16))
}

extern "C" fn h_write_barrier<H: JitHost>(ctx: *mut JitCtx, obj_bits: u64, slot: u32, val_bits: u64) -> u32 {
    enter::<H, _>(ctx, EXIT_PANIC, |_, host| {
        host.jit_write_barrier(obj_bits, slot, val_bits);
        0
    })
}

extern "C" fn h_truthy<H: JitHost>(ctx: *mut JitCtx, val_bits: u64) -> u32 {
    enter::<H, _>(ctx, LEAVE, |_, host| u32::from(host.jit_truthy(val_bits)))
}

extern "C" fn h_cmp_slow<H: JitHost>(ctx: *mut JitCtx, pc: u32) -> u32 {
    answer::<H>(ctx, pc, |ctx, host| {
        host.jit_cmp_slow(ctx.frame(pc))
    })
}

extern "C" fn h_for_in_next<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, a: u32) -> u32 {
    answer::<H>(ctx, pc, |ctx, host| {
        host.jit_for_in_next(ctx.frame(pc), d as u8, a as u8)
    })
}

extern "C" fn h_iterator_step<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, i: u32, n: u32) -> u32 {
    answer::<H>(ctx, pc, |ctx, host| {
        host.jit_iterator_step(ctx.frame(pc), d as u8, i as u8, n as u8)
    })
}

pub(crate) fn make_helpers<H: JitHost>() -> JitHelpers {
    JitHelpers {
        refuel: h_refuel::<H>,
        exec_op: h_exec_op::<H>,
        get_prop_slow: h_get_prop_slow::<H>,
        set_prop_slow: h_set_prop_slow::<H>,
        get_elem_slow: h_get_elem_slow::<H>,
        set_elem_slow: h_set_elem_slow::<H>,
        get_typed_elem: h_get_typed_elem::<H>,
        set_typed_elem: h_set_typed_elem::<H>,
        load_global: h_load_global::<H>,
        store_global: h_store_global::<H>,
        load_env: h_load_env::<H>,
        store_env: h_store_env::<H>,
        call_op: h_call_op::<H>,
        call_getter: h_call_getter::<H>,
        call_setter: h_call_setter::<H>,
        define_prop_slow: h_define_prop_slow::<H>,
        new_object: h_new_object::<H>,
        new_array: h_new_array::<H>,
        catch_throw: h_catch_throw::<H>,
        load_const_atom: h_load_const_atom::<H>,
        write_barrier: h_write_barrier::<H>,
        truthy: h_truthy::<H>,
        cmp_slow: h_cmp_slow::<H>,
        for_in_next: h_for_in_next::<H>,
        iterator_step: h_iterator_step::<H>,
    }
}
