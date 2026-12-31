//! Constants, register moves, arithmetic, bitwise, and unary op codegen for ARM64 JIT.

use super::{
    emit_as_f64, emit_branch_truthy, emit_check_both_int32, emit_exec_op_fallback, emit_exit_kind, CANON_NAN,
    T_BOOL_FALSE, T_BOOL_TRUE, T_HOLE, T_NULL, T_UNDEFINED,
};
use crate::arm64::*;
use crate::JitHelpers;
use sg_bytecode::{Const, Function, Imm, Op};
use sg_value::Value;
use std::mem::offset_of;

pub(super) fn try_emit(a: &mut Asm, func: &Function, pc: usize, op: Op, epilogue: Label) -> bool {
    if try_emit_moves(a, func, op, epilogue) {
        return true;
    }
    if try_emit_binary_arith(a, pc, op, epilogue) {
        return true;
    }
    if try_emit_imm_and_unary(a, pc, op, epilogue) {
        return true;
    }
    try_emit_bitwise(a, pc, op, epilogue)
}

fn emit_to_int32_fast(a: &mut Asm, src: XReg, dst: WReg, slow: Label) {
    let is_double = a.label();
    let ready = a.label();
    a.eor_x(X9, src, X23);
    a.tst_x_hi32(X9);
    a.b_cond(Cond::Ne, is_double);
    a.mov_w(dst, src.w());
    a.b(ready);

    a.bind(is_double);
    a.cmp_x(src, X23);
    a.b_cond(Cond::Hs, slow);
    a.fmov_d_from_x(D0, src);
    a.lsr_x_imm(X9, src, 52);
    a.mov_imm32(W10, 0x7FF);
    a.and_w(W9, W9, W10);
    a.cmp_w_imm(W9, 1085);
    a.b_cond(Cond::Hs, slow);
    a.fcvtzs_x_from_d(X9, D0);
    a.mov_w(dst, W9);
    a.bind(ready);
}

fn emit_store_f64(a: &mut Asm, d: u8) {
    let not_nan = a.label();
    let store = a.label();
    a.fcmp_d(D2, D2);
    a.b_cond(Cond::Vc, not_nan);
    a.mov_imm64(X2, CANON_NAN);
    a.b(store);
    a.bind(not_nan);
    a.fmov_x_from_d(X2, D2);
    a.bind(store);
    a.str_x(X2, X19, u32::from(d) * 8);
}

fn try_emit_moves(a: &mut Asm, func: &Function, op: Op, epilogue: Label) -> bool {
    match op {
        Op::LoadInt { d, i } => {
            a.mov_imm64(X0, Value::int32(i).bits());
            a.str_x(X0, X19, u32::from(d) * 8);
        }
        Op::LoadImm { d, v } => {
            let bits = match v {
                Imm::Undefined => T_UNDEFINED,
                Imm::Null => T_NULL,
                Imm::True => T_BOOL_TRUE,
                Imm::False => T_BOOL_FALSE,
                Imm::Hole => T_HOLE,
            };
            a.mov_imm64(X0, bits);
            a.str_x(X0, X19, u32::from(d) * 8);
        }
        Op::LoadConst { d, k } => match func.consts[usize::from(k)] {
            Const::Double(n) => {
                a.mov_imm64(X0, Value::from_f64(n).bits());
                a.str_x(X0, X19, u32::from(d) * 8);
            }
            Const::Str(_) | Const::BigInt(_) => {
                a.mov_x(X0, X20);
                a.mov_imm32(W1, u32::from(k));
                a.ldr_x(X16, X26, offset_of!(JitHelpers, load_const_atom) as u32);
                a.blr(X16);
                let ok = a.label();
                a.cbnz_x(X0, ok);
                emit_exit_kind(a, epilogue);
                a.bind(ok);
                a.str_x(X0, X19, u32::from(d) * 8);
            }
        },
        Op::Move { d, a: src } => {
            if d != src {
                a.ldr_x(X0, X19, u32::from(src) * 8);
                a.str_x(X0, X19, u32::from(d) * 8);
            }
        }
        Op::LoadFar { d, r } => {
            a.mov_imm32(W9, u32::from(func.near) + u32::from(r));
            a.ldr_x_reg_lsl3(X0, X19, X9);
            a.str_x(X0, X19, u32::from(d) * 8);
        }
        Op::StoreFar { r, a: src } => {
            a.mov_imm32(W9, u32::from(func.near) + u32::from(r));
            a.ldr_x(X0, X19, u32::from(src) * 8);
            a.str_x_reg_lsl3(X0, X19, X9);
        }
        _ => return false,
    }
    true
}

fn try_emit_binary_arith(a: &mut Asm, pc: usize, op: Op, epilogue: Label) -> bool {
    match op {
        Op::Add { d, a: ra, b: rb, .. } | Op::Sub { d, a: ra, b: rb, .. } => {
            let is_add = matches!(op, Op::Add { .. });
            let try_f64 = a.label();
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.ldr_x(X1, X19, u32::from(rb) * 8);
            emit_check_both_int32(a, X0, X1, try_f64);
            if is_add { a.adds_w(W2, W0, W1); } else { a.subs_w(W2, W0, W1); }
            a.b_cond(Cond::Vs, try_f64);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);

            a.bind(try_f64);
            emit_as_f64(a, X0, D0, slow);
            emit_as_f64(a, X1, D1, slow);
            if is_add { a.fadd_d(D2, D0, D1); } else { a.fsub_d(D2, D0, D1); }
            emit_store_f64(a, d);
            a.b(done);

            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::Mul { d, a: ra, b: rb, .. } => {
            let try_f64 = a.label();
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.ldr_x(X1, X19, u32::from(rb) * 8);
            emit_check_both_int32(a, X0, X1, try_f64);
            a.smull(X2, W0, W1);
            a.cmp_x_sxtw(X2, W2);
            a.b_cond(Cond::Ne, try_f64);
            a.cbz_w(W2, try_f64);
            a.mov_w(W2, W2);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);

            a.bind(try_f64);
            emit_as_f64(a, X0, D0, slow);
            emit_as_f64(a, X1, D1, slow);
            a.fmul_d(D2, D0, D1);
            emit_store_f64(a, d);
            a.b(done);

            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::Div { d, a: ra, b: rb, .. } => {
            let try_f64 = a.label();
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.ldr_x(X1, X19, u32::from(rb) * 8);
            emit_check_both_int32(a, X0, X1, try_f64);
            a.cbz_w(W0, try_f64);
            a.cbz_w(W1, try_f64);
            a.mov_imm32(W9, 0x8000_0000);
            a.cmp_w(W0, W9);
            let ok_div = a.label();
            a.b_cond(Cond::Ne, ok_div);
            a.add_w_imm(W10, W1, 1);
            a.cbz_w(W10, try_f64);
            a.bind(ok_div);
            a.sdiv_w(W2, W0, W1);
            a.msub_w(W9, W2, W1, W0);
            a.cbnz_w(W9, try_f64);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);

            a.bind(try_f64);
            emit_as_f64(a, X0, D0, slow);
            emit_as_f64(a, X1, D1, slow);
            a.fdiv_d(D2, D0, D1);
            emit_store_f64(a, d);
            a.b(done);

            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::Mod { d, a: ra, b: rb, .. } => {
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.ldr_x(X1, X19, u32::from(rb) * 8);
            emit_check_both_int32(a, X0, X1, slow);
            a.cmp_w_imm(W0, 0);
            a.b_cond(Cond::Lt, slow);
            a.cmp_w_imm(W1, 0);
            a.b_cond(Cond::Le, slow);
            a.sdiv_w(W9, W0, W1);
            a.msub_w(W2, W9, W1, W0);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);

            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        _ => return false,
    }
    true
}

fn try_emit_imm_and_unary(a: &mut Asm, pc: usize, op: Op, epilogue: Label) -> bool {
    match op {
        Op::AddInt { d, a: ra, i, .. } | Op::SubInt { d, a: ra, i, .. } => {
            let delta = if matches!(op, Op::AddInt { .. }) { i32::from(i) } else { -i32::from(i) };
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.eor_x(X9, X0, X23);
            a.tst_x_hi32(X9);
            a.b_cond(Cond::Ne, slow);
            if delta >= 0 { a.adds_w_imm(W2, W0, delta as u16); } else { a.subs_w_imm(W2, W0, delta.unsigned_abs() as u16); }
            a.b_cond(Cond::Vs, slow);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);
            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::Inc { d, a: ra, .. } | Op::Dec { d, a: ra, .. } => {
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.eor_x(X9, X0, X23);
            a.tst_x_hi32(X9);
            a.b_cond(Cond::Ne, slow);
            if matches!(op, Op::Inc { .. }) { a.adds_w_imm(W2, W0, 1); } else { a.subs_w_imm(W2, W0, 1); }
            a.b_cond(Cond::Vs, slow);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);
            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::Neg { d, a: ra, .. } => {
            let try_f64 = a.label();
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.eor_x(X9, X0, X23);
            a.tst_x_hi32(X9);
            a.b_cond(Cond::Ne, try_f64);
            a.cbz_w(W0, try_f64);
            a.subs_w(W2, WZR, W0);
            a.b_cond(Cond::Vs, try_f64);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);
            a.bind(try_f64);
            emit_as_f64(a, X0, D0, slow);
            a.fneg_d(D2, D0);
            emit_store_f64(a, d);
            a.b(done);
            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::ToNumber { d, a: ra } | Op::ToNumeric { d, a: ra } => {
            let slow = a.label();
            let is_num = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.cmp_x(X0, X23);
            a.b_cond(Cond::Lo, is_num);
            a.eor_x(X9, X0, X23);
            a.tst_x_hi32(X9);
            a.b_cond(Cond::Ne, slow);
            a.bind(is_num);
            a.str_x(X0, X19, u32::from(d) * 8);
            a.b(done);
            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::Not { d, a: ra } => {
            let is_true = a.label();
            let is_false = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            emit_branch_truthy(a, X0, is_true, is_false, epilogue);
            a.bind(is_true);
            a.str_x(X25, X19, u32::from(d) * 8);
            a.b(done);
            a.bind(is_false);
            a.add_x_imm(X0, X25, 1);
            a.str_x(X0, X19, u32::from(d) * 8);
            a.bind(done);
        }
        _ => return false,
    }
    true
}

fn try_emit_bitwise(a: &mut Asm, pc: usize, op: Op, epilogue: Label) -> bool {
    match op {
        Op::BitAnd { d, a: ra, b: rb, .. }
        | Op::BitOr { d, a: ra, b: rb, .. }
        | Op::BitXor { d, a: ra, b: rb, .. }
        | Op::Shl { d, a: ra, b: rb, .. }
        | Op::Shr { d, a: ra, b: rb, .. }
        | Op::Ushr { d, a: ra, b: rb, .. } => {
            let try_num = a.label();
            let do_op = a.label();
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            a.ldr_x(X1, X19, u32::from(rb) * 8);
            emit_check_both_int32(a, X0, X1, try_num);
            a.b(do_op);
            a.bind(try_num);
            emit_to_int32_fast(a, X0, W0, slow);
            emit_to_int32_fast(a, X1, W1, slow);
            a.bind(do_op);
            match op {
                Op::BitAnd { .. } => a.and_w(W2, W0, W1),
                Op::BitOr { .. } => a.orr_w(W2, W0, W1),
                Op::BitXor { .. } => a.eor_w(W2, W0, W1),
                Op::Shl { .. } => a.lslv_w(W2, W0, W1),
                Op::Shr { .. } => a.asrv_w(W2, W0, W1),
                Op::Ushr { .. } => {
                    a.lsrv_w(W2, W0, W1);
                    let as_int = a.label();
                    a.cmp_w_imm(W2, 0);
                    a.b_cond(Cond::Ge, as_int);
                    a.ucvtf_d_from_w(D2, W2);
                    a.fmov_x_from_d(X2, D2);
                    a.str_x(X2, X19, u32::from(d) * 8);
                    a.b(done);
                    a.bind(as_int);
                }
                _ => unreachable!(),
            }
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);
            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        Op::BitNot { d, a: ra, .. } => {
            let slow = a.label();
            let done = a.label();
            a.ldr_x(X0, X19, u32::from(ra) * 8);
            emit_to_int32_fast(a, X0, W0, slow);
            a.mvn_w(W2, W0);
            a.orr_x(X2, X23, X2);
            a.str_x(X2, X19, u32::from(d) * 8);
            a.b(done);
            a.bind(slow);
            emit_exec_op_fallback(a, pc, epilogue);
            a.bind(done);
        }
        _ => return false,
    }
    true
}
