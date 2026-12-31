//! Bytecode-to-AArch64 compiler for Striped Gorilla (`sg-bytecode::Function` -> native ARM64).
//!
//! Register allocation inside compiled functions (AAPCS64 callee-saved):
//! - `X19`: `frame_regs` pointer (`ctx.regs_base + ctx.frame_base * 8`)
//! - `X20`: `ctx: *mut JitCtx`
//! - `X21`: `fuel: u64` (low 32 bits)
//! - `X22`: `ic_ptr: *const PropIcSlot`
//! - `X23`: `T_INT32_TAG` (`0xFFF1_0000_0000_0000`)
//! - `X24`: `T_OBJECT_TAG` (`0xFFFD_0000_0000_0000`)
//! - `X25`: `T_BOOL_FALSE` (`0xFFF4_0000_0000_0000`)
//! - `X26`: `helpers: *const JitHelpers`
//! - `X27`: `call_ic_ptr: *const CallIc`
//! - `X28`: `remaining: u64` (loop rounds left to this frame, from `ctx.loop_limit`; `u64::MAX` without a limit)

mod arith;
mod call;
mod control;
mod prop;

use crate::arm64::*;
use crate::{CompiledFn, JitArena, JitCtx, JitHelpers, EXIT_BAILOUT, EXIT_THROW};
use sg_bytecode::{Function, Op};
use std::mem::offset_of;

pub(super) const T_INT32_TAG: u64 = 0xFFF1_0000_0000_0000;
pub(super) const T_UNDEFINED: u64 = 0xFFF2_0000_0000_0000;
pub(super) const T_NULL: u64 = 0xFFF3_0000_0000_0000;
pub(super) const T_BOOL_FALSE: u64 = 0xFFF4_0000_0000_0000;
pub(super) const T_BOOL_TRUE: u64 = 0xFFF4_0000_0000_0001;
pub(super) const T_HOLE: u64 = 0xFFF5_0000_0000_0000;
pub(super) const T_STRING_HI16: u16 = 0xFFFA;
pub(super) const T_SYMBOL_HI16: u16 = 0xFFFB;
pub(super) const T_OBJECT_TAG: u64 = 0xFFFD_0000_0000_0000;
pub(super) const CANON_NAN: u64 = 0x7FF8_0000_0000_0000;
/// `Class::HtmlDda as u8`, pinned by `const assert!` in `sg-store`.
pub(super) const CLASS_HTML_DDA: u16 = 47;
/// Byte 4 of the 64-bit shape word at `OFF_SHAPE_ID` holds `HOLEY` (bit 0) and 7-bit class (bits 1..7).
pub(super) const OFF_CLASS_BYTE: u32 = OFF_SHAPE_ID + 4;
/// Low 32 bits of word 0 of a string data object (`HEADER_WORDS * 8 = 16`) store UTF-16 unit length.
pub(super) const OFF_STRING_LEN: u32 = 2 * 8;

/// Maximum bytecode instructions in a single function eligible for JIT compilation.
const MAX_CODE_LEN: usize = 16_384;
/// Mirror of `sg_vm::FUEL`.
pub(super) const FUEL_RELOAD: u32 = 4096;
/// Mirror of `sg_vm::MAX_FRAMES` and `RESERVE`.
pub(super) const MAX_FRAMES: u32 = 10_000;
pub(super) const RESERVE: u32 = 64;
/// What a compiled function takes on the native stack. Nothing else moves the stack pointer but the save area of a
/// direct call: [`crate::frames`] finds the save areas by that.
pub(crate) const FRAME_BYTES: usize = 112;

/// Object slot byte offsets matching `sg-heap` (`HEADER_WORDS = 2`) and `sg-store` (`INLINE = 4`).
pub(super) const OFF_SHAPE_ID: u32 = 8;
pub(super) const OFF_OVERFLOW: u32 = (2 + 4) * 8; // 0x30
pub(super) const OFF_ELEMENTS: u32 = (2 + 5) * 8; // 0x38
pub(super) const OFF_PROTO: u32 = (2 + 6) * 8; // 0x40
pub(super) const OFF_TAG: u32 = (2 + 7) * 8; // 0x48
pub(super) const OFF_FN_CODE: u32 = (2 + 8) * 8; // 0x50
pub(super) const OFF_FN_ENV: u32 = (2 + 9) * 8; // 0x58
pub(super) const OFF_ARRAY_LEN: u32 = (2 + 8) * 8; // 0x50
pub(super) const OFF_ELEMS_LEN: u32 = 2 * 8; // 0x10 (slot 0 of elements array)
pub(super) const OFF_ENV_OUTER: u32 = 2 * 8; // 0x10 (slot 0 of Env)
pub(super) const OFF_PAIR_GETTER: u32 = 2 * 8; // 0x10 (slot 0 of PAIR_KIND accessor pair)
pub(super) const OFF_PAIR_SETTER: u32 = 3 * 8; // 0x18 (slot 1 of PAIR_KIND accessor pair)
pub(super) const OBJECT_KIND: u16 = 1;
pub(super) const ENV_KIND: u16 = 9;

/// Inline-cache tag for dense elements on `GetElem`/`SetElem`.
pub const IC_ELEM_DENSE: u8 = 6;

/// Returns whether `func` is eligible for ARM64 JIT compilation.
pub fn is_eligible(func: &Function) -> bool {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return false;
    }
    if func.code.is_empty() || func.code.len() > MAX_CODE_LEN {
        return false;
    }
    if func.flags.generator || func.flags.async_fn || !func.eval_sites.is_empty() || func.not_built.is_some() {
        return false;
    }
    true
}

/// Returns whether `func` can be invoked directly via a fast JIT-to-JIT `CallIc`.
pub fn is_fast_callable(func: &Function) -> bool {
    let f = func.flags;
    !f.class
        && !f.derived
        && !f.arguments
        && !f.rest
        && !f.generator
        && !f.async_fn
        && func.far == 0
        && func.frame_size() <= 256
        && func.eval_sites.is_empty()
        && !func.code.iter().any(|op| {
            matches!(
                op,
                Op::ReturnDerived { .. }
                    | Op::DirectEval { .. }
                    | Op::DirectEvalList { .. }
                    | Op::Generator { .. }
                    | Op::Suspend { .. }
                    | Op::Resumed { .. }
                    | Op::Async { .. }
                    | Op::Await { .. }
                    | Op::AsyncSettle { .. }
            )
        })
}

pub fn compile_function(arena: &mut JitArena, func: &Function) -> Option<CompiledFn> {
    if !is_eligible(func) {
        return None;
    }
    let n = func.code.len();
    let mut a = Asm::new();
    let pc_labels: Vec<Label> = (0..n).map(|_| a.label()).collect();
    let epilogue = a.label();

    // `execute` enters here, compiled code after it.
    a.mov_x(X9, SP);
    a.str_x(X9, X0, offset_of!(JitCtx, entry_sp) as u32);
    let direct_entry = a.byte_pos();

    // ---- Prologue (112-byte 16-aligned frame) ----
    a.stp_pre(FP, LR, -(FRAME_BYTES as i32));
    a.mov_x(FP, SP);
    a.stp_off(X19, X20, 16);
    a.stp_off(X21, X22, 32);
    a.stp_off(X23, X24, 48);
    a.stp_off(X25, X26, 64);
    a.stp_off(X27, X28, 80);

    a.mov_x(X20, X0);
    a.ldr_x(X9, X20, offset_of!(JitCtx, regs_base) as u32);
    a.ldr_w(W10, X20, offset_of!(JitCtx, frame_base) as u32);
    a.add_x_lsl(X19, X9, X10, 3);
    a.ldr_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
    a.ldr_x(X22, X20, offset_of!(JitCtx, ic_ptr) as u32);
    a.mov_imm64(X23, T_INT32_TAG);
    a.mov_imm64(X24, T_OBJECT_TAG);
    a.mov_imm64(X25, T_BOOL_FALSE);
    a.ldr_x(X26, X20, offset_of!(JitCtx, helpers) as u32);
    a.ldr_x(X27, X20, offset_of!(JitCtx, call_ic_ptr) as u32);
    a.ldr_x(X28, X20, offset_of!(JitCtx, remaining) as u32);

    // OSR dispatch: X1 is byte offset relative to `pc_labels[0]`.
    let osr_dispatch = a.label();
    a.bind(osr_dispatch);
    a.cbz_x(X1, pc_labels[0]);
    a.emit(0x1000_0069); // ADR X9, .+12 (points right at pc_labels[0])
    a.add_x(X9, X9, X1);
    a.br(X9);

    let pc0_byte_pos = a.byte_pos();
    let mut pc_offsets = vec![u32::MAX; n];

    for (pc, &op) in func.code.iter().enumerate() {
        a.bind(pc_labels[pc]);
        pc_offsets[pc] = (a.byte_pos() - pc0_byte_pos) as u32;
        emit_op(&mut a, func, pc, op, &pc_labels, epilogue);
    }

    // ---- Shared Epilogue (W0 = exit_kind) ----
    a.bind(epilogue);
    if !func.handlers.is_empty() {
        let real_epilogue = a.label();
        let uncaught = a.label();
        a.ldr_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
        a.cmp_w_imm(W0, EXIT_THROW as u16);
        a.b_cond(Cond::Ne, real_epilogue);
        a.str_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
        a.str_x(X28, X20, offset_of!(JitCtx, remaining) as u32);
        a.mov_x(X0, X20);
        a.ldr_x(X16, X26, offset_of!(JitHelpers, catch_throw) as u32);
        a.blr(X16);
        a.ldr_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
        a.ldr_x(X28, X20, offset_of!(JitCtx, remaining) as u32);
        a.cbz_x(X0, uncaught);
        a.sub_x_imm(X1, X0, 1);
        a.b(osr_dispatch);
        a.bind(uncaught);
        // Still EXIT_THROW, or EXIT_PANIC if the look-up itself panicked.
        a.ldr_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
        a.bind(real_epilogue);
    }
    a.str_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
    a.str_x(X28, X20, offset_of!(JitCtx, remaining) as u32);
    a.ldp_off(X27, X28, 80);
    a.ldp_off(X25, X26, 64);
    a.ldp_off(X23, X24, 48);
    a.ldp_off(X21, X22, 32);
    a.ldp_off(X19, X20, 16);
    a.ldp_post(FP, LR, FRAME_BYTES as i32);
    a.ret();

    let words = a.finish().ok()?;
    let code = arena.emit(&words).ok()?;
    Some(CompiledFn {
        entry: code.start().wrapping_add(direct_entry),
        code,
        feedback: usize::from(func.feedback),
        pc_offsets: pc_offsets.into_boxed_slice(),
        fast_callable: is_fast_callable(func),
        has_finally: func.handlers.iter().any(|h| h.is_finally),
        needs_this_obj: func.flags.this && !func.flags.strict && !func.flags.arrow,
        params: u16::from(func.params),
        frame_size: func.frame_size() as u16,
    })
}

fn emit_op(a: &mut Asm, func: &Function, pc: usize, op: Op, pc_labels: &[Label], epilogue: Label) {
    if arith::try_emit(a, func, pc, op, epilogue) {
        return;
    }
    if control::try_emit(a, pc, op, pc_labels, epilogue) {
        return;
    }
    if prop::try_emit(a, func, pc, op, epilogue) {
        return;
    }
    if call::try_emit(a, func, pc, op, epilogue) {
        return;
    }
    match op {
        Op::Throw { .. } | Op::ThrowConst { .. } | Op::DeleteSuper {} => {
            emit_exec_op_fallback(a, pc, epilogue);
        }
        Op::CheckHole { a: ra, .. } => {
            let ok = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.mov_imm64(X9, T_HOLE);
            a.cmp_x(X0, X9);
            a.b_cond(Cond::Ne, ok);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(ok);
        }
        Op::ReturnDerived { .. }
        | Op::DirectEval { .. }
        | Op::DirectEvalList { .. }
        | Op::Generator { .. }
        | Op::Suspend { .. }
        | Op::Resumed { .. }
        | Op::Async { .. }
        | Op::Await { .. }
        | Op::AsyncSettle { .. } => emit_bailout(a, pc, epilogue),
        Op::Debugger {} => {}
        _ => emit_exec_op_fallback(a, pc, epilogue),
    }
}

pub(super) fn emit_sync_fuel_and_call(a: &mut Asm, helper_off: usize, check_exit: bool, epilogue: Label) {
    a.str_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
    a.str_x(X28, X20, offset_of!(JitCtx, remaining) as u32);
    a.ldr_x(X16, X26, helper_off as u32);
    a.blr(X16);
    a.ldr_w(X21.w(), X20, offset_of!(JitCtx, fuel) as u32);
    a.ldr_x(X28, X20, offset_of!(JitCtx, remaining) as u32);
    if check_exit {
        a.cbnz_w(W0, epilogue);
    }
}

pub(super) fn emit_exec_op_fallback(a: &mut Asm, pc: usize, epilogue: Label) {
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, exec_op), true, epilogue);
}

pub(super) fn emit_bailout(a: &mut Asm, pc: usize, epilogue: Label) {
    a.mov_imm32(W0, EXIT_BAILOUT);
    a.str_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
    a.mov_imm32(W1, pc as u32);
    a.str_w(W1, X20, offset_of!(JitCtx, exit_pc) as u32);
    a.b(epilogue);
}

pub(super) fn emit_check_both_int32(a: &mut Asm, reg_a: XReg, reg_b: XReg, not_both_int: Label) {
    a.eor_x(X9, reg_a, X23);
    a.eor_x(X10, reg_b, X23);
    a.orr_x(X9, X9, X10);
    a.tst_x_hi32(X9);
    a.b_cond(Cond::Ne, not_both_int);
}

pub(super) fn emit_as_f64(a: &mut Asm, src: XReg, dst: DReg, not_num: Label) {
    let is_int = a.label();
    let ready = a.label();
    a.cmp_x(src, X23);
    a.b_cond(Cond::Hs, is_int);
    a.fmov_d_from_x(dst, src);
    a.b(ready);
    a.bind(is_int);
    a.eor_x(X9, src, X23);
    a.tst_x_hi32(X9);
    a.b_cond(Cond::Ne, not_num);
    a.scvtf_d_from_w(dst, src.w());
    a.bind(ready);
}

pub(super) fn emit_ic_addr(a: &mut Asm, dst: XReg, base: XReg, fb: u16, stride: u32) {
    let byte_off = u32::from(fb) * stride;
    if byte_off < 4096 {
        a.add_x_imm(dst, base, byte_off as u16);
    } else {
        a.mov_imm32(dst.w(), byte_off);
        a.add_x(dst, base, dst);
    }
}

pub(super) fn emit_store_slot_with_wb(
    a: &mut Asm,
    obj_val_reg: XReg,
    obj_addr_reg: XReg,
    slot_reg: WReg,
    val_reg: XReg,
    epilogue: Label,
) {
    let do_direct = a.label();
    let call_wb = a.label();
    let done = a.label();

    a.lsr_x_imm(X15, val_reg, 48);
    a.movz_w(W12, 0xFFFA, 0);
    a.cmp_x(X15, X12);
    a.b_cond(Cond::Lo, do_direct);

    a.ubfx_x_48(X15, val_reg);
    a.ldr_x(X12, X20, offset_of!(JitCtx, nursery_start) as u32);
    a.ldr_x(X13, X20, offset_of!(JitCtx, nursery_end) as u32);
    a.cmp_x(X15, X12);
    a.b_cond(Cond::Lo, do_direct);
    a.cmp_x(X15, X13);
    a.b_cond(Cond::Hs, do_direct);

    a.cmp_x(obj_addr_reg, X12);
    a.b_cond(Cond::Lo, call_wb);
    a.cmp_x(obj_addr_reg, X13);
    a.b_cond(Cond::Hs, call_wb);

    a.bind(do_direct);
    a.add_w_imm(W15, slot_reg, 2); // HEADER_WORDS = 2
    a.str_x_reg_lsl3(val_reg, obj_addr_reg, X15);
    a.b(done);

    a.bind(call_wb);
    a.mov_x(X12, obj_val_reg);
    a.mov_w(W13, slot_reg);
    a.mov_x(X15, val_reg);
    a.mov_x(X0, X20);
    a.mov_x(X1, X12);
    a.mov_w(W2, W13);
    a.mov_x(X3, X15);
    a.ldr_x(X16, X26, offset_of!(JitHelpers, write_barrier) as u32);
    a.blr(X16);
    a.cbnz_w(W0, epilogue);

    a.bind(done);
}

pub(super) fn emit_branch_truthy(a: &mut Asm, val: XReg, on_true: Label, on_false: Label, epilogue: Label) {
    let check_int = a.label();
    let check_bool = a.label();
    let check_nullish = a.label();
    let check_object = a.label();
    let check_string = a.label();
    let slow_truthy = a.label();

    a.cmp_x(val, X23);
    a.b_cond(Cond::Hs, check_int);
    a.fmov_d_from_x(D0, val);
    a.fcmp_d_zero(D0);
    a.b_cond(Cond::Eq, on_false);
    a.b_cond(Cond::Vs, on_false);
    a.b(on_true);

    a.bind(check_int);
    a.eor_x(X9, val, X23);
    a.tst_x_hi32(X9);
    a.b_cond(Cond::Ne, check_bool);
    a.cbz_w(val.w(), on_false);
    a.b(on_true);

    a.bind(check_bool);
    a.cmp_x(val, X25);
    a.b_cond(Cond::Eq, on_false);
    a.add_x_imm(X9, X25, 1);
    a.cmp_x(val, X9);
    a.b_cond(Cond::Eq, on_true);

    a.bind(check_nullish);
    a.lsr_x_imm(X9, val, 48);
    a.movz_w(W10, 0xFFF5, 0);
    a.cmp_x(X9, X10);
    a.b_cond(Cond::Ls, on_false);

    // Inline Object truthiness: all objects are truthy except Class::HtmlDda (`document.all`).
    a.bind(check_object);
    a.eor_x(X9, val, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, check_string);
    a.ldrb(W10, X9, OFF_CLASS_BYTE);
    a.lsr_x_imm(X10, X10, 1);
    a.cmp_w_imm(W10, CLASS_HTML_DDA);
    a.b_cond(Cond::Eq, on_false);
    a.b(on_true);

    // Inline String & Symbol truthiness: non-empty string is truthy, every symbol is truthy.
    a.bind(check_string);
    a.movz_x(X10, T_STRING_HI16, 48);
    a.eor_x(X9, val, X10);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow_truthy);
    a.ldr_w(W10, X9, OFF_STRING_LEN);
    a.cbz_w(W10, on_false);
    a.b(on_true);

    a.bind(slow_truthy);
    a.lsr_x_imm(X9, val, 48);
    a.movz_w(W10, T_SYMBOL_HI16, 0);
    a.cmp_x(X9, X10);
    a.b_cond(Cond::Eq, on_true);
    a.mov_x(X1, val);
    a.mov_x(X0, X20);
    a.ldr_x(X16, X26, offset_of!(JitHelpers, truthy) as u32);
    a.blr(X16);
    a.cbz_w(W0, on_false);
    a.cmp_w_imm(W0, 1);
    a.b_cond(Cond::Eq, on_true);
    emit_exit_kind(a, epilogue);
}

/// Leaves the frame for the reason a helper wrote into the context.
pub(super) fn emit_exit_kind(a: &mut Asm, epilogue: Label) {
    a.ldr_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
    a.b(epilogue);
}
