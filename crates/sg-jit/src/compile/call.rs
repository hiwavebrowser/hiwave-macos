//! Direct polymorphic `CallIcSlot`, slow `Call`/`Construct`, and `Return` codegen.

use super::{
    emit_ic_addr, emit_sync_fuel_and_call, FUEL_RELOAD, OBJECT_KIND, OFF_FN_CODE, OFF_TAG, RESERVE,
    T_UNDEFINED,
};
use crate::arm64::*;
use crate::frames::SaveArea;
use crate::{CallIc, CallIcSlot, JitCtx, JitHelpers, CALL_IC_LEXICAL, CALL_IC_WAYS, EXIT_RETURN};
use sg_bytecode::{Function, Op};
use std::mem::{offset_of, size_of};

pub(super) fn try_emit(a: &mut Asm, func: &Function, pc: usize, op: Op, epilogue: Label) -> bool {
    match op {
        Op::Call { d, w, argc, fb } => emit_call(a, func, pc, d, w, argc, fb, epilogue),
        Op::Construct { d, w, argc, fb } | Op::ConstructAs { d, w, argc, fb } => {
            let kind: u32 = if matches!(op, Op::Construct { .. }) { 1 } else { 2 };
            a.ldr_x(X9, X20, offset_of!(JitCtx, calls) as u32);
            a.add_x_imm(X9, X9, 1);
            a.str_x(X9, X20, offset_of!(JitCtx, calls) as u32);
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            a.mov_imm32(W2, u32::from(d) | (u32::from(w) << 8));
            a.mov_imm32(W3, u32::from(argc) | (kind << 8));
            a.mov_imm32(W4, u32::from(fb));
            a.movz_w(W5, 0, 0);
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, call_op), true, epilogue);
        }
        Op::Return { a: ra } => {
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            let store_ret = a.label();
            a.ldr_w(W9, X20, offset_of!(JitCtx, constructing) as u32);
            a.cbz_w(W9, store_ret);
            a.eor_x(X10, X0, X24);
            a.tst_x_hi16(X10);
            a.b_cond(Cond::Eq, store_ret);
            a.ldr_x(X0, X19, 8);
            a.bind(store_ret);
            a.str_x(X0, X20, offset_of!(JitCtx, return_value) as u32);
            a.mov_imm32(W0, EXIT_RETURN);
            a.str_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
            a.b(epilogue);
        }
        Op::ReturnUndefined {} => {
            let is_ctor = a.label();
            let store_ret = a.label();
            a.ldr_w(W9, X20, offset_of!(JitCtx, constructing) as u32);
            a.cbnz_w(W9, is_ctor);
            a.mov_imm64(X0, T_UNDEFINED);
            a.b(store_ret);
            a.bind(is_ctor);
            a.ldr_x(X0, X19, 8);
            a.bind(store_ret);
            a.str_x(X0, X20, offset_of!(JitCtx, return_value) as u32);
            a.mov_imm32(W0, EXIT_RETURN);
            a.str_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
            a.b(epilogue);
        }
        _ => return false,
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn emit_call(a: &mut Asm, func: &Function, pc: usize, d: u8, w: u8, argc: u8, fb: u16, epilogue: Label) {
    let slow_call = a.label();
    let do_refuel = a.label();
    let after_refuel = a.label();
    let done = a.label();

    a.ldr_x(X9, X20, offset_of!(JitCtx, calls) as u32);
    a.add_x_imm(X9, X9, 1);
    a.str_x(X9, X20, offset_of!(JitCtx, calls) as u32);
    a.subs_w_imm(X21.w(), X21.w(), 1);
    a.b_cond(Cond::Eq, do_refuel);
    a.b(after_refuel);
    a.bind(do_refuel);
    a.mov_imm32(X21.w(), FUEL_RELOAD);
    a.ldr_x(X9, X20, offset_of!(JitCtx, refuels) as u32);
    a.add_x_imm(X9, X9, 1);
    a.str_x(X9, X20, offset_of!(JitCtx, refuels) as u32);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, refuel), true, epilogue);
    a.bind(after_refuel);

    if func.far == 0 {
        emit_direct_call_fast(a, pc, d, w, argc, fb, slow_call, done, epilogue);
    }

    a.bind(slow_call);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(d) | (u32::from(w) << 8));
    a.mov_imm32(W3, u32::from(argc));
    a.mov_imm32(W4, u32::from(fb));
    a.movz_w(W5, 0, 0);
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, call_op), true, epilogue);

    a.bind(done);
}

fn emit_probe_call_ic(a: &mut Asm, fb: u16, matched: Label, slow_call: Label) {
    let probe = a.label();
    emit_ic_addr(a, X10, X27, fb, std::mem::size_of::<CallIcSlot>() as u32);
    a.mov_imm32(W8, CALL_IC_WAYS as u32);

    a.bind(probe);
    a.ldr_x(X14, X10, offset_of!(CallIc, entry) as u32);
    a.cbz_x(X14, slow_call);
    a.ldr_w(W13, X10, offset_of!(CallIc, code_id) as u32);
    a.cmp_w(W11, W13);
    a.b_cond(Cond::Eq, matched);
    a.subs_w_imm(W8, W8, 1);
    a.b_cond(Cond::Eq, slow_call);
    a.add_x_imm(X10, X10, std::mem::size_of::<CallIc>() as u16);
    a.b(probe);
}

/// Two words at once: base with top, and the function's number with `constructing`, lie next to each other in the same
/// order in [`JitCtx`] and in a [`SaveArea`], the low half first. So do the two cache pointers in a [`SaveArea`].
const FRAME_PAIR: i32 = offset_of!(SaveArea, base) as i32;
const IC_PAIR: i32 = offset_of!(SaveArea, ic_ptr) as i32;
const _: () = {
    assert!(offset_of!(SaveArea, top) == offset_of!(SaveArea, base) + 4);
    assert!(offset_of!(SaveArea, loaded_id) == offset_of!(SaveArea, base) + 8);
    assert!(offset_of!(SaveArea, constructing) == offset_of!(SaveArea, loaded_id) + 4);
    assert!(offset_of!(SaveArea, call_ic_ptr) == offset_of!(SaveArea, ic_ptr) + 8);
    assert!(offset_of!(JitCtx, frame_top) == offset_of!(JitCtx, frame_base) + 4);
    assert!(offset_of!(JitCtx, frame_base) % 8 == 0 && offset_of!(JitCtx, loaded_id) % 8 == 0);
    assert!(offset_of!(JitCtx, constructing) == offset_of!(JitCtx, loaded_id) + 4);
};

/// Saves the caller's metadata on the stack, where `JitFrame::caller` reads it. Its depth is in W11; leaves its top
/// in W1.
fn emit_save_caller(a: &mut Asm, pc: usize) {
    a.sub_x_imm(SP, SP, size_of::<SaveArea>() as u16);
    a.ldr_x(X0, X20, offset_of!(JitCtx, frame_base) as u32);
    a.ldr_x(X2, X20, offset_of!(JitCtx, loaded_id) as u32);
    a.stp_off(X0, X2, FRAME_PAIR);
    a.lsr_x_imm(X1, X0, 32);
    a.stp_off(X22, X27, IC_PAIR);
    a.str_w(W11, SP, offset_of!(SaveArea, depth) as u32);
    a.mov_imm32(W0, pc as u32);
    a.str_w(W0, SP, offset_of!(SaveArea, pc) as u32);
}

#[allow(clippy::too_many_arguments)]
fn emit_direct_call_fast(
    a: &mut Asm,
    pc: usize,
    d: u8,
    w: u8,
    argc: u8,
    fb: u16,
    slow_call: Label,
    done: Label,
    epilogue: Label,
) {
    a.ldr_x(X0, X19, u32::from(w) * 8);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow_call);
    a.ldrh(W11, X9, 2);
    a.cmp_w_imm(W11, OBJECT_KIND);
    a.b_cond(Cond::Ne, slow_call);

    a.ldr_x(X11, X9, OFF_TAG);
    a.eor_x(X12, X11, X23);
    a.tst_x_hi32(X12);
    a.b_cond(Cond::Ne, slow_call);
    a.ldr_w(W13, X20, offset_of!(JitCtx, expected_fn_tag) as u32);
    // Compare against the active realm, even when another realm populated this site.
    // Delta 0 = SCRIPT, delta 1 = SCRIPT_WITH_THIS; anything else is NATIVE or another realm.
    a.subs_w(X16.w(), W11, W13);
    a.cmp_w_imm(X16.w(), 1);
    a.b_cond(Cond::Hi, slow_call);

    a.ldr_x(X11, X9, OFF_FN_CODE);
    a.mov_x(X17, X9);

    let matched = a.label();
    emit_probe_call_ic(a, fb, matched, slow_call);

    a.bind(matched);
    a.ldrb(W9, X10, offset_of!(CallIc, flags) as u32);
    a.mov_imm32(W13, u32::from(CALL_IC_LEXICAL));
    a.and_w(W13, W9, W13);
    a.cmp_w(X16.w(), W13);
    a.b_cond(Cond::Ne, slow_call);

    let this_ok = a.label();
    a.lsr_x_imm(X9, X9, 1);
    a.cbz_w(W9, this_ok);
    a.ldr_x(X11, X19, (u32::from(w) + 1) * 8);
    a.eor_x(X12, X11, X24);
    a.tst_x_hi16(X12);
    a.b_cond(Cond::Ne, slow_call);
    a.bind(this_ok);

    // Too many frames, or past the VM's share of the native stack: the host makes the call, which ends in a RangeError.
    a.ldr_w(W11, X20, offset_of!(JitCtx, depth) as u32);
    a.ldr_w(W12, X20, offset_of!(JitCtx, depth_limit) as u32);
    a.cmp_w(W11, W12);
    a.b_cond(Cond::Hs, slow_call);

    a.ldr_w(W12, X20, offset_of!(JitCtx, frame_base) as u32);
    a.add_w_imm(W12, W12, u16::from(w));
    a.ldrh(W15, X10, offset_of!(CallIc, frame_size) as u32);
    a.ldrb(W13, X10, offset_of!(CallIc, params) as u32);
    a.add_x(X9, X12, X15); // new_end = new_base + frame_size

    a.add_x_imm(X0, X12, 256);
    let use_end = a.label();
    let check_len = a.label();
    a.cmp_x(X9, X0);
    a.b_cond(Cond::Hs, use_end);
    a.b(check_len);
    a.bind(use_end);
    a.mov_x(X0, X9);
    a.bind(check_len);
    a.add_x_imm(X0, X0, RESERVE as u16);
    a.ldr_x(X1, X20, offset_of!(JitCtx, regs_len) as u32);
    a.cmp_x(X0, X1);
    a.b_cond(Cond::Hi, slow_call);

    // All guards passed. C is two slots after the code (B is the environment).
    let ready = a.label();
    a.cbz_w(X16.w(), ready);
    a.ldr_x(X0, X17, OFF_FN_CODE + 16);
    a.str_x(X0, X19, (u32::from(w) + 1) * 8);
    a.bind(ready);

    // Fill undefined into `[min(argc, params) + 2 .. frame_size]`.
    a.add_x_imm(X0, X19, u16::from(w) * 8);
    a.mov_imm32(W1, u32::from(argc));
    let use_argc = a.label();
    a.cmp_w(W1, W13);
    a.b_cond(Cond::Lo, use_argc);
    a.mov_w(W1, W13);
    a.bind(use_argc);
    a.add_w_imm(W1, W1, 2);
    let fill_loop = a.label();
    let fill_done = a.label();
    a.mov_imm64(X2, T_UNDEFINED);
    a.bind(fill_loop);
    a.cmp_w(W1, W15);
    a.b_cond(Cond::Hs, fill_done);
    a.str_x_reg_lsl3(X2, X0, X1);
    a.add_w_imm(W1, W1, 1);
    a.b(fill_loop);
    a.bind(fill_done);

    emit_save_caller(a, pc);

    // Install callee metadata into ctx.
    let top_ok = a.label();
    a.cmp_w(W1, W9);
    a.b_cond(Cond::Hs, top_ok);
    a.mov_w(W1, W9);
    a.bind(top_ok);
    a.add_x_lsl(X0, X12, X1, 32);
    a.str_x(X0, X20, offset_of!(JitCtx, frame_base) as u32);
    // With `constructing` 0.
    a.ldr_w(W0, X10, offset_of!(CallIc, code_id) as u32);
    a.str_x(X0, X20, offset_of!(JitCtx, loaded_id) as u32);
    a.add_w_imm(W11, W11, 1);
    a.str_w(W11, X20, offset_of!(JitCtx, depth) as u32);
    a.ldr_x(X0, X10, offset_of!(CallIc, ic_ptr) as u32);
    a.str_x(X0, X20, offset_of!(JitCtx, ic_ptr) as u32);
    a.ldr_x(X0, X10, offset_of!(CallIc, call_ic_ptr) as u32);
    a.str_x(X0, X20, offset_of!(JitCtx, call_ic_ptr) as u32);
    a.str_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
    // Every frame counts its loops from the limit. This frame's count stays in X28, which the callee saves and puts back
    // however it leaves, so it is not read from `ctx.remaining` afterwards: that is the callee's.
    a.ldr_x(X0, X20, offset_of!(JitCtx, loop_limit) as u32);
    a.str_x(X0, X20, offset_of!(JitCtx, remaining) as u32);

    // Direct native call.
    a.mov_x(X0, X20);
    a.movz_x(X1, 0, 0);
    a.blr(X14);

    // Reload fuel and restore caller metadata.
    a.ldr_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
    a.ldp_off(X1, X3, FRAME_PAIR);
    a.ldp_off(X22, X27, IC_PAIR);
    a.ldr_w(W5, SP, offset_of!(SaveArea, depth) as u32);
    a.add_x_imm(SP, SP, size_of::<SaveArea>() as u16);

    a.str_x(X1, X20, offset_of!(JitCtx, frame_base) as u32);
    a.str_x(X3, X20, offset_of!(JitCtx, loaded_id) as u32);
    a.str_x(X22, X20, offset_of!(JitCtx, ic_ptr) as u32);
    a.str_x(X27, X20, offset_of!(JitCtx, call_ic_ptr) as u32);
    a.str_w(W5, X20, offset_of!(JitCtx, depth) as u32);

    let call_ok = a.label();
    a.cbz_w(W0, call_ok);
    a.mov_imm32(W1, pc as u32);
    a.str_w(W1, X20, offset_of!(JitCtx, exit_pc) as u32);
    a.b(epilogue);

    a.bind(call_ok);
    a.ldr_x(X0, X20, offset_of!(JitCtx, return_value) as u32);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);
}
