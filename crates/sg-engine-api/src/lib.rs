//! sg-engine-api: the engine interface that differential testing runs every engine through. A leaf crate: it depends on
//! nothing, so the heap, object model and interpreter can implement and test against it without pulling in Boa.
//!
//! An engine runs one program and reports what it observably did. The observable behaviour is fixed by this contract, so any two
//! engines (the Boa fork today, the SG engine later, Node as the oracle) can be compared line for line:
//!
//! 1. The program is source text run by an indirect `eval` (`(0, eval)(source)`) in a fresh global: `var` and function
//!    declarations are global, top-level `let`/`const` stay local to the program, and a syntax error is a catchable `SyntaxError`.
//!    The names starting `__sg_` are reserved for the shell; they are read-only and the program cannot reach its state.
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
