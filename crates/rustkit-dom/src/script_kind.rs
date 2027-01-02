//! What a `<script>` element is, and when the parser runs it (HTML §4.12.1.1 "prepare the script element").

use crate::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptKind {
    /// A classic script with `nomodule`: never run here, as in every browser that has modules.
    Nomodule,
    /// The parser waits for it.
    Classic { external: bool },
    /// It runs when the document is parsed, in document order: `defer`, and every module that is not `async`.
    Defer,
    /// An external script that runs as soon as it is there.
    Async,
}

/// `None` for data blocks (`application/ld+json`, `text/template`, `importmap`, ...), which are not scripts.
pub fn script_kind(node: &Node) -> Option<ScriptKind> {
    let script_type = node.get_attribute("type").map(|t| t.trim().to_ascii_lowercase()).unwrap_or_default();
    // A trailing parameter (`text/javascript; charset=utf-8`) does not change the essence.
    let module = match script_type.split(';').next().unwrap_or("").trim() {
        "" | "text/javascript" | "application/javascript" | "application/x-javascript" | "text/ecmascript" | "application/ecmascript"
        | "text/jscript" => false,
        "module" => true,
        _ => return None,
    };
    // `nomodule` scripts are the legacy half of a module/nomodule pair: in practice polyfill bundles that a modern engine
    // does not need. The attribute is meaningless on a module script.
    if !module && node.get_attribute("nomodule").is_some() {
        return Some(ScriptKind::Nomodule);
    }
    let external = node.get_attribute("src").is_some();
    Some(if external && node.get_attribute("async").is_some() {
        ScriptKind::Async
    } else if module || (external && node.get_attribute("defer").is_some()) {
        ScriptKind::Defer
    } else {
        ScriptKind::Classic { external }
    })
}

pub fn is_import_map(node: &Node) -> bool {
    node.get_attribute("src").is_none() && node.get_attribute("type").is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap"))
}
