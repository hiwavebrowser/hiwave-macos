//! Text a script writes into the document while it is being parsed (`document.write`, HTML §8.4.3).
//!
//! A page is parsed as a whole before its scripts run, so the parser is not where the running script is. The first write
//! takes it there: the page's text is read once more as far as that script (`Page`), which gives the parser's state, and the
//! state is carried over to the live tree (`live::Live`). What is written goes in front of what the parse put behind the
//! script. When the parser is then in the state it was in, the rest of the page is as it was. When it is not (an element
//! left open, a comment), the rest is read again over the nodes that are there: see `docs/design/DOCUMENT_WRITE.md`.

mod live;

use super::*;
use live::{Live, Read};
use rustkit_html::{Parser, TreeSink, Unread};

/// What `document.write` did to a tree, for those who watch it.
#[derive(Debug, Clone, PartialEq)]
pub enum Written {
    /// `node` went into `parent`, between `previous` and `next`.
    Node { parent: usize, node: usize, previous: Option<usize>, next: Option<usize> },
    /// Text `node` had `old` before.
    Text { node: usize, old: String },
    /// An attribute was added to `node` (a second `<html>` or `<body>`).
    Attribute { node: usize, name: String },
}

/// Finds a template's contents, or makes them.
pub type Contents = Rc<dyn Fn(&Rc<Node>) -> Rc<Node>>;

/// How many writes can be inside each other: a script that is written may write. Chrome's `kMaxWriteRecursionDepth`.
const MAX_DEPTH: usize = 21;

/// The parser of a document that is still being parsed, as its scripts see it.
pub struct Writing {
    doc: Rc<Document>,
    contents: Contents,
    /// The page's text and how far it was read again; gone once the rest is read by `live`.
    page: Option<Page>,
    /// The page's script that runs, or ran last.
    script: Option<NodeId>,
    live: Option<Parser<Live>>,
    /// What waits behind each script that runs, the outermost first.
    waiting: Vec<Unread>,
    /// A script the parser stands before: it has to run before the parser goes on.
    blocked: Option<NodeId>,
    too_deep: bool,
    /// Nodes were put back to where they were before the rest of the page was read: it has to be read again.
    put_back: bool,
    /// The rest of the page is read by `live`: which script is next is found out on the way.
    reads_rest: bool,
    ended: bool,
}

/// What the parser came to (`Writing::go_on`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stop {
    /// A script element whose end tag was read.
    Script(NodeId),
    /// Nothing is left to read of what was written.
    Used,
}

struct Page {
    text: String,
    parser: Option<Parser<Read>>,
}

impl Page {
    /// Read on as far as the end tag of `script`. `false`: there is no such script in the text.
    fn read_to(&mut self, script: NodeId, scripting: bool) -> bool {
        if self.parser.is_none() && self.text.contains('\r') {
            self.text = self.text.replace("\r\n", "\n").replace('\r', "\n");
        }
        let parser = self.parser.get_or_insert_with(|| Parser::new(Read::new(), scripting));
        while parser.sink().stopped_at != Some(script) {
            let Some(node) = parser.run(Some(&self.text)) else { return false };
            parser.sink_mut().stopped_at = Some(node.id);
        }
        true
    }

    fn rest(&self) -> &str {
        let left = self.parser.as_ref().map_or(self.text.len(), |p| p.sink().left);
        &self.text[self.text.len() - left..]
    }
}

impl Writing {
    /// `text` is what `doc` was parsed from.
    pub fn new(doc: Rc<Document>, text: String, contents: Contents) -> Self {
        Self {
            doc,
            contents,
            page: Some(Page { text, parser: None }),
            script: None,
            live: None,
            waiting: Vec::new(),
            blocked: None,
            too_deep: false,
            put_back: false,
            reads_rest: false,
            ended: false,
        }
    }

    /// The parser's script `node` is about to run. Answers how many run now, for `leave`.
    pub fn enter(&mut self, node: NodeId) -> usize {
        if self.blocked == Some(node) {
            self.blocked = None;
        }
        if self.waiting.is_empty() && self.live.is_none() {
            self.script = Some(node);
        }
        let unread = self.live.as_mut().map(Parser::take_unread).unwrap_or_default();
        self.waiting.push(unread);
        self.count_held();
        self.waiting.len()
    }

    /// The script `enter` answered `level` for has run, and all it wrote that ran inside it: also when it was stopped.
    pub fn leave(&mut self, level: usize) {
        while self.waiting.len() >= level.max(1) {
            let Some(unread) = self.waiting.pop() else { break };
            if let Some(live) = &mut self.live {
                live.put_back(unread);
            }
        }
        self.count_held();
    }

    fn count_held(&mut self) {
        if let Some(live) = &mut self.live {
            live.sink_mut().held = self.waiting.iter().map(Unread::bytes).sum();
        }
    }

    /// Whether a script runs that the parser stopped for: only then there is a place to write to.
    pub fn has_place(&self) -> bool {
        !self.waiting.is_empty() && !self.ended
    }

    /// Put `text` where the parser is. Nothing is read yet (`go_on`). `false`: it was not taken, being too deep in other
    /// writes, or there is no place for it.
    pub fn write(&mut self, text: &str) -> bool {
        self.too_deep = self.waiting.len() > MAX_DEPTH || (self.too_deep && self.waiting.len() > 1);
        if self.too_deep || !self.has_place() || self.live.is_none() && !self.start() {
            return false;
        }
        if let Some(live) = &mut self.live {
            live.feed(text);
        }
        true
    }

    /// Carry the parser's state at the running script over to the live tree.
    fn start(&mut self) -> bool {
        let (Some(page), Some(script)) = (&mut self.page, self.script) else { return false };
        if !page.read_to(script, self.doc.scripting()) {
            return false;
        }
        let Some(read) = &page.parser else { return false };
        let from = read.sink().next_id();
        let mut live = Live::new(self.doc.clone(), self.contents.clone(), from);
        // `</b>` of a `<b><p>` moves the paragraph and all it holds, a script too. Where that end tag comes after the
        // script, it has not been read yet.
        let open = read.open();
        self.put_back = false;
        if open.iter().any(|e| e.last_child().is_some_and(|child| !live.is_in(child.id, e.id))) {
            let Ok(whole) = Document::parse_html_scripted(&page.text, self.doc.scripting()) else { return false };
            for element in &open {
                for child in element.children() {
                    let last = whole.get_node(child.id).and_then(|n| n.parent()).map(|p| p.id);
                    if last.is_some_and(|last| last != element.id && live.is_in(child.id, last)) {
                        live.put_back(element.id, child.id);
                        self.put_back = true;
                    }
                }
            }
        }
        self.live = Some(read.with_sink(live, |node| node.id.raw()));
        true
    }

    /// Read what there is to read, up to the next script.
    pub fn go_on(&mut self) -> Stop {
        if self.blocked.is_some() || self.ended {
            return Stop::Used;
        }
        let Some(live) = &mut self.live else { return Stop::Used };
        match live.run(None) {
            Some(script) => Stop::Script(NodeId::new(script)),
            None => Stop::Used,
        }
    }

    /// Whether the script of the last stop is in the document for the parser. One in a template, or in an open element that a
    /// script took out, is not, and does not run.
    pub fn place_is_connected(&mut self) -> bool {
        let Some(live) = &mut self.live else { return true };
        let parent = live.current();
        live.sink_mut().is_connected(parent)
    }

    /// The parser waits for `script`, which was the last stop.
    pub fn block(&mut self, script: NodeId) {
        self.blocked = Some(script);
    }

    /// The script the parser waits for.
    pub fn blocked(&self) -> Option<NodeId> {
        self.blocked
    }

    /// Whether something was written that is not read, or that changed how the page goes on: `read_rest` has to be asked.
    pub fn is_open(&self) -> bool {
        self.live.is_some() && !self.ended
    }

    /// What was written and waits behind a script.
    pub fn unread(&self) -> &str {
        self.live.as_ref().map_or("", Parser::unread)
    }

    /// The same without the page's own text.
    pub fn unread_written(&self) -> &str {
        if self.reads_rest { "" } else { self.unread() }
    }

    /// All that the last script of the page wrote has been read and has run: go on with the page. Its nodes are right as
    /// they are if the parser is in the state it was in behind that script (`false`). If not they are read again, and
    /// `go_on` comes to the next script (`true`).
    pub fn read_rest(&mut self) -> bool {
        if self.reads_rest || !self.waiting.is_empty() || self.blocked.is_some() {
            return self.reads_rest && !self.ended;
        }
        let (Some(live), Some(page)) = (&mut self.live, &mut self.page) else { return false };
        let frameset = contains_ignore_case(page.rest(), "<frameset");
        let Some(read) = page.parser.as_ref() else { return false };
        if !self.put_back && live.same_state(read, |a, b| *a == b.id.raw(), frameset) {
            let parent = live.current();
            live.sink_mut().join_texts(parent);
            self.live = None;
            return false;
        }
        live.feed(page.rest());
        live.end();
        let Some(mut page) = self.page.take() else { return false };
        if let Some(mut read) = page.parser.take() {
            read.sink_mut().keep_places();
            while read.run(Some(&page.text)).is_some() {}
            live.sink_mut().take_over(read.into_sink());
        }
        self.reads_rest = true;
        true
    }

    /// Whether the rest of the page is read again: `go_on` finds the page's scripts.
    pub fn reads_rest(&self) -> bool {
        self.reads_rest && !self.ended
    }

    /// The parser stopped in the rest of the page: what it did not come across up to here is not in the page any more.
    /// `end`: it has read all.
    pub fn settle(&mut self, end: bool) {
        if !self.reads_rest || self.ended {
            return;
        }
        if let Some(live) = &mut self.live {
            live.sink_mut().drop_passed(end);
        }
        self.ended |= end;
    }

    /// Whether `node` is of the page's own text, and not of what was written.
    pub fn of_page(&self, node: NodeId) -> bool {
        node.raw() < self.doc.parsed_until.get()
    }

    /// Whether `node` is of the page's own text behind the script that writes: for the parser it is not there yet.
    pub fn is_ahead(&self, node: NodeId) -> bool {
        self.of_page(node) && self.script.is_some_and(|script| node.raw() > script.raw())
    }

    /// Whether `node`, of the page's own text, is no longer made by it: an earlier script opened a comment, for one.
    pub fn is_swallowed(&self, node: NodeId) -> bool {
        self.live.as_ref().is_some_and(|live| live.sink().dropped.contains(&node.raw()))
    }

    /// `node` of the page as its text has it, while the rest of it is read again: a script may have freed it.
    pub fn as_parsed(&self, node: NodeId) -> Option<Rc<Node>> {
        self.live.as_ref()?.sink().as_parsed(node)
    }

    /// Note what is done to the tree, for `take_changes`.
    pub fn watch(&mut self, on: bool) {
        if let Some(live) = &mut self.live {
            live.sink_mut().watched = on;
        }
    }

    /// What was done since the last call: every change if the tree is watched, and the topmost nodes that are new.
    pub fn take_changes(&mut self) -> (Vec<Written>, Vec<usize>) {
        match &mut self.live {
            Some(live) => (std::mem::take(&mut live.sink_mut().changes), live.sink_mut().take_arrived()),
            None => Default::default(),
        }
    }

    /// The document has no more parser scripts: nothing can be written any more, and the text is let go.
    pub fn end(&mut self) {
        self.page = None;
        self.ended = true;
        self.waiting.clear();
        self.blocked = None;
        if !self.reads_rest {
            self.live = None;
        }
    }

    /// The bytes of the page's text that are kept.
    pub fn kept(&self) -> usize {
        self.page.as_ref().map_or(0, |page| page.text.len())
    }
}

fn contains_ignore_case(text: &str, what: &str) -> bool {
    text.as_bytes().windows(what.len()).any(|w| w.eq_ignore_ascii_case(what.as_bytes()))
}

#[cfg(test)]
mod tests;
