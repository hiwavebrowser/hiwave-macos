//! sg-engine: the engine interface that differential testing runs every engine through.
//!
//! An engine runs one program and reports what it observably did. The observable behaviour is fixed by this contract, so any two
//! engines (the Boa fork today, the SG engine later, Node as the oracle) can be compared line for line:
//!
//! 1. The program is source text run by an indirect `eval` (`(0, eval)(source)`) in a fresh global: `var` and function
//!    declarations are global, top-level `let`/`const` stay local to the program, and a syntax error is a catchable `SyntaxError`.
//!    The names `__sg_out` and `__sg_end` are reserved for the shell.
//! 2. The program prints with a global `print(...args)`: each argument goes through `String(...)` (an argument whose conversion
//!    throws becomes `<unprintable>`), the pieces are joined with one space, and the result is one output entry. An entry is kept
//!    exactly as printed, so `print('')` is one empty line and `print('a\nb')` is one entry holding a newline. Lone surrogates are
//!    replaced with U+FFFD (`toWellFormed`) so every engine writes the same bytes. Nothing else is output; there is no `console`.
//! 3. The end is decided by the synchronous run of the program. It ends normally, or an exception escapes it, recorded as the
//!    exception's `name` (`TypeError`, `SyntaxError`, a user class's name) or `Uncaught` when what was thrown is not an object
//!    with a string `name`, or when reading `name` throws. The message is never compared: engines word their messages differently
//!    and the message is not part of the language.
//! 4. After the program returns (or throws), promise jobs run to completion, and what they print counts. A job cannot change the
//!    end: a rejection nobody handles, or an exception inside a job, is ignored. There are no timers.
//! 5. One engine is one run: [`Engine::run`] takes the engine by value, so no state or output carries into a second program.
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

/// A JavaScript engine run through the contract above. One value is one realm and one run; `run` is called on the thread that
/// built it and consumes the engine, so a second program always gets a fresh realm.
pub trait Engine: Sized {
    /// A short stable name (`boa`, later `sg`), used in reports.
    fn name(&self) -> &'static str;
    /// Run `source` as a script in this engine's realm and report what it observably did.
    fn run(self, source: &str) -> Outcome;
}

/// The Boa fork, through `rustkit-js`.
pub struct BoaEngine {
    runtime: rustkit_js::JsRuntime,
}

/// `print` as the contract defines it, collected into an array the engine reads back after the program ends.
const PRELUDE: &str = "globalThis.__sg_out = []; globalThis.__sg_end = null; \
    globalThis.print = function print() { \
        var parts = []; \
        for (var i = 0; i < arguments.length; i++) { \
            try { parts.push(String(arguments[i])); } catch (e) { parts.push('<unprintable>'); } \
        } \
        globalThis.__sg_out.push(parts.join(' ').toWellFormed()); \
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

    fn run(mut self, source: &str) -> Outcome {
        // The exception is caught in JavaScript, so its `name` is read as the language defines it, not parsed out of a message.
        // The end goes into `__sg_end` (null = normal) rather than being returned, because promise jobs run before this call
        // returns and a failing job must not hide it.
        let program = format!(
            "(function () {{ try {{ (0, eval)({}); }} catch (e) {{ \
               var name = 'Uncaught'; \
               try {{ if (e !== null && typeof e === 'object') {{ var n = e.name; if (typeof n === 'string') name = n.toWellFormed(); }} }} catch (_) {{}} \
               globalThis.__sg_end = name; }} }})()",
            js_string_literal(source)
        );
        let _ = self.runtime.evaluate_script(&program);
        // Read back the array itself, as JSON, so an empty entry or an entry with a newline survives exactly.
        let read = self.runtime.evaluate_script("JSON.stringify([globalThis.__sg_end, globalThis.__sg_out])");
        let parsed = match read {
            Ok(rustkit_js::JsValue::String(json)) => serde_json::from_str::<(Option<String>, Vec<String>)>(&json).ok(),
            _ => None,
        };
        match parsed {
            Some((end, lines)) => Outcome { lines, end: end.map_or(End::Normal, End::Threw) },
            // Only a program that overwrote the reserved names gets here.
            None => Outcome { lines: Vec::new(), end: End::Threw("Uncaught".to_owned()) },
        }
    }
}

#[cfg(test)]
mod tests;
