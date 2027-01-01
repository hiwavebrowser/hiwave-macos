//! A parse that stops at the end tag of each script and goes on when it is told to, with text put in where it stopped
//! (`document.write`, HTML §8.4.3). Its state can be carried over to another tree.

use super::*;

/// A document's parser.
pub struct Parser<S: TreeSink> {
    builder: TreeBuilder<S>,
    tokenizer: Tokenizer,
}

/// Input the tokenizer has not read, taken off while a script that stands before it runs.
#[derive(Default)]
pub struct Unread {
    text: String,
    after_cr: bool,
    /// Nothing comes behind it (`Parser::end`).
    ended: bool,
}

impl Unread {
    pub fn bytes(&self) -> usize {
        self.text.len()
    }
}

impl<S: TreeSink> Parser<S> {
    /// A parser of the text given to each `run`.
    pub fn new(sink: S, scripting: bool) -> Self {
        Self { builder: TreeBuilder::new(sink, scripting), tokenizer: Tokenizer::new("") }
    }

    pub fn sink(&self) -> &S {
        &self.builder.sink
    }

    pub fn sink_mut(&mut self) -> &mut S {
        &mut self.builder.sink
    }

    pub fn into_sink(self) -> S {
        self.builder.sink
    }

    /// The state of this parser over the tree of `sink`, with no input yet: `node` names each node there.
    pub fn with_sink<T: TreeSink>(&self, sink: T, node: impl Fn(&S::NodeId) -> T::NodeId) -> Parser<T> {
        let from = &self.builder;
        let mut tokenizer = Tokenizer::streaming();
        tokenizer.set_state(self.tokenizer.state());
        tokenizer.set_last_start_tag(self.tokenizer.last_start_tag());
        Parser {
            tokenizer,
            builder: TreeBuilder {
                sink,
                mode: from.mode,
                original_mode: from.original_mode,
                open: from.open.map(&node),
                deepest: from.deepest,
                sunk: from.sunk,
                active: from.active.clone(),
                copies: from.copies,
                hasher: from.hasher.clone(),
                template_modes: from.template_modes.clone(),
                foster_parenting: from.foster_parenting,
                frameset_ok: from.frameset_ok,
                text: String::new(),
                text_place: None,
                ignore_lf: from.ignore_lf,
                table_text: from.table_text.clone(),
                quirks_mode: from.quirks_mode,
                srcdoc: from.srcdoc,
                fragment: None,
                head: from.head.as_ref().map(&node),
                form: from.form,
                scripting: from.scripting,
                next_state: from.next_state,
                closed_script: None,
            },
        }
    }

    /// Whether both parsers make the same nodes of the same text, `same` telling which nodes are one. `frameset`: the
    /// text has a frameset, which only a page with no content yet takes.
    pub fn same_state<T: TreeSink>(&self, other: &Parser<T>, same: impl Fn(&S::NodeId, &T::NodeId) -> bool, frameset: bool) -> bool {
        let (a, b) = (&self.builder, &other.builder);
        let holds_text = matches!(a.mode, Mode::Text | Mode::InTableText);
        let same_option = |a: Option<&S::NodeId>, b: Option<&T::NodeId>| match (a, b) {
            (Some(a), Some(b)) => same(a, b),
            (None, None) => true,
            _ => false,
        };
        let open = |a: Option<&Open<S::NodeId>>, b: Option<&Open<T::NodeId>>| same_option(a.map(|e| &e.node), b.map(|e| &e.node));
        self.tokenizer.is_between_tokens()
            && other.tokenizer.is_between_tokens()
            && self.tokenizer.state() == other.tokenizer.state()
            && a.mode == b.mode
            && (!holds_text || a.original_mode == b.original_mode && a.table_text == b.table_text)
            && a.template_modes == b.template_modes
            && a.foster_parenting == b.foster_parenting
            && a.ignore_lf == b.ignore_lf
            && (!frameset || a.frameset_ok == b.frameset_ok)
            && same_option(a.head.as_ref(), b.head.as_ref())
            && open(a.form_element(), b.form_element())
            && a.open.len() == b.open.len()
            && a.open.iter().zip(b.open.iter()).all(|(a, b)| open(Some(a), Some(b)) && a.name == b.name)
            && a.active.len() == b.active.len()
            && a.active.iter().zip(&b.active).all(|(x, y)| match (x, y) {
                (Formatting::Marker, Formatting::Marker) => true,
                (Formatting::Element(x), Formatting::Element(y)) => {
                    let element = |at: Option<usize>| at.and_then(|at| a.open.get(at));
                    let other = |at: Option<usize>| at.and_then(|at| b.open.get(at));
                    x.name == y.name && x.attrs == y.attrs && open(element(a.open.find(x.element)), other(b.open.find(y.element)))
                }
                _ => false,
            })
    }

    /// The innermost open element.
    pub fn current(&self) -> Option<S::NodeId> {
        self.builder.open.last().map(|e| e.node.clone())
    }

    /// The open elements, the outermost first.
    pub fn open(&self) -> Vec<S::NodeId> {
        self.builder.open.iter().map(|e| e.node.clone()).collect()
    }

    /// Put `text` behind the input there is.
    pub fn feed(&mut self, text: &str) {
        self.tokenizer.feed(text);
    }

    /// No more input will come: the next `run` reads to the end of the document.
    pub fn end(&mut self) {
        self.tokenizer.end();
    }

    /// Input that has not been read, which the text a script writes now goes in front of.
    pub fn take_unread(&mut self) -> Unread {
        let (text, after_cr, ended) = self.tokenizer.take_unread();
        Unread { text, after_cr, ended }
    }

    /// The end of `take_unread`.
    pub fn put_back(&mut self, unread: Unread) {
        self.tokenizer.put_back(&unread.text, unread.after_cr);
        if unread.ended {
            self.tokenizer.end();
        }
    }

    /// The input that has not been read, without what was taken away.
    pub fn unread(&self) -> &str {
        self.tokenizer.unread(None)
    }

    /// Read `text` on from where the last call stopped, or the input fed when there is none. Answers the script whose
    /// end tag was just read, or `None` when the input is used up. The tree has all the text read so far.
    pub fn run(&mut self, text: Option<&str>) -> Option<S::NodeId> {
        while let Some(token) = self.tokenizer.next_from(self.builder.takes_cdata(), text) {
            let done = token == Token::Eof;
            self.builder.sink.at(self.tokenizer.unread(text).len());
            self.builder.accept(token);
            if let Some(state) = self.builder.next_state.take() {
                self.tokenizer.set_state(state);
            }
            if done || self.builder.closed_script.is_some() {
                break;
            }
        }
        self.builder.flush_text();
        self.builder.closed_script.take()
    }
}

impl<S: TreeSink> TreeBuilder<S> {
    fn form_element(&self) -> Option<&Open<S::NodeId>> {
        self.form.and_then(|form| self.open.find(form)).and_then(|at| self.open.get(at))
    }

    /// `element`, taken off the stack by its end tag (or self-closed): a script stops the parser. Its text goes in now
    /// also when nothing stops, so that nodes are made in the same order each time a text is read.
    pub(super) fn note_script(&mut self, element: Option<Open<S::NodeId>>) {
        if let Some(element) = element.filter(|e| e.name == "script") {
            self.flush_text();
            self.closed_script = Some(element.node);
        }
    }
}
