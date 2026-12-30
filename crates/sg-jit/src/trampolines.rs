//! `extern "C"` slow-path trampolines bridged from ARM64 JIT code to safe [`JitHost`] methods.

use crate::{JitCtx, JitHelpers, JitHost, EXIT_INTERRUPTED, EXIT_THROW};

#[inline(always)]
fn sync_after_gc<H: JitHost>(ctx: &mut JitCtx, host: &H) {
    let (ns, ne) = host.jit_nursery_range();
    ctx.nursery_start = ns;
    ctx.nursery_end = ne;
}

extern "C" fn h_refuel<H: JitHost>(ctx: *mut JitCtx, pc: u32) -> u32 {
    // SAFETY: `ctx` is a valid `&mut JitCtx` on the caller's stack and `ctx.host` is a valid `&H`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_refuel();
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_exec_op<H: JitHost>(ctx: *mut JitCtx, pc: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_exec_op(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_get_prop_slow<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, o: u32, name: u32, fb: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_get_prop_slow(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, d as u8, o as u8, name as u16, fb as u16);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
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
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_set_prop_slow(
        ctx.loaded_id,
        pc,
        ctx.frame_base,
        ctx.frame_top,
        o as u8,
        name as u16,
        a as u8,
        fb as u16,
        strict != 0,
    );
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_get_elem_slow<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, o: u32, k: u32, fb: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_get_elem_slow(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, d as u8, o as u8, k as u8, fb as u16);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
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
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_set_elem_slow(
        ctx.loaded_id,
        pc,
        ctx.frame_base,
        ctx.frame_top,
        o as u8,
        k as u8,
        a as u8,
        fb as u16,
        strict != 0,
    );
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_load_global<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, name: u32, or_undef: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_load_global(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, d as u8, name as u16, or_undef != 0);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_store_global<H: JitHost>(ctx: *mut JitCtx, pc: u32, name: u32, a: u32, strict: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_store_global(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, name as u16, a as u8, strict != 0);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_load_env<H: JitHost>(ctx: *mut JitCtx, d: u32, env: u32, depth: u32, slot: u32) {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &*ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    host.jit_load_env(ctx.frame_base, d as u8, env as u8, depth as u8, slot as u16);
}

extern "C" fn h_store_env<H: JitHost>(ctx: *mut JitCtx, env: u32, depth: u32, slot: u32, a: u32) {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &*ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    host.jit_store_env(ctx.frame_base, env as u8, depth as u8, slot as u16, a as u8);
}

extern "C" fn h_call_op<H: JitHost>(ctx: *mut JitCtx, pc: u32, d_w: u32, argc_kind: u32, fb: u32, _unused: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let d = (d_w & 0xFF) as u8;
    let w = ((d_w >> 8) & 0xFF) as u8;
    let argc = (argc_kind & 0xFF) as u8;
    let kind = ((argc_kind >> 8) & 0xFF) as u8;
    let rc = host.jit_call_op(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, d, w, argc, fb as u16, kind);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_call_getter<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    d: u32,
    o: u32,
    getter_bits: u64,
) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_call_getter(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, d as u8, o as u8, getter_bits);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_call_setter<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    o: u32,
    a: u32,
    setter_bits: u64,
) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_call_setter(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, o as u8, a as u8, setter_bits);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_define_prop_slow<H: JitHost>(
    ctx: *mut JitCtx,
    pc: u32,
    o: u32,
    name: u32,
    a: u32,
    fb: u32,
) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_define_prop_slow(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, o as u8, name as u16, a as u8, fb as u16);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_new_object<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_new_object(ctx.frame_base, ctx.frame_top, d as u8);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_new_array<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_new_array(ctx.frame_base, ctx.frame_top, d as u8);
    sync_after_gc(ctx, host);
    if rc != 0 {
        ctx.exit_kind = rc;
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_catch_throw<H: JitHost>(ctx: *mut JitCtx) -> u64 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let target_plus_one = host.jit_catch_throw(ctx.loaded_id, ctx.exit_pc, ctx.frame_base, ctx.frame_top);
    sync_after_gc(ctx, host);
    if target_plus_one != 0 {
        ctx.exit_kind = 0;
    }
    target_plus_one
}

extern "C" fn h_load_const_atom<H: JitHost>(ctx: *mut JitCtx, k: u32) -> u64 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &*ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    host.jit_load_const_atom(ctx.loaded_id, k as u16)
}

extern "C" fn h_write_barrier<H: JitHost>(ctx: *mut JitCtx, obj_bits: u64, slot: u32, val_bits: u64) {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &*ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    host.jit_write_barrier(obj_bits, slot, val_bits);
}

extern "C" fn h_truthy<H: JitHost>(ctx: *mut JitCtx, val_bits: u64) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &*ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    u32::from(host.jit_truthy(val_bits))
}

extern "C" fn h_cmp_slow<H: JitHost>(ctx: *mut JitCtx, pc: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_cmp_slow(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top);
    sync_after_gc(ctx, host);
    if rc >= 2 {
        ctx.exit_kind = if rc == 3 { EXIT_INTERRUPTED } else { EXIT_THROW };
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_for_in_next<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, a: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_for_in_next(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, d as u8, a as u8);
    sync_after_gc(ctx, host);
    if rc >= 2 {
        ctx.exit_kind = if rc == 3 { EXIT_INTERRUPTED } else { EXIT_THROW };
        ctx.exit_pc = pc;
    }
    rc
}

extern "C" fn h_iterator_step<H: JitHost>(ctx: *mut JitCtx, pc: u32, d: u32, i: u32, n: u32) -> u32 {
    // SAFETY: `ctx` and `ctx.host` are live for the duration of `execute`.
    let ctx = unsafe { &mut *ctx };
    let host = unsafe { &*(ctx.host.cast::<H>()) };
    let rc = host.jit_iterator_step(ctx.loaded_id, pc, ctx.frame_base, ctx.frame_top, d as u8, i as u8, n as u8);
    sync_after_gc(ctx, host);
    if rc >= 2 {
        ctx.exit_kind = if rc == 3 { EXIT_INTERRUPTED } else { EXIT_THROW };
        ctx.exit_pc = pc;
    }
    rc
}

pub(crate) fn make_helpers<H: JitHost>() -> JitHelpers {
    JitHelpers {
        refuel: h_refuel::<H>,
        exec_op: h_exec_op::<H>,
        get_prop_slow: h_get_prop_slow::<H>,
        set_prop_slow: h_set_prop_slow::<H>,
        get_elem_slow: h_get_elem_slow::<H>,
        set_elem_slow: h_set_elem_slow::<H>,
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
