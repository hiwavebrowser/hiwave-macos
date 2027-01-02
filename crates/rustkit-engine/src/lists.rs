//! css-lists-3: the markers of list items, and the counters `content` and markers print. A box is
//! built without its numbers; `number_tree` writes them over the whole tree once every box is there,
//! because a box that comes or goes renumbers the ones after it.

use super::*;
use rustkit_css::content::{Piece, Quotes};
use rustkit_css::lists::{counter_text, CounterList, ListStyleType};
use rustkit_css::DisplayModifier;
use rustkit_layout::{ListMarker, MarkerKind};
use std::collections::{HashMap, HashSet};

/// The names presentational hints use for what CSS has no property for. Not identifiers, so no
/// author declaration has them.
pub(crate) const HINT_START: &str = "<list start>";
pub(crate) const HINT_REVERSED: &str = "<list reversed>";
pub(crate) const HINT_VALUE: &str = "<list value>";
pub(crate) const HINT_DETAILS: &str = "<details open>";
pub(crate) const HINT_SUMMARY: &str = "<details summary>";

/// HTML §15.3.7 (`type`, `start`, `reversed`, `value`) and §15.5.3 (`<details>`): what the element's
/// attributes and place say about lists, as hints.
pub(crate) fn list_hints(
    tag: &str,
    attributes: &rustkit_dom::AttrMap,
    first_of_type: bool,
    out: &mut Vec<(&'static str, String)>,
) {
    let integer = |name: &str| attributes.get(name).and_then(|v| html_integer(v));
    match tag {
        "ol" | "ul" | "li" => {
            if let Some(kind) = attributes.get("type").and_then(|t| type_attribute(tag, t.trim())) {
                out.push(("list-style-type", kind.to_string()));
            }
            match tag {
                "ol" => {
                    if let Some(n) = integer("start") {
                        out.push((HINT_START, n.to_string()));
                    }
                    if attributes.contains_key("reversed") {
                        out.push((HINT_REVERSED, String::new()));
                    }
                }
                "li" => {
                    if let Some(n) = integer("value") {
                        out.push((HINT_VALUE, n.to_string()));
                    }
                }
                _ => {}
            }
        }
        "details" => out.push((HINT_DETAILS, attributes.contains_key("open").to_string())),
        "summary" if first_of_type => out.push((HINT_SUMMARY, String::new())),
        _ => {}
    }
}

fn type_attribute(tag: &str, value: &str) -> Option<&'static str> {
    let numbers = match value {
        "1" => Some("decimal"),
        "a" => Some("lower-alpha"),
        "A" => Some("upper-alpha"),
        "i" => Some("lower-roman"),
        "I" => Some("upper-roman"),
        _ => None,
    };
    let shapes = match value.to_ascii_lowercase().as_str() {
        "disc" => Some("disc"),
        "circle" => Some("circle"),
        "square" => Some("square"),
        "none" => Some("none"),
        _ => None,
    };
    match tag {
        "ol" => numbers,
        "ul" => shapes,
        _ => numbers.or(shapes),
    }
}

/// HTML's rules for parsing integers: leading white space, a sign, digits; the rest is ignored.
fn html_integer(value: &str) -> Option<i32> {
    let v = value.trim_start();
    let digits = v.strip_prefix(['-', '+']).unwrap_or(v);
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let n: i32 = digits[..end].parse().ok()?;
    Some(if v.starts_with('-') { -n } else { n })
}

/// Apply one of this module's hints; false for another property. `parent` is the parent's style.
pub(crate) fn apply_hint(style: &mut ComputedStyle, parent: Option<&ComputedStyle>, name: &str, value: &str) -> bool {
    let hints = &mut style.list_hints;
    match name {
        HINT_START => hints.start = value.parse().ok(),
        HINT_REVERSED => hints.reversed = true,
        HINT_VALUE => hints.value = value.parse().ok(),
        HINT_DETAILS => hints.details_open = Some(value == "true"),
        HINT_SUMMARY => {
            if let Some(open) = parent.and_then(|p| p.list_hints.details_open) {
                summary_style(style, open);
            }
        }
        _ => return false,
    }
    true
}

/// Chrome's `details > summary:first-of-type`: a list item that counts nothing.
pub(crate) fn summary_style(style: &mut ComputedStyle, open: bool) {
    style.display = rustkit_css::Display::Block;
    style.display_modifier = DisplayModifier::ListItem;
    style.counter_increment = Some(Arc::from([(Arc::from("list-item"), 0)]));
    let name = if open { "disclosure-open" } else { "disclosure-closed" };
    style.list_style_type = ListStyleType::Named(name.into());
    style.list_style_inside = true;
}

/// The UA sheet's `list-style-type` for a list element: by how many lists it is in.
pub(crate) fn enter_list(style: &mut ComputedStyle, parent: Option<&ComputedStyle>, tag: &str) {
    let outer = parent.map_or(0, |p| p.list_depth);
    style.list_depth = (outer + 1).min(3);
    style.list_hints.is_list = true;
    style.list_style_type = match (tag, outer) {
        ("ol", _) => ListStyleType::Named("decimal".into()),
        (_, 0) => ListStyleType::Disc,
        (_, 1) => ListStyleType::Named("circle".into()),
        _ => ListStyleType::Named("square".into()),
    };
}

/// `value` at its white space outside strings and functions.
fn tokens(value: &str) -> Vec<&str> {
    let (mut out, mut from, mut depth, mut quote, mut escaped) = (Vec::new(), None, 0usize, None, false);
    for (i, c) in value.char_indices() {
        let inside = depth > 0 || quote.is_some();
        match (quote, c) {
            _ if escaped => escaped = false,
            (_, '\\') => escaped = true,
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            _ => {}
        }
        if !inside && c.is_whitespace() {
            out.extend(from.take().map(|start| &value[start..i]));
        } else if from.is_none() {
            from = Some(i);
        }
    }
    out.extend(from.map(|start| &value[start..]));
    out
}

/// `list-style`: a type, a position and an image in any order; `None` when invalid.
pub(crate) fn parse_list_style(value: &str) -> Option<(ListStyleType, bool, Option<Arc<str>>)> {
    let (mut kind, mut inside, mut image, mut nones) = (None, None, None, 0);
    for token in tokens(value) {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "none" => nones += 1,
            "inside" | "outside" if inside.is_none() => inside = Some(lower == "inside"),
            _ if image.is_none() && parse_list_image(token).is_some() => image = parse_list_image(token),
            _ if kind.is_none() => kind = Some(ListStyleType::parse(token)?),
            _ => return None,
        }
    }
    // Each `none` is the type's or the image's, whichever is not given (css-lists-3 §3.4).
    if nones > usize::from(kind.is_none()) + usize::from(image.is_none()) || value.trim().is_empty() {
        return None;
    }
    let kind = kind.unwrap_or(if nones > 0 { ListStyleType::None } else { ListStyleType::Disc });
    Some((kind, inside.unwrap_or(false), image.flatten()))
}

/// `list-style-image`: `Some(Some(url))`, `Some(None)` for a gradient (valid, not drawn as a marker).
pub(crate) fn parse_list_image(value: &str) -> Option<Option<Arc<str>>> {
    let v = value.trim();
    if v.get(..4).is_some_and(|h| h.eq_ignore_ascii_case("url(")) {
        return rustkit_css::mask::parse_css_url(v).map(|u| Some(u.into()));
    }
    parse_gradient(v).map(|_| None)
}

impl layout_ctx::LayoutCtx {
    /// Give `item`'s box its marker, when its style shows one. `own` is its `::marker` style.
    pub(crate) fn add_list_marker(item: &mut LayoutBox, own: Option<ComputedStyle>) {
        if item.style.display_modifier != DisplayModifier::ListItem {
            return;
        }
        if own.as_ref().is_some_and(|s| s.content_none) {
            return;
        }
        let style = &item.style;
        let content = own.as_ref().and_then(|s| s.content.clone());
        let image = style.list_style_image.as_ref().filter(|_| content.is_none() && !style.list_style_inside);
        let kind = match (content, image) {
            (Some(text), _) => MarkerKind::Text(text),
            (None, Some(url)) => MarkerKind::Image(url.to_string()),
            (None, None) => match style.list_style_type.symbol() {
                Some(symbol) => MarkerKind::Symbol(symbol),
                None => match style.list_style_type.marker_text(0) {
                    Some(text) => MarkerKind::Text(text),
                    None => return,
                },
            },
        };
        let marker = ListMarker::new(kind, own.map(Box::new));
        if style.list_style_inside {
            let mut inside = marker.into_inside_box(&item.style.clone());
            inside.inside_marker = true;
            item.children.insert(0, inside);
        } else {
            item.list_marker = Some(Box::new(marker));
        }
    }
}

/// One counter in scope: the box whose children it is for (its creator's parent), and its value.
struct Counter {
    scope: usize,
    value: i32,
    /// `<ol reversed>`: its items count down.
    down: bool,
}

/// The items of one list element, or of no list. Their markers are numbered apart from the
/// `list-item` counter, as in Chrome 148: `<li value>` moves the markers and not the counter, and an
/// `ol`'s own `counter-reset` moves the counter and not the markers.
struct Items {
    /// The number before the first item's.
    last: i32,
    step: i32,
}

struct Numbering {
    counters: HashMap<Arc<str>, Vec<Counter>>,
    lists: Vec<Items>,
    seen: HashSet<usize>,
    next_scope: usize,
    /// How many quotes are open.
    quote_depth: usize,
}

const LIST_ITEM: &str = "list-item";

/// Whether anything under `b` counts or is numbered.
fn counts(b: &LayoutBox) -> bool {
    let s = &b.style;
    s.display_modifier == DisplayModifier::ListItem
        || s.content_counters.is_some()
        || s.counter_reset.is_some()
        || b.children.iter().any(counts)
}

/// The text of `pieces` before any counter or the depth of quotes is known: each counter is 0, and
/// every quote is shown.
pub(crate) fn unnumbered(pieces: &[Piece], quotes: &Quotes) -> String {
    let mut depth = pieces.iter().filter(|p| matches!(p, Piece::CloseQuote { .. })).count();
    text_of(&HashMap::new(), pieces, quotes, &mut depth)
}

/// The text of `pieces` with `counters` in scope (one that is not is 0), `depth` quotes deep.
fn text_of(
    counters: &HashMap<Arc<str>, Vec<Counter>>, pieces: &[Piece], quotes: &Quotes, depth: &mut usize,
) -> String {
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Counter { name, separator, style } => {
                let values = counters.get(name).map(Vec::as_slice).unwrap_or(&[]);
                match (separator, values.last()) {
                    (_, None) => out.push_str(&counter_text(0, style)),
                    (None, Some(c)) => out.push_str(&counter_text(c.value, style)),
                    (Some(separator), _) => {
                        let shown: Vec<String> = values.iter().map(|c| counter_text(c.value, style)).collect();
                        out.push_str(&shown.join(&**separator));
                    }
                }
            }
            Piece::OpenQuote { shown } => {
                if *shown {
                    out.push_str(quotes.pair(*depth).0);
                }
                *depth += 1;
            }
            // One that closes nothing shows nothing.
            Piece::CloseQuote { shown } => {
                if *depth > 0 {
                    *depth -= 1;
                    if *shown {
                        out.push_str(quotes.pair(*depth).1);
                    }
                }
            }
        }
    }
    out
}

/// `text` without the edge spaces `edge_spaces::settle` took from `shown`, the run it is for.
fn edged_as(text: &str, shown: &str) -> String {
    let text = if shown.starts_with(' ') { text } else { text.trim_start_matches(' ') };
    let text = if shown.ends_with(' ') { text } else { text.trim_end_matches(' ') };
    text.to_string()
}

/// Write the number of every list marker and counter of `root`'s tree.
pub(crate) fn number_tree(root: &mut LayoutBox) {
    if counts(root) {
        let lists = vec![Items { last: 0, step: 1 }];
        Numbering { counters: HashMap::new(), lists, seen: HashSet::new(), next_scope: 0, quote_depth: 0 }.children(root);
    }
}

impl Numbering {
    /// The children of an element's box, whose counters end with it.
    fn children(&mut self, b: &mut LayoutBox) {
        self.next_scope += 1;
        let scope = self.next_scope;
        for child in &mut b.children {
            self.visit(child, scope);
        }
        for stack in self.counters.values_mut() {
            while stack.last().is_some_and(|c| c.scope == scope) {
                stack.pop();
            }
        }
    }

    fn visit(&mut self, b: &mut LayoutBox, scope: usize) {
        let element = match b.node_id {
            // A text run, a second piece of a split inline: its element counted already.
            Some(node) => !matches!(b.box_type, BoxType::Text(_)) && self.seen.insert(node),
            None => b.pseudo_animation_key.is_some() && !matches!(b.box_type, BoxType::Text(_)),
        };
        if element {
            self.leave_siblings(scope);
            self.count(b, scope);
        } else if b.node_id.is_none() && b.pseudo_animation_key.is_none() {
            // An anonymous box: its children are its parent's.
            for child in &mut b.children {
                self.visit(child, scope);
            }
            return;
        }
        // On an element `content` shows nothing (CSS Content 3 §2, but for an image).
        if let Some(content) = b.style.content_counters.clone().filter(|_| b.node_id.is_none()) {
            let text = self.content(&content.1, &b.style.quotes);
            for run in &mut b.children {
                if let BoxType::Text(shown) = &mut run.box_type {
                    *shown = edged_as(&text, shown);
                    break;
                }
            }
        }
        let list = element && b.style.list_hints.is_list;
        if list {
            let (first, step) = Self::first_and_step(b);
            self.lists.push(Items { last: first.saturating_sub(step), step });
        }
        self.children(b);
        if list {
            self.lists.pop();
        }
    }

    fn first_and_step(list: &LayoutBox) -> (i32, i32) {
        let hints = &list.style.list_hints;
        let step = if hints.reversed { -1 } else { 1 };
        (hints.start.unwrap_or_else(|| if hints.reversed { owned_items(list) } else { 1 }), step)
    }

    fn count(&mut self, b: &mut LayoutBox, scope: usize) {
        let s = b.style.clone();
        let item = s.display_modifier == DisplayModifier::ListItem;
        let names_list_item = |l: &Option<CounterList>| l.iter().flat_map(|l| l.iter()).any(|(n, _)| &**n == LIST_ITEM);
        if s.list_hints.is_list && !names_list_item(&s.counter_reset) {
            let (first, step) = Self::first_and_step(b);
            self.reset(LIST_ITEM, scope, first.saturating_sub(step), step < 0);
        }
        for (name, value) in s.counter_reset.iter().flat_map(|l| l.iter()) {
            self.reset(name, scope, *value, false);
        }
        if item && !names_list_item(&s.counter_increment) {
            let counter = self.counter(LIST_ITEM, scope);
            counter.value = counter.value.saturating_add(if counter.down { -1 } else { 1 });
        }
        for (name, by) in s.counter_increment.iter().flat_map(|l| l.iter()) {
            let counter = self.counter(name, scope);
            counter.value = counter.value.saturating_add(*by);
        }
        for (name, value) in s.counter_set.iter().flat_map(|l| l.iter()) {
            self.counter(name, scope).value = *value;
        }
        if item {
            let given = |l: &Option<CounterList>| {
                l.iter().flat_map(|l| l.iter()).filter(|(n, _)| &**n == LIST_ITEM).map(|(_, v)| *v).last()
            };
            let list = self.lists.last_mut().expect("the outermost is never popped");
            let step = given(&s.counter_increment).unwrap_or(list.step);
            list.last = s
                .list_hints
                .value
                .or_else(|| given(&s.counter_set))
                .unwrap_or_else(|| list.last.saturating_add(step));
            let number = list.last;
            self.number_marker(b, number);
        }
    }

    fn number_marker(&mut self, item: &mut LayoutBox, number: i32) {
        let text = item.style.list_style_type.marker_text(number).unwrap_or_default();
        // `quotes` does not apply to a `::marker`: the item's are drawn (Chrome 148).
        let quotes = item.style.quotes.clone();
        let own_text = |style: &Option<Box<ComputedStyle>>| style.as_ref().is_some_and(|s| s.content.is_some());
        if let Some(marker) = item.list_marker.as_deref_mut() {
            if own_text(&marker.style) {
                if let Some(content) = marker.style.as_ref().and_then(|s| s.content_counters.clone()) {
                    marker.kind = MarkerKind::Text(self.content(&content.1, &quotes));
                }
            } else if let MarkerKind::Text(shown) = &mut marker.kind {
                *shown = text;
            }
        } else if let Some(inside) = item.children.first_mut().filter(|c| c.inside_marker) {
            let content = inside.style.content_counters.clone();
            let fixed = inside.style.content.is_some();
            for run in &mut inside.children {
                if let BoxType::Text(shown) = &mut run.box_type {
                    match &content {
                        Some(content) => *shown = self.content(&content.1, &quotes),
                        None if fixed => {}
                        None => *shown = text.clone(),
                    }
                }
            }
        }
    }

    /// An element takes an earlier sibling's counter only where no ancestor has one of that name
    /// (css-lists-3 §4.4.1): past the sibling, the ancestor's is back.
    fn leave_siblings(&mut self, scope: usize) {
        for stack in self.counters.values_mut() {
            if stack.len() > 1 && stack.last().is_some_and(|c| c.scope == scope) {
                stack.pop();
            }
        }
    }

    /// `counter-reset` makes a new counter, or takes over the one an earlier sibling made.
    fn reset(&mut self, name: &str, scope: usize, value: i32, down: bool) {
        let stack = self.counters.entry(name.into()).or_default();
        if stack.last().is_some_and(|c| c.scope == scope) {
            stack.pop();
        }
        stack.push(Counter { scope, value, down });
    }

    /// The innermost counter of `name`, made here at 0 when none is in scope.
    fn counter(&mut self, name: &str, scope: usize) -> &mut Counter {
        let stack = self.counters.entry(name.into()).or_default();
        if stack.is_empty() {
            stack.push(Counter { scope, value: 0, down: false });
        }
        stack.last_mut().expect("pushed")
    }

    fn content(&mut self, pieces: &[Piece], quotes: &Quotes) -> String {
        text_of(&self.counters, pieces, quotes, &mut self.quote_depth)
    }
}

/// `fresh`, one box of a build of a few elements, takes the numbers the whole tree gave the same box
/// `kept`: only `number_tree` can count. A style that would number it otherwise differs, and that
/// is a layout.
pub(crate) fn adopt_number(fresh: &mut LayoutBox, kept: &LayoutBox) {
    if let (Some(f), Some(k)) = (fresh.list_marker.as_deref_mut(), kept.list_marker.as_deref()) {
        // Text of its own has no number, but for the counters it may print.
        let own = |marker: &ListMarker| {
            marker.style.as_ref().is_some_and(|s| s.content.is_some() && s.content_counters.is_none())
        };
        if own(f) || own(k) {
            return;
        }
        if let (MarkerKind::Text(shown), MarkerKind::Text(numbered)) = (&mut f.kind, &k.kind) {
            shown.clone_from(numbered);
        }
    }
    if fresh.style.content_counters.is_some() || fresh.inside_marker {
        for (f, k) in fresh.children.iter_mut().zip(&kept.children) {
            if let (BoxType::Text(shown), BoxType::Text(numbered)) = (&mut f.box_type, &k.box_type) {
                // Other edge spaces are of other neighbours: `number_tree` goes by those of `fresh` (`edged_as`).
                if (shown.starts_with(' '), shown.ends_with(' ')) == (numbered.starts_with(' '), numbered.ends_with(' ')) {
                    shown.clone_from(numbered);
                }
            }
        }
    }
}

/// The list items a reversed list starts from: the ones it owns, not a nested list's.
fn owned_items(list: &LayoutBox) -> i32 {
    fn walk(b: &LayoutBox) -> i32 {
        b.children
            .iter()
            .map(|c| {
                let own = i32::from(c.node_id.is_some() && c.style.display_modifier == DisplayModifier::ListItem);
                own + if c.style.list_hints.is_list { 0 } else { walk(c) }
            })
            .sum()
    }
    walk(list)
}
