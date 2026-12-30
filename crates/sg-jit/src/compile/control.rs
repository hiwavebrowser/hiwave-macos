//! Comparisons, jumps, loop back-edges, and fused compare-and-branch codegen.

use super::{
    emit_as_f64, emit_branch_truthy, emit_check_both_int32, emit_exec_op_fallback,
    emit_sync_fuel_and_call, FUEL_RELOAD, T_NULL, T_UNDEFINED,
};
use crate::arm64::*;
use crate::{JitCtx, JitHelpers, EXIT_INTERRUPTED};
use sg_bytecode::Op;
use std::mem::offset_of;

pub(super) fn try_emit(
    a: &mut Asm,
    pc: usize,
    op: Op,
    pc_labels: &[Label],
    epilogue: Label,
) -> bool {
    if try_emit_compare(a, pc, op, epilogue) {
        return true;
    }
    if try_emit_jump(a, pc, op, pc_labels, epilogue) {
        return true;
    }
    try_emit_jump_compare(a, pc, op, pc_labels, epilogue)
}

/// Branches to `target` if `val` has an identity-compared tag (`undefined`, `null`, `bool`,
/// `hole`, `symbol`, or `object`). Given `X0 != X1`, if either operand is identity-tagged then
/// `X0 === X1` is guaranteed false.
fn emit_branch_if_identity_tagged(a: &mut Asm, val: XReg, target: Label) {
    // Tags: Undefined=0xFFF2, Null=0xFFF3, Bool=0xFFF4, Hole=0xFFF5, Symbol=0xFFFB, Object=0xFFFD.
    a.lsr_x_imm(X9, val, 48);
    a.movz_w(W10, 0xFFF2, 0);
    a.sub_x(X9, X9, X10);
    a.cmp_x_imm(X9, 3);
    a.b_cond(Cond::Ls, target);
    a.cmp_x_imm(X9, 9);
    a.b_cond(Cond::Eq, target);
    a.cmp_x_imm(X9, 11);
    a.b_cond(Cond::Eq, target);
}

fn try_emit_compare(a: &mut Asm, pc: usize, op: Op, epilogue: Label) -> bool {
    let (d, ra, rb, int_cond, fp_cond, is_strict, is_ne) = match op {
        Op::Lt { d, a, b, .. } => (d, a, b, Cond::Lt, Cond::Mi, false, false),
        Op::Le { d, a, b, .. } => (d, a, b, Cond::Le, Cond::Ls, false, false),
        Op::Gt { d, a, b, .. } => (d, a, b, Cond::Gt, Cond::Gt, false, false),
        Op::Ge { d, a, b, .. } => (d, a, b, Cond::Ge, Cond::Ge, false, false),
        Op::Eq { d, a, b, .. } => (d, a, b, Cond::Eq, Cond::Eq, false, false),
        Op::Ne { d, a, b, .. } => (d, a, b, Cond::Ne, Cond::Ne, false, true),
        Op::StrictEq { d, a, b, .. } => (d, a, b, Cond::Eq, Cond::Eq, true, false),
        Op::StrictNe { d, a, b, .. } => (d, a, b, Cond::Ne, Cond::Ne, true, true),
        _ => return false,
    };
    let try_f64 = a.label();
    let slow = a.label();
    let done = a.label();
    a.ldr_x(X0, X19, u32::from(ra) * 8);
    a.ldr_x(X1, X19, u32::from(rb) * 8);
    emit_check_both_int32(a, X0, X1, try_f64);
    a.cmp_w(W0, W1);
    a.cset_w(W2, int_cond);
    a.orr_x(X2, X25, X2);
    a.str_x(X2, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(try_f64);
    if is_strict {
        let not_same = a.label();
        let is_distinct = a.label();
        let try_num = a.label();
        a.cmp_x(X0, X1);
        a.b_cond(Cond::Ne, not_same);
        a.cmp_x(X0, X23);
        a.b_cond(Cond::Lo, not_same);
        if is_ne {
            a.str_x(X25, X19, u32::from(d) * 8);
        } else {
            a.add_x_imm(X2, X25, 1);
            a.str_x(X2, X19, u32::from(d) * 8);
        }
        a.b(done);
        a.bind(not_same);
        emit_branch_if_identity_tagged(a, X0, is_distinct);
        emit_branch_if_identity_tagged(a, X1, is_distinct);
        a.b(try_num);
        a.bind(is_distinct);
        if is_ne {
            a.add_x_imm(X2, X25, 1);
            a.str_x(X2, X19, u32::from(d) * 8);
        } else {
            a.str_x(X25, X19, u32::from(d) * 8);
        }
        a.b(done);
        a.bind(try_num);
    }
    emit_as_f64(a, X0, D0, slow);
    emit_as_f64(a, X1, D1, slow);
    a.fcmp_d(D0, D1);
    a.cset_w(W2, fp_cond);
    a.orr_x(X2, X25, X2);
    a.str_x(X2, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(slow);
    emit_exec_op_fallback(a, pc, epilogue);
    a.bind(done);
    true
}

fn try_emit_jump(a: &mut Asm, pc: usize, op: Op, pc_labels: &[Label], epilogue: Label) -> bool {
    match op {
        Op::Jump { to } => a.b(pc_labels[to as usize]),
        Op::Loop { to } => {
            let check_fuel = a.label();
            let do_refuel = a.label();
            a.cbnz_x(X28, check_fuel);
            a.mov_imm32(W0, EXIT_INTERRUPTED);
            a.str_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
            a.mov_imm32(W1, pc as u32);
            a.str_w(W1, X20, offset_of!(JitCtx, exit_pc) as u32);
            a.b(epilogue);

            a.bind(check_fuel);
            a.sub_x_imm(X28, X28, 1);
            a.subs_w_imm(X21.w(), X21.w(), 1);
            a.b_cond(Cond::Eq, do_refuel);
            a.b(pc_labels[to as usize]);

            a.bind(do_refuel);
            a.mov_imm32(X21.w(), FUEL_RELOAD);
            a.ldr_x(X9, X20, offset_of!(JitCtx, refuels) as u32);
            a.add_x_imm(X9, X9, 1);
            a.str_x(X9, X20, offset_of!(JitCtx, refuels) as u32);
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, refuel), true, epilogue);
            a.b(pc_labels[to as usize]);
        }
        Op::JumpTrue { a: ra, to } => {
            let fallthrough = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            emit_branch_truthy(a, X0, pc_labels[to as usize], fallthrough);
            a.bind(fallthrough);
        }
        Op::JumpFalse { a: ra, to } => {
            let fallthrough = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            emit_branch_truthy(a, X0, fallthrough, pc_labels[to as usize]);
            a.bind(fallthrough);
        }
        Op::JumpNullish { a: ra, to } => {
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.mov_imm64(X9, T_UNDEFINED);
            a.cmp_x(X0, X9);
            a.b_cond(Cond::Eq, pc_labels[to as usize]);
            a.mov_imm64(X9, T_NULL);
            a.cmp_x(X0, X9);
            a.b_cond(Cond::Eq, pc_labels[to as usize]);
        }
        Op::JumpNotNullish { a: ra, to } => {
            let fallthrough = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.mov_imm64(X9, T_UNDEFINED);
            a.cmp_x(X0, X9);
            a.b_cond(Cond::Eq, fallthrough);
            a.mov_imm64(X9, T_NULL);
            a.cmp_x(X0, X9);
            a.b_cond(Cond::Ne, pc_labels[to as usize]);
            a.bind(fallthrough);
        }
        Op::JumpNotUndefined { a: ra, to } => {
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.mov_imm64(X9, T_UNDEFINED);
            a.cmp_x(X0, X9);
            a.b_cond(Cond::Ne, pc_labels[to as usize]);
        }
        Op::ForInNext { d, a: ra, to } => {
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            a.mov_imm32(W2, u32::from(d));
            a.mov_imm32(W3, u32::from(ra));
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, for_in_next), false, epilogue);
            emit_private_helper_status(a, pc_labels[to as usize], epilogue);
        }
        Op::IteratorStep { d, i, n, to } => {
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            a.mov_imm32(W2, u32::from(d));
            a.mov_imm32(W3, u32::from(i));
            a.mov_imm32(W4, u32::from(n));
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, iterator_step), false, epilogue);
            emit_private_helper_status(a, pc_labels[to as usize], epilogue);
        }
        _ => return false,
    }
    true
}

fn try_emit_jump_compare(
    a: &mut Asm,
    pc: usize,
    op: Op,
    pc_labels: &[Label],
    epilogue: Label,
) -> bool {
    let (ra, rb, to, int_cond, fp_cond, same_non_double_takes) = match op {
        Op::JumpEq { a, b, to, .. } => (a, b, to, Cond::Eq, Cond::Eq, Some(true)),
        Op::JumpNe { a, b, to, .. } => (a, b, to, Cond::Ne, Cond::Ne, Some(false)),
        Op::JumpStrictEq { a, b, to, .. } => (a, b, to, Cond::Eq, Cond::Eq, Some(true)),
        Op::JumpStrictNe { a, b, to, .. } => (a, b, to, Cond::Ne, Cond::Ne, Some(false)),
        Op::JumpLt { a, b, to, .. } => (a, b, to, Cond::Lt, Cond::Mi, None),
        Op::JumpNotLt { a, b, to, .. } => (a, b, to, Cond::Ge, Cond::Pl, None),
        Op::JumpLe { a, b, to, .. } => (a, b, to, Cond::Le, Cond::Ls, None),
        Op::JumpNotLe { a, b, to, .. } => (a, b, to, Cond::Gt, Cond::Hi, None),
        Op::JumpGt { a, b, to, .. } => (a, b, to, Cond::Gt, Cond::Gt, None),
        Op::JumpNotGt { a, b, to, .. } => (a, b, to, Cond::Le, Cond::Le, None),
        Op::JumpGe { a, b, to, .. } => (a, b, to, Cond::Ge, Cond::Ge, None),
        Op::JumpNotGe { a, b, to, .. } => (a, b, to, Cond::Lt, Cond::Lt, None),
        _ => return false,
    };
    let target = pc_labels[(pc as isize + 1 + isize::from(to)) as usize];
    let try_f64 = a.label();
    let slow = a.label();
    let done = a.label();

    a.ldr_x(X0, X19, u32::from(ra) * 8);
    a.ldr_x(X1, X19, u32::from(rb) * 8);
    emit_check_both_int32(a, X0, X1, try_f64);
    a.cmp_w(W0, W1);
    a.b_cond(int_cond, target);
    a.b(done);

    a.bind(try_f64);
    if let Some(takes_if_equal) = same_non_double_takes {
        let not_same = a.label();
        a.cmp_x(X0, X1);
        a.b_cond(Cond::Ne, not_same);
        a.cmp_x(X0, X23);
        a.b_cond(Cond::Lo, not_same);
        a.b(if takes_if_equal { target } else { done });
        a.bind(not_same);
        if matches!(op, Op::JumpStrictEq { .. } | Op::JumpStrictNe { .. }) {
            let distinct_target = if matches!(op, Op::JumpStrictNe { .. }) {
                target
            } else {
                done
            };
            emit_branch_if_identity_tagged(a, X0, distinct_target);
            emit_branch_if_identity_tagged(a, X1, distinct_target);
        }
    }
    emit_as_f64(a, X0, D0, slow);
    emit_as_f64(a, X1, D1, slow);
    a.fcmp_d(D0, D1);
    a.b_cond(fp_cond, target);
    a.b(done);

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, cmp_slow), false, epilogue);
    a.cmp_w_imm(W0, 1);
    a.b_cond(Cond::Eq, target);
    a.b_cond(Cond::Ls, done);
    // W0 is 2 (throw) or 3 (interrupt). Those values collide with
    // EXIT_INTERRUPTED / EXIT_BAILOUT if a handler-less epilogue returns W0.
    emit_exit_kind(a, epilogue);

    a.bind(done);
    true
}

/// `for_in_next` / `iterator_step` return 0 (continue), 1 (loop done), 2 (throw),
/// or 3 (interrupt). Reload `exit_kind` on the error path so the epilogue reports
/// `EXIT_THROW` rather than treating helper status 2 as an interrupt.
fn emit_private_helper_status(a: &mut Asm, done: Label, epilogue: Label) {
    let ok = a.label();
    a.cmp_w_imm(W0, 2);
    a.b_cond(Cond::Lo, ok);
    emit_exit_kind(a, epilogue);
    a.bind(ok);
    a.cbnz_w(W0, done);
}

fn emit_exit_kind(a: &mut Asm, epilogue: Label) {
    a.ldr_w(W0, X20, offset_of!(JitCtx, exit_kind) as u32);
    a.b(epilogue);
}
