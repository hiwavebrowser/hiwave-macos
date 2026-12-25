//! Compiles the program on standard input and says what of it stops: the whole program, or how many of its functions
//! when they are called, by what they need. It runs nothing.
use std::collections::BTreeMap;
use std::io::Read;

fn walk(f: &sg_bytecode::Function, all: &mut u32, by: &mut BTreeMap<&'static str, u32>) {
    for inner in &f.functions {
        *all += 1;
        if let Some(what) = inner.not_built {
            *by.entry(what).or_default() += 1;
        }
        walk(inner, all, by);
    }
}

fn main() {
    let mut source = String::new();
    std::io::stdin().read_to_string(&mut source).expect("a text");
    let line = rustkit_js::spawn_script_thread("stubs", move || {
        match sg_bytecode::compile(&source, rustkit_js::SCRIPT_THREAD_STACK_SIZE / 2) {
            Ok(main) => {
                let (mut all, mut by) = (0, BTreeMap::new());
                walk(&main, &mut all, &mut by);
                format!("{{\"functions\": {all}, \"stop\": {by:?}}}")
            }
            Err(e) => format!("{{\"error\": {:?}}}", format!("{e:?}").chars().take(120).collect::<String>()),
        }
    })
    .expect("a thread")
    .join()
    .expect("the compiler ends");
    println!("{line}");
}
