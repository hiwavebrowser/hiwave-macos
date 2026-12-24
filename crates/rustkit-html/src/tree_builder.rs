//! HTML tree construction (HTML §13.2.6).
//!
//! `TreeBuilder` owns the stack of open elements and the insertion modes;
//! the sink only makes nodes and puts them where it is told. Section numbers
//! in comments are the standard's.

use crate::foreign::{self, Namespace};
use crate::open_elements::{class, Handle, Open, OpenElements};
use crate::tokenizer::{content_state, Comment, TagAttrs, TextState, Token, Tokenizer};
use crate::{ParseOptions, TreeSink};
use std::hash::{BuildHasher, RandomState};

/// Quirks mode for the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuirksMode {
    /// No quirks mode (standards mode)
    #[default]
    NoQuirks,
    /// Limited quirks mode (almost standards mode)
    LimitedQuirks,
    /// Full quirks mode
    Quirks,
}

/// The context element of a fragment parse (`innerHTML` and the like).
#[derive(Debug, Clone)]
pub struct FragmentContext {
    /// Its local name, in the case its namespace has.
    pub name: String,
    pub namespace: Namespace,
    /// It is a MathML `annotation-xml` whose `encoding` makes it an HTML
    /// integration point.
    pub html_annotation: bool,
    /// It is a form or in one: a `<form>` in the fragment is then ignored.
    pub in_form: bool,
    /// The quirks mode of its document.
    pub quirks: QuirksMode,
}

impl FragmentContext {
    /// An HTML context element.
    pub fn new(name: &str) -> Self {
        Self::in_namespace(&name.to_ascii_lowercase(), Namespace::Html)
    }

    pub fn in_namespace(name: &str, namespace: Namespace) -> Self {
        Self {
            name: name.to_string(),
            namespace,
            html_annotation: false,
            in_form: false,
            quirks: QuirksMode::NoQuirks,
        }
    }
}

/// Insertion mode (§13.2.4.1). There is no "in select": the select parser
/// Chrome 148 has reads a select's content "in body".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InTableText,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
}

/// The `class` of an element. `search` is not special in Chrome 148.
fn classify(name: &str, namespace: Namespace, html_annotation: bool) -> u16 {
    use class::*;
    const FOREIGN: u16 = SPECIAL | SCOPE | ITEM_END;
    match namespace {
        Namespace::Html => HTML | match name {
            "caption" | "html" | "td" | "th" | "template" => SPECIAL | SCOPE | ITEM_END | MODE,
            "applet" | "marquee" | "object" | "select" => SPECIAL | SCOPE | ITEM_END,
            "table" => SPECIAL | SCOPE | ITEM_END | MODE | TABLE,
            "tbody" | "tfoot" | "thead" | "tr" => SPECIAL | ITEM_END | MODE | TABLE,
            "body" | "colgroup" | "frameset" | "head" => SPECIAL | ITEM_END | MODE,
            "p" => SPECIAL | IMPLIED_END,
            "dd" | "dt" | "li" => SPECIAL | ITEM_END | IMPLIED_END,
            "address" | "div" => SPECIAL,
            "optgroup" | "option" | "rb" | "rp" | "rt" | "rtc" => IMPLIED_END,
            "area" | "article" | "aside" | "base" | "basefont" | "bgsound" | "blockquote" | "br" | "button" | "center"
            | "col" | "details" | "dir" | "dl" | "embed" | "fieldset" | "figcaption" | "figure" | "footer" | "form"
            | "frame" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hgroup" | "hr" | "iframe" | "img"
            | "input" | "keygen" | "link" | "listing" | "main" | "menu" | "meta" | "nav" | "noembed" | "noframes"
            | "noscript" | "ol" | "param" | "plaintext" | "pre" | "script" | "section" | "source" | "style"
            | "summary" | "textarea" | "title" | "track" | "ul" | "wbr" | "xmp" => SPECIAL | ITEM_END,
            _ => 0,
        },
        Namespace::Svg if foreign::is_svg_html_integration_point(name) => FOREIGN | HTML_POINT,
        Namespace::MathMl if foreign::is_math_text_integration_point(name) => FOREIGN | MATH_TEXT_POINT,
        Namespace::MathMl if name == "annotation-xml" => FOREIGN | if html_annotation { HTML_POINT } else { 0 },
        _ => 0,
    }
}

/// An entry of the list of active formatting elements (§13.2.4.3).
enum Formatting {
    Marker,
    Element(Listed),
}

struct Listed {
    /// Its element, which may be closed.
    element: Handle,
    name: String,
    attrs: Vec<(String, String)>,
    /// Equal for equal names and attributes in any order.
    hash: u64,
    /// What a copy of it counts in `TreeBuilder::copies`.
    weight: usize,
}

/// Where a node goes.
#[derive(Clone)]
enum Place<N> {
    LastChildOf(N),
    Before(N),
}

struct Tag {
    name: String,
    attrs: TagAttrs,
    self_closing: bool,
}

/// Which elements bound a scope besides the default ones.
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Default,
    ListItem,
    Button,
    Table,
}

/// How many open elements the tree nests (Chrome's
/// `kMaximumHTMLParserDOMTreeDepth`). A fragment's root counts.
const MAX_OPEN: usize = 512;

/// How deep an element or comment gets: where the one opened with `MAX_OPEN`
/// open goes. An end tag can take an element off the
/// stack and leave its content where it is, so without this the tree could be
/// deeper than the stack nests. Chrome lets it.
const MAX_DEPTH: usize = MAX_OPEN + 1;

/// How many elements after the last marker the formatting list keeps: as many
/// as the tree nests. Chrome keeps them all.
const MAX_LISTED: usize = MAX_OPEN;

/// What a parse may spend on copies of formatting elements, and what each
/// token adds. A copy costs one, and more with long attributes. Chrome has no
/// such bound: `<b>`s left open in one block are copied into every later one.
const COPIES: usize = 1 << 16;
const COPIES_A_TOKEN: usize = 16;

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Count `n` steps through the open elements or the formatting list, in tests.
#[inline(always)]
fn step(n: usize) {
    #[cfg(test)]
    crate::work_tests::STEPS.with(|steps| steps.set(steps.get() + n as u64));
    #[cfg(not(test))]
    let _ = n;
}

fn sorted(attrs: &[(String, String)]) -> Vec<&(String, String)> {
    let mut sorted: Vec<_> = attrs.iter().collect();
    sorted.sort_unstable();
    sorted
}

fn is_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' ')
}

/// Split `text` after the whitespace it starts with.
fn split_space(text: &str) -> (&str, &str) {
    text.split_at(text.find(|c| !is_space(c)).unwrap_or(text.len()))
}

/// The document mode a doctype sets (§13.2.6.4.1).
fn doctype_mode(name: Option<&str>, public_id: Option<&str>, system_id: Option<&str>, force_quirks: bool) -> QuirksMode {
    const QUIRKS_PREFIXES: &[&str] = &[
        "+//silmaril//dtd html pro v0r11 19970101//",
        "-//as//dtd html 3.0 aswedit + extensions//",
        "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
        "-//ietf//dtd html 2.0 level 1//",
        "-//ietf//dtd html 2.0 level 2//",
        "-//ietf//dtd html 2.0 strict level 1//",
        "-//ietf//dtd html 2.0 strict level 2//",
        "-//ietf//dtd html 2.0 strict//",
        "-//ietf//dtd html 2.0//",
        "-//ietf//dtd html 2.1e//",
        "-//ietf//dtd html 3.0//",
        "-//ietf//dtd html 3.2 final//",
        "-//ietf//dtd html 3.2//",
        "-//ietf//dtd html 3//",
        "-//ietf//dtd html level 0//",
        "-//ietf//dtd html level 1//",
        "-//ietf//dtd html level 2//",
        "-//ietf//dtd html level 3//",
        "-//ietf//dtd html strict level 0//",
        "-//ietf//dtd html strict level 1//",
        "-//ietf//dtd html strict level 2//",
        "-//ietf//dtd html strict level 3//",
        "-//ietf//dtd html strict//",
        "-//ietf//dtd html//",
        "-//metrius//dtd metrius presentational//",
        "-//microsoft//dtd internet explorer 2.0 html strict//",
        "-//microsoft//dtd internet explorer 2.0 html//",
        "-//microsoft//dtd internet explorer 2.0 tables//",
        "-//microsoft//dtd internet explorer 3.0 html strict//",
        "-//microsoft//dtd internet explorer 3.0 html//",
        "-//microsoft//dtd internet explorer 3.0 tables//",
        "-//netscape comm. corp.//dtd html//",
        "-//netscape comm. corp.//dtd strict html//",
        "-//o'reilly and associates//dtd html 2.0//",
        "-//o'reilly and associates//dtd html extended 1.0//",
        "-//o'reilly and associates//dtd html extended relaxed 1.0//",
        "-//sq//dtd html 2.0 hotmetal + extensions//",
        "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
        "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
        "-//spyglass//dtd html 2.0 extended//",
        "-//sun microsystems corp.//dtd hotjava html//",
        "-//sun microsystems corp.//dtd hotjava strict html//",
        "-//w3c//dtd html 3 1995-03-24//",
        "-//w3c//dtd html 3.2 draft//",
        "-//w3c//dtd html 3.2 final//",
        "-//w3c//dtd html 3.2//",
        "-//w3c//dtd html 3.2s draft//",
        "-//w3c//dtd html 4.0 frameset//",
        "-//w3c//dtd html 4.0 transitional//",
        "-//w3c//dtd html experimental 19960712//",
        "-//w3c//dtd html experimental 970421//",
        "-//w3c//dtd w3 html//",
        "-//w3o//dtd w3 html 3.0//",
        "-//webtechs//dtd mozilla html 2.0//",
        "-//webtechs//dtd mozilla html//",
    ];
    const FRAMESET_OR_TRANSITIONAL_401: [&str; 2] = ["-//w3c//dtd html 4.01 frameset//", "-//w3c//dtd html 4.01 transitional//"];
    const LIMITED_PREFIXES: [&str; 2] = ["-//w3c//dtd xhtml 1.0 frameset//", "-//w3c//dtd xhtml 1.0 transitional//"];
    let public = public_id.map(str::to_ascii_lowercase);
    let public = public.as_deref().unwrap_or("");
    let system = system_id.unwrap_or("");
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| public.starts_with(p));
    if force_quirks
        || name != Some("html")
        || matches!(public, "-//w3o//dtd w3 html strict 3.0//en//" | "-/w3c/dtd html 4.0 transitional/en" | "html")
        || system.eq_ignore_ascii_case("http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd")
        || starts(QUIRKS_PREFIXES)
        || (system_id.is_none() && starts(&FRAMESET_OR_TRANSITIONAL_401))
    {
        QuirksMode::Quirks
    } else if starts(&LIMITED_PREFIXES) || starts(&FRAMESET_OR_TRANSITIONAL_401) {
        QuirksMode::LimitedQuirks
    } else {
        QuirksMode::NoQuirks
    }
}

/// HTML tree builder.
pub struct TreeBuilder<S: TreeSink> {
    sink: S,
    mode: Mode,
    /// The mode "text" and "in table text" go back to.
    original_mode: Mode,
    open: OpenElements<S::NodeId>,
    /// The deepest an element was put, and how much deeper than it was put a
    /// node can be since.
    deepest: usize,
    sunk: usize,
    active: Vec<Formatting>,
    /// What is left to spend on copies of formatting elements.
    copies: usize,
    hasher: RandomState,
    template_modes: Vec<Mode>,
    foster_parenting: bool,
    frameset_ok: bool,
    /// Text not given to the sink yet, and where it goes. Every other change
    /// to the tree writes it out first.
    text: String,
    text_place: Option<Place<S::NodeId>>,
    /// The next token's first character is dropped if it is a newline (after
    /// `<pre>`, `<listing>` and `<textarea>`).
    ignore_lf: bool,
    /// The characters of "in table text".
    table_text: String,
    quirks_mode: QuirksMode,
    fragment: Option<FragmentContext>,
    head: Option<S::NodeId>,
    form: Option<Handle>,
    scripting: bool,
    declarative_shadow_roots: bool,
    /// The state the start tag just processed puts the tokenizer in.
    next_state: Option<TextState>,
}

impl<S: TreeSink> TreeBuilder<S> {
    /// A tree builder for a whole document.
    pub fn new(sink: S, options: ParseOptions) -> Self {
        Self {
            sink,
            mode: Mode::Initial,
            original_mode: Mode::InBody,
            open: OpenElements::new(),
            deepest: 0,
            sunk: 0,
            active: Vec::new(),
            copies: COPIES,
            hasher: RandomState::new(),
            template_modes: Vec::new(),
            foster_parenting: false,
            frameset_ok: true,
            text: String::new(),
            text_place: None,
            ignore_lf: false,
            table_text: String::new(),
            quirks_mode: QuirksMode::NoQuirks,
            fragment: None,
            head: None,
            form: None,
            scripting: options.scripting,
            declarative_shadow_roots: options.declarative_shadow_roots,
            next_state: None,
        }
    }

    /// A tree builder for a fragment (§13.4). The sink's document stands for
    /// the root `html` element: the fragment's nodes are its children.
    pub fn new_fragment(sink: S, context: FragmentContext, options: ParseOptions) -> Self {
        let mut builder = Self::new(sink, options);
        builder.quirks_mode = context.quirks;
        let root = builder.sink.document();
        builder.open.push(root, "html".to_string(), Namespace::Html, classify("html", Namespace::Html, false), 0);
        if context.namespace == Namespace::Html {
            builder.next_state = Some(content_state(&context.name, options.scripting));
            if context.name == "template" {
                builder.template_modes.push(Mode::InTemplate);
            }
        }
        builder.fragment = Some(context);
        builder.reset_insertion_mode();
        builder
    }

    /// Parse `html` to its end.
    pub fn parse(mut self, html: &str) -> S {
        let mut tokenizer = Tokenizer::new(html);
        // No start tag was seen, so no end tag closes a raw text context.
        if let Some(state) = self.next_state.take() {
            tokenizer.set_state(state);
        }
        while let Some(token) = tokenizer.next_token(self.takes_cdata()) {
            let done = token == Token::Eof;
            self.accept(token);
            if let Some(state) = self.next_state.take() {
                tokenizer.set_state(state);
            }
            if done {
                break;
            }
        }
        self.flush_text();
        self.sink
    }

    /// One token from the tokenizer.
    fn accept(&mut self, mut token: Token) {
        self.copies = self.copies.saturating_add(COPIES_A_TOKEN);
        if std::mem::take(&mut self.ignore_lf) {
            if let Token::Characters(text) = &mut token {
                if text.starts_with('\n') {
                    text.remove(0);
                    if text.is_empty() {
                        return;
                    }
                }
            }
        }
        self.process(token);
    }

    fn make_comment(&mut self, comment: Comment) -> S::NodeId {
        match comment.target {
            Some(target) => self.sink.create_processing_instruction(target, comment.data),
            None => self.sink.create_comment(comment.data),
        }
    }

    // ---- The tree construction dispatcher (§13.2.6) ----

    fn process(&mut self, token: Token) {
        if self.foreign_rules_apply(&token) {
            self.in_foreign_content(token);
        } else {
            self.process_in(self.mode, token);
        }
    }

    fn process_in(&mut self, mode: Mode, token: Token) {
        match mode {
            Mode::Initial => self.initial(token),
            Mode::BeforeHtml => self.before_html(token),
            Mode::BeforeHead => self.before_head(token),
            Mode::InHead => self.in_head(token),
            Mode::InHeadNoscript => self.in_head_noscript(token),
            Mode::AfterHead => self.after_head(token),
            Mode::InBody => self.in_body(token),
            Mode::Text => self.in_text(token),
            Mode::InTable => self.in_table(token),
            Mode::InTableText => self.in_table_text(token),
            Mode::InCaption => self.in_caption(token),
            Mode::InColumnGroup => self.in_column_group(token),
            Mode::InTableBody => self.in_table_body(token),
            Mode::InRow => self.in_row(token),
            Mode::InCell => self.in_cell(token),
            Mode::InTemplate => self.in_template(token),
            Mode::AfterBody => self.after_body(token),
            Mode::InFrameset => self.in_frameset(token),
            Mode::AfterFrameset => self.after_frameset(token),
            Mode::AfterAfterBody => self.after_after_body(token),
            Mode::AfterAfterFrameset => self.after_after_frameset(token),
        }
    }

    /// Switch to `mode` and process the token again.
    fn again_in(&mut self, mode: Mode, token: Token) {
        self.mode = mode;
        self.process(token);
    }

    /// The adjusted current node (§13.2.4.2): the fragment's context element
    /// while only the root is open. Its namespace, name and class.
    fn adjusted_current(&self) -> Option<(Namespace, &str, u16)> {
        if let (Some(context), true) = (&self.fragment, self.open.len() == 1) {
            let class = classify(&context.name, context.namespace, context.html_annotation);
            return Some((context.namespace, &context.name, class));
        }
        self.open.last().map(|e| (e.namespace, e.name.as_str(), e.class))
    }

    /// Not at an integration point: Chrome 148 reads `<![CDATA[` as a comment
    /// there.
    fn takes_cdata(&self) -> bool {
        self.adjusted_current().is_some_and(|(namespace, _, class)| {
            namespace != Namespace::Html && class & (class::HTML_POINT | class::MATH_TEXT_POINT) == 0
        })
    }

    fn foreign_rules_apply(&self, token: &Token) -> bool {
        let Some((namespace, name, class)) = self.adjusted_current() else { return false };
        if namespace == Namespace::Html {
            return false;
        }
        match token {
            Token::Eof => false,
            Token::Characters(_) => class & (class::HTML_POINT | class::MATH_TEXT_POINT) == 0,
            Token::StartTag { name: tag, .. } => {
                !(class & class::HTML_POINT != 0
                    || (class & class::MATH_TEXT_POINT != 0 && !matches!(tag.as_str(), "mglyph" | "malignmark"))
                    || (namespace == Namespace::MathMl && name == "annotation-xml" && tag == "svg"))
            }
            _ => true,
        }
    }

    // ---- The stack of open elements ----

    fn current(&self) -> Option<&Open<S::NodeId>> {
        self.open.last()
    }

    fn current_is(&self, name: &str) -> bool {
        self.current().is_some_and(|e| e.is(name))
    }

    fn current_is_any(&self, names: &[&str]) -> bool {
        self.current().is_some_and(|e| e.is_any(names))
    }

    /// Is the open element at `target` in this scope (§13.2.4.2).
    fn scoped(&self, scope: Scope, target: Option<usize>) -> bool {
        let end = match scope {
            Scope::Table => self.open.top_of(&["table", "template"]),
            Scope::Default => self.open.top_in(class::SCOPE),
            Scope::ListItem => self.open.top_in(class::SCOPE).max(self.open.top_of(&["ol", "ul"])),
            Scope::Button => self.open.top_in(class::SCOPE).max(self.open.top_named("button")),
        };
        step(1);
        target.is_some() && target >= end
    }

    fn in_scope(&self, name: &str) -> bool {
        self.scoped(Scope::Default, self.open.top_named(name))
    }

    fn in_table_scope(&self, name: &str) -> bool {
        self.scoped(Scope::Table, self.open.top_named(name))
    }

    fn p_in_button_scope(&self) -> bool {
        let p = self.open.top_named("p");
        p.is_some() && self.scoped(Scope::Button, p)
    }

    fn has_open_template(&self) -> bool {
        self.open.top_named("template").is_some()
    }

    fn pop(&mut self) -> Option<Open<S::NodeId>> {
        self.close(self.open.top()?)
    }

    fn close(&mut self, at: usize) -> Option<Open<S::NodeId>> {
        step(1);
        self.open.close(at)
    }

    /// Pop everything from `at` on.
    fn close_from(&mut self, at: usize) {
        while self.open.top() >= Some(at) {
            self.pop();
        }
    }

    /// Pop up to and including the nearest HTML element named `name`.
    fn pop_through(&mut self, name: &str) {
        self.pop_through_any(&[name]);
    }

    fn pop_through_any(&mut self, names: &[&str]) {
        while let Some(entry) = self.pop() {
            if entry.is_any(names) {
                break;
            }
        }
    }

    /// Pop until the current node is one of `names`.
    fn clear_back_to(&mut self, names: &[&str]) {
        while self.current().is_some_and(|e| !e.is_any(names)) {
            self.pop();
        }
    }

    fn clear_back_to_table(&mut self) {
        self.clear_back_to(&["table", "template", "html"]);
    }

    fn clear_back_to_table_body(&mut self) {
        self.clear_back_to(&["tbody", "tfoot", "thead", "template", "html"]);
    }

    fn clear_back_to_row(&mut self) {
        self.clear_back_to(&["tr", "template", "html"]);
    }

    fn generate_implied_end_tags(&mut self, except: &str) {
        while self.current().is_some_and(|e| e.has(class::IMPLIED_END) && e.name != except) {
            self.pop();
        }
    }

    fn close_p(&mut self) {
        self.generate_implied_end_tags("p");
        self.pop_through("p");
    }

    fn close_p_in_button_scope(&mut self) {
        if self.p_in_button_scope() {
            self.close_p();
        }
    }

    fn close_cell(&mut self) {
        self.generate_implied_end_tags("");
        self.pop_through_any(&["td", "th"]);
        self.clear_active_to_marker();
        self.mode = Mode::InRow;
    }

    /// "Reset the insertion mode appropriately" (§13.2.4.1).
    fn reset_insertion_mode(&mut self) {
        self.mode = self.appropriate_mode();
    }

    fn appropriate_mode(&self) -> Mode {
        let Some(at) = self.open.top_in(class::MODE) else { return Mode::InBody };
        // Nothing but the root is left: the fragment's context stands for it.
        let last = at == 0;
        let name = match (&self.fragment, self.open.get(at)) {
            (Some(context), _) if last && context.namespace != Namespace::Html => return Mode::InBody,
            (Some(context), _) if last => context.name.as_str(),
            (_, Some(entry)) => entry.name.as_str(),
            (_, None) => return Mode::InBody,
        };
        match name {
            "td" | "th" if !last => Mode::InCell,
            "tr" => Mode::InRow,
            "tbody" | "thead" | "tfoot" => Mode::InTableBody,
            "caption" => Mode::InCaption,
            "colgroup" => Mode::InColumnGroup,
            "table" => Mode::InTable,
            "template" => self.template_modes.last().copied().unwrap_or(Mode::InTemplate),
            "head" if !last => Mode::InHead,
            "frameset" => Mode::InFrameset,
            "html" if self.head.is_none() => Mode::BeforeHead,
            "html" => Mode::AfterHead,
            _ => Mode::InBody,
        }
    }

    // ---- Inserting nodes (§13.2.6.1) ----

    /// The appropriate place for inserting a node, with an override target
    /// given by its place on the stack, and how deep the node then is.
    fn place_in(&self, target: usize) -> Option<(Place<S::NodeId>, usize)> {
        step(1);
        let inside = |at: usize| self.open.get(at).map(|e| (Place::LastChildOf(e.node.clone()), e.depth + 1));
        if !(self.foster_parenting && self.open.get(target)?.has(class::TABLE)) {
            return inside(target);
        }
        let template = self.open.top_named("template");
        let table = self.open.top_named("table");
        match (template, table) {
            (Some(template), table) if Some(template) > table => inside(template),
            (_, Some(table)) => {
                let entry = self.open.get(table)?;
                if self.sink.parent(&entry.node).is_some() {
                    return Some((Place::Before(entry.node.clone()), entry.depth));
                }
                inside(self.open.below(table).unwrap_or(0))
            }
            _ => inside(0),
        }
    }

    fn place(&self) -> Option<(Place<S::NodeId>, usize)> {
        self.place_in(self.open.top()?)
    }

    /// Where a new element or comment goes: with more than `MAX_OPEN` elements
    /// open, beside the element it would have gone into. It is still opened,
    /// so the tree gets no deeper. Text, and what is foster-parented, is not
    /// moved.
    fn place_for_node(&self) -> Option<(Place<S::NodeId>, usize)> {
        let (place, depth) = self.place()?;
        if let Place::LastChildOf(parent) = &place {
            if self.open.len() > MAX_OPEN || depth + self.sunk > MAX_DEPTH {
                if let Some(above) = self.sink.parent(parent) {
                    return Some((Place::LastChildOf(above), depth - 1));
                }
            }
        }
        Some((place, depth))
    }

    fn put(&mut self, place: Place<S::NodeId>, node: S::NodeId) {
        self.flush_text();
        match place {
            Place::LastChildOf(parent) => self.sink.append(&parent, node),
            Place::Before(sibling) => self.sink.insert_before(&sibling, node),
        }
    }

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let Some((place, _)) = self.place() else { return };
        let same = match (&self.text_place, &place) {
            (Some(Place::LastChildOf(a)), Place::LastChildOf(b)) | (Some(Place::Before(a)), Place::Before(b)) => {
                self.sink.same_node(a, b)
            }
            _ => false,
        };
        if !same {
            self.flush_text();
            self.text_place = Some(place);
        }
        self.text.push_str(text);
    }

    /// Give the sink the text waiting for its place.
    fn flush_text(&mut self) {
        let Some(place) = self.text_place.take() else { return };
        let text = std::mem::take(&mut self.text);
        match place {
            Place::LastChildOf(parent) => self.sink.append_text(&parent, text),
            Place::Before(sibling) => self.sink.insert_text_before(&sibling, text),
        }
    }

    fn insert_comment(&mut self, comment: Comment) {
        let Some((place, _)) = self.place_for_node() else { return };
        let comment = self.make_comment(comment);
        self.put(place, comment);
    }

    fn comment_in(&mut self, parent: S::NodeId, comment: Comment) {
        let comment = self.make_comment(comment);
        self.put(Place::LastChildOf(parent), comment);
    }

    fn comment_in_document(&mut self, comment: Comment) {
        let document = self.sink.document();
        self.comment_in(document, comment);
    }

    /// Insert an element without opening it. Its node, and how deep it is.
    fn insert_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> (S::NodeId, usize) {
        let place = self.place_for_node();
        let node = self.sink.create_element(name, namespace, attrs);
        let Some((place, depth)) = place else { return (node, 0) };
        self.put(place, node.clone());
        (node, depth)
    }

    fn open_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> Handle {
        let html_annotation = namespace == Namespace::MathMl
            && name == "annotation-xml"
            && attrs.iter().any(|(n, v)| n == "encoding" && foreign::is_html_annotation_encoding(v));
        let class = classify(&name, namespace, html_annotation);
        let (node, depth) = self.insert_element(name.clone(), namespace, attrs);
        self.deepest = self.deepest.max(depth);
        self.open.push(node, name, namespace, class, depth)
    }

    /// "Insert an HTML element for the token".
    fn insert_html(&mut self, tag: Tag) -> Handle {
        self.open_element(tag.name, Namespace::Html, tag.attrs.into_vec())
    }

    fn insert_implied(&mut self, name: &str) -> Handle {
        self.open_element(name.to_string(), Namespace::Html, Vec::new())
    }

    /// Open the head and remember it.
    fn insert_head(&mut self, attrs: Vec<(String, String)>) {
        let head = self.open_element("head".to_string(), Namespace::Html, attrs);
        self.head = self.open.get(head.at).map(|e| e.node.clone());
        self.mode = Mode::InHead;
    }

    /// Insert an element and pop it at once.
    fn insert_void(&mut self, tag: Tag) {
        self.insert_element(tag.name, Namespace::Html, tag.attrs.into_vec());
    }

    /// The generic raw text and RCDATA element parsing algorithms, and the
    /// script start tag's steps (§13.2.6.2, §13.2.6.4.4).
    fn insert_text_element(&mut self, tag: Tag) {
        self.next_state = Some(content_state(&tag.name, true));
        self.insert_html(tag);
        self.original_mode = self.mode;
        self.mode = Mode::Text;
    }

    // ---- Active formatting elements (§13.2.4.3) ----

    fn push_formatting(&mut self, tag: Tag) {
        let name = tag.name.clone();
        let attrs = tag.attrs.clone().into_vec();
        let element = self.insert_html(tag);
        let hash = self.hasher.hash_one((&name, sorted(&attrs)));
        let bytes: usize = attrs.iter().map(|(n, v)| n.len() + v.len()).sum();
        let weight = 1 + attrs.len() + bytes / 64;
        // The Noah's Ark clause: at most three alike after the last marker.
        let (mut alike, mut listed) = (0, 0);
        let (mut third, mut first) = (None, None);
        for (i, entry) in self.active.iter().enumerate().rev() {
            step(1);
            let Formatting::Element(entry) = entry else { break };
            listed += 1;
            first = Some(i);
            if entry.hash == hash && entry.name == name && sorted(&entry.attrs) == sorted(&attrs) {
                alike += 1;
                third = Some(i);
            }
        }
        if let (true, Some(i)) = (alike >= 3, third) {
            self.unlist(i);
        } else if let (true, Some(i)) = (listed >= MAX_LISTED, first) {
            self.unlist(i);
        }
        self.set_listed(element, true);
        self.active.push(Formatting::Element(Listed { element, name, attrs, hash, weight }));
    }

    fn set_listed(&mut self, element: Handle, listed: bool) {
        if let Some(entry) = self.open.find(element).and_then(|at| self.open.get_mut(at)) {
            entry.listed = listed;
        }
    }

    /// Take the entry at `i` off the formatting list.
    fn unlist(&mut self, i: usize) {
        if let Formatting::Element(entry) = self.active.remove(i) {
            self.set_listed(entry.element, false);
        }
    }

    /// Close the element at `at` and take it off the formatting list.
    fn end_listed(&mut self, at: usize) {
        let listed = self.open.get(at).filter(|e| e.listed).map(|e| e.handle(at));
        if let Some(i) = listed.and_then(|element| self.active_index_of(element)) {
            self.unlist(i);
        }
        self.close(at);
    }

    fn clear_active_to_marker(&mut self) {
        while let Some(entry) = self.active.pop() {
            match entry {
                Formatting::Marker => break,
                Formatting::Element(entry) => self.set_listed(entry.element, false),
            }
        }
    }

    fn listed(&self, i: usize) -> Option<&Listed> {
        match self.active.get(i) {
            Some(Formatting::Element(entry)) => Some(entry),
            _ => None,
        }
    }

    /// Where `element` is in the formatting list after the last marker. What
    /// is asked for is a formatting element found there, or open above one.
    fn active_index_of(&self, element: Handle) -> Option<usize> {
        for (i, entry) in self.active.iter().enumerate().rev() {
            step(1);
            match entry {
                Formatting::Marker => return None,
                Formatting::Element(entry) if entry.element.same(element) => return Some(i),
                _ => {}
            }
        }
        None
    }

    /// The last active element named `name` after the last marker.
    fn active_named(&self, name: &str) -> Option<usize> {
        for (i, entry) in self.active.iter().enumerate().rev() {
            step(1);
            match entry {
                Formatting::Marker => return None,
                Formatting::Element(entry) if entry.name == name => return Some(i),
                _ => {}
            }
        }
        None
    }

    fn reconstruct_active_formatting(&mut self) {
        let mut from = self.active.len();
        let mut weight = 0;
        while let Some(entry) = from.checked_sub(1).and_then(|i| self.listed(i)) {
            step(1);
            if self.open.find(entry.element).is_some() {
                break;
            }
            weight += entry.weight;
            from -= 1;
        }
        if weight > self.copies {
            self.active.truncate(from);
            return;
        }
        self.copies -= weight;
        for i in from..self.active.len() {
            let Some(entry) = self.listed(i) else { continue };
            let element = self.open_element(entry.name.clone(), Namespace::Html, entry.attrs.clone());
            self.set_listed(element, true);
            if let Formatting::Element(entry) = &mut self.active[i] {
                entry.element = element;
            }
        }
    }

    /// Pay for a copy of the formatting element at `i`, if there is enough.
    fn copy_of(&mut self, i: usize) -> Option<(String, Vec<(String, String)>)> {
        let entry = self.listed(i)?;
        let left = self.copies.checked_sub(entry.weight)?;
        let copy = (entry.name.clone(), entry.attrs.clone());
        self.copies = left;
        Some(copy)
    }

    /// How much deeper than now the content of `furthest` can be once the
    /// adoption agency has moved it to `depth`, `None` for past the bound.
    fn sinks(&self, element_at: usize, furthest_at: usize, depth: usize) -> Option<usize> {
        // At most three elements between the two stay between them.
        let mut between = 0;
        let mut at = self.open.above(element_at);
        while at != Some(furthest_at) && between < 3 {
            between += 1;
            at = at.and_then(|at| self.open.above(at));
        }
        let content = depth + between + 1;
        let sinks = content.saturating_sub(self.open.get(furthest_at)?.depth);
        (self.deepest.max(content) + self.sunk + sinks <= MAX_DEPTH || sinks == 0).then_some(sinks)
    }

    /// Put a copy in the place of the open element at `at`, the formatting
    /// element at `i`.
    fn replace(&mut self, at: usize, copy: S::NodeId, i: usize) {
        let handle = self.open.replace(at, copy);
        if let (Some(handle), Some(Formatting::Element(entry))) = (handle, self.active.get_mut(i)) {
            entry.element = handle;
        }
    }

    /// The adoption agency algorithm (§13.2.6.4.7) for an end tag `subject`.
    fn adoption_agency(&mut self, subject: &str) {
        if self.current().is_some_and(|e| e.is(subject) && !e.listed) {
            self.pop();
            return;
        }
        for _ in 0..8 {
            let Some(formatting) = self.active_named(subject) else {
                self.any_other_end_tag(subject);
                return;
            };
            let Some(element_at) = self.listed(formatting).and_then(|e| self.open.find(e.element)) else {
                self.unlist(formatting);
                return;
            };
            // Not in scope: something above it bounds the scope.
            if self.open.top_in(class::SCOPE) > Some(element_at) {
                return;
            }
            if self.open.top_in(class::SPECIAL) < Some(element_at) {
                self.close_from(element_at);
                self.unlist(formatting);
                return;
            }
            if !self.adopt(formatting, element_at) {
                return;
            }
        }
    }

    /// One pass of the agency's outer loop, for the formatting element at
    /// `element_at` with a special element above it.
    fn adopt(&mut self, mut formatting: usize, element_at: usize) -> bool {
        let mut above = self.open.above(element_at);
        while let Some(at) = above.filter(|at| self.open.get(*at).is_some_and(|e| !e.has(class::SPECIAL))) {
            step(1);
            above = self.open.above(at);
        }
        let (Some(furthest_at), Some(ancestor)) = (above, self.open.below(element_at)) else { return false };
        let Some((place, depth)) = self.place_in(ancestor) else { return false };
        let sinks = self.sinks(element_at, furthest_at, depth);
        let copy = if sinks.is_some() { self.copy_of(formatting) } else { None };
        let (Some(sinks), Some((name, attrs))) = (sinks, copy) else {
            // Past a bound the element just ends, and with it those between
            // the two: the next end tag would walk past them again.
            self.unlist(formatting);
            let mut at = Some(element_at);
            while let Some(here) = at.filter(|at| *at != furthest_at) {
                at = self.open.above(here);
                self.end_listed(here);
            }
            return true;
        };
        self.sunk += sinks;
        self.flush_text();
        let Some(furthest) = self.open.get(furthest_at).map(|e| e.node.clone()) else { return false };
        let mut bookmark = formatting;
        let mut last = furthest.clone();
        let mut next = self.open.below(furthest_at);
        let mut inner = 0;
        while let Some(at) = next.filter(|at| *at != element_at) {
            inner += 1;
            next = self.open.below(at);
            let Some(entry) = self.open.get(at) else { break };
            let listed = if entry.listed { self.active_index_of(entry.handle(at)) } else { None };
            let copy = if inner > 3 { None } else { listed.and_then(|i| self.copy_of(i)) };
            let (Some(i), Some((name, attrs))) = (listed, copy) else {
                if let Some(i) = listed {
                    self.unlist(i);
                    bookmark -= usize::from(i < bookmark);
                    formatting -= usize::from(i < formatting);
                }
                self.close(at);
                continue;
            };
            let clone = self.sink.create_element(name, Namespace::Html, attrs);
            self.replace(at, clone.clone(), i);
            if self.sink.same_node(&last, &furthest) {
                bookmark = i + 1;
            }
            self.sink.detach(&last);
            self.sink.append(&clone, last);
            last = clone;
        }
        self.sink.detach(&last);
        self.put(place, last);
        let clone = self.sink.create_element(name, Namespace::Html, attrs);
        self.sink.reparent_children(&furthest, &clone);
        self.sink.append(&furthest, clone.clone());
        self.replace(element_at, clone, formatting);

        // In the list the clone goes to the bookmark, on the stack to just
        // above the furthest block.
        let places = self.open.move_above(element_at, furthest_at);
        for (i, at) in places.iter().enumerate() {
            step(1);
            let Some(entry) = self.open.get_mut(*at) else { continue };
            entry.depth = depth + i;
            self.deepest = self.deepest.max(entry.depth);
            let handle = entry.handle(*at);
            if self.form.is_some_and(|form| form.same(handle)) {
                self.form = Some(handle);
            }
            if entry.listed {
                if let Some(Formatting::Element(entry)) = self.active_index_of(handle).map(|i| &mut self.active[i]) {
                    entry.element = handle;
                }
            }
        }
        let entry = self.active.remove(formatting);
        bookmark -= usize::from(formatting < bookmark);
        self.active.insert(bookmark.min(self.active.len()), entry);
        true
    }

    // ---- The insertion modes (§13.2.6.4) ----

    fn initial(&mut self, token: Token) {
        match token {
            Token::Characters(text) => {
                let (_, rest) = split_space(&text);
                if !rest.is_empty() {
                    self.no_doctype(Token::Characters(rest.to_string()));
                }
            }
            Token::Comment(data) => self.comment_in_document(data),
            Token::Doctype { name, public_id, system_id, force_quirks } => {
                self.quirks_mode = doctype_mode(name.as_deref(), public_id.as_deref(), system_id.as_deref(), force_quirks);
                self.sink.set_quirks_mode(self.quirks_mode);
                self.sink.append_doctype(
                    name.unwrap_or_default(),
                    public_id.unwrap_or_default(),
                    system_id.unwrap_or_default(),
                );
                self.mode = Mode::BeforeHtml;
            }
            token => self.no_doctype(token),
        }
    }

    fn no_doctype(&mut self, token: Token) {
        self.quirks_mode = QuirksMode::Quirks;
        self.sink.set_quirks_mode(self.quirks_mode);
        self.again_in(Mode::BeforeHtml, token);
    }

    fn insert_root(&mut self, attrs: Vec<(String, String)>) {
        let node = self.sink.create_element("html".to_string(), Namespace::Html, attrs);
        let document = self.sink.document();
        self.put(Place::LastChildOf(document), node.clone());
        self.open.push(node, "html".to_string(), Namespace::Html, classify("html", Namespace::Html, false), 1);
        self.mode = Mode::BeforeHead;
    }

    fn before_html(&mut self, token: Token) {
        let token = match token {
            Token::Doctype { .. } => return,
            Token::Comment(data) => return self.comment_in_document(data),
            Token::StartTag { name, attrs, .. } if name == "html" => return self.insert_root(attrs.into_vec()),
            Token::EndTag { name } if !matches!(name.as_str(), "head" | "body" | "html" | "br") => return,
            Token::Characters(text) => match split_space(&text) {
                (_, "") => return,
                (_, rest) => Token::Characters(rest.to_string()),
            },
            token => token,
        };
        self.insert_root(Vec::new());
        self.process(token);
    }

    fn before_head(&mut self, token: Token) {
        let token = match token {
            Token::Doctype { .. } => return,
            Token::Comment(data) => return self.insert_comment(data),
            Token::StartTag { ref name, .. } if name == "html" => return self.in_body(token),
            Token::StartTag { name, attrs, .. } if name == "head" => return self.insert_head(attrs.into_vec()),
            Token::EndTag { name } if !matches!(name.as_str(), "head" | "body" | "html" | "br") => return,
            Token::Characters(text) => match split_space(&text) {
                (_, "") => return,
                (_, rest) => Token::Characters(rest.to_string()),
            },
            token => token,
        };
        self.insert_head(Vec::new());
        self.process(token);
    }

    /// Insert the whitespace `text` starts with. The rest, if any.
    fn insert_leading_space(&mut self, text: String) -> Option<Token> {
        let (space, rest) = split_space(&text);
        self.insert_text(space);
        (!rest.is_empty()).then(|| Token::Characters(rest.to_string()))
    }

    fn in_head(&mut self, token: Token) {
        let token = match token {
            Token::Characters(text) => match self.insert_leading_space(text) {
                Some(rest) => rest,
                None => return,
            },
            Token::Comment(data) => return self.insert_comment(data),
            Token::Doctype { .. } => return,
            Token::StartTag { name, attrs, self_closing } => {
                let tag = Tag { name, attrs, self_closing };
                match tag.name.as_str() {
                    "html" => return self.start_in_body(tag),
                    "base" | "basefont" | "bgsound" | "link" | "meta" => return self.insert_void(tag),
                    "title" | "noframes" | "style" | "script" => return self.insert_text_element(tag),
                    "noscript" if self.scripting => return self.insert_text_element(tag),
                    "noscript" => {
                        self.insert_html(tag);
                        self.mode = Mode::InHeadNoscript;
                        return;
                    }
                    "template" => {
                        self.active.push(Formatting::Marker);
                        self.frameset_ok = false;
                        self.mode = Mode::InTemplate;
                        self.template_modes.push(Mode::InTemplate);
                        match self.declarative_shadow_root(&tag) {
                            // The shadow root stands for the template's
                            // content: what follows goes into it.
                            Some((root, depth)) => {
                                let class = classify("template", Namespace::Html, false);
                                self.deepest = self.deepest.max(depth);
                                self.open.push(root, tag.name, Namespace::Html, class, depth);
                            }
                            None => {
                                self.insert_html(tag);
                            }
                        }
                        return;
                    }
                    "head" => return,
                    _ => {}
                }
                let Tag { name, attrs, self_closing } = tag;
                Token::StartTag { name, attrs, self_closing }
            }
            Token::EndTag { name } => match name.as_str() {
                "head" => {
                    self.pop();
                    self.mode = Mode::AfterHead;
                    return;
                }
                "template" => {
                    if self.has_open_template() {
                        self.close_template();
                    }
                    return;
                }
                "body" | "html" | "br" => Token::EndTag { name },
                _ => return,
            },
            Token::Eof => Token::Eof,
        };
        self.pop();
        self.again_in(Mode::AfterHead, token);
    }

    /// §13.2.6.4.4: the shadow root of a `<template shadowrootmode>` that is
    /// a child of an element of this parse, and how deep it is.
    fn declarative_shadow_root(&mut self, tag: &Tag) -> Option<(S::NodeId, usize)> {
        let mode = tag.attrs.get("shadowrootmode")?;
        let valid = mode.eq_ignore_ascii_case("open") || mode.eq_ignore_ascii_case("closed");
        // The root itself is not a host.
        if !self.declarative_shadow_roots || !valid || self.open.len() < 2 {
            return None;
        }
        let (host, depth) = self.current().map(|e| (e.node.clone(), e.depth + 1))?;
        // Content past the bound goes beside its parent, and a shadow root has
        // nothing beside it: the first element in one must be within the bound.
        if self.open.len() >= MAX_OPEN || depth + self.sunk >= MAX_DEPTH {
            return None;
        }
        self.flush_text();
        Some((self.sink.attach_declarative_shadow(&host, &tag.attrs)?, depth))
    }

    /// The `</template>` steps, with a template open.
    fn close_template(&mut self) {
        self.pop_through("template");
        self.clear_active_to_marker();
        self.template_modes.pop();
        self.reset_insertion_mode();
    }

    fn in_head_noscript(&mut self, token: Token) {
        let token = match token {
            Token::Doctype { .. } => return,
            Token::Comment(_) => return self.in_head(token),
            Token::Characters(text) => match self.insert_leading_space(text) {
                Some(rest) => rest,
                None => return,
            },
            Token::StartTag { ref name, .. } => match name.as_str() {
                "html" => return self.in_body(token),
                "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style" => return self.in_head(token),
                "noscript" => return,
                // `head` too ends it (Chrome 148).
                _ => token,
            },
            Token::EndTag { ref name } => match name.as_str() {
                "noscript" => {
                    self.pop();
                    self.mode = Mode::InHead;
                    return;
                }
                "br" => token,
                _ => return,
            },
            Token::Eof => token,
        };
        self.pop();
        self.again_in(Mode::InHead, token);
    }

    fn after_head(&mut self, token: Token) {
        let token = match token {
            Token::Characters(text) => match self.insert_leading_space(text) {
                Some(rest) => rest,
                None => return,
            },
            Token::Comment(data) => return self.insert_comment(data),
            Token::Doctype { .. } => return,
            Token::StartTag { name, attrs, self_closing } => {
                let tag = Tag { name, attrs, self_closing };
                match tag.name.as_str() {
                    "html" => return self.start_in_body(tag),
                    "body" => {
                        self.insert_html(tag);
                        self.frameset_ok = false;
                        self.mode = Mode::InBody;
                        return;
                    }
                    "frameset" => {
                        self.insert_html(tag);
                        self.mode = Mode::InFrameset;
                        return;
                    }
                    "head" => return,
                    _ => {}
                }
                let Tag { name, attrs, self_closing } = tag;
                // An element of the head after `</head>` goes into the head.
                let in_head = matches!(
                    name.as_str(),
                    "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template" | "title"
                );
                let token = Token::StartTag { name, attrs, self_closing };
                match (in_head, self.head.clone()) {
                    (true, Some(head)) => {
                        let class = classify("head", Namespace::Html, false);
                        let head = self.open.push(head, "head".to_string(), Namespace::Html, class, 2);
                        self.in_head(token);
                        if let Some(at) = self.open.find(head) {
                            self.close(at);
                        }
                        return;
                    }
                    _ => token,
                }
            }
            Token::EndTag { ref name } => match name.as_str() {
                "template" => return self.in_head(token),
                "body" | "html" | "br" => token,
                _ => return,
            },
            Token::Eof => token,
        };
        self.insert_implied("body");
        self.again_in(Mode::InBody, token);
    }

    fn in_body(&mut self, token: Token) {
        match token {
            Token::Characters(text) => self.characters_in_body(&text),
            Token::Comment(data) => self.insert_comment(data),
            Token::Doctype { .. } => {}
            Token::StartTag { name, attrs, self_closing } => self.start_in_body(Tag { name, attrs, self_closing }),
            Token::EndTag { name } => self.end_in_body(name),
            Token::Eof if !self.template_modes.is_empty() => self.in_template(Token::Eof),
            Token::Eof => {}
        }
    }

    fn characters_in_body(&mut self, text: &str) {
        let without_nulls;
        let mut text = text;
        if text.as_bytes().contains(&0) {
            without_nulls = text.replace('\0', "");
            text = &without_nulls;
        }
        if text.is_empty() {
            return;
        }
        self.reconstruct_active_formatting();
        self.insert_text(text);
        if self.frameset_ok && !text.chars().all(is_space) {
            self.frameset_ok = false;
        }
    }

    fn start_in_body(&mut self, tag: Tag) {
        match tag.name.as_str() {
            "html" => {
                if self.fragment.is_none() && !self.has_open_template() {
                    if let Some(root) = self.open.root() {
                        self.sink.add_attrs_if_missing(&root.node, tag.attrs.into_vec());
                    }
                }
            }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template" | "title" => {
                let Tag { name, attrs, self_closing } = tag;
                self.in_head(Token::StartTag { name, attrs, self_closing });
            }
            "body" => {
                if self.has_open_template() {
                    return;
                }
                if let Some(body) = self.open.second().filter(|e| e.is("body")) {
                    self.frameset_ok = false;
                    self.sink.add_attrs_if_missing(&body.node, tag.attrs.into_vec());
                }
            }
            "frameset" => {
                let body = self.open.second().filter(|e| self.frameset_ok && e.is("body")).map(|e| e.node.clone());
                if let Some(body) = body {
                    self.flush_text();
                    self.sink.detach(&body);
                    self.close_from(1);
                    self.insert_html(tag);
                    self.mode = Mode::InFrameset;
                }
            }
            "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog" | "dir" | "div" | "dl"
            | "fieldset" | "figcaption" | "figure" | "footer" | "header" | "hgroup" | "main" | "menu" | "nav" | "ol"
            | "p" | "search" | "section" | "summary" | "ul" => {
                self.close_p_in_button_scope();
                self.insert_html(tag);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.close_p_in_button_scope();
                if self.current_is_any(HEADINGS) {
                    self.pop();
                }
                self.insert_html(tag);
            }
            "pre" | "listing" => {
                self.close_p_in_button_scope();
                self.insert_html(tag);
                self.ignore_lf = true;
                self.frameset_ok = false;
            }
            "form" => {
                let in_template = self.has_open_template();
                let in_form = self.form.is_some() || self.fragment.as_ref().is_some_and(|c| c.in_form);
                if in_template || !in_form {
                    self.close_p_in_button_scope();
                    let form = self.insert_html(tag);
                    if !in_template {
                        self.form = Some(form);
                    }
                }
            }
            "li" => {
                self.frameset_ok = false;
                self.close_list_item(&["li"]);
                self.close_p_in_button_scope();
                self.insert_html(tag);
            }
            "dd" | "dt" => {
                self.frameset_ok = false;
                self.close_list_item(&["dd", "dt"]);
                self.close_p_in_button_scope();
                self.insert_html(tag);
            }
            "plaintext" => {
                self.close_p_in_button_scope();
                self.insert_html(tag);
                self.next_state = Some(TextState::PlainText);
            }
            _ => self.start_inline(tag),
        }
    }

    /// The rest of the start tags "in body": most first reopen the formatting
    /// elements.
    fn start_inline(&mut self, tag: Tag) {
        match tag.name.as_str() {
            "button" => {
                if self.in_scope("button") {
                    self.generate_implied_end_tags("");
                    self.pop_through("button");
                }
                self.reconstruct_active_formatting();
                self.insert_html(tag);
                self.frameset_ok = false;
            }
            "a" => {
                if let Some(a) = self.active_named("a").and_then(|i| self.listed(i)).map(|e| e.element) {
                    self.adoption_agency("a");
                    if let Some(i) = self.active_index_of(a) {
                        self.unlist(i);
                    }
                    if let Some(at) = self.open.find(a) {
                        self.close(at);
                    }
                }
                self.reconstruct_active_formatting();
                self.push_formatting(tag);
            }
            "b" | "big" | "code" | "em" | "font" | "i" | "s" | "small" | "strike" | "strong" | "tt" | "u" => {
                self.reconstruct_active_formatting();
                self.push_formatting(tag);
            }
            "nobr" => {
                self.reconstruct_active_formatting();
                if self.in_scope("nobr") {
                    self.adoption_agency("nobr");
                    self.reconstruct_active_formatting();
                }
                self.push_formatting(tag);
            }
            "applet" | "marquee" | "object" => {
                self.reconstruct_active_formatting();
                self.insert_html(tag);
                self.active.push(Formatting::Marker);
                self.frameset_ok = false;
            }
            "table" => {
                if self.quirks_mode != QuirksMode::Quirks {
                    self.close_p_in_button_scope();
                }
                self.insert_html(tag);
                self.frameset_ok = false;
                self.mode = Mode::InTable;
            }
            "area" | "br" | "embed" | "img" | "keygen" | "wbr" => {
                self.reconstruct_active_formatting();
                self.insert_void(tag);
                self.frameset_ok = false;
            }
            "input" => {
                if self.in_scope("select") {
                    self.pop_through("select");
                }
                self.reconstruct_active_formatting();
                if !is_hidden_input(&tag) {
                    self.frameset_ok = false;
                }
                self.insert_void(tag);
            }
            "param" | "source" | "track" => self.insert_void(tag),
            "hr" => {
                self.close_p_in_button_scope();
                if self.in_scope("select") {
                    self.generate_implied_end_tags("");
                }
                self.insert_void(tag);
                self.frameset_ok = false;
            }
            "image" => self.start_in_body(Tag { name: "img".to_string(), ..tag }),
            "textarea" => {
                self.insert_text_element(tag);
                self.ignore_lf = true;
                self.frameset_ok = false;
            }
            "xmp" => {
                self.close_p_in_button_scope();
                self.reconstruct_active_formatting();
                self.frameset_ok = false;
                self.insert_text_element(tag);
            }
            "iframe" => {
                self.frameset_ok = false;
                self.insert_text_element(tag);
            }
            "noembed" => self.insert_text_element(tag),
            "noscript" if self.scripting => self.insert_text_element(tag),
            "select" => {
                if self.fragment_context_is("select") {
                    return;
                }
                if self.in_scope("select") {
                    self.pop_through("select");
                    return;
                }
                self.reconstruct_active_formatting();
                self.insert_html(tag);
                self.frameset_ok = false;
            }
            "option" | "optgroup" => {
                if self.in_scope("select") {
                    // A new option leaves an open optgroup open.
                    self.generate_implied_end_tags(if tag.name == "option" { "optgroup" } else { "" });
                } else if self.current_is("option") {
                    self.pop();
                }
                self.reconstruct_active_formatting();
                self.insert_html(tag);
            }
            "rb" | "rtc" => {
                if self.in_scope("ruby") {
                    self.generate_implied_end_tags("");
                }
                self.insert_html(tag);
            }
            "rp" | "rt" => {
                if self.in_scope("ruby") {
                    self.generate_implied_end_tags("rtc");
                }
                self.insert_html(tag);
            }
            "math" | "svg" => {
                self.reconstruct_active_formatting();
                let namespace = if tag.name == "svg" { Namespace::Svg } else { Namespace::MathMl };
                self.insert_foreign(tag, namespace);
            }
            "caption" | "col" | "colgroup" | "frame" | "head" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => {}
            _ => {
                self.reconstruct_active_formatting();
                self.insert_html(tag);
            }
        }
    }

    fn fragment_context_is(&self, name: &str) -> bool {
        self.fragment.as_ref().is_some_and(|c| c.namespace == Namespace::Html && c.name == name)
    }

    /// The loop of the `li` and `dd`/`dt` start tags: close an open item of
    /// the same list.
    fn close_list_item(&mut self, names: &[&str]) {
        let item = self.open.top_of(names);
        if item < self.open.top_in(class::ITEM_END) {
            return;
        }
        if let Some(name) = item.and_then(|at| self.open.get(at)).map(|e| e.name.clone()) {
            self.generate_implied_end_tags(&name);
            self.pop_through(&name);
        }
    }

    fn end_in_body(&mut self, name: String) {
        match name.as_str() {
            "template" => self.in_head(Token::EndTag { name }),
            "body" | "html" => {
                if self.in_scope("body") {
                    self.mode = Mode::AfterBody;
                    if name == "html" {
                        self.process(Token::EndTag { name });
                    }
                }
            }
            "address" | "article" | "aside" | "blockquote" | "button" | "center" | "details" | "dialog" | "dir"
            | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "header" | "hgroup" | "listing"
            | "main" | "menu" | "nav" | "ol" | "pre" | "search" | "section" | "select" | "summary" | "ul" => {
                if self.in_scope(&name) {
                    self.generate_implied_end_tags("");
                    self.pop_through(&name);
                }
            }
            "form" => {
                if self.has_open_template() {
                    if self.in_scope("form") {
                        self.generate_implied_end_tags("");
                        self.pop_through("form");
                    }
                    return;
                }
                let Some(form) = self.form.take() else { return };
                let Some(at) = self.open.find(form) else { return };
                if self.open.top_in(class::SCOPE) > Some(at) {
                    return;
                }
                self.generate_implied_end_tags("");
                self.close(at);
            }
            "p" => {
                if !self.p_in_button_scope() {
                    self.insert_implied("p");
                }
                self.close_p();
            }
            "li" => {
                if self.scoped(Scope::ListItem, self.open.top_named("li")) {
                    self.generate_implied_end_tags("li");
                    self.pop_through("li");
                }
            }
            "dd" | "dt" => {
                if self.in_scope(&name) {
                    self.generate_implied_end_tags(&name);
                    self.pop_through(&name);
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if self.scoped(Scope::Default, self.open.top_of(HEADINGS)) {
                    self.generate_implied_end_tags("");
                    self.pop_through_any(HEADINGS);
                }
            }
            "a" | "b" | "big" | "code" | "em" | "font" | "i" | "nobr" | "s" | "small" | "strike" | "strong" | "tt" | "u" => {
                self.adoption_agency(&name);
            }
            "applet" | "marquee" | "object" => {
                if self.in_scope(&name) {
                    self.generate_implied_end_tags("");
                    self.pop_through(&name);
                    self.clear_active_to_marker();
                }
            }
            "br" => {
                self.reconstruct_active_formatting();
                self.insert_element(name, Namespace::Html, Vec::new());
                self.frameset_ok = false;
            }
            _ => self.any_other_end_tag(&name),
        }
    }

    fn any_other_end_tag(&mut self, name: &str) {
        step(1);
        let Some(at) = self.open.top_named(name) else { return };
        if Some(at) >= self.open.top_in(class::SPECIAL) {
            self.generate_implied_end_tags(name);
            self.close_from(at);
        }
    }

    fn in_text(&mut self, token: Token) {
        match token {
            Token::Characters(text) => self.insert_text(&text),
            Token::Eof => {
                self.pop();
                self.again_in(self.original_mode, Token::Eof);
            }
            _ => {
                self.pop();
                self.mode = self.original_mode;
            }
        }
    }

    /// "In body" with foster parenting on: what a table does not take.
    fn foster(&mut self, token: Token) {
        self.foster_parenting = true;
        self.in_body(token);
        self.foster_parenting = false;
    }

    fn in_table(&mut self, token: Token) {
        match token {
            Token::Characters(_) if self.current().is_some_and(|e| e.has(class::TABLE) || e.is("template")) => {
                self.table_text.clear();
                self.original_mode = self.mode;
                self.again_in(Mode::InTableText, token);
            }
            Token::Characters(_) => self.foster(token),
            Token::Comment(data) => self.insert_comment(data),
            Token::Doctype { .. } => {}
            Token::StartTag { name, attrs, self_closing } => {
                let tag = Tag { name, attrs, self_closing };
                match tag.name.as_str() {
                    "caption" => {
                        self.clear_back_to_table();
                        self.active.push(Formatting::Marker);
                        self.insert_html(tag);
                        self.mode = Mode::InCaption;
                    }
                    "colgroup" => {
                        self.clear_back_to_table();
                        self.insert_html(tag);
                        self.mode = Mode::InColumnGroup;
                    }
                    "tbody" | "tfoot" | "thead" => {
                        self.clear_back_to_table();
                        self.insert_html(tag);
                        self.mode = Mode::InTableBody;
                    }
                    "col" | "td" | "th" | "tr" => {
                        self.clear_back_to_table();
                        let (implied, mode) =
                            if tag.name == "col" { ("colgroup", Mode::InColumnGroup) } else { ("tbody", Mode::InTableBody) };
                        self.insert_implied(implied);
                        let Tag { name, attrs, self_closing } = tag;
                        self.again_in(mode, Token::StartTag { name, attrs, self_closing });
                    }
                    "table" => {
                        if self.in_table_scope("table") {
                            self.pop_through("table");
                            self.reset_insertion_mode();
                            let Tag { name, attrs, self_closing } = tag;
                            self.process(Token::StartTag { name, attrs, self_closing });
                        }
                    }
                    "style" | "script" | "template" => {
                        let Tag { name, attrs, self_closing } = tag;
                        self.in_head(Token::StartTag { name, attrs, self_closing });
                    }
                    "input" if is_hidden_input(&tag) => self.insert_void(tag),
                    "form" => {
                        let in_form = self.form.is_some() || self.fragment.as_ref().is_some_and(|c| c.in_form);
                        if !in_form && !self.has_open_template() {
                            let form = self.insert_html(tag);
                            self.form = Some(form);
                            self.pop();
                        }
                    }
                    _ => {
                        let Tag { name, attrs, self_closing } = tag;
                        self.foster(Token::StartTag { name, attrs, self_closing });
                    }
                }
            }
            Token::EndTag { name } => match name.as_str() {
                "table" => {
                    if self.in_table_scope("table") {
                        self.pop_through("table");
                        self.reset_insertion_mode();
                    }
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => {}
                "template" => self.in_head(Token::EndTag { name }),
                _ => self.foster(Token::EndTag { name }),
            },
            Token::Eof => self.in_body(token),
        }
    }

    fn in_table_text(&mut self, token: Token) {
        if let Token::Characters(text) = token {
            self.table_text.extend(text.chars().filter(|c| *c != '\0'));
            return;
        }
        let text = std::mem::take(&mut self.table_text);
        self.mode = self.original_mode;
        if text.chars().all(is_space) {
            self.insert_text(&text);
        } else {
            self.foster(Token::Characters(text));
        }
        self.process(token);
    }

    fn in_caption(&mut self, token: Token) {
        let (closes, again) = match &token {
            Token::EndTag { name } => match name.as_str() {
                "caption" => (true, false),
                "table" => (true, true),
                "body" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => return,
                _ => (false, false),
            },
            Token::StartTag { name, .. } => {
                let closes = matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
                );
                (closes, closes)
            }
            _ => (false, false),
        };
        if !closes {
            return self.in_body(token);
        }
        if self.in_table_scope("caption") {
            self.generate_implied_end_tags("");
            self.pop_through("caption");
            self.clear_active_to_marker();
            self.mode = Mode::InTable;
            if again {
                self.process(token);
            }
        }
    }

    fn in_column_group(&mut self, token: Token) {
        let token = match token {
            Token::Characters(text) => match self.insert_leading_space(text) {
                Some(rest) => rest,
                None => return,
            },
            Token::Comment(data) => return self.insert_comment(data),
            Token::Doctype { .. } => return,
            Token::StartTag { name, attrs, self_closing } if name == "col" => {
                return self.insert_void(Tag { name, attrs, self_closing });
            }
            Token::StartTag { ref name, .. } if name == "html" => return self.in_body(token),
            Token::StartTag { ref name, .. } if name == "template" => return self.in_head(token),
            Token::EndTag { ref name } => match name.as_str() {
                "colgroup" => {
                    if self.current_is("colgroup") {
                        self.pop();
                        self.mode = Mode::InTable;
                    }
                    return;
                }
                "col" => return,
                "template" => return self.in_head(token),
                _ => token,
            },
            Token::Eof => return self.in_body(token),
            token => token,
        };
        if self.current_is("colgroup") {
            self.pop();
            self.again_in(Mode::InTable, token);
        }
    }

    fn in_table_body(&mut self, token: Token) {
        match token {
            Token::StartTag { name, attrs, self_closing } => {
                let tag = Tag { name, attrs, self_closing };
                match tag.name.as_str() {
                    "tr" => {
                        self.clear_back_to_table_body();
                        self.insert_html(tag);
                        self.mode = Mode::InRow;
                    }
                    "td" | "th" => {
                        self.clear_back_to_table_body();
                        self.insert_implied("tr");
                        let Tag { name, attrs, self_closing } = tag;
                        self.again_in(Mode::InRow, Token::StartTag { name, attrs, self_closing });
                    }
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" => {
                        let Tag { name, attrs, self_closing } = tag;
                        self.close_table_body(Token::StartTag { name, attrs, self_closing });
                    }
                    _ => {
                        let Tag { name, attrs, self_closing } = tag;
                        self.in_table(Token::StartTag { name, attrs, self_closing });
                    }
                }
            }
            Token::EndTag { ref name } => match name.as_str() {
                "tbody" | "tfoot" | "thead" => {
                    if self.in_table_scope(name) {
                        self.clear_back_to_table_body();
                        self.pop();
                        self.mode = Mode::InTable;
                    }
                }
                "table" => self.close_table_body(token),
                "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr" => {}
                _ => self.in_table(token),
            },
            token => self.in_table(token),
        }
    }

    /// Close the open table section and process the token "in table".
    fn close_table_body(&mut self, token: Token) {
        if self.scoped(Scope::Table, self.open.top_of(&["tbody", "thead", "tfoot"])) {
            self.clear_back_to_table_body();
            self.pop();
            self.again_in(Mode::InTable, token);
        }
    }

    fn in_row(&mut self, token: Token) {
        match token {
            Token::StartTag { name, attrs, self_closing } => match name.as_str() {
                "td" | "th" => {
                    self.clear_back_to_row();
                    self.insert_html(Tag { name, attrs, self_closing });
                    self.mode = Mode::InCell;
                    self.active.push(Formatting::Marker);
                }
                "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr" => {
                    self.close_row(Some(Token::StartTag { name, attrs, self_closing }));
                }
                _ => self.in_table(Token::StartTag { name, attrs, self_closing }),
            },
            Token::EndTag { ref name } => match name.as_str() {
                "tr" => self.close_row(None),
                "table" => self.close_row(Some(token)),
                "tbody" | "tfoot" | "thead" => {
                    if self.in_table_scope(name) {
                        self.close_row(Some(token));
                    }
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" => {}
                _ => self.in_table(token),
            },
            token => self.in_table(token),
        }
    }

    /// Close the open row and process `again` "in table body".
    fn close_row(&mut self, again: Option<Token>) {
        if self.in_table_scope("tr") {
            self.clear_back_to_row();
            self.pop();
            self.mode = Mode::InTableBody;
            if let Some(token) = again {
                self.process(token);
            }
        }
    }

    fn in_cell(&mut self, token: Token) {
        match &token {
            Token::EndTag { name } => match name.as_str() {
                "td" | "th" => {
                    if self.in_table_scope(name) {
                        self.generate_implied_end_tags("");
                        self.pop_through(name);
                        self.clear_active_to_marker();
                        self.mode = Mode::InRow;
                    }
                    return;
                }
                "body" | "caption" | "col" | "colgroup" | "html" => return,
                "table" | "tbody" | "tfoot" | "thead" | "tr" => {
                    if self.in_table_scope(name) {
                        self.close_cell();
                        self.process(token);
                    }
                    return;
                }
                _ => {}
            },
            Token::StartTag { name, .. }
                if matches!(
                    name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
                ) =>
            {
                if self.scoped(Scope::Table, self.open.top_of(&["td", "th"])) {
                    self.close_cell();
                    self.process(token);
                }
                return;
            }
            _ => {}
        }
        self.in_body(token);
    }

    fn in_template(&mut self, token: Token) {
        match token {
            Token::Characters(_) | Token::Comment(_) | Token::Doctype { .. } => self.in_body(token),
            Token::StartTag { ref name, .. } => {
                let mode = match name.as_str() {
                    "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template"
                    | "title" => return self.in_head(token),
                    "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => Mode::InTable,
                    "col" => Mode::InColumnGroup,
                    "tr" => Mode::InTableBody,
                    "td" | "th" => Mode::InRow,
                    _ => Mode::InBody,
                };
                self.template_modes.pop();
                self.template_modes.push(mode);
                self.again_in(mode, token);
            }
            Token::EndTag { ref name } => {
                if name == "template" {
                    self.in_head(token);
                }
            }
            Token::Eof => {
                // Each mode a template leaves to comes back here for the next.
                if self.has_open_template() {
                    while self.has_open_template() {
                        self.close_template();
                    }
                    self.process(token);
                }
            }
        }
    }

    fn after_body(&mut self, token: Token) {
        let token = match token {
            Token::Comment(data) => {
                if let Some(root) = self.open.root().map(|e| e.node.clone()) {
                    self.comment_in(root, data);
                }
                return;
            }
            token => token,
        };
        self.after_body_or_later(token, Mode::AfterBody);
    }

    fn after_after_body(&mut self, token: Token) {
        match token {
            Token::Comment(data) => self.comment_in_document(data),
            token => self.after_body_or_later(token, Mode::AfterAfterBody),
        }
    }

    /// What the two "after body" modes share: whitespace stays in the body,
    /// anything else reopens it.
    fn after_body_or_later(&mut self, token: Token, mode: Mode) {
        match token {
            Token::Doctype { .. } | Token::Eof => {}
            Token::Characters(text) => {
                let (space, rest) = split_space(&text);
                if !space.is_empty() {
                    self.characters_in_body(space);
                }
                if !rest.is_empty() {
                    self.again_in(Mode::InBody, Token::Characters(rest.to_string()));
                }
            }
            Token::StartTag { ref name, .. } if name == "html" => self.in_body(token),
            Token::EndTag { ref name } if name == "html" && mode == Mode::AfterBody => {
                if self.fragment.is_none() {
                    self.mode = Mode::AfterAfterBody;
                }
            }
            token => self.again_in(Mode::InBody, token),
        }
    }

    /// Insert only the whitespace of `text`.
    fn insert_only_space(&mut self, text: &str) {
        let space: String = text.chars().filter(|c| is_space(*c)).collect();
        self.insert_text(&space);
    }

    fn in_frameset(&mut self, token: Token) {
        match token {
            Token::Characters(text) => self.insert_only_space(&text),
            Token::Comment(data) => self.insert_comment(data),
            Token::StartTag { name, attrs, self_closing } => match name.as_str() {
                "html" => self.start_in_body(Tag { name, attrs, self_closing }),
                "frameset" => {
                    self.insert_html(Tag { name, attrs, self_closing });
                }
                "frame" => self.insert_void(Tag { name, attrs, self_closing }),
                "noframes" => self.in_head(Token::StartTag { name, attrs, self_closing }),
                _ => {}
            },
            Token::EndTag { name } if name == "frameset" && self.open.len() > 1 => {
                self.pop();
                if self.fragment.is_none() && !self.current_is("frameset") {
                    self.mode = Mode::AfterFrameset;
                }
            }
            Token::EndTag { .. } | Token::Doctype { .. } | Token::Eof => {}
        }
    }

    fn after_frameset(&mut self, token: Token) {
        match token {
            Token::Characters(text) => self.insert_only_space(&text),
            Token::Comment(data) => self.insert_comment(data),
            Token::StartTag { ref name, .. } if name == "html" => self.in_body(token),
            Token::StartTag { ref name, .. } if name == "noframes" => self.in_head(token),
            Token::EndTag { name } if name == "html" => self.mode = Mode::AfterAfterFrameset,
            _ => {}
        }
    }

    fn after_after_frameset(&mut self, token: Token) {
        match token {
            Token::Characters(text) => {
                let space: String = text.chars().filter(|c| is_space(*c)).collect();
                self.characters_in_body(&space);
            }
            Token::Comment(data) => self.comment_in_document(data),
            Token::StartTag { ref name, .. } if name == "html" => self.in_body(token),
            Token::StartTag { ref name, .. } if name == "noframes" => self.in_head(token),
            _ => {}
        }
    }

    // ---- Foreign content (§13.2.6.5) ----

    fn insert_foreign(&mut self, tag: Tag, namespace: Namespace) {
        let Tag { name, attrs, self_closing } = tag;
        let mut attrs = attrs.into_vec();
        let mut name = name;
        match namespace {
            Namespace::Svg => {
                name = foreign::adjust_svg_tag_name(name);
                for (n, _) in &mut attrs {
                    *n = foreign::adjust_svg_attribute_name(std::mem::take(n));
                }
            }
            Namespace::MathMl => {
                for (n, _) in &mut attrs {
                    *n = foreign::adjust_mathml_attribute_name(std::mem::take(n));
                }
            }
            Namespace::Html => {}
        }
        self.open_element(name, namespace, attrs);
        if self_closing {
            self.pop();
        }
    }

    fn in_foreign_content(&mut self, token: Token) {
        match token {
            Token::Characters(text) => {
                if self.frameset_ok && !text.chars().all(|c| is_space(c) || c == '\0') {
                    self.frameset_ok = false;
                }
                if text.as_bytes().contains(&0) {
                    self.insert_text(&text.replace('\0', "\u{fffd}"));
                } else {
                    self.insert_text(&text);
                }
            }
            Token::Comment(data) => self.insert_comment(data),
            Token::Doctype { .. } | Token::Eof => {}
            Token::StartTag { name, attrs, self_closing } => {
                if foreign::breaks_out(&name, |a| attrs.contains_key(a)) {
                    self.leave_foreign_content(Token::StartTag { name, attrs, self_closing });
                    return;
                }
                let namespace = self.adjusted_current().map_or(Namespace::Html, |(namespace, ..)| namespace);
                self.insert_foreign(Tag { name, attrs, self_closing }, namespace);
            }
            Token::EndTag { name } if matches!(name.as_str(), "br" | "p") => {
                self.leave_foreign_content(Token::EndTag { name });
            }
            Token::EndTag { name } => {
                step(1);
                match self.open.top_foreign(&name) {
                    Some(at) if Some(at) > self.open.top_in(class::HTML) => self.close_from(at),
                    // Down to a fragment's root, which is an HTML element.
                    _ if self.open.len() > 1 => self.process_in(self.mode, Token::EndTag { name }),
                    _ => {}
                }
            }
        }
    }

    /// Pop the foreign elements down to an integration point or an HTML
    /// element, then process the token by the insertion mode.
    fn leave_foreign_content(&mut self, token: Token) {
        while self
            .current()
            .is_some_and(|e| e.namespace != Namespace::Html && !e.has(class::HTML_POINT | class::MATH_TEXT_POINT))
        {
            self.pop();
        }
        self.process_in(self.mode, token);
    }
}

fn is_hidden_input(tag: &Tag) -> bool {
    tag.attrs.get("type").is_some_and(|t| t.eq_ignore_ascii_case("hidden"))
}
