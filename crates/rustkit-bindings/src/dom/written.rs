//! `document.write` while the engine runs a parser-inserted classic script
//! (HTML §8.4.3): the state behind `__rustkit_dom_document_write`. The script
//! half is in web_scripts.js, the parsing in rustkit-dom (`DocumentWriter`).
//! A write at any other time (an `async` or deferred script, a timer, a
//! listener) is dropped.

use super::host::DomHost;
use super::mutate::adopt_template_contents;
use rustkit_dom::{DocumentWriter, NodeId};
use rustkit_js::JsValue;

/// The parser-inserted script the engine runs, and what it has written.
#[derive(Default)]
pub(crate) struct Writing {
    /// Its node id.
    script: Option<usize>,
    /// Its code (or a written script's) is on the stack.
    running: bool,
    /// Made by its first write.
    writer: Option<DocumentWriter>,
    /// The written `<script src>`s that have yet to run, each written by the
    /// one before it: the parser waits for the last.
    waits_for: Vec<usize>,
    /// How many of them have run since the parser last went on.
    ran: usize,
}

impl DomHost {
    /// The parser reached `script` and runs it.
    pub(crate) fn begin_parser_script(&mut self, script: usize) {
        self.writing = Writing { script: Some(script), running: true, ..Default::default() };
    }

    /// Its own code has returned.
    pub(crate) fn pause_parser_script(&mut self) {
        self.writing.running = false;
    }

    /// The written script the parser waits for. `None` and true: every one
    /// has run, and the parser has to go on.
    pub(crate) fn written_script_waited_for(&self) -> (Option<usize>, bool) {
        (self.writing.waits_for.last().copied(), self.writing.ran > 0)
    }

    /// The engine runs the code of `script`, which may be the one the parser
    /// waits for: that one can write too.
    pub(crate) fn script_starts(&mut self, script: usize) {
        if self.writing.waits_for.last() == Some(&script) {
            self.writing.waits_for.pop();
            self.writing.ran += 1;
            self.writing.running = true;
        }
    }

    /// Parse on behind the written scripts that ran. `failed`: the one
    /// waited for never will. False when another is waited for.
    pub(crate) fn go_on_writing(&mut self, failed: Option<usize>) -> bool {
        if let Some(script) = failed {
            self.script_starts(script);
        }
        if !self.writing.waits_for.is_empty() {
            self.writing.running = false;
            return false;
        }
        for _ in 0..std::mem::take(&mut self.writing.ran) {
            if let Some(writer) = &mut self.writing.writer {
                writer.leave_script();
            }
        }
        self.writing.running = true;
        true
    }

    /// The parser is past the script. Whether it had written anything.
    pub(crate) fn end_parser_script(&mut self) -> bool {
        let Some(writer) = std::mem::take(&mut self.writing).writer else { return false };
        writer.finish();
        if let Some(document) = self.document.clone() {
            adopt_template_contents(&document, document.root(), self.templates.get_mut());
        }
        true
    }

    /// `document_write(op, text)`:
    /// - "write": add `text` to the parser's input. False when no parser is
    ///   at a script now.
    /// - "next": parse up to the next written script's end; its node id, or
    ///   null when the input is used up or the parser waits.
    /// - "left": the script "next" answered has run.
    /// - "wait": it has a `src`, which the engine fetches and runs.
    pub(super) fn document_write(&mut self, op: &str, text: &str) -> JsValue {
        let writing = &mut self.writing;
        let (Some(script), true) = (writing.script, writing.running) else { return JsValue::Boolean(false) };
        match op {
            "write" => {
                if writing.writer.is_none() {
                    let document = self.document.as_ref();
                    writing.writer = document.and_then(|d| DocumentWriter::new(d, &d.get_node(NodeId::new(script))?));
                }
                let Some(writer) = &mut writing.writer else { return JsValue::Boolean(false) };
                writer.write(text);
                JsValue::Boolean(true)
            }
            "next" if writing.waits_for.is_empty() => {
                match writing.writer.as_mut().and_then(|w| w.run().inspect(|_| w.enter_script())) {
                    Some(script) => JsValue::Number(script.raw() as f64),
                    None => JsValue::Null,
                }
            }
            "left" => {
                if let Some(writer) = &mut writing.writer {
                    writer.leave_script();
                }
                JsValue::Null
            }
            "wait" => {
                writing.waits_for.extend(text.parse::<usize>());
                JsValue::Null
            }
            _ => JsValue::Null,
        }
    }
}
