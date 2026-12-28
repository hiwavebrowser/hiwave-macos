//! `sg-shell [--engine boa|sg] FILE`: run one program through an engine and print its normalized output (see `sg_engine_api`).
//! `SG_ENGINE` in the environment is the default engine. `FILE` of `-` reads the program from standard input. The exit status is 0 when the shell ran the program, whatever the program
//! did; 2 for a bad command line; 3 when the `sg` engine does not have something the program needs yet. A program that never ends is the caller's to kill.

use sg_engine::{BoaEngine, Engine, SgEngine};
use std::io::{Read, Write};

fn main() {
    let mut engine_name = std::env::var("SG_ENGINE").unwrap_or_else(|_| "boa".to_owned());
    let mut file = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--engine" => engine_name = args.next().unwrap_or_default(),
            _ if file.is_none() => file = Some(a),
            _ => usage(),
        }
    }
    let Some(file) = file else { usage() };
    if engine_name != "boa" && engine_name != "sg" {
        eprintln!("sg-shell: unknown engine {engine_name:?} (known: boa, sg)");
        std::process::exit(2);
    }
    let source = if file == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).expect("read stdin");
        s
    } else {
        std::fs::read_to_string(&file).unwrap_or_else(|e| {
            eprintln!("sg-shell: {file}: {e}");
            std::process::exit(2);
        })
    };
    // Boa's realm wants the script thread, as every host runs it; the shared parser recurses too.
    let out = rustkit_js::spawn_script_thread("sg-shell", move || {
        if engine_name == "sg" {
            SgEngine::new().try_run(&source).map(|o| o.render())
        } else {
            Ok(BoaEngine::new().expect("engine").run(&source).render())
        }
    })
    .expect("script thread")
    .join()
    .expect("engine panicked");
    let out = out.unwrap_or_else(|what| {
        eprintln!("sg-shell: unsupported: {what}");
        std::process::exit(3);
    });
    std::io::stdout().write_all(out.as_bytes()).expect("write");
}

fn usage() -> ! {
    eprintln!("usage: sg-shell [--engine boa|sg] FILE|-");
    std::process::exit(2);
}
