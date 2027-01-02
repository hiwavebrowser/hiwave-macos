//! The `<style>` sheets of an SVG document that is an image (drawing programs write their fills that way:
//! `<style>.st0{fill:#95BF47}</style><path class="st0" …>`). Each element gets the declarations that match it in its `style`
//! attribute, which the parser reads. An svg in an HTML page is styled by the page's cascade instead.
//!
//! Selectors: type, class, id, `*`, compounds of them, descendants and children. A rule with another one has no effect.

use rustkit_css::{PropertyValue, Stylesheet};
use std::borrow::Cow;

struct Compound<'a> {
    child: bool,
    name: Option<&'a str>,
    ids: Vec<&'a str>,
    classes: Vec<&'a str>,
}

/// A selector, its last compound first, and its specificity.
struct Selector<'a> {
    compounds: Vec<Compound<'a>>,
    weight: (usize, usize, usize),
}

struct Open {
    name: String,
    id: Option<String>,
    classes: Vec<String>,
}

/// `xml` with the rules of its `<style>` elements in the `style` attributes of what they match.
pub(crate) fn with_own_styles(xml: &str) -> Cow<'_, str> {
    if !xml.contains("<style") {
        return Cow::Borrowed(xml);
    }
    let mut css = String::new();
    tokens(xml, |token| {
        if let Token::Style(text) = token {
            css.push_str(&text.replace("<![CDATA[", "").replace("]]>", "").replace("&gt;", ">").replace("&amp;", "&"));
            css.push('\n');
        }
    });
    let Ok(sheet) = Stylesheet::parse(&css) else {
        return Cow::Borrowed(xml);
    };
    let rules: Vec<_> = sheet
        .rules
        .iter()
        .filter(|rule| rule.container.is_empty() && rule.applies_at(300.0, 150.0))
        .flat_map(|rule| rule.selector.split(',').filter_map(selector).map(move |s| (s, rule)))
        .collect();
    if rules.is_empty() {
        return Cow::Borrowed(xml);
    }
    let (mut out, mut copied, mut open) = (String::with_capacity(xml.len() * 2), 0, Vec::<Open>::new());
    tokens(xml, |token| match token {
        Token::End => {
            open.pop();
        }
        Token::Start { at, text, empty } => {
            let value = |name: &str| attribute(text, name).map(|(_, value)| value);
            let name = text[1..].split(|c: char| c.is_whitespace() || c == '/' || c == '>').next().unwrap_or("");
            open.push(Open {
                name: name.to_string(),
                id: value("id"),
                classes: value("class").unwrap_or_default().split_whitespace().map(str::to_string).collect(),
            });
            let mut matched: Vec<_> = rules.iter().filter(|(s, _)| s.matches(&open)).collect();
            if !matched.is_empty() {
                matched.sort_by_key(|(s, _)| s.weight);
                let declared = |important: bool| {
                    matched.iter().flat_map(|(_, rule)| &rule.declarations).filter(move |d| d.important == important).filter_map(|d| match &d.value {
                        PropertyValue::Specified(value) => Some(format!("{}:{};", d.property, value.replace('"', "'"))),
                        _ => None,
                    })
                };
                let (place, own) = attribute(text, "style").unwrap_or((0..0, String::new()));
                let style: String = declared(false).chain([own.replace('"', "'"), ";".to_string()]).chain(declared(true)).collect();
                let behind_name = 1 + name.len();
                out.push_str(&xml[copied..at + behind_name]);
                out.push_str(&format!(" style=\"{style}\""));
                // The element's own one is in it now.
                out.push_str(&text[behind_name..place.start.max(behind_name)]);
                copied = at + place.end.max(behind_name);
            }
            if empty {
                open.pop();
            }
        }
        Token::Style(_) => {}
    });
    out.push_str(&xml[copied..]);
    Cow::Owned(out)
}

/// Where the attribute `name` stands in the start tag `tag`, and its value.
fn attribute(tag: &str, name: &str) -> Option<(std::ops::Range<usize>, String)> {
    let mut at = tag.find(char::is_whitespace)?;
    while let Some((key, value, rest)) = crate::parse_attr(&tag[at..]) {
        let (start, end) = (tag.len() - tag[at..].trim_start().len(), tag.len() - rest.len());
        if key == name {
            return Some((start..end, value));
        }
        at = end;
    }
    None
}

fn is_name(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

fn selector(text: &str) -> Option<Selector<'_>> {
    let mut compounds = Vec::new();
    let (mut weight, mut child) = ((0, 0, 0), false);
    for part in text.split_whitespace().flat_map(|p| p.split_inclusive('>')).flat_map(|p| match p.strip_suffix('>') {
        Some(before) => [before, ">"],
        None => [p, ""],
    }) {
        match part {
            "" => continue,
            ">" if !child && !compounds.is_empty() => child = true,
            ">" => return None,
            _ => {
                let mut c = Compound { child: std::mem::take(&mut child), name: None, ids: Vec::new(), classes: Vec::new() };
                let mut rest = part;
                let end = |s: &str| s.find(['.', '#']).unwrap_or(s.len());
                if !rest.starts_with(['.', '#']) {
                    let (name, after) = rest.split_at(end(rest));
                    if name != "*" {
                        c.name = Some(name);
                        weight.2 += 1;
                    }
                    rest = after;
                }
                while !rest.is_empty() {
                    let (word, after) = rest[1..].split_at(end(&rest[1..]));
                    if rest.starts_with('#') {
                        c.ids.push(word);
                        weight.0 += 1;
                    } else {
                        c.classes.push(word);
                        weight.1 += 1;
                    }
                    rest = after;
                }
                if !c.name.iter().chain(&c.ids).chain(&c.classes).all(|word| is_name(word)) {
                    return None;
                }
                compounds.push(c);
            }
        }
    }
    (!child && !compounds.is_empty()).then(|| {
        compounds.reverse();
        Selector { compounds, weight }
    })
}

impl Selector<'_> {
    /// Whether the innermost of `open` is its subject.
    fn matches(&self, open: &[Open]) -> bool {
        fn from(compounds: &[Compound<'_>], open: &[Open]) -> bool {
            let (Some((c, rest)), Some((e, above))) = (compounds.split_first(), open.split_last()) else {
                return compounds.is_empty();
            };
            if !c.matches(e) {
                return false;
            }
            match rest.is_empty() {
                true => true,
                false if c.child => from(rest, above),
                false => (1..=above.len()).rev().any(|n| from(rest, &above[..n])),
            }
        }
        from(&self.compounds, open)
    }
}

impl Compound<'_> {
    fn matches(&self, e: &Open) -> bool {
        self.name.is_none_or(|n| n == e.name)
            && self.ids.iter().all(|id| e.id.as_deref() == Some(id))
            && self.classes.iter().all(|c| e.classes.iter().any(|own| own == c))
    }
}

enum Token<'a> {
    /// A start tag at a place in the text, and whether it closes itself.
    Start { at: usize, text: &'a str, empty: bool },
    End,
    /// The text of a `<style>` element.
    Style(&'a str),
}

/// The tags of `xml` in order; comments, processing instructions and the doctype are passed over.
fn tokens<'a>(xml: &'a str, mut f: impl FnMut(Token<'a>)) {
    let mut at = 0;
    while let Some(start) = xml[at..].find('<').map(|i| at + i) {
        let rest = &xml[start..];
        let past = |end: &str| rest.find(end).map_or(xml.len(), |i| start + i + end.len());
        at = if rest.starts_with("<!--") {
            past("-->")
        } else if rest.starts_with("<![CDATA[") {
            past("]]>")
        } else if rest.starts_with("<?") {
            past("?>")
        } else if rest.starts_with("<!") {
            match rest.find(['[', '>']).filter(|i| rest[*i..].starts_with('[')) {
                Some(_) => past("]>"),
                None => past(">"),
            }
        } else if rest.starts_with("</") {
            f(Token::End);
            past(">")
        } else {
            let end = tag_end(rest);
            let (text, empty) = (&rest[..end], rest[..end].ends_with("/>"));
            f(Token::Start { at: start, text, empty });
            let behind = start + end;
            let is_style = text[1..].starts_with("style") && text[6..].starts_with(|c: char| c.is_whitespace() || c == '>');
            if is_style && !empty {
                let close = xml[behind..].find("</style").map_or(xml.len(), |i| behind + i);
                f(Token::Style(&xml[behind..close]));
                close
            } else {
                behind
            }
        };
    }
}

/// The length of the tag that `text` begins with: a `>` in a quoted value does not end it.
fn tag_end(text: &str) -> usize {
    let mut quote = None;
    for (i, b) in text.bytes().enumerate() {
        match (quote, b) {
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return i + 1,
            (Some(q), _) if q == b => quote = None,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::with_own_styles;

    fn of(style: &str, body: &str) -> String {
        let out = with_own_styles(&format!("<svg><style>{style}</style>{body}</svg>")).into_owned();
        out[out.find("</style>").unwrap() + 8..].trim_end_matches("</svg>").to_string()
    }

    #[test]
    fn rules_go_into_the_style_attributes_of_what_they_match() {
        assert_eq!(of(".a{fill:red}", r#"<path class="b a" d="M0 0"/>"#), r#"<path style="fill:red;;" class="b a" d="M0 0"/>"#);
        assert_eq!(of(".a{fill:red}", r#"<path class="b"/>"#), r#"<path class="b"/>"#);
        assert_eq!(of("g .a{fill:red}", r#"<g><x><path class="a"/></x></g><path class="a"/>"#), r#"<g><x><path style="fill:red;;" class="a"/></x></g><path class="a"/>"#);
        assert_eq!(of("g>.a{fill:red}", r#"<g><x><path class="a"/></x><path class="a"/></g>"#), r#"<g><x><path class="a"/></x><path style="fill:red;;" class="a"/></g>"#);
        assert_eq!(of("#q{fill:red}path{fill:blue}", r#"<path id="q"/>"#), r#"<path style="fill:blue;fill:red;;" id="q"/>"#);
        assert_eq!(of(".a{fill:url(\"#g\")}", r#"<path class="a"></path>"#), r#"<path style="fill:url('#g');;" class="a"></path>"#);
    }

    #[test]
    fn an_elements_own_style_wins_but_not_over_important() {
        assert_eq!(
            of(".a{fill:red;stroke:red!important}", r#"<path class="a" style="fill:blue;stroke:blue" d=""/>"#),
            r#"<path style="fill:red;fill:blue;stroke:blue;stroke:red;" class="a"  d=""/>"#
        );
    }

    #[test]
    fn what_is_no_plain_sheet_changes_nothing() {
        for xml in ["<svg><path/></svg>", "<svg><style></style><path/></svg>", "<svg><style>.a:hover{fill:red}</style><path class=\"a\"/></svg>", "<svg><style>.a{", "<style", "<svg><style>.a{fill:red}</style><path class='"] {
            assert_eq!(with_own_styles(xml), xml);
        }
        let commented = "<?xml?><!DOCTYPE svg [<!ENTITY a \"<g>\">]><svg><!-- <g class='a'> --><style><![CDATA[.a{fill:red}]]></style><g class='a'/></svg>";
        assert!(with_own_styles(commented).contains("<g style=\"fill:red;;\" class='a'/>"));
        assert!(with_own_styles(commented).contains("<!-- <g class='a'> -->"));
    }
}
