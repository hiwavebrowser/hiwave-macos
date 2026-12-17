//! sg-engine: the engine interface that differential testing runs every engine through.
//!
//! An engine runs one program and reports what it observably did. The observable behaviour is fixed by this contract, so any two
//! engines (the Boa fork today, the SG engine later, Node as the oracle) can be compared line for line:
//!
//! 1. The program is source text run by an indirect `eval` (`(0, eval)(source)`) in a fresh global: `var` and function
//!    declarations are global, top-level `let`/`const` stay local to the program, and a syntax error is a catchable `SyntaxError`.
//! 2. The program prints with a global `print(...args)`: each argument goes through `String(...)`, the pieces are joined with one
//!    space, and the result is one output line. Nothing else is output; there is no `console`.
//! 3. The program ends normally, or an exception escapes it. The end is recorded as the exception's `name` (`TypeError`,
//!    `SyntaxError`, a user class's name) or `Uncaught` when what was thrown is not an object with a string `name`. The message is
//!    never compared: engines word their messages differently and the message is not part of the language.
//!
//! The rendered form ([`Outcome::render`]) is the print lines, then one last line, `# ok` or `# throw <Name>`.

/// How a program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Ran to completion.
    Normal,
    /// An exception escaped; the exception's `name`, or `Uncaught`.
    Threw(String),
}

/// What running a program did, in the normalized form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub lines: Vec<String>,
    pub end: End,
}

impl Outcome {
    /// The text two engines are compared on: the print lines, then `# ok` or `# throw <Name>`, each line ending in `\n`.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(line);
            out.push('\n');
        }
        match &self.end {
            End::Normal => out.push_str("# ok\n"),
            End::Threw(name) => {
                out.push_str("# throw ");
                out.push_str(name);
                out.push('\n');
            }
        }
        out
    }
}

/// A JavaScript engine run through the contract above. One value is one realm; `run` is called on the thread that built it.
pub trait Engine {
    /// A short stable name (`boa`, later `sg`), used in reports.
    fn name(&self) -> &'static str;
    /// Run `source` as a script in this engine's realm and report what it observably did.
    fn run(&mut self, source: &str) -> Outcome;
}

/// The Boa fork, through `rustkit-js`.
pub struct BoaEngine {
    runtime: rustkit_js::JsRuntime,
}

/// `print` as the contract defines it, collected into an array the engine reads back after the program ends.
const PRELUDE: &str = "globalThis.__sg_out = []; \
    globalThis.print = function print() { \
        var parts = []; \
        for (var i = 0; i < arguments.length; i++) { \
            try { parts.push(String(arguments[i])); } catch (e) { parts.push('<unprintable>'); } \
        } \
        globalThis.__sg_out.push(parts.join(' ')); \
    };";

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

    fn run(&mut self, source: &str) -> Outcome {
        // The exception is caught in JavaScript, so its `name` is read as the language defines it, not parsed out of a message.
        let program = format!(
            "(function () {{ try {{ (0, eval)({}); return ''; }} catch (e) {{ \
               return (e !== null && typeof e === 'object' && typeof e.name === 'string') ? e.name : 'Uncaught'; }} }})()",
            js_string_literal(source)
        );
        let end = match self.runtime.evaluate_script(&program) {
            Ok(rustkit_js::JsValue::String(name)) if name.is_empty() => End::Normal,
            Ok(rustkit_js::JsValue::String(name)) => End::Threw(name),
            _ => End::Threw("Uncaught".to_owned()),
        };
        // The print lines, as the program left them (also when it then threw).
        let lines = match self.runtime.evaluate_script("globalThis.__sg_out.join('\\n')") {
            Ok(rustkit_js::JsValue::String(s)) if !s.is_empty() => s.split('\n').map(str::to_owned).collect(),
            _ => Vec::new(),
        };
        Outcome { lines, end }
    }
}

#[cfg(test)]
mod tests;
