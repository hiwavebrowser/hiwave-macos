//! sg-engine: the shell that differential tests run engines through, and the Boa fork's engine.
//!
//! The interface itself (the contract, [`Engine`], [`Outcome`], [`End`]) lives in the leaf crate `sg-engine-api` and is
//! re-exported here, so existing callers keep their paths.

mod sg;

pub use sg::SgEngine;
pub use sg_engine_api::{End, Engine, Outcome};

/// The Boa fork, through `rustkit-js`.
pub struct BoaEngine {
    runtime: rustkit_js::JsRuntime,
}

/// The shell's state, kept in a closure so the program (and its promise jobs) cannot reach it, and four read-only,
/// non-configurable entry points. `print` is the program's own and stays an ordinary global. The entry points use only values
/// captured here, never what the program may have changed since.
const PRELUDE: &str = "(function () { \
    var out = [], count = 0, end = null, started = false; \
    var toString = String; \
    function def(name, fn) { Object.defineProperty(globalThis, name, { value: fn, writable: false, configurable: false, enumerable: false }); } \
    globalThis.print = function print() { \
        var parts = []; \
        for (var i = 0; i < arguments.length; i++) { \
            try { parts[parts.length] = toString(arguments[i]); } catch (e) { parts[parts.length] = '<unprintable>'; } \
        } \
        out[count++] = parts.join(' ').toWellFormed(); \
    }; \
    def('__sg_run', function (source) { \
        if (started) return; started = true; \
        try { (0, eval)(source); } catch (e) { \
            var name = 'Uncaught'; \
            try { if (e !== null && typeof e === 'object') { var n = e.name; if (typeof n === 'string') name = n.toWellFormed(); } } catch (_) {} \
            end = name; \
        } \
    }); \
    def('__sg_count', function () { return count; }); \
    def('__sg_entry', function (i) { return out[i]; }); \
    def('__sg_end', function () { return end; }); \
})();";

impl BoaEngine {
    pub fn new() -> Result<Self, String> {
        let mut runtime = rustkit_js::JsRuntime::new().map_err(|e| format!("{e:?}"))?;
        runtime.evaluate_script(PRELUDE).map_err(|e| format!("{e:?}"))?;
        Ok(Self { runtime })
    }
}

/// `source` as a JavaScript string literal (every character that could end or change the literal escaped).
fn js_string_literal(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 2);
    out.push('"');
    for c in source.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Engine for BoaEngine {
    fn name(&self) -> &'static str {
        "boa"
    }

    fn run(mut self, source: &str) -> Outcome {
        // The exception is caught in JavaScript, so its `name` is read as the language defines it, not parsed out of a message.
        // Promise jobs run before this call returns; a failing job cannot hide or change the end, which lives in the closure.
        let _ = self.runtime.evaluate_script(&format!("__sg_run({})", js_string_literal(source)));
        let count = match self.runtime.evaluate_script("__sg_count()") {
            Ok(rustkit_js::JsValue::Number(n)) if n >= 0.0 => n as usize,
            _ => 0,
        };
        // Read each entry itself, so an empty entry or an entry with a newline survives exactly.
        let lines = (0..count)
            .map(|i| match self.runtime.evaluate_script(&format!("__sg_entry({i})")) {
                Ok(rustkit_js::JsValue::String(s)) => s,
                _ => String::new(),
            })
            .collect();
        let end = match self.runtime.evaluate_script("__sg_end()") {
            Ok(rustkit_js::JsValue::String(name)) => End::Threw(name),
            _ => End::Normal,
        };
        Outcome { lines, end }
    }
}

#[cfg(test)]
mod tests;
