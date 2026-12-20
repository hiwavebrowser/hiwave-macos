//! `document` / `Node` / `Element` read access backed by the Rust DOM
//! (js-ladder rung 0, read slice; design pin: trench/DESIGN-dom-bindings-rung0.md).
//!
//! The split follows the pin's §1/§2:
//! - Rust owns the nodes. Script reaches them only through host functions
//!   that take and return primitives: a node crosses the boundary as its
//!   raw `NodeId` number, a list of nodes as a space-separated id string.
//! - Each wrapper is a plain JS object whose one host payload is a hidden
//!   slot `{ id, gen }`. The identity cache (`Map<NodeId, wrapper>`) lives
//!   in the bindings' JS closure, so the same node always yields the same
//!   object and Rust never holds a `JsObject`.
//! - `gen` is the document generation. NodeIds restart at 1 in every
//!   Document, so a bare id is ambiguous once a new document is bound.
//!   Binding one bumps `gen` and drops the cache; a host function called
//!   with a stale `gen` answers null, so old wrappers fail soft instead of
//!   reading the new page's nodes.
//!
//! Tree moves (`appendChild`/`insertBefore`/`removeChild`/`remove`) write
//! the Rust tree and mark the §3 `DomDirty` bucket, which the engine flushes
//! with one relayout when the script settles. Writes to a node's own data
//! (attributes, text) go through `Document::replace_node_data`, which keeps
//! the NodeId, so wrappers and the identity cache are untouched by them.


mod controls;
mod dirty_reach;
pub(crate) mod editing;
mod host;
mod host_fns;
mod layout_sync;
mod mutate;
mod node_apis;
mod node_info;
mod query;
mod serialize;
mod shadow;
mod types;

pub use dirty_reach::{inline_size_change, paint_property_reads, var_use_reads};
pub use host::INDETERMINATE_KEY_BIT;
pub use types::{
    AnimatedStyles, BoxGeometry, ComputedLines, ControlWrites, CssAnimationControl,
    CssAnimationInfo, ElementScrolls, ForcedGeometry, ForcedLayout, ForcedReadProbe,
    GeometrySource, HitTester, SelectorMatchFn, SharedAnimatedStyles, SharedElementScrolls,
    TextRects,
};

pub(crate) use host::{DomHost, SharedDomHost};
pub(crate) use host_fns::install;
pub(crate) use types::PendingGeometry;
#[cfg(test)]
pub(crate) use query::named_walks;
use controls::control_record;
use dirty_reach::{log_tree, rendered_connected};
use mutate::{adopt_template_contents, is_valid_name, note_mutation};
use node_info::{id_list, node_id, string_arg};

/// surface. `__rk.domReset(gen)` rebinds it to a new document.
#[cfg(test)]
pub(crate) const WRAPPERS_JS_FOR_TESTS: &str = WRAPPERS_JS;

const WRAPPERS_JS: &str = include_str!("wrappers.js");

#[cfg(test)]
mod tests;

