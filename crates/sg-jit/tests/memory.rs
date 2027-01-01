//! Memory for machine code: it has a limit, and it stays as long as a function in it does.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use sg_jit::{compile_function, execute, CallIcSlot, CompiledFn, JitArena, JitExit, JitFrame, JitHost, PropIcSlot, EXIT_STOPPED};
use sg_value::Value;
use std::cell::Cell;

/// Stops at whatever machine code asks for.
struct Host;

#[rustfmt::skip]
impl JitHost for Host {
    fn jit_refuel(&self) -> u32 { EXIT_STOPPED }
    fn jit_exec_op(&self, _: JitFrame<'_>) -> u32 { EXIT_STOPPED }
    fn jit_get_prop_slow(&self, _: JitFrame<'_>, _: u8, _: u8, _: u16, _: u16) -> u32 { EXIT_STOPPED }
    fn jit_set_prop_slow(&self, _: JitFrame<'_>, _: u8, _: u16, _: u8, _: u16, _: bool) -> u32 { EXIT_STOPPED }
    fn jit_get_elem_slow(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8, _: u16) -> u32 { EXIT_STOPPED }
    fn jit_set_elem_slow(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8, _: u16, _: bool) -> u32 { EXIT_STOPPED }
    fn jit_load_global(&self, _: JitFrame<'_>, _: u8, _: u16, _: bool) -> u32 { EXIT_STOPPED }
    fn jit_store_global(&self, _: JitFrame<'_>, _: u16, _: u8, _: bool) -> u32 { EXIT_STOPPED }
    fn jit_load_env(&self, _: u32, _: u8, _: u8, _: u8, _: u16) {}
    fn jit_store_env(&self, _: u32, _: u8, _: u8, _: u16, _: u8) {}
    fn jit_get_typed_elem(&self, _: u32, _: u8, _: u8, _: u8) -> bool { false }
    fn jit_set_typed_elem(&self, _: u32, _: u8, _: u8, _: u8) -> bool { false }
    fn jit_call_op(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8, _: u16, _: u8) -> u32 { EXIT_STOPPED }
    fn jit_call_getter(&self, _: JitFrame<'_>, _: u8, _: u8, _: u64) -> u32 { EXIT_STOPPED }
    fn jit_call_setter(&self, _: JitFrame<'_>, _: u8, _: u8, _: u64) -> u32 { EXIT_STOPPED }
    fn jit_define_prop_slow(&self, _: JitFrame<'_>, _: u8, _: u16, _: u8, _: u16) -> u32 { EXIT_STOPPED }
    fn jit_new_object(&self, _: u32, _: u32, _: u8) -> u32 { EXIT_STOPPED }
    fn jit_new_array(&self, _: u32, _: u32, _: u8) -> u32 { EXIT_STOPPED }
    fn jit_catch_throw(&self, _: u32, _: u32, _: u32, _: u32) -> u64 { 0 }
    fn jit_load_const_atom(&self, _: u32, _: u16) -> u64 { 0 }
    fn jit_write_barrier(&self, _: u64, _: u32, _: u64) {}
    fn jit_truthy(&self, _: u64) -> bool { false }
    fn jit_cmp_slow(&self, _: JitFrame<'_>) -> u32 { 4 }
    fn jit_for_in_next(&self, _: JitFrame<'_>, _: u8, _: u8) -> u32 { 4 }
    fn jit_iterator_step(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8) -> u32 { 4 }
    fn jit_nursery_range(&self) -> (u64, u64) { (0, 0) }
}

fn compile(arena: &mut JitArena, body: &str) -> Option<(CompiledFn, usize)> {
    let main = sg_bytecode::compile(&format!("function f() {{ {body} }}"), 1 << 20).expect("compiles");
    let func = &main.functions[0];
    compile_function(arena, func).map(|compiled| (compiled, usize::from(func.feedback)))
}

fn run((compiled, feedback): &(CompiledFn, usize), registers: usize) -> JitExit {
    let registers = vec![Cell::new(Value::undefined()); registers];
    let ic = vec![Cell::new(PropIcSlot::default()); *feedback];
    let call_ic = vec![Cell::new(CallIcSlot::empty()); *feedback];
    let (mut fuel, mut refuels, mut calls, mut remaining) = (100, 0, 0, u64::MAX);
    execute(
        compiled, &Host, &registers, &ic, &call_ic, 0, 0, 0, u32::from(compiled.frame_size), false, &mut fuel,
        &mut refuels, &mut calls, u64::MAX, &mut remaining, (0, 0), 0, 0, 1,
    )
}

#[test]
fn an_arena_keeps_to_its_limit_and_what_it_holds_still_runs() {
    let mut arena = JitArena::with_limit(2 << 20);
    let body = format!("{} return 7;", "g(1, 2, 3);".repeat(40));
    let mut all = vec![compile(&mut arena, "return 7;").expect("room for one")];
    while let Some(compiled) = compile(&mut arena, &body) {
        all.push(compiled);
        assert!(arena.emitted_bytes() <= 2 << 20);
    }
    assert!(all.len() > 10 && arena.emitted_bytes() > 1 << 20, "{} functions, {} bytes", all.len(), arena.emitted_bytes());
    assert!(compile(&mut arena, &body).is_none(), "and again");
    assert_eq!(run(&all[0], 1024), JitExit::Return(Value::int32(7).bits()));
    // The functions keep the memory, not the arena.
    drop(arena);
    assert_eq!(run(&all[0], 1024), JitExit::Return(Value::int32(7).bits()));
    assert_eq!(run(all.last().expect("some"), 1024), JitExit::Stopped);
}

#[test]
fn no_room_for_a_first_piece_is_no_machine_code() {
    assert!(compile(&mut JitArena::with_limit(0), "return 7;").is_none());
}

#[test]
fn execute_refuses_too_few_registers_and_cache_slots() {
    let mut arena = JitArena::new();
    let returns = compile(&mut arena, "return 7;").expect("compiles");
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&returns, 255))).is_err());
    let (reads, feedback) = compile(&mut arena, "return this.a;").expect("compiles");
    assert!(feedback > 0);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&(reads, 0), 1024))).is_err());
}
