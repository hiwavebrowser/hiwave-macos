//! What HTML's presentational attributes say, as declarations above the UA sheet and below the page's (HTML §15.3):
//! `align`, `bgcolor`, `<font>`, `nowrap`, `<br clear>` and the like, which older pages and mails are written with; the
//! quirks that a page without a doctype adds for tables; and blocks aligned by `<center>` and `align`.
//! Chrome's answers: tools/parity_oracle/attribute_hint_cases.json.
//!
//! LIMITS: `<body link>`, `<table rules>` and `frame`, `<marquee>`, `<caption align>` are not read.

use crate::style_share::{html_dimension, html_legacy_color};
use rustkit_css::{ComputedStyle, Display, Float, Length, Position, TextAlign};

pub(crate) fn attribute_hints(tag: &str, attributes: &rustkit_dom::AttrMap, out: &mut Vec<(&'static str, String)>) {
    if attributes.is_empty() && tag != "nobr" {
        return;
    }
    let attr = |name: &str| attributes.get(name).map(|v| v.trim());
    let word = |name: &str| attr(name).map(str::to_ascii_lowercase);
    let number = |name: &str| attr(name).and_then(|v| html_dimension(v, false));
    let color = |name: &str| attr(name).filter(|v| !v.is_empty()).map(html_legacy_color);
    let mut say = |property: &'static str, value: Option<String>| out.extend(value.map(|v| (property, v)));
    if matches!(tag, "body" | "table" | "tr" | "tbody" | "thead" | "tfoot") {
        say("background-color", color("bgcolor"));
    }
    if matches!(tag, "body" | "table" | "tr" | "tbody" | "thead" | "tfoot" | "td" | "th") {
        let image = attr("background").filter(|v| !v.is_empty() && !v.contains(['"', '\\', '\n']));
        say("background-image", image.map(|v| format!("url(\"{v}\")")));
    }
    match tag {
        "body" => {
            say("color", color("text"));
            say("margin-left", number("leftmargin"));
            say("margin-right", number("rightmargin"));
            say("margin-top", number("topmargin"));
            say("margin-bottom", number("bottommargin"));
        }
        "font" => {
            say("color", color("color"));
            say("font-size", attr("size").and_then(font_size).map(str::to_string));
            say("font-family", attr("face").filter(|v| !v.is_empty()).map(str::to_string));
        }
        "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "tbody" | "thead" | "tfoot" | "td" | "th" => {
            let align = word("align");
            // A heading aligns its text only.
            let heading = tag.starts_with('h');
            say("text-align", match align.as_deref() {
                Some("center" | "middle") if heading => Some("center".into()),
                Some(side @ ("left" | "right")) if heading => Some(side.into()),
                Some("center" | "middle") => Some("-webkit-center".into()),
                Some("left") => Some("-webkit-left".into()),
                Some("right") => Some("-webkit-right".into()),
                Some("justify") => Some("justify".into()),
                _ => None,
            });
            if matches!(tag, "td" | "th") {
                say("white-space", attr("nowrap").map(|_| "nowrap".into()));
            } else if tag.starts_with('t') {
                say("vertical-align", word("valign").filter(|v| matches!(v.as_str(), "top" | "middle" | "bottom" | "baseline")));
            }
            if tag == "tr" {
                say("height", number("height"));
            }
        }
        "table" => say("border-color", color("bordercolor")),
        "br" => say("clear", match word("clear").as_deref() {
            Some(side @ ("left" | "right")) => Some(side.into()),
            Some("all" | "both") => Some("both".into()),
            _ => None,
        }),
        "hr" => rule_hints(&attr, &mut say),
        "nobr" => say("white-space", Some("nowrap".into())),
        "textarea" => say("white-space", word("wrap").filter(|v| v == "off").map(|_| "pre".into())),
        "abbr" | "acronym" => say("text-decoration", attr("title").map(|_| "underline dotted".into())),
        "img" | "iframe" | "embed" | "object" | "input" => {
            if tag == "input" && word("type").as_deref() != Some("image") {
                return;
            }
            let align = word("align");
            match align.as_deref() {
                Some(side @ ("left" | "right")) => say("float", Some(side.into())),
                Some(other) => say("vertical-align", match other {
                    "top" => Some("top".into()),
                    "texttop" => Some("text-top".into()),
                    "middle" | "center" | "absmiddle" | "abscenter" => Some("middle".into()),
                    "absbottom" => Some("bottom".into()),
                    "bottom" | "baseline" => Some("baseline".into()),
                    _ => None,
                }),
                None => {}
            }
            for (name, sides) in [("hspace", ["margin-left", "margin-right"]), ("vspace", ["margin-top", "margin-bottom"])] {
                sides.into_iter().for_each(|side| say(side, number(name)));
            }
            if matches!(tag, "img" | "input") {
                if let Some(width) = number("border") {
                    say("border-width", Some(width));
                    say("border-style", Some("solid".into()));
                }
            }
        }
        _ => {}
    }
}

/// `<hr width size color noshade align>`. Its `size` counts its borders.
fn rule_hints<'a>(attr: &dyn Fn(&str) -> Option<&'a str>, say: &mut dyn FnMut(&'static str, Option<String>)) {
    say("width", attr("width").and_then(|v| html_dimension(v, true)));
    let color = attr("color").filter(|v| !v.is_empty()).map(html_legacy_color);
    if color.is_some() || attr("noshade").is_some() {
        say("border-style", Some("solid".into()));
        let color = color.unwrap_or_else(|| "gray".into());
        say("background-color", Some(color.clone()));
        say("border-color", Some(color));
    }
    match attr("size").and_then(|v| v.parse::<u32>().ok()) {
        Some(0 | 1) => say("border-bottom-width", Some("0px".into())),
        Some(size) => say("height", Some(format!("{}px", size.min(10_000) - 2))),
        None => {}
    }
    let (left, right) = match attr("align").map(str::to_ascii_lowercase).as_deref() {
        Some("left") => ("0px", "auto"),
        Some("right") => ("auto", "0px"),
        Some(_) => ("auto", "auto"),
        None => return,
    };
    say("margin-left", Some(left.into()));
    say("margin-right", Some(right.into()));
}

/// HTML's "rules for parsing a legacy font size": 1 to 7, or so many steps from 3.
fn font_size(value: &str) -> Option<&'static str> {
    let (steps, digits) = match value.as_bytes().first()? {
        b'+' => (1, &value[1..]),
        b'-' => (-1, &value[1..]),
        _ => (0, value),
    };
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let n: i32 = digits[..end].parse().ok()?;
    let size = if steps == 0 { n } else { n.min(10).saturating_mul(steps) + 3 };
    Some(["x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large"][size.clamp(1, 7) as usize - 1])
}

thread_local! {
    /// The document being styled has no doctype, or one that asks for quirks (`NameScope::install`).
    static QUIRKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Sets whether the document being styled is in quirks mode; answers what was set.
pub(crate) fn set_quirks(on: bool) -> bool {
    QUIRKS.with(|q| q.replace(on))
}

/// Chromium's quirks.css: a table does not inherit what its text looks like.
pub(crate) fn quirky_table(style: &mut ComputedStyle) {
    if !QUIRKS.with(|q| q.get()) {
        return;
    }
    let initial = ComputedStyle::new();
    style.copy_font_size_from(&initial);
    style.font_weight = initial.font_weight;
    style.font_style = initial.font_style;
    style.line_height = initial.line_height;
    style.white_space = initial.white_space;
    style.text_align = TextAlign::Start;
    style.text_align_blocks = false;
}

/// `text-align: -webkit-center` and `-webkit-right` of a block align the blocks in it too: those with no margins of their
/// own take the free width at that side. Once the cascade of the child is done.
pub(crate) fn align_as_block(style: &mut ComputedStyle, parent: Option<&ComputedStyle>) {
    let Some(parent) = parent.filter(|p| p.text_align_blocks) else {
        return;
    };
    let in_block_flow = !parent.display.is_flex()
        && !parent.display.is_grid()
        && matches!(style.display, Display::Block | Display::Flex | Display::Grid | Display::Table)
        && style.float == Float::None
        && !matches!(style.position, Position::Absolute | Position::Fixed);
    let none = |l: &Length| matches!(l, Length::Zero | Length::Px(0.0));
    if !in_block_flow || !none(&style.margin_left) || !none(&style.margin_right) {
        return;
    }
    match parent.text_align {
        TextAlign::Center => (style.margin_left, style.margin_right) = (Length::Auto, Length::Auto),
        TextAlign::Right => style.margin_left = Length::Auto,
        _ => {}
    }
}
