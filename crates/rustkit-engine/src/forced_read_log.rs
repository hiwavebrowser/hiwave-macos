//! What a forced read was asked for after, for its log line: why only a whole build would cover the writes
//! since the last forced build, and which inline style properties they changed.
//!
//! Shapes only: kinds, and tag, attribute and property names the engine knows itself. No value, no selector,
//! no class or id, no text of the page.

use crate::restyle_invalidation::DirtySet;
use rustkit_bindings::{MutationKind, MutationLog};
use rustkit_dom::{Document, NodeId};

/// Names besides those of the animation property table (`animations::prop_indices`).
const ALSO_KNOWN: [&str; 14] = [
    "display", "position", "overflow", "overflow-x", "overflow-y", "float", "clear", "content", "contain",
    "pointer-events", "cursor", "direction", "white-space", "transition",
];

/// The name of a written property as the log may print it.
fn known(name: &str) -> &str {
    match name {
        custom if custom.starts_with("--") => "--*",
        name if ALSO_KNOWN.contains(&name) || !crate::animations::prop_indices(name).is_empty() => name,
        _ => "other",
    }
}

/// The attributes the log may name, sorted.
const ATTRIBUTES: [&str; 42] = [
    "-", "align", "alink", "alt", "background", "bgcolor", "checked", "class", "color", "cols", "colspan",
    "contenteditable", "dir", "disabled", "draggable", "height", "hidden", "href", "id", "inert", "lang", "link", "name",
    "open", "part", "popover", "rel", "role", "rows", "rowspan", "selected", "size", "slot", "src", "style", "tabindex",
    "text", "title", "translate", "type", "vlink", "width",
];

/// The name of a written attribute as the log may print it.
pub(crate) fn known_attribute(name: &str) -> &str {
    match name {
        name if ATTRIBUTES.binary_search(&name).is_ok() => name,
        data if data.starts_with("data-") => "data-*",
        aria if aria.starts_with("aria-") => "aria-*",
        _ => "other",
    }
}

/// How many style writes a log line looks at.
const MAX_STYLE_WRITES: usize = 8;

/// The inline style properties the first writes of `log` changed: the first, and how many more there are.
fn style_names(log: &MutationLog, document: &Document) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    let styles = log.records.iter().filter(|r| r.kind == MutationKind::Style && r.attr.is_some());
    for record in styles.take(MAX_STYLE_WRITES) {
        let now = document
            .get_node(NodeId::new(record.node))
            .and_then(|node| node.get_attribute("style").map(|style| style.to_string()));
        for name in rustkit_bindings::inline_style_changes(record.old.as_deref(), now.as_deref())? {
            let name = known(&name).to_string();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let more = names.len().checked_sub(1)?;
    Some(if more == 0 { names.swap_remove(0) } else { format!("{}+{more}", names[0]) })
}

/// The log line's `after=`: `log` is what was written since the last forced build and `set` what it reaches.
pub(crate) fn after(
    log: Option<&MutationLog>,
    set: Option<&DirtySet>,
    unlogged: Option<&'static str>,
    document: &Document,
) -> String {
    let mut out = match (unlogged, set.and_then(|set| set.full)) {
        (Some(kind), _) => format!("unlogged_mark:{kind}"),
        (None, Some(reason)) => reason.to_string(),
        (None, None) if set.is_some() => "subtree".to_string(),
        (None, None) => "log_overflow".to_string(),
    };
    if let Some(write) = set.and_then(|set| set.root_write.as_deref()) {
        out.push_str(&format!(",{write}"));
    }
    if let Some(log) = log {
        out.push_str(&format!(",writes:{}", log.records.len()));
        if let Some(names) = style_names(log, document) {
            out.push_str(&format!(",style:{names}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustkit_bindings::MutationRecord;

    #[test]
    fn a_name_is_the_engines_own_or_it_is_not_printed() {
        for name in ["width", "margin-top", "display", "transform"] {
            assert_eq!(known(name), name);
        }
        assert_eq!(known("--page-words"), "--*");
        assert_eq!(known("page-words"), "other");
        assert!(ATTRIBUTES.is_sorted());
        for (name, printed) in [
            ("class", "class"), ("width", "width"), ("data-page-words", "data-*"), ("aria-hidden", "aria-*"),
            ("page-words", "other"), ("", "other"), ("-", "-"),
        ] {
            assert_eq!(known_attribute(name), printed);
        }
    }

    /// The line has the kinds of the writes and the engine's own names for them, and nothing of the page.
    #[test]
    fn the_line_tells_kinds_and_never_the_page() {
        let page = "<body><p id=secret class=secret style='width: 7px; --secret: secret; secret: secret'>secret</p>";
        let document = Document::parse_html(page).expect("document");
        let node = document.get_element_by_id("secret").expect("p").id.raw();
        let write = |old: &str| MutationRecord {
            node,
            kind: MutationKind::Style,
            attr: Some("style".to_string()),
            old: Some(old.to_string()),
            child: None,
            gap: None,
        };
        let mut log = MutationLog::default();
        log.push(write("--secret: secret; secret: secret"));
        assert_eq!(style_names(&log, &document).as_deref(), Some("width"));
        log.push(write(""));
        let full = DirtySet::full("root_or_body");
        assert_eq!(after(Some(&log), Some(&full), None, &document), "root_or_body,writes:2,style:width+2");
        assert_eq!(after(Some(&log), Some(&full), Some("sheet"), &document), "unlogged_mark:sheet,writes:2,style:width+2");
        assert_eq!(after(None, None, None, &document), "log_overflow");
    }
}
