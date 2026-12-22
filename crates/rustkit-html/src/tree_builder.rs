//! HTML tree construction (HTML §13.2.6).
//!
//! `TreeBuilder` owns the stack of open elements and the insertion modes;
//! the sink only makes nodes and puts them where it is told. Section numbers
//! in comments are the standard's.

use crate::foreign::{self, Namespace};
use crate::tokenizer::{content_state, TagAttrs, TextState, Token, Tokenizer};
use crate::{ParseOptions, TreeSink};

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

/// Facts about an element that depend only on its name and namespace, looked
/// up once when it is opened. `search` is not special in Chrome 148.
mod class {
    /// The "special" category (§13.2.4.2).
    pub const SPECIAL: u8 = 1;
    /// Ends the default scope.
    pub const SCOPE: u8 = 2;
    /// Closed by "generate implied end tags".
    pub const IMPLIED_END: u8 = 4;
    /// `table`, `tbody`, `tfoot`, `thead`, `tr`: content is foster-parented.
    pub const TABLE: u8 = 8;
    /// An HTML integration point.
    pub const HTML_POINT: u8 = 16;
    /// A MathML text integration point.
    pub const MATH_TEXT_POINT: u8 = 32;
}

fn classify(name: &str, namespace: Namespace, html_annotation: bool) -> u8 {
    use class::*;
    match namespace {
        Namespace::Html => match name {
            "applet" | "caption" | "html" | "td" | "th" | "marquee" | "object" | "select" | "template" => SPECIAL | SCOPE,
            "table" => SPECIAL | SCOPE | TABLE,
            "tbody" | "tfoot" | "thead" | "tr" => SPECIAL | TABLE,
            "dd" | "dt" | "li" | "p" => SPECIAL | IMPLIED_END,
            "optgroup" | "option" | "rb" | "rp" | "rt" | "rtc" => IMPLIED_END,
            "address" | "area" | "article" | "aside" | "base" | "basefont" | "bgsound" | "blockquote" | "body"
            | "br" | "button" | "center" | "col" | "colgroup" | "details" | "dir" | "div" | "dl" | "embed"
            | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "frame" | "frameset" | "h1" | "h2" | "h3"
            | "h4" | "h5" | "h6" | "head" | "header" | "hgroup" | "hr" | "iframe" | "img" | "input" | "keygen"
            | "link" | "listing" | "main" | "menu" | "meta" | "nav" | "noembed" | "noframes" | "noscript" | "ol"
            | "param" | "plaintext" | "pre" | "script" | "section" | "source" | "style" | "summary"
            | "textarea" | "title" | "track" | "ul" | "wbr" | "xmp" => SPECIAL,
            _ => 0,
        },
        Namespace::Svg if foreign::is_svg_html_integration_point(name) => SPECIAL | SCOPE | HTML_POINT,
        Namespace::MathMl if foreign::is_math_text_integration_point(name) => SPECIAL | SCOPE | MATH_TEXT_POINT,
        Namespace::MathMl if name == "annotation-xml" => SPECIAL | SCOPE | if html_annotation { HTML_POINT } else { 0 },
        _ => 0,
    }
}

/// An entry of the stack of open elements.
#[derive(Clone)]
struct Open<N> {
    node: N,
    name: String,
    namespace: Namespace,
    class: u8,
    /// How many times over the adoption agency nested content in here.
    wrapped: usize,
}

impl<N> Open<N> {
    fn is(&self, name: &str) -> bool {
        self.namespace == Namespace::Html && self.name == name
    }

    fn is_any(&self, names: &[&str]) -> bool {
        self.namespace == Namespace::Html && names.contains(&self.name.as_str())
    }

    fn has(&self, class: u8) -> bool {
        self.class & class != 0
    }
}

/// An entry of the list of active formatting elements (§13.2.4.3).
enum Formatting<N> {
    Marker,
    Element { node: N, name: String, attrs: Vec<(String, String)> },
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

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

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

/// An element that is open where a parse goes on (`TreeBuilder::resume`).
pub struct OpenElement<N> {
    pub node: N,
    pub name: String,
    pub namespace: Namespace,
    pub attrs: Vec<(String, String)>,
}

/// HTML tree builder.
pub struct TreeBuilder<S: TreeSink> {
    sink: S,
    tokenizer: Tokenizer,
    /// The script whose end tag was the last token.
    ended_script: Option<S::NodeId>,
    /// A resumed parse in a document that has a body: opened, not made, when
    /// the head is left.
    body: Option<S::NodeId>,
    mode: Mode,
    /// The mode "text" and "in table text" go back to.
    original_mode: Mode,
    open: Vec<Open<S::NodeId>>,
    active: Vec<Formatting<S::NodeId>>,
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
    form: Option<S::NodeId>,
    scripting: bool,
    declarative_shadow_roots: bool,
    /// The comment token being processed is a processing instruction with
    /// this target.
    instruction: Option<String>,
    /// The state the start tag just processed puts the tokenizer in.
    next_state: Option<TextState>,
}

impl<S: TreeSink> TreeBuilder<S> {
    /// A tree builder for a whole document.
    pub fn new(sink: S, options: ParseOptions) -> Self {
        Self {
            sink,
            tokenizer: Tokenizer::streaming(),
            ended_script: None,
            body: None,
            mode: Mode::Initial,
            original_mode: Mode::InBody,
            open: Vec::new(),
            active: Vec::new(),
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
            instruction: None,
            next_state: None,
        }
    }

    /// A tree builder for a fragment (§13.4). The sink's document stands for
    /// the root `html` element: the fragment's nodes are its children.
    pub fn new_fragment(sink: S, context: FragmentContext, options: ParseOptions) -> Self {
        let mut builder = Self::new(sink, options);
        builder.quirks_mode = context.quirks;
        let root = builder.sink.document();
        builder.open.push(Open {
            node: root,
            name: "html".to_string(),
            namespace: Namespace::Html,
            class: classify("html", Namespace::Html, false),
            wrapped: 0,
        });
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

    /// A tree builder that goes on in a document already built, inside
    /// `open` (the `html` element first): what `document.write` parses with.
    /// `body` is the document's body when it is not among them.
    pub fn resume(
        sink: S,
        open: Vec<OpenElement<S::NodeId>>,
        head: Option<S::NodeId>,
        body: Option<S::NodeId>,
        quirks: QuirksMode,
        options: ParseOptions,
    ) -> Self {
        let mut builder = Self::new(sink, options);
        builder.head = head;
        builder.body = body;
        builder.quirks_mode = quirks;
        builder.frameset_ok = false;
        for OpenElement { node, name, namespace, attrs } in open {
            if namespace == Namespace::Html {
                match name.as_str() {
                    "a" | "b" | "big" | "code" | "em" | "font" | "i" | "nobr" | "s" | "small" | "strike" | "strong"
                    | "tt" | "u" => {
                        builder.active.push(Formatting::Element { node: node.clone(), name: name.clone(), attrs });
                    }
                    "applet" | "marquee" | "object" | "td" | "th" | "caption" => builder.active.push(Formatting::Marker),
                    "form" => builder.form = Some(node.clone()),
                    _ => {}
                }
            }
            let class = classify(&name, namespace, false);
            builder.open.push(Open { node, name, namespace, class, wrapped: 0 });
        }
        builder.reset_insertion_mode();
        builder
    }

    pub fn tokenizer(&mut self) -> &mut Tokenizer {
        &mut self.tokenizer
    }

    pub fn sink(&mut self) -> &mut S {
        &mut self.sink
    }

    /// The open elements, outermost first.
    pub fn open_nodes(&self) -> Vec<S::NodeId> {
        self.open.iter().map(|e| e.node.clone()).collect()
    }

    /// Close the elements at the end of the stack that any next block closes
    /// (`p`, `li` and the like), down to one that `keep` takes.
    pub fn close_implied(&mut self, keep: impl Fn(&S::NodeId) -> bool) {
        while self.current().is_some_and(|e| e.has(class::IMPLIED_END) && !keep(&e.node)) {
            self.pop();
        }
    }

    /// Process an end tag that is not in the input.
    pub fn end_tag(&mut self, name: &str) {
        self.process(Token::EndTag { name: name.to_string() });
        self.flush_text();
    }

    /// Parse the input there is, up to the end tag of a script, which is
    /// answered. `None` when the input is used up.
    pub fn run(&mut self) -> Option<S::NodeId> {
        self.ended_script = None;
        while self.step() {
            if self.ended_script.is_some() {
                break;
            }
        }
        self.flush_text();
        self.ended_script.take()
    }

    /// The end of a resumed parse: the text still waiting for more input goes
    /// in. The document goes on after it, so nothing is closed.
    pub fn end_resumed(&mut self) {
        self.tokenizer.end();
        loop {
            let foreign = self.takes_cdata();
            match self.tokenizer.next_token(foreign) {
                Some(Token::Eof) | None => break,
                Some(token) => self.accept(token),
            }
        }
        if self.mode == Mode::InTableText {
            let text = std::mem::take(&mut self.table_text);
            self.mode = self.original_mode;
            self.insert_table_text(text);
        }
        self.flush_text();
    }

    /// Process one token. False at the end, and when the token is not whole.
    fn step(&mut self) -> bool {
        let foreign = self.takes_cdata();
        let Some(token) = self.tokenizer.next_token(foreign) else { return false };
        let more = token != Token::Eof;
        self.accept(token);
        if let Some(state) = self.next_state.take() {
            self.tokenizer.set_state(state);
        }
        more
    }

    /// Parse `html` to its end.
    pub fn parse(mut self, html: &str) -> S {
        self.tokenizer.feed(html);
        self.tokenizer.end();
        // No start tag was seen, so no end tag closes a raw text context.
        if let Some(state) = self.next_state.take() {
            self.tokenizer.set_state(state);
        }
        while self.step() {}
        self.flush_text();
        self.sink
    }

    /// One token from the tokenizer.
    fn accept(&mut self, mut token: Token) {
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
        // It goes wherever a comment would.
        if let Token::ProcessingInstruction { target, data } = token {
            self.instruction = Some(target);
            token = Token::Comment(data);
        }
        self.process(token);
        self.instruction = None;
    }

    /// The node for a comment token.
    fn make_comment(&mut self, data: String) -> S::NodeId {
        match self.instruction.take() {
            Some(target) => self.sink.create_processing_instruction(target, data),
            None => self.sink.create_comment(data),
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
    fn adjusted_current(&self) -> Option<(Namespace, &str, u8)> {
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

    fn index_of(&self, node: &S::NodeId) -> Option<usize> {
        self.open.iter().rposition(|e| self.sink.same_node(&e.node, node))
    }

    /// Is an element that `target` takes in this scope (§13.2.4.2).
    fn scoped(&self, scope: Scope, target: impl Fn(&Open<S::NodeId>) -> bool) -> bool {
        for entry in self.open.iter().rev() {
            if target(entry) {
                return true;
            }
            let bounds = match scope {
                Scope::Table => entry.is_any(&["html", "table", "template"]),
                _ if entry.has(class::SCOPE) => true,
                Scope::ListItem => entry.is_any(&["ol", "ul"]),
                Scope::Button => entry.is("button"),
                Scope::Default => false,
            };
            if bounds {
                return false;
            }
        }
        false
    }

    fn in_scope(&self, name: &str) -> bool {
        self.scoped(Scope::Default, |e| e.is(name))
    }

    fn in_table_scope(&self, name: &str) -> bool {
        self.scoped(Scope::Table, |e| e.is(name))
    }

    fn has_open_template(&self) -> bool {
        self.open.iter().any(|e| e.is("template"))
    }

    fn pop(&mut self) -> Option<Open<S::NodeId>> {
        (!self.open.is_empty()).then(|| self.close(self.open.len() - 1))
    }

    /// Take the entry at `at` off the stack. How deep its content was wrapped
    /// is now a fact about the content of the one below.
    fn close(&mut self, at: usize) -> Open<S::NodeId> {
        let entry = self.open.remove(at);
        if let Some(below) = at.checked_sub(1).and_then(|i| self.open.get_mut(i)) {
            below.wrapped = below.wrapped.max(entry.wrapped);
        }
        entry
    }

    /// Pop everything from `at` on.
    fn close_from(&mut self, at: usize) {
        while self.open.len() > at {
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
        if self.scoped(Scope::Button, |e| e.is("p")) {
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
        for (i, entry) in self.open.iter().enumerate().rev() {
            let last = i == 0;
            let (name, namespace) = match &self.fragment {
                Some(context) if last => (context.name.as_str(), context.namespace),
                _ => (entry.name.as_str(), entry.namespace),
            };
            if namespace == Namespace::Html {
                match name {
                    "td" | "th" if !last => return Mode::InCell,
                    "tr" => return Mode::InRow,
                    "tbody" | "thead" | "tfoot" => return Mode::InTableBody,
                    "caption" => return Mode::InCaption,
                    "colgroup" => return Mode::InColumnGroup,
                    "table" => return Mode::InTable,
                    "template" => return self.template_modes.last().copied().unwrap_or(Mode::InTemplate),
                    "head" if !last => return Mode::InHead,
                    "body" => return Mode::InBody,
                    "frameset" => return Mode::InFrameset,
                    "html" if self.head.is_none() => return Mode::BeforeHead,
                    "html" => return Mode::AfterHead,
                    _ => {}
                }
            }
        }
        Mode::InBody
    }

    // ---- Inserting nodes (§13.2.6.1) ----

    /// The appropriate place for inserting a node, with an override target
    /// given by its index on the stack.
    fn place_in(&self, target: usize) -> Place<S::NodeId> {
        let entry = &self.open[target];
        if !(self.foster_parenting && entry.has(class::TABLE)) {
            return Place::LastChildOf(entry.node.clone());
        }
        let template = self.open.iter().rposition(|e| e.is("template"));
        let table = self.open.iter().rposition(|e| e.is("table"));
        match (template, table) {
            (Some(template), table) if table.is_none_or(|table| template > table) => {
                Place::LastChildOf(self.open[template].node.clone())
            }
            (_, Some(table)) if self.sink.parent(&self.open[table].node).is_some() => {
                Place::Before(self.open[table].node.clone())
            }
            (_, Some(table)) if table > 0 => Place::LastChildOf(self.open[table - 1].node.clone()),
            _ => Place::LastChildOf(self.open[0].node.clone()),
        }
    }

    fn place(&self) -> Place<S::NodeId> {
        self.place_in(self.open.len() - 1)
    }

    /// Where a new element or comment goes: with more than `MAX_OPEN` elements
    /// open, beside the element it would have gone into. It is still opened,
    /// so the tree gets no deeper. Text, and what is foster-parented, is not
    /// moved.
    fn place_for_node(&self) -> Place<S::NodeId> {
        match self.place() {
            Place::LastChildOf(parent) if self.open.len() > MAX_OPEN => {
                Place::LastChildOf(self.sink.parent(&parent).unwrap_or(parent))
            }
            place => place,
        }
    }

    fn put(&mut self, place: Place<S::NodeId>, node: S::NodeId) {
        self.flush_text();
        match place {
            Place::LastChildOf(parent) => self.sink.append(&parent, node),
            Place::Before(sibling) => self.sink.insert_before(&sibling, node),
        }
    }

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() || self.open.is_empty() {
            return;
        }
        let place = self.place();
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

    fn insert_comment(&mut self, data: String) {
        let place = self.place_for_node();
        let comment = self.make_comment(data);
        self.put(place, comment);
    }

    fn comment_in(&mut self, parent: S::NodeId, data: String) {
        let comment = self.make_comment(data);
        self.put(Place::LastChildOf(parent), comment);
    }

    fn comment_in_document(&mut self, data: String) {
        let document = self.sink.document();
        self.comment_in(document, data);
    }

    /// Insert an element without opening it.
    fn insert_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> S::NodeId {
        let place = self.place_for_node();
        let node = self.sink.create_element(name, namespace, attrs);
        self.put(place, node.clone());
        node
    }

    fn open_element(&mut self, name: String, namespace: Namespace, attrs: Vec<(String, String)>) -> S::NodeId {
        let html_annotation = namespace == Namespace::MathMl
            && name == "annotation-xml"
            && attrs.iter().any(|(n, v)| n == "encoding" && foreign::is_html_annotation_encoding(v));
        let class = classify(&name, namespace, html_annotation);
        let node = self.insert_element(name.clone(), namespace, attrs);
        self.open.push(Open { node: node.clone(), name, namespace, class, wrapped: 0 });
        node
    }

    /// "Insert an HTML element for the token".
    fn insert_html(&mut self, tag: Tag) -> S::NodeId {
        self.open_element(tag.name, Namespace::Html, tag.attrs.into_vec())
    }

    fn insert_implied(&mut self, name: &str) -> S::NodeId {
        self.open_element(name.to_string(), Namespace::Html, Vec::new())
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
        let node = self.insert_html(tag);
        // The Noah's Ark clause: at most three alike after the last marker.
        let mut alike = 0;
        let mut earliest = None;
        for (i, entry) in self.active.iter().enumerate().rev() {
            match entry {
                Formatting::Marker => break,
                Formatting::Element { name: n, attrs: a, .. } => {
                    if *n == name && a.len() == attrs.len() && attrs.iter().all(|x| a.contains(x)) {
                        alike += 1;
                        earliest = Some(i);
                    }
                }
            }
        }
        if let (true, Some(i)) = (alike >= 3, earliest) {
            self.active.remove(i);
        }
        self.active.push(Formatting::Element { node, name, attrs });
    }

    fn clear_active_to_marker(&mut self) {
        while let Some(entry) = self.active.pop() {
            if matches!(entry, Formatting::Marker) {
                break;
            }
        }
    }

    fn active_index_of(&self, node: &S::NodeId) -> Option<usize> {
        self.active.iter().rposition(|e| matches!(e, Formatting::Element { node: n, .. } if self.sink.same_node(n, node)))
    }

    /// The last active element named `name` after the last marker.
    fn active_named(&self, name: &str) -> Option<usize> {
        for (i, entry) in self.active.iter().enumerate().rev() {
            match entry {
                Formatting::Marker => return None,
                Formatting::Element { name: n, .. } if n == name => return Some(i),
                _ => {}
            }
        }
        None
    }

    fn reconstruct_active_formatting(&mut self) {
        let is_open = |b: &Self, i: usize| match &b.active[i] {
            Formatting::Marker => true,
            Formatting::Element { node, .. } => b.index_of(node).is_some(),
        };
        let mut from = self.active.len();
        while from > 0 && !is_open(self, from - 1) {
            from -= 1;
        }
        for i in from..self.active.len() {
            let Formatting::Element { name, attrs, .. } = &self.active[i] else { continue };
            let (name, attrs) = (name.clone(), attrs.clone());
            let new = self.open_element(name, Namespace::Html, attrs);
            if let Formatting::Element { node, .. } = &mut self.active[i] {
                *node = new;
            }
        }
    }

    /// The adoption agency algorithm (§13.2.6.4.7) for an end tag `subject`.
    fn adoption_agency(&mut self, subject: &str) {
        if self.current().is_some_and(|e| e.is(subject) && self.active_index_of(&e.node).is_none()) {
            self.pop();
            return;
        }
        for _ in 0..8 {
            let Some(formatting) = self.active_named(subject) else {
                self.any_other_end_tag(subject);
                return;
            };
            let Formatting::Element { node: element, name, attrs } = &self.active[formatting] else { return };
            let (element, name, attrs) = (element.clone(), name.clone(), attrs.clone());
            let Some(element_at) = self.index_of(&element) else {
                self.active.remove(formatting);
                return;
            };
            // Not in scope: something above it bounds the scope.
            if self.open[element_at + 1..].iter().any(|e| e.has(class::SCOPE)) {
                return;
            }
            let Some(furthest_at) = (element_at + 1..self.open.len()).find(|i| self.open[*i].has(class::SPECIAL)) else {
                self.close_from(element_at);
                self.active.remove(formatting);
                return;
            };
            self.flush_text();
            let furthest = self.open[furthest_at].node.clone();
            let mut bookmark = formatting;
            let mut last = furthest.clone();
            let wrapped = self.open[furthest_at].wrapped;
            let mut at = furthest_at;
            let mut inner = 0;
            loop {
                inner += 1;
                at -= 1;
                if at == element_at {
                    break;
                }
                let mut listed = self.active_index_of(&self.open[at].node);
                if let (true, Some(i)) = (inner > 3, listed) {
                    self.active.remove(i);
                    if i < bookmark {
                        bookmark -= 1;
                    }
                    listed = None;
                }
                let Some(i) = listed else {
                    self.close(at);
                    continue;
                };
                let Formatting::Element { node, name, attrs } = &mut self.active[i] else { continue };
                let clone = self.sink.create_element(name.clone(), Namespace::Html, attrs.clone());
                *node = clone.clone();
                self.open[at].node = clone.clone();
                if self.sink.same_node(&last, &furthest) {
                    bookmark = i + 1;
                }
                self.sink.detach(&last);
                self.sink.append(&clone, last);
                last = clone;
            }
            self.sink.detach(&last);
            let place = self.place_in(element_at - 1);
            self.put(place, last);
            // The clone nests the content of the furthest block one deeper:
            // past the bound the element just ends.
            if wrapped >= MAX_OPEN {
                if let Some(i) = self.active_index_of(&element) {
                    self.active.remove(i);
                }
                self.close(element_at);
                continue;
            }
            if let Some(i) = self.index_of(&furthest) {
                self.open[i].wrapped += 1;
            }
            let clone = self.sink.create_element(name.clone(), Namespace::Html, attrs.clone());
            self.sink.reparent_children(&furthest, &clone);
            self.sink.append(&furthest, clone.clone());
            if let Some(i) = self.active_index_of(&element) {
                self.active.remove(i);
                if i < bookmark {
                    bookmark -= 1;
                }
            }
            let bookmark = bookmark.min(self.active.len());
            self.active.insert(bookmark, Formatting::Element { node: clone.clone(), name: name.clone(), attrs });
            let mut entry = self.close(element_at);
            entry.node = clone;
            if let Some(furthest_at) = self.index_of(&furthest) {
                self.open.insert(furthest_at + 1, entry);
            }
        }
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
        let class = classify("html", Namespace::Html, false);
        self.open.push(Open { node, name: "html".to_string(), namespace: Namespace::Html, class, wrapped: 0 });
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
            Token::StartTag { name, attrs, self_closing } if name == "head" => {
                self.head = Some(self.insert_html(Tag { name, attrs, self_closing }));
                self.mode = Mode::InHead;
                return;
            }
            Token::EndTag { name } if !matches!(name.as_str(), "head" | "body" | "html" | "br") => return,
            Token::Characters(text) => match split_space(&text) {
                (_, "") => return,
                (_, rest) => Token::Characters(rest.to_string()),
            },
            token => token,
        };
        self.head = Some(self.insert_implied("head"));
        self.again_in(Mode::InHead, token);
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
                            Some(root) => {
                                let class = classify("template", Namespace::Html, false);
                                self.open.push(Open { node: root, name: tag.name, namespace: Namespace::Html, class, wrapped: 0 });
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
    /// a child of an element of this parse.
    fn declarative_shadow_root(&mut self, tag: &Tag) -> Option<S::NodeId> {
        let mode = tag.attrs.get("shadowrootmode")?;
        let valid = mode.eq_ignore_ascii_case("open") || mode.eq_ignore_ascii_case("closed");
        // A shadow root has no parent to go beside: none past the bound.
        if !self.declarative_shadow_roots || !valid || !(2..=MAX_OPEN).contains(&self.open.len()) {
            return None;
        }
        self.flush_text();
        let host = self.current()?.node.clone();
        self.sink.attach_declarative_shadow(&host, &tag.attrs)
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
                        self.open_body(tag.attrs.into_vec());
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
                        self.open.push(Open {
                            node: head.clone(),
                            name: "head".to_string(),
                            namespace: Namespace::Html,
                            class,
                            wrapped: 0,
                        });
                        self.in_head(token);
                        if let Some(at) = self.index_of(&head) {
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
        self.open_body(Vec::new());
        self.again_in(Mode::InBody, token);
    }

    fn open_body(&mut self, attrs: Vec<(String, String)>) {
        let Some(node) = self.body.take() else {
            self.open_element("body".to_string(), Namespace::Html, attrs);
            return;
        };
        self.sink.add_attrs_if_missing(&node, attrs);
        let class = classify("body", Namespace::Html, false);
        self.open.push(Open { node, name: "body".to_string(), namespace: Namespace::Html, class, wrapped: 0 });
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
                    let root = self.open[0].node.clone();
                    self.sink.add_attrs_if_missing(&root, tag.attrs.into_vec());
                }
            }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template" | "title" => {
                let Tag { name, attrs, self_closing } = tag;
                self.in_head(Token::StartTag { name, attrs, self_closing });
            }
            "body" => {
                if self.open.get(1).is_some_and(|e| e.is("body")) && !self.has_open_template() {
                    self.frameset_ok = false;
                    let body = self.open[1].node.clone();
                    self.sink.add_attrs_if_missing(&body, tag.attrs.into_vec());
                }
            }
            "frameset" => {
                if self.frameset_ok && self.open.get(1).is_some_and(|e| e.is("body")) {
                    self.flush_text();
                    let body = self.open[1].node.clone();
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
                if let Some(i) = self.active_named("a") {
                    let Formatting::Element { node, .. } = &self.active[i] else { return };
                    let node = node.clone();
                    self.adoption_agency("a");
                    if let Some(i) = self.active_index_of(&node) {
                        self.active.remove(i);
                    }
                    if let Some(i) = self.index_of(&node) {
                        self.close(i);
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
        for i in (0..self.open.len()).rev() {
            let entry = &self.open[i];
            if entry.is_any(names) {
                let name = entry.name.clone();
                self.generate_implied_end_tags(&name);
                self.pop_through(&name);
                return;
            }
            if entry.has(class::SPECIAL) && !entry.is_any(&["address", "div", "p"]) {
                return;
            }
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
                let Some(at) = self.index_of(&form) else { return };
                if self.open[at + 1..].iter().any(|e| e.has(class::SCOPE)) {
                    return;
                }
                self.generate_implied_end_tags("");
                if at < self.open.len() {
                    self.close(at);
                }
            }
            "p" => {
                if !self.scoped(Scope::Button, |e| e.is("p")) {
                    self.insert_implied("p");
                }
                self.close_p();
            }
            "li" => {
                if self.scoped(Scope::ListItem, |e| e.is("li")) {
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
                if self.scoped(Scope::Default, |e| e.is_any(HEADINGS)) {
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
        for i in (0..self.open.len()).rev() {
            if self.open[i].is(name) {
                self.generate_implied_end_tags(name);
                self.close_from(i);
                return;
            }
            if self.open[i].has(class::SPECIAL) {
                return;
            }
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
                if let Some(entry) = self.pop().filter(|e| e.is("script")) {
                    self.ended_script = Some(entry.node);
                }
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
        self.insert_table_text(text);
        self.process(token);
    }

    fn insert_table_text(&mut self, text: String) {
        if text.chars().all(is_space) {
            self.insert_text(&text);
        } else {
            self.foster(Token::Characters(text));
        }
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
        if self.scoped(Scope::Table, |e| e.is_any(&["tbody", "thead", "tfoot"])) {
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
                if self.scoped(Scope::Table, |e| e.is_any(&["td", "th"])) {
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
                if self.has_open_template() {
                    self.close_template();
                    self.process(token);
                }
            }
        }
    }

    fn after_body(&mut self, token: Token) {
        let token = match token {
            Token::Comment(data) => {
                let root = self.open[0].node.clone();
                return self.comment_in(root, data);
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
                for i in (1..self.open.len()).rev() {
                    if self.open[i].namespace == Namespace::Html {
                        return self.process_in(self.mode, Token::EndTag { name });
                    }
                    if self.open[i].name.eq_ignore_ascii_case(&name) {
                        self.close_from(i);
                        return;
                    }
                }
                // Down to a fragment's root, which is an HTML element.
                if self.open.len() > 1 {
                    self.process_in(self.mode, Token::EndTag { name });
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
