//! Test support (behind the `tape` feature): a record of what the embedder gives a runtime (its scripts, its
//! functions, and what they answered), in order, so that another engine can be handed the same sequence.
use crate::JsValue;
use std::cell::RefCell;

#[derive(Clone, Debug)]
pub enum Entry {
    /// A script. `host`: a function body that is given the host object, the arguments and the realm.
    Script { text: String, host: bool, args: Vec<String>, kept: bool },
    Function { name: String, length: usize, kind: &'static str },
    /// What a function answered. For a handle, whether there was one.
    Answer { name: String, args: Vec<JsValue>, value: JsValue },
    Slots { shared: bool, names: Vec<String> },
    Symbols(Vec<String>),
    Global(String, JsValue),
}

thread_local! {
    static TAPE: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
}

pub fn start() {
    TAPE.with(|t| *t.borrow_mut() = Some(Vec::new()));
}

pub fn stop() -> Vec<Entry> {
    TAPE.with(|t| t.borrow_mut().take()).unwrap_or_default()
}

pub(crate) fn note(entry: impl FnOnce() -> Entry) {
    TAPE.with(|t| {
        if let Some(tape) = t.borrow_mut().as_mut() {
            tape.push(entry());
        }
    });
}

pub(crate) fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}
