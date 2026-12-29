//! A small XML 1.0 + Namespaces parser for `DOMParser` and `XMLHttpRequest.responseXML`.
//!
//! Non-validating: no external DTD is read and an internal one is skipped, so only the five predefined entities and
//! character references resolve. The answers are Chrome 148's (`tools/parity_oracle/xml_parser_cases.json`): the tree up to the
//! first error stays, and the caller puts the `<parsererror>` in it. CDATA becomes a Text node (there is no
//! CDATASection node here).

use std::collections::HashMap;
use std::rc::Rc;

use crate::{attr_map::AttrMap, Document, Node, NodeType};

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
/// Elements open at once. Chromium allows 5000.
const MAX_DEPTH: usize = 2048;
/// Every element holds its namespace name; the total is limited. An SVG of a million elements needs 26 MB.
const MAX_NAMESPACE_BYTES: usize = 64 << 20;

/// Where and why the text is not well-formed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

type Step<T> = Result<T, String>;

struct Parser<'a> {
    text: &'a str,
    at: usize,
    /// Character data read and not in the tree yet, with its parent: the DOM has one node for a run of it.
    pending: Option<(Rc<Node>, String)>,
    namespace_bytes: usize,
}

/// The namespaces in scope by prefix.
type Scope = HashMap<String, String>;
/// What an element's declarations replaced, to put back at its end.
type Undo = Vec<(String, Option<String>)>;

/// The first namespace error. Unlike the others it does not stop the parse (libxml2).
type NamespaceError = Option<(usize, String)>;

struct Open {
    node: Rc<Node>,
    name: String,
    undo: Undo,
}

impl Document {
    /// Parse `text` as XML into `parent`, a detached Document node of this document's node table.
    pub fn parse_xml_into(&self, parent: &Rc<Node>, text: &str) -> Result<(), XmlError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        // XML 1.0 §2.11: every line end reads as a newline.
        let normal;
        let text = if text.contains('\r') {
            normal = text.replace("\r\n", "\n").replace('\r', "\n");
            normal.as_str()
        } else {
            text
        };
        let mut parser = Parser { text, at: 0, pending: None, namespace_bytes: 0 };
        let mut namespace_error = None;
        let failed = match parser.document(self, parent, &mut namespace_error) {
            Err(message) => Some((parser.at, message)),
            Ok(()) => None,
        };
        parser.flush_text(self);
        let first = [namespace_error, failed].into_iter().flatten().min_by_key(|(at, _)| *at);
        match first {
            None => Ok(()),
            Some((at, message)) => {
                let before = text.get(..at).unwrap_or(text);
                let line = before.matches('\n').count() + 1;
                let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
                Err(XmlError { line, column, message })
            }
        }
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(c, ':' | '_')
        || matches!(c as u32,
            0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2FF | 0x370..=0x37D | 0x37F..=0x1FFF | 0x200C..=0x200D
            | 0x2070..=0x218F | 0x2C00..=0x2FEF | 0x3001..=0xD7FF | 0xF900..=0xFDCF | 0xFDF0..=0xFFFD
            | 0x10000..=0xEFFFF)
}

fn is_name_char(c: char) -> bool {
    is_name_start(c)
        || c.is_ascii_digit()
        || matches!(c, '-' | '.' | '\u{B7}')
        || matches!(c as u32, 0x300..=0x36F | 0x203F..=0x2040)
}

fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or("")
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !keep(c)).unwrap_or(rest.len());
        self.at += end;
        rest.get(..end).unwrap_or("")
    }

    /// The text up to `end`, which is consumed.
    fn until(&mut self, end: &str, what: &str) -> Step<&'a str> {
        let rest = self.rest();
        let Some((inside, _)) = rest.split_once(end) else {
            self.at = self.text.len();
            return Err(format!("{what} not terminated"));
        };
        if let Some(bad) = inside.find(|c| !is_char(c)) {
            self.at += bad;
            return Err("PCDATA invalid Char value".into());
        }
        self.at += inside.len() + end.len();
        Ok(inside)
    }

    fn name(&mut self) -> Step<&'a str> {
        if !self.peek().is_some_and(is_name_start) {
            return Err("StartTag: invalid element name".into());
        }
        Ok(self.take_while(is_name_char))
    }

    fn push_text(&mut self, parent: &Rc<Node>, text: &str) {
        self.pending.get_or_insert_with(|| (parent.clone(), String::new())).1.push_str(text);
    }

    /// Put the text read so far in the tree: another kind of node, or an element's end, comes next.
    fn flush_text(&mut self, doc: &Document) {
        if let Some((parent, text)) = self.pending.take().filter(|(_, text)| !text.is_empty()) {
            parent.append_child(doc.create_node(NodeType::Text(text)));
        }
    }

    fn document(&mut self, doc: &Document, root: &Rc<Node>, namespace_error: &mut NamespaceError) -> Step<()> {
        if self.rest().starts_with("<?xml") && self.rest().get(5..).is_some_and(|r| r.starts_with(is_space)) {
            self.until("?>", "XML declaration")?;
        }
        let mut stack: Vec<Open> = Vec::new();
        let mut scope: Scope = HashMap::from([("xml".to_string(), XML_NS.to_string())]);
        let mut root_seen = false;
        loop {
            let parent = stack.last().map_or(root, |open| &open.node).clone();
            if stack.is_empty() {
                self.take_while(is_space);
                if self.rest().is_empty() {
                    return if root_seen { Ok(()) } else { Err("Document is empty".into()) };
                }
                if self.peek() != Some('<') {
                    return Err(if root_seen { "Extra content at the end of the document" } else { "Start tag expected, '<' not found" }.into());
                }
            } else if self.rest().is_empty() {
                let name = stack.last().map_or("", |open| open.name.as_str());
                return Err(format!("Premature end of data in tag {name}"));
            }
            if self.peek() != Some('<') {
                let text = self.text_run()?;
                self.push_text(&parent, &text);
                continue;
            }
            if self.eat("<![CDATA[") {
                if stack.is_empty() {
                    return Err("StartTag: invalid element name".into());
                }
                let data = self.until("]]>", "CData section")?;
                self.push_text(&parent, data);
                continue;
            }
            self.flush_text(doc);
            if self.eat("<!--") {
                let data = self.until("--", "Comment")?;
                if !self.eat(">") {
                    return Err("Double hyphen within comment".into());
                }
                parent.append_child(doc.create_node(NodeType::Comment(data.to_string())));
            } else if self.eat("<?") {
                let target = self.name()?;
                if target.eq_ignore_ascii_case("xml") {
                    return Err("XML declaration allowed only at the start of the document".into());
                }
                let data = self.until("?>", "Processing instruction")?.trim_start_matches(is_space);
                parent.append_child(doc.create_node(NodeType::ProcessingInstruction { target: target.to_string(), data: data.to_string() }));
            } else if self.rest().starts_with("<!DOCTYPE") {
                if root_seen || root.children().iter().any(|n| matches!(n.node_type, NodeType::DocumentType { .. })) {
                    return Err("Misplaced DOCTYPE declaration".into());
                }
                let doctype = self.doctype()?;
                parent.append_child(doc.create_node(doctype));
            } else if self.eat("</") {
                let name = self.name()?;
                self.take_while(is_space);
                let Some(open) = stack.pop() else { return Err("Extra content at the end of the document".into()) };
                if open.name != name {
                    return Err(format!("Opening and ending tag mismatch: {} and {name}", open.name));
                }
                if !self.eat(">") {
                    return Err("expected '>'".into());
                }
                restore(&mut scope, open.undo);
            } else {
                if root_seen && stack.is_empty() {
                    return Err("Extra content at the end of the document".into());
                }
                let start = self.at;
                self.at += 1;
                let name = self.name()?.to_string();
                let (attributes, empty) = self.attributes()?;
                let undo = declare(&attributes, &mut scope);
                let namespace = namespace_of(&name, &scope).unwrap_or_else(|prefix| {
                    namespace_error.get_or_insert((start, format!("Namespace prefix {prefix} on {name} is not defined")));
                    String::new()
                });
                for (attr, _) in attributes.iter() {
                    if let Some(prefix) = unknown_prefix(attr, &scope) {
                        // Chrome drops the whole start tag: its error comes before the element.
                        return Err(format!("Namespace prefix {prefix} for {attr} on {name} is not defined"));
                    }
                }
                self.namespace_bytes = self.namespace_bytes.saturating_add(namespace.len());
                if self.namespace_bytes > MAX_NAMESPACE_BYTES {
                    return Err("Namespace names too long for this many elements".into());
                }
                let node = doc.create_node(NodeType::Element { tag_name: name.clone(), namespace, attributes });
                parent.append_child(node.clone());
                root_seen = true;
                if !empty {
                    if stack.len() >= MAX_DEPTH {
                        return Err(format!("Excessive depth in document: {MAX_DEPTH}"));
                    }
                    stack.push(Open { node, name, undo });
                } else {
                    restore(&mut scope, undo);
                }
            }
        }
    }

    /// Character data up to the next `<`.
    fn text_run(&mut self) -> Step<String> {
        let mut out = String::new();
        loop {
            let plain = self.take_while(|c| is_char(c) && !matches!(c, '<' | '&' | ']'));
            out.push_str(plain);
            match self.peek() {
                None | Some('<') => return Ok(out),
                Some('&') => out.push(self.reference()?),
                Some(']') => {
                    if self.rest().starts_with("]]>") {
                        return Err("Sequence ']]>' not allowed in content".into());
                    }
                    self.at += 1;
                    out.push(']');
                }
                Some(_) => return Err("PCDATA invalid Char value".into()),
            }
        }
    }

    /// `&name;` or `&#n;`, at the `&`.
    fn reference(&mut self) -> Step<char> {
        let rest = self.rest().get(1..).unwrap_or("");
        // The longest valid reference is short; do not scan the whole text for a `;`.
        let end = rest.char_indices().take(64).find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '#' | '_' | '-' | '.' | ':')));
        let name = match end {
            Some((end, ';')) if end > 0 => rest.get(..end).unwrap_or(""),
            _ => return Err("xmlParseEntityRef: no name".into()),
        };
        let value = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let Some(number) = name.strip_prefix('#') else {
                    return Err(format!("Entity '{name}' not defined"));
                };
                let code = match number.strip_prefix('x') {
                    Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(hex, 16).ok(),
                    None if number.bytes().all(|b| b.is_ascii_digit()) => number.parse().ok(),
                    _ => None,
                };
                match code.and_then(char::from_u32).filter(|c| is_char(*c)) {
                    Some(c) => c,
                    None => return Err("xmlParseCharRef: invalid value".into()),
                }
            }
        };
        self.at += name.len() + 2;
        Ok(value)
    }

    /// The attributes of a start tag and its end: `true` for `/>`.
    fn attributes(&mut self) -> Step<(AttrMap, bool)> {
        let mut attributes = AttrMap::new();
        loop {
            let spaced = !self.take_while(is_space).is_empty();
            if self.eat("/>") {
                return Ok((attributes, true));
            }
            if self.eat(">") {
                return Ok((attributes, false));
            }
            if !spaced || self.rest().is_empty() {
                return Err("attributes construct error".into());
            }
            let name = self.name().map_err(|_| "attributes construct error".to_string())?.to_string();
            self.take_while(is_space);
            if !self.eat("=") {
                return Err(format!("Specification mandates value for attribute {name}"));
            }
            self.take_while(is_space);
            let quote = match self.peek() {
                Some(q @ ('"' | '\'')) => q,
                _ => return Err("AttValue: \" or ' expected".into()),
            };
            self.at += 1;
            let mut value = String::new();
            loop {
                let plain = self.take_while(|c| is_char(c) && !matches!(c, '<' | '&') && !is_space(c) && c != quote);
                value.push_str(plain);
                match self.peek() {
                    Some(c) if c == quote => break,
                    // Attribute-value normalization (XML 1.0 §3.3.3).
                    Some(c) if is_space(c) => {
                        self.at += 1;
                        value.push(' ');
                    }
                    Some('&') => value.push(self.reference()?),
                    Some('<') => return Err("Unescaped '<' not allowed in attributes values".into()),
                    Some(_) => return Err("invalid character in attribute value".into()),
                    None => return Err("AttValue: ' expected".into()),
                }
            }
            self.at += 1;
            if attributes.get(&name).is_some() {
                return Err(format!("Attribute {name} redefined"));
            }
            attributes.insert(name, value);
        }
    }

    fn doctype(&mut self) -> Step<NodeType> {
        self.at += "<!DOCTYPE".len();
        self.take_while(is_space);
        let name = self.name()?.to_string();
        self.take_while(is_space);
        let (mut public_id, mut system_id) = (String::new(), String::new());
        if self.eat("PUBLIC") {
            public_id = self.literal()?;
            system_id = self.literal()?;
        } else if self.eat("SYSTEM") {
            system_id = self.literal()?;
        }
        self.take_while(is_space);
        if self.eat("[") {
            // Skipped, quoted text and comments whole.
            loop {
                self.take_while(|c| !matches!(c, ']' | '"' | '\'' | '<'));
                if self.eat("]") {
                    break;
                } else if self.eat("<!--") {
                    self.until("-->", "Comment")?;
                } else if self.eat("<") {
                    // A declaration's start: its quoted text comes next.
                } else if self.eat("\"") {
                    self.until("\"", "Entity value")?;
                } else if self.eat("'") {
                    self.until("'", "Entity value")?;
                } else {
                    return Err("DOCTYPE improperly terminated".into());
                }
            }
            self.take_while(is_space);
        }
        if !self.eat(">") {
            return Err("DOCTYPE improperly terminated".into());
        }
        Ok(NodeType::DocumentType { name, public_id, system_id })
    }

    fn literal(&mut self) -> Step<String> {
        self.take_while(is_space);
        for quote in ["\"", "'"] {
            if self.eat(quote) {
                return self.until(quote, "SystemLiteral").map(str::to_string);
            }
        }
        Err("SystemLiteral \" or ' expected".into())
    }
}

/// Bring the element's `xmlns` declarations into `scope`; what they replaced.
fn declare(attributes: &AttrMap, scope: &mut Scope) -> Undo {
    let mut undo = Vec::new();
    for (name, value) in attributes.iter() {
        let prefix = if name == "xmlns" { "" } else if let Some(p) = name.strip_prefix("xmlns:") { p } else { continue };
        undo.push((prefix.to_string(), scope.insert(prefix.to_string(), value.clone())));
    }
    undo
}

fn restore(scope: &mut Scope, undo: Undo) {
    for (prefix, before) in undo {
        match before {
            Some(value) => scope.insert(prefix, value),
            None => scope.remove(&prefix),
        };
    }
}

/// An element name's namespace (empty: none), or its undeclared prefix.
fn namespace_of(name: &str, scope: &Scope) -> Result<String, String> {
    match name.split_once(':') {
        None => Ok(scope.get("").cloned().unwrap_or_default()),
        Some((prefix, _)) => scope.get(prefix).cloned().ok_or_else(|| prefix.to_string()),
    }
}

/// An attribute's prefix when no declaration in scope names it.
fn unknown_prefix<'n>(attr: &'n str, scope: &Scope) -> Option<&'n str> {
    let (prefix, _) = attr.split_once(':')?;
    (prefix != "xmlns" && !scope.contains_key(prefix)).then_some(prefix)
}
