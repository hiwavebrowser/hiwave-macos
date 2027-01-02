//! Polymorphic property ICs, dense element ICs, globals, and closure environment codegen.

use super::{
    emit_ic_addr, emit_store_slot_with_wb, emit_sync_fuel_and_call, ENV_KIND, OBJECT_KIND, OFF_ARRAY_LEN,
    OFF_ELEMENTS, OFF_ELEMS_LEN, OFF_ENV_OUTER, OFF_FN_ENV, OFF_OVERFLOW, OFF_PAIR_GETTER, OFF_PAIR_SETTER,
    OFF_PROTO, OFF_SHAPE_ID, OFF_STRING_LEN, T_HOLE, T_STRING_HI16, T_UNDEFINED,
};
use crate::arm64::*;
use crate::trampolines::ELEM_SLOW;
use crate::{
    JitHelpers, PropIc, PropIcSlot, IC_ARRAY_LENGTH, IC_ELEM_DENSE, IC_ELEM_TYPED, IC_FLAG_OVERFLOW, IC_FLAG_WRITABLE,
    IC_KEYED_OWN_INLINE, IC_KEYED_OWN_OVERFLOW, IC_OWN_INLINE, IC_OWN_OVERFLOW, IC_PROTO_DATA, IC_PROTO_GETTER,
    IC_PROTO_MISSING, IC_PROTO_SETTER, IC_STRING_PROTO_DATA, IC_TRANSITION_INLINE, IC_TRANSITION_OVERFLOW, IC_WAYS,
};
use sg_bytecode::{Const, Function, Op};
use std::mem::offset_of;

const LENGTH_UTF16: &[u16] = &[b'l' as u16, b'e' as u16, b'n' as u16, b'g' as u16, b't' as u16, b'h' as u16];

pub(super) fn try_emit(a: &mut Asm, func: &Function, pc: usize, op: Op, epilogue: Label) -> bool {
    match op {
        Op::GetProp { d, o, name, fb } => {
            let is_length =
                matches!(func.consts.get(usize::from(name)), Some(Const::Str(s)) if s.as_ref() == LENGTH_UTF16);
            emit_get_prop(a, pc, d, o, name, fb, is_length, epilogue);
        }
        Op::SetProp { o, name, a: ra, fb } | Op::SetPropStrict { o, name, a: ra, fb } => {
            let strict = func.flags.strict || matches!(op, Op::SetPropStrict { .. });
            emit_set_prop(a, pc, o, name, ra, fb, strict, epilogue);
        }
        Op::DefineProp { o, name, a: ra, fb } => emit_define_prop(a, pc, o, name, ra, fb, epilogue),
        Op::NewObject { d } => {
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            a.mov_imm32(W2, u32::from(d));
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, new_object), true, epilogue);
        }
        Op::NewArray { d } => {
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            a.mov_imm32(W2, u32::from(d));
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, new_array), true, epilogue);
        }
        Op::GetElem { d, o, k, fb } => emit_get_elem(a, pc, d, o, k, fb, epilogue),
        Op::SetElem { o, k, a: ra, fb } | Op::SetElemStrict { o, k, a: ra, fb } => {
            let strict = func.flags.strict || matches!(op, Op::SetElemStrict { .. });
            emit_set_elem(a, pc, o, k, ra, fb, strict, epilogue);
        }
        Op::LoadGlobal { d, name, .. } | Op::LoadGlobalOrUndefined { d, name, .. } => {
            let or_undef = matches!(op, Op::LoadGlobalOrUndefined { .. });
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            a.mov_imm32(W2, u32::from(d));
            a.mov_imm32(W3, u32::from(name));
            a.mov_imm32(W4, u32::from(or_undef));
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, load_global), true, epilogue);
        }
        Op::StoreGlobal { name, a: ra, .. } | Op::StoreGlobalStrict { name, a: ra, .. } => {
            let strict = func.flags.strict || matches!(op, Op::StoreGlobalStrict { .. });
            a.mov_x(X0, X20);
            a.mov_imm32(W1, pc as u32);
            a.mov_imm32(W2, u32::from(name));
            a.mov_imm32(W3, u32::from(ra));
            a.mov_imm32(W4, u32::from(strict));
            emit_sync_fuel_and_call(a, offset_of!(JitHelpers, store_global), true, epilogue);
        }
        Op::LoadEnv { d, env, depth, slot } => emit_load_env(a, d, env, depth, slot, epilogue),
        Op::StoreEnv { env, depth, slot, a: ra } => emit_store_env(a, env, depth, slot, ra, epilogue),
        _ => return false,
    }
    true
}

fn emit_probe_prop_ic(a: &mut Asm, fb: u16, matched: Label, slow: Label) {
    let probe = a.label();
    let next_way = a.label();
    let check_p1 = a.label();
    emit_ic_addr(a, X10, X22, fb, std::mem::size_of::<PropIcSlot>() as u32);
    a.ldr_w(W12, X9, OFF_SHAPE_ID);
    a.mov_imm32(W8, IC_WAYS as u32);

    a.bind(probe);
    a.ldr_w(W11, X10, offset_of!(PropIc, shape) as u32);
    a.cbz_w(W11, slow);
    a.cmp_w(W12, W11);
    a.b_cond(Cond::Ne, next_way);
    // When `p1_shape != 0`, verify `object[OFF_PROTO].shape == p1_shape` so multiple prototypes
    // sharing one leaf shape (e.g. HTML vs SVG elements) can coexist in the same 4-way bucket.
    a.ldr_w(W15, X10, offset_of!(PropIc, p1_shape) as u32);
    a.cbnz_w(W15, check_p1);
    a.b(matched);

    a.bind(check_p1);
    a.ldr_x(X11, X9, OFF_PROTO);
    a.eor_x(X11, X11, X24);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, next_way);
    a.ldr_w(W11, X11, OFF_SHAPE_ID);
    a.cmp_w(W11, W15);
    a.b_cond(Cond::Eq, matched);

    a.bind(next_way);
    a.subs_w_imm(W8, W8, 1);
    a.b_cond(Cond::Eq, slow);
    a.add_x_imm(X10, X10, std::mem::size_of::<PropIc>() as u16);
    a.b(probe);
}

/// Walks `ic.hops` (`0..=15`) prototype links from receiver address `X9` (with IC pointer in `X10`
/// and slot in `W14`), then loads the inline or overflow slot value into `X0`. Jumps to `slow` if
/// any prototype link is not a heap object.
fn emit_proto_walk_and_load(a: &mut Asm, slow: Label) {
    let proto_loop = a.label();
    let proto_holder_ready = a.label();
    let proto_inline = a.label();
    a.mov_x(X11, X9);
    a.ldrb(W12, X10, offset_of!(PropIc, hops) as u32);
    a.cbz_w(W12, proto_holder_ready);
    a.bind(proto_loop);
    a.ldr_x(X11, X11, OFF_PROTO);
    a.eor_x(X11, X11, X24);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, slow);
    a.subs_w_imm(W12, W12, 1);
    a.b_cond(Cond::Ne, proto_loop);

    a.bind(proto_holder_ready);
    a.ldrb(W15, X10, offset_of!(PropIc, flags) as u32);
    a.cmp_w_imm(W15, u16::from(IC_FLAG_OVERFLOW));
    a.b_cond(Cond::Ne, proto_inline);
    a.ldr_x(X11, X11, OFF_OVERFLOW);
    a.ubfx_x_48(X11, X11);
    a.bind(proto_inline);
    a.add_w_imm(W14, W14, 2);
    a.ldr_x_reg_lsl3(X0, X11, X14);
}

#[allow(clippy::too_many_arguments)]
fn emit_get_prop(a: &mut Asm, pc: usize, d: u8, o: u8, name: u16, fb: u16, is_length: bool, epilogue: Label) {
    let slow = a.label();
    let matched = a.label();
    let check_other = a.label();
    let check_ov = a.label();
    let check_proto = a.label();
    let done = a.label();

    a.ldr_x(X0, X19, u32::from(o) * 8);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    let check_str = a.label();
    a.b_cond(Cond::Ne, check_str);

    emit_probe_prop_ic(a, fb, matched, slow);

    a.bind(matched);
    a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
    a.ldr_w(W14, X10, offset_of!(PropIc, slot) as u32);

    a.cmp_w_imm(W13, u16::from(IC_OWN_INLINE));
    a.b_cond(Cond::Ne, check_other);
    a.add_w_imm(W14, W14, 2);
    a.ldr_x_reg_lsl3(X0, X9, X14);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(check_other);
    a.cmp_w_imm(W13, u16::from(IC_ARRAY_LENGTH));
    a.b_cond(Cond::Ne, check_ov);
    a.ldr_x(X0, X9, OFF_ARRAY_LEN);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(check_ov);
    a.cmp_w_imm(W13, u16::from(IC_OWN_OVERFLOW));
    a.b_cond(Cond::Ne, check_proto);
    a.ldr_x(X11, X9, OFF_OVERFLOW);
    a.ubfx_x_48(X11, X11);
    a.add_w_imm(W14, W14, 2);
    a.ldr_x_reg_lsl3(X0, X11, X14);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(check_proto);
    let walk_proto = a.label();
    let is_missing = a.label();
    a.cmp_w_imm(W13, u16::from(IC_PROTO_DATA));
    a.b_cond(Cond::Eq, walk_proto);
    a.cmp_w_imm(W13, u16::from(IC_PROTO_GETTER));
    a.b_cond(Cond::Eq, walk_proto);
    a.cmp_w_imm(W13, u16::from(IC_PROTO_MISSING));
    a.b_cond(Cond::Ne, slow);

    a.bind(is_missing);
    // `IC_PROTO_MISSING` always has `p1_shape != 0`, already verified by `emit_probe_prop_ic`.
    a.mov_imm64(X0, T_UNDEFINED);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(walk_proto);
    emit_proto_walk_and_load(a, slow);
    let is_getter = a.label();
    a.cmp_w_imm(W13, u16::from(IC_PROTO_GETTER));
    a.b_cond(Cond::Eq, is_getter);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(is_getter);
    // `X0` holds the `PAIR_KIND` accessor pair; slot 0 (`OFF_PAIR_GETTER`) is the getter function.
    a.eor_x(X11, X0, X24);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X4, X11, OFF_PAIR_GETTER);
    a.mov_imm64(X12, T_UNDEFINED);
    let call_getter = a.label();
    a.cmp_x(X4, X12);
    a.b_cond(Cond::Ne, call_getter);
    a.str_x(X12, X19, u32::from(d) * 8);
    a.b(done);
    a.bind(call_getter);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(d));
    a.mov_imm32(W3, u32::from(o));
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, call_getter), true, epilogue);
    a.b(done);

    a.bind(check_str);
    a.movz_x(X10, T_STRING_HI16, 48);
    a.eor_x(X9, X0, X10);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow);
    if is_length {
        a.ldr_w(W0, X9, OFF_STRING_LEN);
        a.orr_x(X0, X23, X0);
        a.str_x(X0, X19, u32::from(d) * 8);
        a.b(done);
    } else {
        // The site's entries are probed on the shape of this realm's `String.prototype`. An entry for an object of
        // that shape may come first in the bucket: then strings stay slow at this site, with the right answer.
        a.ldr_x(X9, X20, offset_of!(crate::JitCtx, string_proto) as u32);
        a.eor_x(X9, X9, X24);
        a.tst_x_hi16(X9);
        a.b_cond(Cond::Ne, slow);
        let str_matched = a.label();
        emit_probe_prop_ic(a, fb, str_matched, slow);
        a.bind(str_matched);
        a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
        a.cmp_w_imm(W13, u16::from(IC_STRING_PROTO_DATA));
        a.b_cond(Cond::Ne, slow);
        a.ldr_w(W14, X10, offset_of!(PropIc, slot) as u32);
        emit_proto_walk_and_load(a, slow);
        a.str_x(X0, X19, u32::from(d) * 8);
        a.b(done);
    }

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(d));
    a.mov_imm32(W3, u32::from(o));
    a.mov_imm32(W4, u32::from(name));
    a.mov_imm32(W5, u32::from(fb));
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, get_prop_slow), true, epilogue);

    a.bind(done);
}

#[allow(clippy::too_many_arguments)]
fn emit_set_prop(a: &mut Asm, pc: usize, o: u8, name: u16, ra: u8, fb: u16, strict: bool, epilogue: Label) {
    let slow = a.label();
    let matched = a.label();
    let check_ov = a.label();
    let check_trans = a.label();
    let check_setter = a.label();
    let done = a.label();

    a.ldr_x(X0, X19, u32::from(o) * 8);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow);

    emit_probe_prop_ic(a, fb, matched, slow);

    a.bind(matched);
    a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
    a.ldr_w(W14, X10, offset_of!(PropIc, slot) as u32);
    a.ldr_x(X1, X19, u32::from(ra) * 8);

    a.cmp_w_imm(W13, u16::from(IC_OWN_INLINE));
    a.b_cond(Cond::Ne, check_ov);
    a.ldrb(W15, X10, offset_of!(PropIc, flags) as u32);
    a.cmp_w_imm(W15, u16::from(IC_FLAG_WRITABLE));
    a.b_cond(Cond::Ne, slow);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(check_ov);
    a.cmp_w_imm(W13, u16::from(IC_OWN_OVERFLOW));
    a.b_cond(Cond::Ne, check_trans);
    a.ldrb(W15, X10, offset_of!(PropIc, flags) as u32);
    a.cmp_w_imm(W15, u16::from(IC_FLAG_WRITABLE));
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X0, X9, OFF_OVERFLOW);
    a.ubfx_x_48(X9, X0);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(check_trans);
    let do_trans = a.label();
    let do_trans_ov = a.label();
    a.cmp_w_imm(W13, u16::from(IC_TRANSITION_INLINE));
    a.b_cond(Cond::Eq, do_trans);
    a.cmp_w_imm(W13, u16::from(IC_TRANSITION_OVERFLOW));
    a.b_cond(Cond::Ne, check_setter);

    a.bind(do_trans);
    // Prototype objects (`PROTO_HOLDER`, header bit 15) must take the slow path to bump `shape_epoch`.
    a.ldrh(W12, X9, 0);
    a.lsr_x_imm(X12, X12, 15);
    a.cbnz_w(W12, slow);
    // If `p1_shape == 0`, verify `object[OFF_PROTO]` is non-object (`null`); non-zero `p1_shape` was
    // already verified by `emit_probe_prop_ic`.
    let proto_ok = a.label();
    a.ldr_w(W15, X10, offset_of!(PropIc, p1_shape) as u32);
    a.cbnz_w(W15, proto_ok);
    a.ldr_x(X11, X9, OFF_PROTO);
    a.eor_x(X12, X11, X24);
    a.tst_x_hi16(X12);
    a.b_cond(Cond::Eq, slow);
    a.bind(proto_ok);
    a.cmp_w_imm(W13, u16::from(IC_TRANSITION_OVERFLOW));
    a.b_cond(Cond::Eq, do_trans_ov);
    a.ldr_w(W12, X10, offset_of!(PropIc, to_shape) as u32);
    a.str_w(W12, X9, OFF_SHAPE_ID);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(do_trans_ov);
    // Verify overflow array exists and has capacity > W14 before updating shape.
    a.ldr_x(X11, X9, OFF_OVERFLOW);
    a.eor_x(X12, X11, X24);
    a.tst_x_hi16(X12);
    a.b_cond(Cond::Ne, slow);
    a.ldr_w(W15, X12, 4);
    a.cmp_w(W14, W15);
    a.b_cond(Cond::Hs, slow);
    a.ldr_w(W15, X10, offset_of!(PropIc, to_shape) as u32);
    a.str_w(W15, X9, OFF_SHAPE_ID);
    a.mov_x(X0, X11);
    a.mov_x(X9, X12);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(check_setter);
    a.cmp_w_imm(W13, u16::from(IC_PROTO_SETTER));
    a.b_cond(Cond::Ne, slow);
    emit_proto_walk_and_load(a, slow);
    // `X0` holds the `PAIR_KIND` accessor pair; slot 1 (`OFF_PAIR_SETTER`) is the setter function.
    a.eor_x(X11, X0, X24);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X4, X11, OFF_PAIR_SETTER);
    a.mov_imm64(X12, T_UNDEFINED);
    a.cmp_x(X4, X12);
    a.b_cond(Cond::Eq, if strict { slow } else { done });
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(o));
    a.mov_imm32(W3, u32::from(ra));
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, call_setter), true, epilogue);
    a.b(done);

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(o));
    a.mov_imm32(W3, u32::from(name));
    a.mov_imm32(W4, u32::from(ra));
    a.mov_imm32(W5, u32::from(fb));
    a.mov_imm32(W6, u32::from(strict));
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, set_prop_slow), true, epilogue);

    a.bind(done);
}

#[allow(clippy::too_many_arguments)]
fn emit_define_prop(a: &mut Asm, pc: usize, o: u8, name: u16, ra: u8, fb: u16, epilogue: Label) {
    let slow = a.label();
    let matched = a.label();
    let check_ov = a.label();
    let check_trans = a.label();
    let do_trans_ov = a.label();
    let done = a.label();

    a.ldr_x(X0, X19, u32::from(o) * 8);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow);

    emit_probe_prop_ic(a, fb, matched, slow);

    a.bind(matched);
    a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
    a.ldr_w(W14, X10, offset_of!(PropIc, slot) as u32);
    a.ldr_x(X1, X19, u32::from(ra) * 8);

    a.cmp_w_imm(W13, u16::from(IC_TRANSITION_INLINE));
    a.b_cond(Cond::Ne, check_trans);
    // Prototype objects (`PROTO_HOLDER`, header bit 15) must take the slow path to bump `shape_epoch`.
    a.ldrh(W12, X9, 0);
    a.lsr_x_imm(X12, X12, 15);
    a.cbnz_w(W12, slow);
    a.ldr_w(W12, X10, offset_of!(PropIc, to_shape) as u32);
    a.str_w(W12, X9, OFF_SHAPE_ID);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(check_trans);
    a.cmp_w_imm(W13, u16::from(IC_TRANSITION_OVERFLOW));
    a.b_cond(Cond::Eq, do_trans_ov);
    a.cmp_w_imm(W13, u16::from(IC_OWN_INLINE));
    a.b_cond(Cond::Ne, check_ov);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(check_ov);
    a.cmp_w_imm(W13, u16::from(IC_OWN_OVERFLOW));
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X0, X9, OFF_OVERFLOW);
    a.ubfx_x_48(X9, X0);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(do_trans_ov);
    a.ldrh(W12, X9, 0);
    a.lsr_x_imm(X12, X12, 15);
    a.cbnz_w(W12, slow);
    a.ldr_x(X11, X9, OFF_OVERFLOW);
    a.eor_x(X12, X11, X24);
    a.tst_x_hi16(X12);
    a.b_cond(Cond::Ne, slow);
    a.ldr_w(W15, X12, 4);
    a.cmp_w(W14, W15);
    a.b_cond(Cond::Hs, slow);
    a.ldr_w(W15, X10, offset_of!(PropIc, to_shape) as u32);
    a.str_w(W15, X9, OFF_SHAPE_ID);
    a.mov_x(X0, X11);
    a.mov_x(X9, X12);
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(o));
    a.mov_imm32(W3, u32::from(name));
    a.mov_imm32(W4, u32::from(ra));
    a.mov_imm32(W5, u32::from(fb));
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, define_prop_slow), true, epilogue);

    a.bind(done);
}

/// Has a typed array's element read or written by a helper that neither runs code nor collects, so the frame is not
/// noted and the registers this code keeps its state in are not read again.
fn emit_typed_elem(a: &mut Asm, helper: usize, registers: [u8; 3], slow: Label, done: Label, epilogue: Label) {
    a.mov_x(X0, X20);
    for (to, register) in [W1, W2, W3].into_iter().zip(registers) {
        a.mov_imm32(to, u32::from(register));
    }
    a.ldr_x(X16, X26, helper as u32);
    a.blr(X16);
    a.cbz_w(W0, done);
    a.cmp_w_imm(W0, ELEM_SLOW as u16);
    a.b_cond(Cond::Ne, epilogue);
    a.b(slow);
}

fn emit_get_elem(a: &mut Asm, pc: usize, d: u8, o: u8, k: u8, fb: u16, epilogue: Label) {
    let slow = a.label();
    let check_str = a.label();
    let dense_probe = a.label();
    let dense_next = a.label();
    let shape_hit = a.label();
    let typed_probe = a.label();
    let str_probe = a.label();
    let str_next = a.label();
    let str_hit = a.label();
    let str_check_ov = a.label();
    let done = a.label();

    a.ldr_x(X0, X19, u32::from(o) * 8);
    a.ldr_x(X1, X19, u32::from(k) * 8);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow);

    // Fast path 1: non-negative Int32 index against 4-way dense element IC.
    a.eor_x(X10, X1, X23);
    a.tst_x_hi32(X10);
    a.b_cond(Cond::Ne, check_str);
    a.cmp_w_imm(W1, 0);
    a.b_cond(Cond::Lt, slow);

    emit_ic_addr(a, X10, X22, fb, std::mem::size_of::<PropIcSlot>() as u32);
    a.ldr_w(W12, X9, OFF_SHAPE_ID);
    a.mov_imm32(W8, IC_WAYS as u32);
    a.bind(dense_probe);
    a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
    a.cbz_w(W13, slow);
    a.ldr_w(W11, X10, offset_of!(PropIc, shape) as u32);
    a.cmp_w(W12, W11);
    a.b_cond(Cond::Eq, shape_hit);
    a.bind(dense_next);
    a.subs_w_imm(W8, W8, 1);
    a.b_cond(Cond::Eq, slow);
    a.add_x_imm(X10, X10, std::mem::size_of::<PropIc>() as u16);
    a.b(dense_probe);

    a.bind(typed_probe);
    a.cmp_w_imm(W13, u16::from(IC_ELEM_TYPED));
    a.b_cond(Cond::Ne, dense_next);
    emit_typed_elem(a, offset_of!(JitHelpers, get_typed_elem), [d, o, k], slow, done, epilogue);

    // The shape of an entry for a text key is no answer here.
    a.bind(shape_hit);
    a.cmp_w_imm(W13, u16::from(IC_ELEM_DENSE));
    a.b_cond(Cond::Ne, typed_probe);
    a.ldr_x(X11, X9, OFF_ELEMENTS);
    a.eor_x(X11, X11, X24);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X12, X11, OFF_ELEMS_LEN);
    a.eor_x(X13, X12, X23);
    a.tst_x_hi32(X13);
    a.b_cond(Cond::Ne, slow);
    a.cmp_w(W1, W12);
    a.b_cond(Cond::Hs, slow);
    a.add_w_imm(W14, W1, 4);
    a.ldr_x_reg_lsl3(X0, X11, X14);
    a.mov_imm64(X15, T_HOLE);
    a.cmp_x(X0, X15);
    a.b_cond(Cond::Eq, slow);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    // Fast path 2: String key with cached `(atom_id, (atom_epoch << 2) | 1)` in its shape word.
    a.bind(check_str);
    a.movz_x(X10, T_STRING_HI16, 48);
    a.eor_x(X11, X1, X10);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, slow);
    a.ldr_w(W14, X11, OFF_SHAPE_ID);
    a.ldr_w(W15, X11, OFF_SHAPE_ID + 4);
    a.cbz_w(W15, slow);

    emit_ic_addr(a, X10, X22, fb, std::mem::size_of::<PropIcSlot>() as u32);
    a.ldr_w(W12, X9, OFF_SHAPE_ID);
    a.mov_imm32(W8, IC_WAYS as u32);
    a.bind(str_probe);
    a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
    a.cbz_w(W13, slow);
    a.ldr_w(W11, X10, offset_of!(PropIc, shape) as u32);
    a.cmp_w(W12, W11);
    a.b_cond(Cond::Ne, str_next);
    a.ldr_w(W11, X10, offset_of!(PropIc, to_shape) as u32);
    a.cmp_w(W14, W11);
    a.b_cond(Cond::Ne, str_next);
    a.ldr_w(W11, X10, offset_of!(PropIc, p1_shape) as u32);
    a.cmp_w(W15, W11);
    a.b_cond(Cond::Eq, str_hit);
    a.bind(str_next);
    a.subs_w_imm(W8, W8, 1);
    a.b_cond(Cond::Eq, slow);
    a.add_x_imm(X10, X10, std::mem::size_of::<PropIc>() as u16);
    a.b(str_probe);

    a.bind(str_hit);
    a.ldr_w(W14, X10, offset_of!(PropIc, slot) as u32);
    a.cmp_w_imm(W13, u16::from(IC_KEYED_OWN_INLINE));
    a.b_cond(Cond::Ne, str_check_ov);
    a.add_w_imm(W14, W14, 2);
    a.ldr_x_reg_lsl3(X0, X9, X14);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(str_check_ov);
    a.cmp_w_imm(W13, u16::from(IC_KEYED_OWN_OVERFLOW));
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X11, X9, OFF_OVERFLOW);
    a.ubfx_x_48(X11, X11);
    a.add_w_imm(W14, W14, 2);
    a.ldr_x_reg_lsl3(X0, X11, X14);
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(d));
    a.mov_imm32(W3, u32::from(o));
    a.mov_imm32(W4, u32::from(k));
    a.mov_imm32(W5, u32::from(fb));
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, get_elem_slow), true, epilogue);
    a.bind(done);
}

#[allow(clippy::too_many_arguments)]
fn emit_set_elem(a: &mut Asm, pc: usize, o: u8, k: u8, ra: u8, fb: u16, strict: bool, epilogue: Label) {
    let slow = a.label();
    let check_str = a.label();
    let dense_probe = a.label();
    let dense_next = a.label();
    let shape_hit = a.label();
    let typed_probe = a.label();
    let str_probe = a.label();
    let str_next = a.label();
    let str_hit = a.label();
    let str_set_ov = a.label();
    let done = a.label();

    a.ldr_x(X0, X19, u32::from(o) * 8);
    a.ldr_x(X1, X19, u32::from(k) * 8);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow);

    // Fast path 1: non-negative Int32 index against 4-way dense element IC.
    a.eor_x(X10, X1, X23);
    a.tst_x_hi32(X10);
    a.b_cond(Cond::Ne, check_str);
    a.cmp_w_imm(W1, 0);
    a.b_cond(Cond::Lt, slow);

    emit_ic_addr(a, X10, X22, fb, std::mem::size_of::<PropIcSlot>() as u32);
    a.ldr_w(W12, X9, OFF_SHAPE_ID);
    a.mov_imm32(W8, IC_WAYS as u32);
    a.bind(dense_probe);
    a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
    a.cbz_w(W13, slow);
    a.ldr_w(W11, X10, offset_of!(PropIc, shape) as u32);
    a.cmp_w(W12, W11);
    a.b_cond(Cond::Eq, shape_hit);
    a.bind(dense_next);
    a.subs_w_imm(W8, W8, 1);
    a.b_cond(Cond::Eq, slow);
    a.add_x_imm(X10, X10, std::mem::size_of::<PropIc>() as u16);
    a.b(dense_probe);

    a.bind(typed_probe);
    a.cmp_w_imm(W13, u16::from(IC_ELEM_TYPED));
    a.b_cond(Cond::Ne, dense_next);
    emit_typed_elem(a, offset_of!(JitHelpers, set_typed_elem), [o, k, ra], slow, done, epilogue);

    // The shape of an entry for a text key is no answer here.
    a.bind(shape_hit);
    a.cmp_w_imm(W13, u16::from(IC_ELEM_DENSE));
    a.b_cond(Cond::Ne, typed_probe);
    a.ldr_x(X0, X9, OFF_ELEMENTS);
    a.eor_x(X11, X0, X24);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X12, X11, OFF_ELEMS_LEN);
    a.eor_x(X13, X12, X23);
    a.tst_x_hi32(X13);
    a.b_cond(Cond::Ne, slow);
    a.cmp_w(W1, W12);
    a.b_cond(Cond::Hs, slow);
    a.add_w_imm(W14, W1, 2);
    a.add_w_imm(W15, W14, 2);
    a.ldr_x_reg_lsl3(X12, X11, X15);
    a.mov_imm64(X13, T_HOLE);
    a.cmp_x(X12, X13);
    a.b_cond(Cond::Eq, slow);
    a.ldr_x(X2, X19, u32::from(ra) * 8);
    emit_store_slot_with_wb(a, X0, X11, W14, X2, epilogue);
    a.b(done);

    // Fast path 2: String key overwriting an existing writable own data property.
    a.bind(check_str);
    a.movz_x(X10, T_STRING_HI16, 48);
    a.eor_x(X11, X1, X10);
    a.tst_x_hi16(X11);
    a.b_cond(Cond::Ne, slow);
    a.ldr_w(W14, X11, OFF_SHAPE_ID);
    a.ldr_w(W15, X11, OFF_SHAPE_ID + 4);
    a.cbz_w(W15, slow);

    emit_ic_addr(a, X10, X22, fb, std::mem::size_of::<PropIcSlot>() as u32);
    a.ldr_w(W12, X9, OFF_SHAPE_ID);
    a.mov_imm32(W8, IC_WAYS as u32);
    a.bind(str_probe);
    a.ldrb(W13, X10, offset_of!(PropIc, kind) as u32);
    a.cbz_w(W13, slow);
    a.ldr_w(W11, X10, offset_of!(PropIc, shape) as u32);
    a.cmp_w(W12, W11);
    a.b_cond(Cond::Ne, str_next);
    a.ldr_w(W11, X10, offset_of!(PropIc, to_shape) as u32);
    a.cmp_w(W14, W11);
    a.b_cond(Cond::Ne, str_next);
    a.ldr_w(W11, X10, offset_of!(PropIc, p1_shape) as u32);
    a.cmp_w(W15, W11);
    a.b_cond(Cond::Eq, str_hit);
    a.bind(str_next);
    a.subs_w_imm(W8, W8, 1);
    a.b_cond(Cond::Eq, slow);
    a.add_x_imm(X10, X10, std::mem::size_of::<PropIc>() as u16);
    a.b(str_probe);

    a.bind(str_hit);
    a.ldrb(W15, X10, offset_of!(PropIc, flags) as u32);
    a.cmp_w_imm(W15, u16::from(IC_FLAG_WRITABLE));
    a.b_cond(Cond::Ne, slow);
    a.ldr_w(W14, X10, offset_of!(PropIc, slot) as u32);
    a.ldr_x(X2, X19, u32::from(ra) * 8);
    a.cmp_w_imm(W13, u16::from(IC_KEYED_OWN_INLINE));
    a.b_cond(Cond::Ne, str_set_ov);
    emit_store_slot_with_wb(a, X0, X9, W14, X2, epilogue);
    a.b(done);

    a.bind(str_set_ov);
    a.cmp_w_imm(W13, u16::from(IC_KEYED_OWN_OVERFLOW));
    a.b_cond(Cond::Ne, slow);
    a.ldr_x(X0, X9, OFF_OVERFLOW);
    a.ubfx_x_48(X9, X0);
    emit_store_slot_with_wb(a, X0, X9, W14, X2, epilogue);
    a.b(done);

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, pc as u32);
    a.mov_imm32(W2, u32::from(o));
    a.mov_imm32(W3, u32::from(k));
    a.mov_imm32(W4, u32::from(ra));
    a.mov_imm32(W5, u32::from(fb));
    a.mov_imm32(W6, u32::from(strict));
    emit_sync_fuel_and_call(a, offset_of!(JitHelpers, set_elem_slow), true, epilogue);
    a.bind(done);
}

fn emit_walk_env(a: &mut Asm, env: u8, depth: u8, slow: Label) {
    let is_env = a.label();
    a.ldr_x(X0, X19, u32::from(env) * 8);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow);
    a.ldrh(W10, X9, 2);
    a.cmp_w_imm(W10, OBJECT_KIND);
    a.b_cond(Cond::Ne, is_env);
    a.ldr_x(X0, X9, OFF_FN_ENV);
    a.eor_x(X9, X0, X24);
    a.tst_x_hi16(X9);
    a.b_cond(Cond::Ne, slow);
    a.ldrh(W10, X9, 2);
    a.bind(is_env);
    a.cmp_w_imm(W10, ENV_KIND);
    a.b_cond(Cond::Ne, slow);
    for _ in 0..depth {
        a.ldr_x(X0, X9, OFF_ENV_OUTER);
        a.eor_x(X9, X0, X24);
        a.tst_x_hi16(X9);
        a.b_cond(Cond::Ne, slow);
    }
}

fn emit_load_env(a: &mut Asm, d: u8, env: u8, depth: u8, slot: u16, epilogue: Label) {
    let slow = a.label();
    let done = a.label();
    emit_walk_env(a, env, depth, slow);
    let word_off = 3u32 + u32::from(slot);
    if word_off < 4096 {
        a.ldr_x(X0, X9, word_off * 8);
    } else {
        a.mov_imm32(W11, word_off);
        a.ldr_x_reg_lsl3(X0, X9, X11);
    }
    a.str_x(X0, X19, u32::from(d) * 8);
    a.b(done);

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, u32::from(d));
    a.mov_imm32(W2, u32::from(env));
    a.mov_imm32(W3, u32::from(depth));
    a.mov_imm32(W4, u32::from(slot));
    a.ldr_x(X16, X26, offset_of!(JitHelpers, load_env) as u32);
    a.blr(X16);
    a.cbnz_w(W0, epilogue);
    a.bind(done);
}

fn emit_store_env(a: &mut Asm, env: u8, depth: u8, slot: u16, ra: u8, epilogue: Label) {
    let slow = a.label();
    let done = a.label();
    emit_walk_env(a, env, depth, slow);
    a.ldr_x(X1, X19, u32::from(ra) * 8);
    a.mov_imm32(W14, 1 + u32::from(slot));
    emit_store_slot_with_wb(a, X0, X9, W14, X1, epilogue);
    a.b(done);

    a.bind(slow);
    a.mov_x(X0, X20);
    a.mov_imm32(W1, u32::from(env));
    a.mov_imm32(W2, u32::from(depth));
    a.mov_imm32(W3, u32::from(slot));
    a.mov_imm32(W4, u32::from(ra));
    a.ldr_x(X16, X26, offset_of!(JitHelpers, store_env) as u32);
    a.blr(X16);
    a.cbnz_w(W0, epilogue);
    a.bind(done);
}
