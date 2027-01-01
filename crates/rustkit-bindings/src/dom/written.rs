//! `document.write` in the page's own document: `rustkit_dom::writing` for the scripts (`js/10_document_write.js`) and for the
//! engine, which runs what the parser waits for. See `docs/design/DOCUMENT_WRITE.md`.

use super::host::DomHost;
use super::mutate::template_content;
use super::node_info::{number_arg, string_arg};
use crate::{BindingError, DomBindings, DomDirty, Logged};
use rustkit_dom::script_kind::{is_import_map, script_kind, ScriptKind};
use rustkit_dom::writing::{Contents, Stop, Writing, Written as Change};
use rustkit_dom::{Document, Node, NodeId, NodeType};
use rustkit_js::JsValue;
use std::collections::HashSet;
use std::rc::Rc;

/// What one document may write, whatever the time it takes: a script that writes without an end is stopped by the work.
/// The bytes are those one script may have (`script_sizes` in rustkit-engine), so no written script is larger than that.
pub const MAX_WRITTEN_BYTES: usize = 24 << 20;
pub const MAX_WRITTEN_SCRIPTS: usize = 5_000;
/// How much of the text that waits for a script is looked through for others to fetch.
const MAX_LOOKED_AHEAD: usize = 64 << 10;

/// What `write` answers to the script.
#[derive(Clone, Copy)]
enum Answer {
    Taken = 0,
    /// No script runs that the parser waits for.
    NoPlace = 1,
    Limit = 2,
    /// Nothing is written, as in every browser: the parser was stopped, or too many writes are inside each other.
    Nothing = 3,
    /// A module runs.
    Module = 4,
}

/// A script that was written and that the engine runs, as it was when the parser came to it: what a script does to its
/// attributes or its text after that is without effect (HTML, "prepare the script element").
#[derive(Clone)]
pub struct WrittenScript {
    /// A copy of the element, with its id.
    pub element: Rc<Node>,
    /// The `href` of the first `<base>` that was written.
    pub base: Option<String>,
    /// The parser waits for it.
    pub blocks: bool,
}

pub(crate) struct Written {
    writing: Writing,
    given: Vec<WrittenScript>,
    bytes: usize,
    scripts: usize,
    /// A stylesheet was written that no script behind it may run before.
    waits_for_sheet: bool,
    /// The first `<base href>` that was written.
    base: Option<usize>,
    stopped: bool,
    /// Something was not written for a limit, and whether that was told.
    over: bool,
    over_told: bool,
    module_runs: bool,
    /// Topmost nodes that came and that the scripts have not been told of.
    came: Vec<usize>,
    /// Scripts that the parser came to outside the document: they do not run unless a script puts them into it. The
    /// scripts have not been told of `held`.
    held: Vec<usize>,
    outside: HashSet<usize>,
    changes: Vec<Change>,
    has_frames: bool,
    /// One of them listens to the wheel by an attribute.
    hears_wheel: bool,
}

impl Written {
    fn new(writing: Writing) -> Self {
        Self {
            writing,
            given: Vec::new(),
            bytes: 0,
            scripts: 0,
            waits_for_sheet: false,
            base: None,
            stopped: false,
            over: false,
            over_told: false,
            module_runs: false,
            came: Vec::new(),
            held: Vec::new(),
            outside: HashSet::new(),
            changes: Vec::new(),
            has_frames: false,
            hears_wheel: false,
        }
    }

    /// `window.stop()`: the parser reads nothing more.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.writing.end();
    }

    fn write(&mut self, text: &str) -> Answer {
        if self.stopped {
            return Answer::Nothing;
        }
        if !self.writing.has_place() {
            return if self.module_runs { Answer::Module } else { Answer::NoPlace };
        }
        self.bytes = self.bytes.saturating_add(text.len());
        if self.bytes > MAX_WRITTEN_BYTES || self.scripts > MAX_WRITTEN_SCRIPTS {
            self.over = true;
            return Answer::Limit;
        }
        if self.writing.write(text) { Answer::Taken } else { Answer::Nothing }
    }

    /// Read on to the next script that is to run now, inside the write. The others are given to the engine.
    fn read_on(&mut self, document: &Document) -> Option<NodeId> {
        while self.writing.blocked().is_none() {
            let stop = self.writing.go_on();
            self.look_at_new(document);
            let Stop::Script(script) = stop else {
                if self.writing.has_place() {
                    return None;
                }
                if self.writing.reads_rest() {
                    self.writing.settle(true);
                }
                if !self.writing.read_rest() {
                    return None;
                }
                continue;
            };
            if !self.writing.has_place() {
                self.writing.settle(false);
            }
            if !self.writing.place_is_connected() {
                self.held.push(script.raw());
                self.outside.insert(script.raw());
                continue;
            }
            // One of the page that a script freed runs in its place too.
            let Some(node) = document.get_node(script).or_else(|| self.writing.as_parsed(script)) else { continue };
            let kind = script_kind(&node);
            let classic = matches!(kind, Some(ScriptKind::Classic { .. }));
            if self.writing.of_page(script) {
                // The engine has it already.
                if classic {
                    self.writing.block(script);
                }
                continue;
            }
            self.scripts += 1;
            if self.scripts > MAX_WRITTEN_SCRIPTS {
                self.over = true;
                continue;
            }
            match kind {
                Some(ScriptKind::Classic { external: false }) if !self.waits_for_sheet => return Some(script),
                Some(_) => {
                    if classic {
                        self.writing.block(script);
                    }
                    self.give(&node, document, classic);
                }
                None if is_import_map(&node) => self.give(&node, document, false),
                None => {}
            }
        }
        None
    }

    fn give(&mut self, script: &Node, document: &Document, blocks: bool) {
        let element = Node::new(script.id, script.node_type.clone());
        element.append_child(Node::new(script.id, NodeType::Text(script.text_content())));
        let base = self.base.and_then(|base| document.get_node(NodeId::new(base)));
        let base = base.and_then(|base| base.get_attribute("href").map(str::to_string));
        self.given.push(WrittenScript { element, base, blocks });
    }

    fn look_at_new(&mut self, document: &Document) {
        let (changes, came) = self.writing.take_changes();
        self.changes.extend(changes);
        for id in &came {
            let mut nodes: Vec<Rc<Node>> = document.get_node(NodeId::new(*id)).into_iter().collect();
            while let Some(node) = nodes.pop() {
                let has = |name: &str| node.get_attribute(name).is_some();
                self.hears_wheel |= has("onwheel") || has("onmousewheel");
                match node.tag_name() {
                    Some("link") if has("href") && !has("disabled") => {
                        let rel = node.get_attribute("rel").unwrap_or_default().to_ascii_lowercase();
                        let mut rel = rel.split_ascii_whitespace();
                        self.waits_for_sheet |= rel.clone().any(|r| r == "stylesheet") && !rel.any(|r| r == "alternate");
                    }
                    Some("base") if self.base.is_none() && has("href") => self.base = Some(node.id.raw()),
                    Some("iframe") => self.has_frames = true,
                    _ => {}
                }
                nodes.extend(node.children());
            }
        }
        self.came.extend(came);
    }

    /// For the script: what to run, which nodes came, and what was changed, if somebody watches.
    fn told(&mut self, script: Option<NodeId>) -> String {
        let writing = &self.writing;
        let changes: Vec<serde_json::Value> = std::mem::take(&mut self.changes)
            .into_iter()
            .map(|change| match change {
                Change::Node { parent, node, previous, next } => {
                    let next = next.filter(|next| !writing.is_ahead(NodeId::new(*next)));
                    serde_json::json!(["node", parent, node, previous, next])
                }
                Change::Text { node, old } => serde_json::json!(["text", node, old]),
                Change::Attribute { node, name } => serde_json::json!(["attribute", node, name]),
            })
            .collect();
        let told = serde_json::json!({
            "script": script.map(|s| s.raw()),
            "came": std::mem::take(&mut self.came),
            "held": std::mem::take(&mut self.held),
            "frames": std::mem::take(&mut self.has_frames),
            "changes": changes,
        });
        told.to_string()
    }
}

/// `writing(op, a)`, for `js/10_document_write.js`.
pub(super) fn call(host: &mut DomHost, dirty: &crate::DirtyMark, args: &[JsValue]) -> JsValue {
    let Some(document) = host.document.clone() else { return JsValue::Null };
    let op = string_arg(args, 0).unwrap_or("");
    let id = number_arg(args, 1).filter(|n| *n >= 0.0).map(|n| n as usize);
    let Some(written) = &mut host.written else {
        return if op == "write" { JsValue::Number(Answer::NoPlace as u8 as f64) } else { JsValue::Null };
    };
    match (op, id) {
        ("write", _) => JsValue::Number(written.write(string_arg(args, 1).unwrap_or("")) as u8 as f64),
        ("place", _) => JsValue::Boolean(written.stopped || written.writing.has_place()),
        ("read", _) => {
            written.writing.watch(matches!(args.get(1), Some(JsValue::Boolean(true))));
            let script = written.read_on(&document);
            // What the parser put in the tree has no record in the mutation log.
            dirty.mark(DomDirty::Style, "parser", Logged::No);
            let told = written.told(script);
            if std::mem::take(&mut written.hears_wheel) {
                host.note_wheel_handler_attribute("onwheel");
            }
            JsValue::String(told)
        }
        ("text", Some(id)) => JsValue::String(document.get_node(NodeId::new(id)).map(|n| n.text_content()).unwrap_or_default()),
        ("enter", Some(id)) => JsValue::Number(written.writing.enter(NodeId::new(id)) as f64),
        ("leave", Some(level)) => {
            written.writing.leave(level);
            JsValue::Null
        }
        _ => JsValue::Null,
    }
}

/// For the engine, which runs the page's scripts.
impl DomBindings {
    /// The text the document was parsed from: with it the page's scripts can write (`end_parser` lets it go).
    pub fn set_page_text(&self, text: String) {
        let mut host = self.dom_host.borrow_mut();
        let Some(document) = host.document.clone() else { return };
        let (templates, doc) = (host.templates.clone(), document.clone());
        let contents: Contents = Rc::new(move |node| template_content(&doc, node, &mut templates.borrow_mut()));
        host.written = Some(Written::new(Writing::new(document, text, contents)));
    }

    fn with_written<R>(&self, f: impl FnOnce(&mut Written) -> R) -> Option<R> {
        self.dom_host.borrow_mut().written.as_mut().map(f)
    }

    /// A script the parser waits for is about to run. The answer is for `leave_parser_script`.
    pub fn enter_parser_script(&self, node: usize) -> Option<usize> {
        self.with_written(|written| written.writing.enter(NodeId::new(node)))
    }

    /// It has run, and its `load` was heard: also when it was stopped on the way.
    pub fn leave_parser_script(&self, level: Option<usize>) {
        if let Some(level) = level {
            self.with_written(|written| written.writing.leave(level));
        }
    }

    /// Whether something was written that has to be read before the page goes on.
    pub fn parser_is_behind(&self) -> bool {
        self.with_written(|written| written.writing.is_open()).unwrap_or(false)
    }

    /// Read on, up to and with the next script that runs at once. `true`: there may be more to read. `false`: the parser
    /// waits for a script (`blocking_script`), or all that was written is read.
    pub fn read_written(&self) -> Result<bool, BindingError> {
        let ran = self.runtime.borrow_mut().evaluate_host_turn("return __rk.readWritten();", &[])?;
        Ok(matches!(ran, JsValue::Boolean(true)))
    }

    /// The script the parser waits for.
    pub fn blocking_script(&self) -> Option<usize> {
        self.with_written(|written| written.writing.blocked()).flatten().map(|node| node.raw())
    }

    /// The engine does not have the script the parser waits for (the page's own, which was a data block when the page was
    /// parsed): the parser goes on without it. `false`: it waits for none.
    pub fn pass_blocking_script(&self) -> bool {
        self.with_written(|written| {
            let Some(node) = written.writing.blocked() else { return false };
            let level = written.writing.enter(node);
            written.writing.leave(level);
            true
        })
        .unwrap_or(false)
    }

    /// The scripts that were written since the last call and that the engine runs, in their order.
    pub fn take_written_scripts(&self) -> Vec<WrittenScript> {
        self.with_written(|written| std::mem::take(&mut written.given)).unwrap_or_default()
    }

    /// The beginning of the text that waits for a script.
    pub fn waiting_text(&self) -> String {
        self.with_written(|written| {
            let text = written.writing.unread_written();
            let mut end = text.len().min(MAX_LOOKED_AHEAD);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text[..end].to_string()
        })
        .unwrap_or_default()
    }

    /// What to tell of a document that reached a limit. Once.
    pub fn take_written_over(&self) -> Option<String> {
        let first = self.with_written(|written| written.over && !std::mem::replace(&mut written.over_told, true));
        let mib = MAX_WRITTEN_BYTES >> 20;
        first?.then(|| format!("Not written: a document may write {mib} MiB and {MAX_WRITTEN_SCRIPTS} scripts, and this one has"))
    }

    /// Whether a stylesheet was written that the scripts behind it wait for. Asked once for each.
    pub fn take_written_sheet(&self) -> bool {
        self.with_written(|written| std::mem::take(&mut written.waits_for_sheet)).unwrap_or(false)
    }

    /// Whether the page's script `node` does not run where the parser is now: what was written before it took its text in,
    /// or it was not in the document when the parser came to it.
    pub fn is_script_passed(&self, node: usize) -> bool {
        let passed = |written: &mut Written| written.outside.contains(&node) || written.writing.is_swallowed(NodeId::new(node));
        self.with_written(passed).unwrap_or(false)
    }

    /// While a module runs, a write is ignored as it is from an external script that the parser did not wait for.
    pub fn set_module_runs(&self, runs: bool) {
        self.with_written(|written| written.module_runs = runs);
    }

    /// The document has no more scripts that the parser waits for: nothing can be written into it, and its text is let go.
    pub fn end_parser(&self) {
        self.with_written(|written| written.writing.end());
    }

    /// The bytes of the page's text that are kept for its scripts.
    pub fn page_text_kept(&self) -> usize {
        self.with_written(|written| written.writing.kept()).unwrap_or(0)
    }
}
