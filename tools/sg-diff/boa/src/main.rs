//! Evaluate one JavaScript file and write its completion value to stdout.
//!
//! A thrown exception is written as `ERR` plus the error name, and the process
//! still exits 0. Exit 2 means the file could not be read. Callers compare stdout.

use boa_engine::{Context, JsError, JsNativeErrorKind, JsString, Source};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: sg-boa <file>");
        return ExitCode::from(2);
    };
    let source = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("read {path}: {err}");
            return ExitCode::from(2);
        }
    };
    let mut context = Context::default();
    let text = match context.eval(Source::from_bytes(&source)) {
        Ok(value) => match value.to_string(&mut context) {
            Ok(text) => js_string(&text),
            Err(err) => format!("ERR {}", error_name(&err)),
        },
        Err(err) => format!("ERR {}", error_name(&err)),
    };
    match io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("write stdout: {err}");
            ExitCode::from(2)
        }
    }
}

fn js_string(text: &JsString) -> String {
    text.to_std_string_lossy()
}

fn error_name(err: &JsError) -> String {
    match err.as_native() {
        Some(native) => match native.kind() {
            JsNativeErrorKind::Uri => "URIError".to_string(),
            other => other.to_string(),
        },
        None => "Error".to_string(),
    }
}
