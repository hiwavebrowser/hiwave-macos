//! The limit on machine code of the whole process. A test binary of its own, with this one test: it takes all there is.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use sg_jit::mem::MAX_MAPPED_BYTES;
use sg_jit::{compile_function, CompiledFn, JitArena};

fn compile(arena: &mut JitArena) -> Option<CompiledFn> {
    let main = sg_bytecode::compile("function f() { return 7; }", 1 << 20).expect("compiles");
    compile_function(arena, &main.functions[0])
}

#[test]
fn all_arenas_share_a_limit_and_give_back_what_nobody_uses() {
    // An arena maps a mebibyte for its first function. The functions keep that, not the arenas.
    let mut all: Vec<CompiledFn> = Vec::new();
    while let Some(function) = compile(&mut JitArena::new()) {
        all.push(function);
        assert!(all.len() <= MAX_MAPPED_BYTES >> 20, "past the limit");
    }
    assert_eq!(all.len(), MAX_MAPPED_BYTES >> 20);
    let last = all.pop().expect("one");
    let same = last.clone();
    drop(last);
    assert!(compile(&mut JitArena::new()).is_none(), "a copy of the function is still there");
    drop(same);
    let mut arena = JitArena::new();
    let first = compile(&mut arena).expect("its memory is free");
    let second = compile(&mut arena).expect("room beside the first");
    assert!(compile(&mut JitArena::new()).is_none());
    drop((arena, first));
    assert!(compile(&mut JitArena::new()).is_none(), "the second function is still there");
    drop(second);
    assert!(compile(&mut JitArena::new()).is_some());
}
