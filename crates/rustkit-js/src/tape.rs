//! Test support (behind the `tape` feature): a record of what the embedder gives a runtime (its scripts, its
//! functions, and what they answered), in order, so that another engine can be handed the same sequence.
use crate::{HandleFunction, JsValue};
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

/// `function`, with each of its answers on the tape.
pub(crate) fn answers<C: 'static>(
    name: &str,
    function: Box<dyn Fn(&[JsValue], C) -> JsValue>,
) -> Box<dyn Fn(&[JsValue], C) -> JsValue> {
    let name = name.to_owned();
    Box::new(move |args, caller| {
        let value = function(args, caller);
        note(|| Entry::Answer { name: name.clone(), args: args.to_vec(), value: value.clone() });
        value
    })
}

/// As [`answers`], for a function that makes a handle.
pub(crate) fn handle_answers(name: &str, function: HandleFunction) -> HandleFunction {
    let name = name.to_owned();
    Box::new(move |args| {
        let made = function(args);
        note(|| Entry::Answer { name: name.clone(), args: args.to_vec(), value: JsValue::Boolean(made.is_some()) });
        made
    })
}
