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

use crate::{inner_text, DomDirty, Gap, MutationKind, MutationLog, MutationRecord, ScriptMutations};
use rustkit_dom::{Document, Node, NodeId, NodeType, QuerySelector};
use rustkit_js::{JsError, JsRuntime, JsValue};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub(crate) mod editing;
mod node_apis;
mod shadow;

/// Does this element match this selector list? `None` means the list is
/// invalid, and script throws `SyntaxError`.
pub type SelectorMatchFn = Rc<dyn Fn(&Rc<Node>, &str, &HashMap<usize, bool>) -> Option<bool>>;

/// Where the layout put one element, in document coordinates, as the engine
/// last measured it (`DomBindings::set_geometry`). The border box is what
/// `getBoundingClientRect()` and `offsetWidth` report; the client box is the
/// padding box (`clientWidth`); the scroll size is the extent of the content
/// and descendants inside the padding box (`scrollWidth`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Left and top border widths (`clientLeft`, `clientTop`).
    pub border_left: f32,
    pub border_top: f32,
    pub client_width: f32,
    pub client_height: f32,
    pub scroll_width: f32,
    pub scroll_height: f32,
    /// 0 static, 1 positioned (relative, absolute, sticky), 2 fixed.
    pub position: u8,
    /// The nearest element scroller or transformed box that moves this box
    /// (`x`, `y` are where layout put it, before any of them). Follow it up
    /// to add them up.
    pub scroller: Option<usize>,
    /// This box's own transform, about its origin, in layout coordinates, as
    /// `[a, b, c, d, e, f]`.
    pub transform: Option<[f32; 6]>,
    /// Whether this box is an element scroller itself.
    pub scrolls: bool,
    /// `position: sticky`: where it moves to. A sticky box is on the
    /// `scroller` chain of the boxes under it, since it moves them too.
    pub sticky: Option<rustkit_css::StickyRule>,
    /// In a fixed box the window's scroll does not move: its rect is where
    /// layout put it, wherever the page is.
    pub held: bool,
}

/// Element ids on a box's `scroller` chain that actually scroll (#850 /
/// ec0b831d). Transformed boxes ride the same chain so rects follow paint,
/// but `scrollChain` / `setOwn` must skip them.
pub(crate) fn scrolling_chain_ids(
    geometry: &HashMap<usize, BoxGeometry>,
    start: Option<usize>,
) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = start;
    while let Some(id) = at {
        match geometry.get(&id) {
            Some(g) => {
                if g.scrolls {
                    out.push(id);
                }
                at = g.scroller;
            }
            None => break,
        }
    }
    out
}

/// What moves a box from where layout put it (`DomHost::moved_by`).
#[derive(Clone, Copy, Default)]
struct MovedBy {
    /// By the element scrollers above it.
    scrolled: (f32, f32),
    /// By sticky boxes: its own shift and those above it.
    stuck: (f32, f32),
    /// The part of `stuck` from inside the nearest scroller.
    above: (f32, f32),
}

/// The offsets script scrolled a view's elements to, by raw NodeId: one table
/// the bindings and the engine share. Script writes it and reads it back at
/// once; the engine applies it when script settles (paint) and on a hit test.
/// It outlives the boxes: an element that goes `display: none` has its offset
/// back when it returns.
#[derive(Debug, Default)]
pub struct ElementScrolls {
    pub offsets: HashMap<usize, (f32, f32)>,
    /// Bumped by each write, so a layout tree knows it is behind.
    pub generation: u64,
    /// Whether a write has not been painted yet.
    pub unpainted: bool,
}

impl ElementScrolls {
    /// A new document: node ids restart.
    pub fn clear(&mut self) {
        self.offsets.clear();
        self.generation += 1;
        self.unpainted = false;
    }
}

/// What `DomBindings::share_element_scrolls` takes.
pub type SharedElementScrolls = Rc<std::cell::RefCell<ElementScrolls>>;

/// The animated-style layer page script drives through Web Animations,
/// shared between the bindings (script writes it) and the engine's build
/// (which overlays it on each element's cascaded style, above its CSS
/// animations and transitions, and leaves the `style` attribute alone),
/// plus the engine's own CSS animations as script sees them.
#[derive(Debug, Default)]
pub struct AnimatedStyles {
    /// Per raw NodeId, in animation order: `(property, value, composite)`
    /// with composite `replace`, `add` or `accumulate`. An entry composes
    /// on what the entries before it (and the CSS) left.
    pub script: HashMap<usize, Vec<(String, String, String)>>,
    /// Bumped by each write.
    pub generation: u64,
    /// The engine's CSS animations and transitions as of the last layout,
    /// what `getAnimations()` lists.
    pub css: Vec<CssAnimationInfo>,
    /// The properties those animate, per raw NodeId: a `getComputedStyle`
    /// read keeps the published row for them rather than the inline text.
    pub css_props: HashMap<usize, Vec<String>>,
    /// Script's `pause()`/`play()`/`cancel()`/`finish()` on those, for the
    /// engine to apply at its next layout.
    pub controls: Vec<CssAnimationControl>,
}

/// One of the engine's CSS animations or transitions, for script.
#[derive(Debug, Clone, PartialEq)]
pub struct CssAnimationInfo {
    /// The engine's id for this one animation or transition, unique in the
    /// view: script's `CSSAnimation`/`CSSTransition` object is keyed on it,
    /// so a restart or a same-name replacement is a new object.
    pub id: u64,
    /// The element: the originating element of a pseudo-element's.
    pub node: usize,
    /// `::before` or `::after` for a pseudo-element's animation
    /// (`effect.pseudoElement`), `None` for the element's own.
    pub pseudo: Option<&'static str>,
    /// `animation` or `transition`.
    pub kind: &'static str,
    /// The `animation` list index, or the transition's property index.
    pub index: usize,
    /// The `@keyframes` name, or the transitioned property.
    pub name: String,
    /// When it started (its delay counts from here), on the page's clock.
    pub start_ms: f64,
    /// The local time it is held at, when paused.
    pub paused_ms: Option<f64>,
    pub delay_ms: f64,
    pub duration_ms: f64,
    /// `f32::INFINITY` for `infinite`.
    pub iterations: f32,
    pub direction: &'static str,
    pub fill: &'static str,
    pub easing: String,
    /// Its active phase is over.
    pub ended: bool,
}

/// Script's control of one of the engine's CSS animations.
#[derive(Debug, Clone, PartialEq)]
pub struct CssAnimationControl {
    /// The animation's `CssAnimationInfo::id`.
    pub id: u64,
    pub node: usize,
    pub kind: String,
    /// `pause`, `play`, `cancel` or `finish`.
    pub op: String,
}

/// What `DomBindings::share_animated_styles` takes.
pub type SharedAnimatedStyles = Rc<std::cell::RefCell<AnimatedStyles>>;

/// Builds the geometry and computed-style maps of the layout it was made
/// for (`DomBindings::set_geometry_source`).
pub type GeometrySource =
    Box<dyn FnOnce() -> (HashMap<usize, BoxGeometry>, HashMap<usize, String>)>;

/// One element's computed style as `name\tvalue` lines, formatted on the
/// first read of that element (LAT8): a read of one element no longer
/// formats every element's. `None` when the layout has no style for it.
pub type ComputedLines = Rc<dyn Fn(usize) -> Option<String>>;

/// Whether an element's computed rows are svg content's paint rows alone (`fill`, `stroke`): the
/// engine has not styled it (SVG-CHILD-COMPUTED-STYLE).
fn svg_paint_rows_only(lines: &str) -> bool {
    lines.lines().filter(|l| !l.is_empty()).all(|l| l.starts_with("fill\t") || l.starts_with("stroke\t"))
}

/// The node under a viewport point, from the layout's hit test. `scroll`
/// is the view's offset. `None` is a miss.
pub type HitTester = Rc<dyn Fn(f32, f32, (f32, f32)) -> Option<usize>>;

/// Where characters `[start, end)` of a text node (by NodeId, offsets in
/// characters) are in the layout: `[x, y, width, height]` per line, in
/// document coordinates (`Range.getClientRects`).
///
/// The second pair is the same span counted after white-space collapsing
/// (each run of white space as one character): the numbering of a run whose
/// white space collapses.
pub type TextRects = Rc<dyn Fn(usize, (usize, usize), (usize, usize)) -> Vec<[f32; 4]>>;

/// Control writes script made that the engine has not taken yet. A forced
/// layout copies them into the engine's edit state before it builds, and
/// drains what it applied (`ForcedLayout`).
#[derive(Default)]
pub struct ControlWrites {
    pub values: Vec<(usize, String)>,
    pub checked: Vec<(usize, Option<bool>)>,
    /// LAT19: the only write since the last published layout is Web
    /// Animations' layer: an animation frame over the published boxes
    /// answers the read without a build when it can. LAT22: whatever
    /// properties the layer holds, not only the paint ones (`transform`,
    /// `opacity`, colours); the frame itself refuses when a value a
    /// layout places moved (`LayoutCtx::animation_frame`), and the read
    /// then builds. Until 2026-11-12 one property outside the paint list
    /// (a constant `width` beside a `transform`) made every read of every
    /// frame build the whole tree.
    pub layer_only: bool,
    /// FORCED-SUBTREE-BUILD: the script writes since the last forced build in this task, or since
    /// the log was last taken (`None` when the bindings keep no log). `full` when the log overflowed
    /// or a mark with no record behind it is pending (`DirtyMark::unlogged`): no dirty set is
    /// trusted from it then.
    pub log_since: Option<MutationLog>,
    /// REBUILD-AUDIT-READS: the read needs computed style alone. The engine styles the DOM
    /// (the build) without the layout pass, and the result carries only `computed_lines`; its
    /// geometry, hit tester and text rects are not a layout's and are not used.
    pub style_only: bool,
    /// LAT22 probe: what the read was and what was pending, for the
    /// engine's log line when the read builds the tree.
    pub probe: ForcedReadProbe,
}

/// LAT22 probe (diagnostics only; shapes, never page content): the read
/// that asked for a forced layout and the writes pending at it.
#[derive(Default, Clone, Copy, Debug)]
pub struct ForcedReadProbe {
    /// The read's kind (`rect`, `offset`, `computed_style`, ...).
    pub read: &'static str,
    /// The kind of the first write since the last published layout.
    pub cause: &'static str,
    /// The element read, when the read is of one element.
    pub read_node: Option<usize>,
    /// A write other than Web Animations' layer is pending (a style,
    /// attribute, child-list, text or form write, logged or not).
    pub other_write_pending: bool,
    /// A write a layout can see is pending (false: only paint-layer
    /// writes, which is what `layer_only` says).
    pub layout_write_pending: bool,
}

/// Keep the size hint and the lazy measurement together. Replacing or
/// consuming the source always discards the old hint, too.
pub(crate) struct PendingGeometry {
    pub(crate) source: GeometrySource,
    pub(crate) offset_size: Option<(usize, f32, f32)>,
}

/// A layout of the DOM as it is now: what a forced layout publishes.
pub struct ForcedGeometry {
    /// Builds the geometry and computed-style maps of this layout, on the
    /// first read that needs them (as `DomBindings::set_geometry_source`).
    pub source: GeometrySource,
    /// Node and untransformed border-box size of a known single box.
    pub offset_size: Option<(usize, f32, f32)>,
    pub hit_tester: Option<HitTester>,
    /// The layout's text geometry, for `Range` rects.
    pub text_rects: Option<TextRects>,
    /// Formats one element's computed style of this layout on its first
    /// read (LAT8); `None` keeps whatever `source` returns.
    pub computed_lines: Option<ComputedLines>,
    /// The furthest the view can scroll over this layout, as
    /// `DomBindings::set_scroll_state` takes it.
    pub max_scroll: (f32, f32),
    /// LAT19: answered from an animation frame over the published boxes
    /// (`ControlWrites::layer_only`), not a build: not a forced layout.
    pub framed: bool,
}

/// REBUILD-AUDIT-READS: what a read of computed style alone reads: an element, and for
/// `innerText` its subtree too. `None`: unknown (counts as under a query container).
pub(crate) struct StyleScope {
    pub(crate) node: Option<Rc<Node>>,
    pub(crate) subtree: bool,
}

/// Which built styles `DomHost::container_reach` asks.
#[derive(Clone, Copy)]
pub(crate) enum StyleLines {
    /// The last style-only build's (`style_lines`).
    Styled,
    /// What was built before this read: the last layout's, and a style-only build since it.
    LastBuilt,
}

/// Lays the page out again for a read of geometry or computed style that
/// follows a script write in the same task (forced layout,
/// `DomBindings::set_forced_layout`). `None` when it cannot now: the read
/// answers from the last layout published.
pub type ForcedLayout = Rc<dyn Fn(&mut ControlWrites) -> Option<ForcedGeometry>>;

/// How many forced layouts one script task gets before its reads answer
/// from the last layout (Prometheus, #812 review): a write-read loop that
/// never settles cannot hold the page thread forever. cnn's header loop
/// needs 8. A count, not a time: a time limit made the page's answer depend
/// on the machine's load (at 1 s, cnn's loop ran out on a loaded seat and
/// laid the header out as before forced layout).
pub(crate) const FORCED_LAYOUTS_PER_TASK: u64 = 256;

/// The document the host functions read, and its generation.
#[derive(Default)]
pub(crate) struct DomHost {
    document: Option<Rc<Document>>,
    /// DOM-NODE-TABLE: detached roots with wrappers that something in Rust still held at the last
    /// sweep (their wrappers stay strong); looked at again at every sweep.
    held_roots: RefCell<Vec<std::rc::Weak<Node>>>,
    generation: u32,
    /// The injected selector matcher (`DomBindings::set_selector_matcher`).
    pub(crate) matcher: Option<SelectorMatchFn>,
    /// Where each element's box is, by NodeId; empty until the engine has
    /// laid the page out (`DomBindings::set_geometry`).
    pub(crate) geometry: HashMap<usize, BoxGeometry>,
    /// The computed style of each laid-out element, by NodeId, as
    /// `name\tvalue` lines (`DomBindings::set_computed_styles`); with
    /// `computed_lines`, the elements read so far.
    pub(crate) computed: RefCell<HashMap<usize, String>>,
    /// Formats an element's computed style of the last layout on its first
    /// read (`DomBindings::set_computed_lines`, LAT8).
    pub(crate) computed_lines: Option<ComputedLines>,
    /// REBUILD-AUDIT-READS: the computed style of the last style-only build (`force_style`),
    /// formatted per element on its first read like `computed_lines`, and the elements read so
    /// far. Read only while `DirtyMark::style_fresh` (no write and no layout since).
    pub(crate) style_lines: Option<ComputedLines>,
    pub(crate) style_computed: RefCell<HashMap<usize, String>>,
    /// What builds `geometry` and `computed` from the last layout, until
    /// script first reads either (`DomBindings::set_geometry_source`).
    pub(crate) geometry_source: Option<PendingGeometry>,
    /// How many times a pending source was built (`DomBindings::geometry_builds`).
    pub(crate) geometry_builds: u64,
    /// Bumped by each published layout or computed-style table: what the observer tick reads
    /// (`DomBindings::observer_key`) has changed when it moves.
    pub(crate) layout_epoch: u64,
    /// Lays out the document the engine last published a layout of.
    pub(crate) forced_layout: Option<ForcedLayout>,
    /// LAT22 probe: the element of the geometry read in progress.
    pub(crate) forced_read_node: Option<usize>,
    /// FORCED-SUBTREE-BUILD: the page's `MutationLog` (shared with `DomBindings`). A forced build
    /// is handed its forced suffix (`ControlWrites::log_since`, `MutationLog::forced_since`): the
    /// writes since the tree it may splice into was built. `forced_unlogged_epoch` is the dirty
    /// mark's unlogged count then: a mark with no record since makes the suffix full (#2945).
    pub(crate) mutation_log: Option<Rc<RefCell<MutationLog>>>,
    pub(crate) forced_unlogged_epoch: u64,
    /// Forced layouts since the engine last took the count
    /// (`DomBindings::take_forced_layouts`).
    pub(crate) forced_layouts: u64,
    /// The forced layouts against this task's budget, and their time (ms,
    /// for the decline log), since the engine last published a layout or
    /// took the count.
    forced_in_task: u64,
    forced_ms: f64,
    /// The forced layouts since the engine last took the count, by cause,
    /// with their time (`DomBindings::take_forced_report`).
    forced_report: crate::ForcedLayoutReport,
    /// Whether the page's sheets have a `:has()` rule now (the engine's
    /// rule index), so a write deep in a subtree can restyle an ancestor.
    /// `None` until the engine installs it: assumed yes.
    pub(crate) has_rules: Option<Rc<dyn Fn() -> bool>>,
    /// IDLE-RELAYOUT F3: whether a sheet of the page (the document's, or a shadow tree's) uses
    /// `:defined`, so `customElements.define` can change which rules match. `None` until the
    /// engine installs it: assumed yes.
    pub(crate) defined_rules: Option<Rc<dyn Fn(&Document) -> bool>>,
    /// Whether some rule of the page's sheets reads the `style` attribute (`[style*=..]`) or
    /// uses `:has()` (the engine's rule index), so an inline style write can change which rules
    /// match. `None` until the engine installs it: assumed yes (TREE-REUSE step (2)).
    pub(crate) style_attr_rules: Option<Rc<dyn Fn(&Rc<Node>, Option<&str>, Option<&str>) -> bool>>,
    /// C2X-ROOT-CLASS-PAINT: whether a change of the class named can switch only paint (every
    /// rule of the page's sheets naming it declares colours only, no selector reads the `class`
    /// attribute, no shadow trees: the engine's rule index). `None` until the engine installs
    /// it: assumed no.
    pub(crate) paint_classes: Option<Rc<dyn Fn(&str) -> bool>>,
    /// CNN-REPLAY-30S: whether a rule of the document's sheets can read an attribute (lowercased
    /// name): a selector names it, or a value uses `attr()`. `None` until the engine installs it:
    /// assumed yes.
    pub(crate) attr_rules: Option<Rc<dyn Fn(&str) -> bool>>,
    /// STYLE-PAINT-CHECK: what the uses of a custom property that can see the node read
    /// (`custom_property_reads`): the read bits when every use of `var(--name)` in a sheet or an
    /// inline style that can reach the node or its subtree is in a paint property's value, `None`
    /// when one may move a box. `None` until the engine installs it: assumed to move one.
    #[allow(clippy::type_complexity)]
    pub(crate) custom_property_uses: Option<Rc<dyn Fn(&Rc<Node>, &str) -> Option<u8>>>,
    /// REBUILD-AUDIT-READS: whether the page's sheets have an `@container` rule (as of the last
    /// build, the style-only ones included). A style-only build answers container queries with
    /// the last layout's container sizes, so with one a read of style alone lays out as before.
    /// `None` until the engine installs it: assumed yes.
    pub(crate) container_rules: Option<Rc<dyn Fn() -> bool>>,
    /// YAHOO-Y1: the engine's flags for hidden subtrees' styles
    /// (`DomBindings::set_hidden_styles`). A computed read of an element
    /// under `display: none` or in `<head>` that no build styled sets
    /// `wanted` and forces that build.
    pub(crate) hidden_styles: Option<Rc<crate::HiddenStyles>>,
    /// A read already forced a build for hidden styles since this layout
    /// was published: the next miss answers from the fallback, so a
    /// page that reads an element no build styles cannot force a build
    /// per read.
    pub(crate) hidden_retried: bool,
    /// NATIVE-SETPROPERTY: each element's inline declarations as last parsed, with the attribute text
    /// they were parsed from (`style_decls`). A pure function of the text, so an entry is right for any
    /// element whose attribute holds that text; at most `STYLE_DECLS_KEPT` are kept.
    style_cache: RefCell<HashMap<usize, (String, Rc<Vec<crate::inline_style::Decl>>)>>,
    /// Whether a read since the count was taken answered from the last
    /// layout instead (budget spent, or the build state busy): logged once.
    forced_declined: bool,
    /// The view's scroll, in the same coordinates as `geometry`, so a
    /// viewport point can be turned into a document point.
    scroll: (f32, f32),
    /// The view's element scroll offsets (web_scroll.js).
    pub(crate) element_scrolls: SharedElementScrolls,
    /// The view's animated-style layer and CSS animations (web_animations.js).
    pub(crate) animated: SharedAnimatedStyles,
    /// The scroll state `window.scrollTo` clamps against (web_scroll.rs);
    /// a forced layout moves its maximum.
    pub(crate) scroll_state: crate::web_scroll::SharedScroll,
    /// Layout hit test `(viewport x, viewport y, scroll) -> node id`,
    /// installed with a layout. Absent until then: a point answers null.
    hit_tester: Option<HitTester>,
    /// Something on the page can hear the user's wheel: a `wheel` or
    /// `mousewheel` listener, or an `onwheel` / `onmousewheel` handler
    /// (assigned, or an attribute). Without one a scroll runs no script.
    wants_wheel: std::cell::Cell<bool>,
    /// One of those can cancel it: a listener that is not passive, or a
    /// handler (never passive). Without one the engine does not ask which
    /// listeners are on the path; the wheel goes after the scroll.
    wheel_blocking: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// A wheel handler attribute (`onwheel`, `onmousewheel`) was parsed or
    /// written in this document: it can hear and cancel the wheel.
    wheel_handler_attribute: std::cell::Cell<bool>,
    /// The layout's text geometry (`TextRects`), installed with a layout.
    text_rects: Option<TextRects>,
    /// HTML §4.10.5.4 "dirty value" of the `<input>`/`<textarea>` controls
    /// that script or the user changed, by NodeId. A control missing here
    /// shows its default value (the `value` attribute, or a textarea's text).
    values: HashMap<usize, String>,
    /// Script value writes the engine has not yet copied into its edit
    /// state, which is what layout paints (`DomBindings::take_value_writes`).
    value_writes: Vec<(usize, String)>,
    /// Checkedness changes the engine has not yet taken
    /// (`DomBindings::take_checked_writes`): (NodeId, the control's
    /// checkedness, or `None` when it follows its `checked` attribute
    /// again). The state itself is script's (web_forms.js).
    checked_writes: Vec<(usize, Option<bool>)>,
    /// The checkedness script holds for each control that no longer
    /// follows its `checked` attribute, by NodeId. The selector matcher
    /// reads it, so `:checked` in a query answers what the page paints.
    checked: HashMap<usize, bool>,
    /// Forms whose `submit` event was not cancelled, with the button that
    /// submitted each, by NodeId (`DomBindings::take_submit_requests`).
    submit_requests: Vec<(usize, Option<usize>)>,
    /// URLs script asked this document to navigate to (`location.href =`,
    /// `link.click()`, `form.submit()`), oldest first
    /// (`DomBindings::take_navigation_requests`).
    /// Each with whether it replaces the current history entry.
    navigation_requests: Vec<(String, bool)>,
    /// `window.stop()` ran since the engine last looked (`DomBindings::take_stop_request`).
    stop_requested: bool,
    /// `window.stop()` stopped this document's parser (the engine says so): its `DOMContentLoaded`
    /// and `load` never fire.
    parser_stopped: bool,
    /// The `<img>` elements (node ids) whose `src` script had written when `window.stop()` was
    /// called, moved out of `image_writes` at that moment: what stop let go of. A write after it
    /// stays in `image_writes` and loads.
    stopped_writes: Vec<usize>,
    /// What asked for each of `navigation_requests` (its kind: `link`, `assign`,
    /// `replace`, `reload`, `refresh`) and the page's frames then (NAV-FORMS).
    navigation_initiators: Vec<(String, Vec<rustkit_js::ScriptFrame>)>,
    /// Each of `navigation_requests`' own referrer policy: a link's `rel=noreferrer` or
    /// `referrerpolicy`, else empty (the page's).
    navigation_policies: Vec<String>,
    /// The policy of the last navigation request taken (`DomBindings::take_navigation_referrer_policy`).
    taken_policy: Option<String>,
    /// The page's frames when each of `submit_requests` was made.
    submit_frames: Vec<Vec<rustkit_js::ScriptFrame>>,
    /// The initiators of the last requests taken: of the last navigation, and of the
    /// last submission (`DomBindings::take_navigation_initiators`).
    taken_initiators: (Option<(String, Vec<rustkit_js::ScriptFrame>)>, Option<Vec<rustkit_js::ScriptFrame>>),
    /// Script elements script inserted with a `src` (HTML §4.12.1.1
    /// "prepare the script element"), oldest first: the engine fetches and
    /// runs them (`DomBindings::take_inserted_scripts`).
    inserted_scripts: Vec<crate::InsertedScript>,
    /// HTML §4.12.3 template contents: each `<template>`'s content
    /// fragment, by the template's NodeId (see `adopt_template_contents`).
    templates: RefCell<HashMap<usize, Rc<Node>>>,
    /// The `<img>` elements (by NodeId) whose `src` or `srcset` script has
    /// written since the engine last took them, in or out of the document
    /// and whether or not the value changed: writing either starts the
    /// image's load over (`DomBindings::take_image_writes`).
    pub(crate) image_writes: RefCell<HashSet<usize>>,
    /// The `<img>` elements whose `src` or `srcset` script wrote and that have not heard `load`,
    /// `error` or the engine's giving up since: the loads that are out (or queued) however many
    /// times the engine has taken `image_writes` since. `window.stop()` lets these go.
    pub(crate) image_loading: RefCell<HashSet<usize>>,
}

pub(crate) type SharedDomHost = Rc<RefCell<DomHost>>;

/// How many elements' inline declarations `DomHost::style_decls` keeps (then it starts again).
const STYLE_DECLS_KEPT: usize = 4096;

/// A node id with this bit set, in the checkedness writes (`DomBindings::take_checked_writes`) and the engine's
/// `checked_states`, is a checkbox's `indeterminate` flag, not its checkedness. Raw NodeIds are small counters.
pub const INDETERMINATE_KEY_BIT: usize = 1 << 62;

impl DomHost {
    /// The inline declarations of element `node` whose `style` attribute is `text`: parsed once per
    /// text, then kept (NATIVE-SETPROPERTY; `inline_style::parse_decls`).
    pub(crate) fn style_decls(&self, node: usize, text: &str) -> Rc<Vec<crate::inline_style::Decl>> {
        let mut cache = self.style_cache.borrow_mut();
        if let Some((kept, decls)) = cache.get(&node) {
            if kept == text {
                return decls.clone();
            }
        }
        let decls = Rc::new(crate::inline_style::parse_decls(text));
        if cache.len() >= STYLE_DECLS_KEPT {
            cache.clear();
        }
        cache.insert(node, (text.to_string(), decls.clone()));
        decls
    }

    /// Keep `decls` as element `node`'s declarations for attribute text `text`, which a native write is
    /// about to write: only a list that reads back from `text` as itself
    /// (`inline_style::reads_back_as_itself`).
    pub(crate) fn keep_style_decls(&self, node: usize, text: &str, decls: Vec<crate::inline_style::Decl>) {
        let mut cache = self.style_cache.borrow_mut();
        if cache.len() >= STYLE_DECLS_KEPT {
            cache.clear();
        }
        cache.insert(node, (text.to_string(), Rc::new(decls)));
    }

    /// Build the geometry and computed styles from the pending source, if
    /// the layout changed since script last read them.
    pub(crate) fn ensure_geometry(&mut self) {
        if let Some(source) = self.geometry_source.take() {
            let computed;
            (self.geometry, computed) = (source.source)();
            // A source with `computed_lines` returns no styles: what was
            // formatted for this layout already stays.
            if !computed.is_empty() {
                *self.computed.borrow_mut() = computed;
            }
            self.geometry_builds += 1;
        }
    }

    /// An element's computed-style lines from the last layout: formatted on
    /// the first read when the layout publishes them lazily (LAT8).
    pub(crate) fn computed_of(&self, node: usize) -> Option<String> {
        if let Some(lines) = self.computed.borrow().get(&node) {
            return Some(lines.clone());
        }
        let lines = (self.computed_lines.as_ref()?)(node)?;
        self.computed.borrow_mut().insert(node, lines.clone());
        Some(lines)
    }

    /// Whether the page's sheets have an `@container` rule (see `container_rules`).
    fn container_rules_present(&self) -> bool {
        self.container_rules.as_ref().is_none_or(|has| has())
    }

    /// REBUILD-AUDIT-READS: whether a container query could answer differently after a layout
    /// for the read `scope`. A style-only build answers `@container` queries with the last
    /// layout's container sizes, so only an element with a query container among its flat-tree
    /// ancestors (css-contain-3 §6.1 "query container": the nearest shadow-including ancestor
    /// in the flat tree with a `container-type` other than `normal`), or one that is a container
    /// itself (its pseudo-elements query it), can read a stale answer. `innerText` reads its
    /// descendants' styles too: its subtree counts. `which` names the styles asked
    /// (`StyleLines`). A page with no `@container` rule is never reached. An element whose
    /// flat-tree parent cannot be told (a host child with no assigned slot) counts as reached;
    /// an ancestor with no published style generated no box in that build, so it measures no
    /// size a layout could change, and does not.
    fn container_reach(&self, scope: &StyleScope, which: StyleLines) -> bool {
        if !self.container_rules_present() {
            return false;
        }
        let Some(node) = scope.node.as_ref() else {
            return true;
        };
        let container = |n: &Node| {
            let raw = n.id.raw();
            let has = |lines: Option<String>| lines.is_some_and(|l| l.lines().any(|r| r.starts_with("container-type\t")));
            match which {
                StyleLines::Styled => has(self.style_of(true, raw)),
                StyleLines::LastBuilt => {
                    has(self.computed_of(raw)) || (self.style_lines.is_some() && has(self.style_of(true, raw)))
                }
            }
        };
        let mut at = Some(node.clone());
        while let Some(n) = at {
            if n.is_element() && container(&n) {
                return true;
            }
            at = match n.parent() {
                Some(p) if p.shadow_root().is_some() => match n.assigned_slot() {
                    Some(slot) => Some(slot),
                    None => return true,
                },
                Some(p) => Some(p),
                None => n.shadow_host(),
            };
        }
        // `innerText`'s subtree (#1699 delta R1 nit 3: the walk is not shared with the read's).
        // Asked of the styles the read then uses (`Styled`: a fresh build, or the one just
        // made), the lines this walk formats are the read's own, kept in `style_computed`, so
        // the read formats nothing twice; only the tree is walked twice. Asked before a build
        // (`LastBuilt`), it formats the last layout's lines, which the read also uses when the
        // answer is "lay out"; when it is not, the read formats the new build's lines for the
        // same elements again. Skipping the subtree here would save that, but a container in it
        // would then cost a whole style-only build before the layout. Sharing one walk needs a
        // cheaper `container-type` probe than formatted lines (an engine-side per-node flag).
        if scope.subtree {
            // Shadow trees too: a container in a descendant host's shadow tree can sit above a
            // slotted light child the read walks (#1699 HOLD 1). The read element's own shadow
            // tree first, then every descendant's.
            let mut stack: Vec<Rc<Node>> = node.children();
            if let Some(root) = node.shadow_root() {
                stack.extend(root.children());
            }
            while let Some(n) = stack.pop() {
                if n.is_element() && container(&n) {
                    return true;
                }
                if let Some(root) = n.shadow_root() {
                    stack.extend(root.children());
                }
                stack.extend(n.children());
            }
        }
        false
    }

    /// Whether `node` is in the bound document's tree (shadow trees included): what a build
    /// of that document styles.
    pub(crate) fn in_bound_document(&self, node: &Rc<Node>) -> bool {
        let mut top = node.clone();
        while let Some(up) = top.parent().or_else(|| top.shadow_host()) {
            top = up;
        }
        self.document.as_ref().is_some_and(|d| Rc::ptr_eq(d.root(), &top))
    }

    /// REBUILD-AUDIT-READS: an element's computed-style lines for a read of style alone: the
    /// last style-only build's while `fresh` (`DirtyMark::style_fresh`), else the last layout's.
    pub(crate) fn style_of(&self, fresh: bool, node: usize) -> Option<String> {
        let Some(lines) = self.style_lines.as_ref().filter(|_| fresh) else {
            return self.computed_of(node);
        };
        if let Some(kept) = self.style_computed.borrow().get(&node) {
            return Some(kept.clone());
        }
        let formatted = lines(node)?;
        self.style_computed.borrow_mut().insert(node, formatted.clone());
        Some(formatted)
    }

    /// The rect of a box under a transform, its own or one above it, as x, y,
    /// width, height: the bounding box of its corners taken up the chain. At
    /// each box its transform, about where layout put it, then its sticky
    /// shift, which carries the transform's origin along; then the scroll of
    /// the scroller above, inside that scroller's own transform. `None` when
    /// no transform is on the chain, and `moved_by` is the whole answer.
    fn transformed_rect(&self, geometry: &BoxGeometry) -> Option<(f32, f32, f32, f32)> {
        let mut chain = vec![(None, geometry)];
        let mut at = geometry.scroller;
        while let Some((node, above)) = at.and_then(|node| Some((node, self.geometry.get(&node)?))) {
            chain.push((Some(node), above));
            at = above.scroller;
        }
        if chain.iter().all(|(_, g)| g.transform.is_none()) {
            return None;
        }
        let scrolls = self.element_scrolls.borrow();
        // Each shift depends on those above it, so these go from the top.
        let mut shifts = vec![(0.0, 0.0); chain.len()];
        let mut moved = MovedBy::default();
        for (i, (node, g)) in chain.iter().enumerate().rev() {
            let before = moved.stuck;
            self.add_sticky(g, &scrolls.offsets, &mut moved);
            shifts[i] = (moved.stuck.0 - before.0, moved.stuck.1 - before.1);
            if node.is_some() && g.scrolls {
                moved.above = (0.0, 0.0);
            }
        }
        let (x, y, r, b) = (geometry.x, geometry.y, geometry.x + geometry.width, geometry.y + geometry.height);
        let mut corners = [(x, y), (r, y), (x, b), (r, b)];
        for (i, (node, g)) in chain.iter().enumerate() {
            let scroll = node.filter(|_| g.scrolls).and_then(|node| scrolls.offsets.get(&node));
            let (dx, dy) = scroll.copied().unwrap_or((0.0, 0.0));
            for c in corners.iter_mut() {
                let (px, py) = (c.0 - dx, c.1 - dy);
                let (tx, ty) = match g.transform {
                    Some(m) => (m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]),
                    None => (px, py),
                };
                *c = (tx + shifts[i].0, ty + shifts[i].1);
            }
        }
        let (mut left, mut top) = corners[0];
        let (mut right, mut bottom) = corners[0];
        for c in &corners[1..] {
            left = left.min(c.0);
            top = top.min(c.1);
            right = right.max(c.0);
            bottom = bottom.max(c.1);
        }
        Some((left, top, right - left, bottom - top))
    }

    /// Where the window is now, script's own scroll included.
    fn window_scroll(&self) -> (f32, f32) {
        let state = self.scroll_state.borrow();
        (state.x, state.y)
    }

    /// What the scrollers and sticky boxes above a box, and the box itself
    /// when it is sticky, have moved it by. Live: script reads a rect right
    /// after a scroll, before the engine hears of it.
    fn moved_by(&self, geometry: &BoxGeometry) -> MovedBy {
        let scrolls = self.element_scrolls.borrow();
        let mut moved = match geometry.scroller {
            Some(above) => self.moved_by_chain(above, &scrolls.offsets),
            None => MovedBy::default(),
        };
        self.add_sticky(geometry, &scrolls.offsets, &mut moved);
        moved
    }

    /// `moved_by` for what is under the box `node`, its own scroll included.
    fn moved_by_chain(&self, node: usize, offsets: &HashMap<usize, (f32, f32)>) -> MovedBy {
        let Some(geometry) = self.geometry.get(&node) else {
            return MovedBy::default();
        };
        let mut moved = match geometry.scroller {
            Some(above) => self.moved_by_chain(above, offsets),
            None => MovedBy::default(),
        };
        self.add_sticky(geometry, offsets, &mut moved);
        if geometry.scrolls {
            if let Some((dx, dy)) = offsets.get(&node) {
                moved.scrolled = (moved.scrolled.0 + dx, moved.scrolled.1 + dy);
            }
            moved.above = (0.0, 0.0);
        }
        moved
    }

    fn add_sticky(&self, geometry: &BoxGeometry, offsets: &HashMap<usize, (f32, f32)>, moved: &mut MovedBy) {
        let Some(rule) = geometry.sticky else {
            return;
        };
        let scroll = match rule.port {
            rustkit_css::StickyPort::Window => self.window_scroll(),
            rustkit_css::StickyPort::Still => (0.0, 0.0),
            rustkit_css::StickyPort::Element(node) => offsets.get(&node).copied().unwrap_or((0.0, 0.0)),
        };
        let (x, y) = rule.shift(scroll, moved.above);
        moved.stuck = (moved.stuck.0 + x, moved.stuck.1 + y);
        moved.above = (moved.above.0 + x, moved.above.1 + y);
    }

    /// What `ensure_geometry` gives, from a layout of the DOM as it is now:
    /// when script wrote to the DOM since the last layout was published, the
    /// page is laid out again first (forced layout), as in a browser.
    /// `read` names the read for the forced-layout log (`offset`, `rect`,
    /// `computed_style`, ...).
    pub(crate) fn ensure_fresh_geometry(host: &SharedDomHost, dirty: &crate::DirtyMark, read: &'static str) {
        Self::force_layout_if_written(host, dirty, read);
        host.borrow_mut().ensure_geometry();
    }

    /// The forced layout half of `ensure_fresh_geometry`, for reads that
    /// need the layout current but not the geometry maps (the scroll
    /// maximum).
    pub(crate) fn force_layout_if_written(host: &SharedDomHost, dirty: &crate::DirtyMark, read: &'static str) {
        dirty.check_parser_sheets();
        if !dirty.needs_layout_for(read) {
            return;
        }
        // Only a paint write is pending: an inline style's (TREE-REUSE step (2)), which names
        // itself, or Web Animations' layer (LAT7c), which does not.
        let cause = match dirty.written_since_layout() {
            true => dirty.cause().unwrap_or("other"),
            false => dirty.cause().unwrap_or("animation"),
        };
        Self::force_layout(host, dirty, read, cause);
    }

    /// Lay the page out again now, through the engine's forced layout,
    /// whatever was written: `force_layout_if_written` once it decided to,
    /// and a computed read that wants hidden subtrees styled (YAHOO-Y1).
    pub(crate) fn force_layout(host: &SharedDomHost, dirty: &crate::DirtyMark, read: &'static str, cause: &'static str) {
        let forced = {
            let mut h = host.borrow_mut();
            let spent = h.forced_in_task >= FORCED_LAYOUTS_PER_TASK;
            match (h.forced_layout.clone(), spent) {
                (Some(_), true) => {
                    h.note_forced_decline("budget spent");
                    None
                }
                (forced, _) => forced,
            }
        };
        let Some(forced) = forced else {
            return;
        };
        let started = std::time::Instant::now();
        // Outside the host borrow: the build does not read the host, and
        // runs no script.
        let mut writes = {
            let mut h = host.borrow_mut();
            ControlWrites {
                values: std::mem::take(&mut h.value_writes),
                checked: std::mem::take(&mut h.checked_writes),
                // A read for hidden styles wants a build, not a frame over the published boxes.
                layer_only: dirty.only_layer_written_since_layout() && cause != "hidden_style",
                style_only: false,
                log_since: h
                    .mutation_log
                    .as_ref()
                    .map(|log| log.borrow().forced_since(dirty.unlogged_epoch() != h.forced_unlogged_epoch)),
                probe: ForcedReadProbe {
                    read,
                    cause,
                    read_node: h.forced_read_node.take(),
                    other_write_pending: dirty.beyond_animation_layer(),
                    layout_write_pending: dirty.written_since_layout(),
                },
            }
        };
        let laid = forced(&mut writes);
        let mut h = host.borrow_mut();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        h.forced_ms += ms;
        // What the layout did not apply stays for the engine's flush.
        writes.values.append(&mut h.value_writes);
        h.value_writes = writes.values;
        writes.checked.append(&mut h.checked_writes);
        h.checked_writes = writes.checked;
        let Some(laid) = laid else {
            h.note_forced_decline("build state in use");
            return;
        };
        h.geometry.clear();
        h.computed.borrow_mut().clear();
        h.hidden_retried = false;
        h.computed_lines = laid.computed_lines;
        h.geometry_source = Some(PendingGeometry { source: laid.source, offset_size: laid.offset_size });
        // A new layout the observer tick has not read: its key moves here, not at the task's republish.
        h.layout_epoch += 1;
        h.hit_tester = laid.hit_tester;
        h.text_rects = laid.text_rects;
        // The document may have grown or shrunk: scrollTo clamps to the new
        // end, and an offset past it comes back to it.
        let scroll = h.scroll_state.clone();
        let mut s = scroll.borrow_mut();
        (s.max_x, s.max_y) = laid.max_scroll;
        s.x = s.x.min(s.max_x.max(0.0));
        s.y = s.y.min(s.max_y.max(0.0));
        h.scroll = (s.x, s.y);
        h.forced_in_task += 1;
        if !laid.framed {
            // FORCED-SUBTREE-BUILD: the next forced build splices into this one's tree.
            if let Some(log) = h.mutation_log.as_ref() {
                log.borrow_mut().forced_built();
            }
            h.forced_unlogged_epoch = dirty.unlogged_epoch();
        }
        if laid.framed {
            // LAT19: a frame over the published boxes, not a layout.
            h.forced_report.framed += 1;
            h.forced_report.framed_ms += ms;
        } else {
            h.forced_layouts += 1;
            h.forced_report.note(cause, read, ms);
        }
        dirty.laid_out();
    }

    /// REBUILD-AUDIT-READS: what `ensure_fresh_geometry` is for a read that needs computed
    /// style alone (`getComputedStyle(el).display`, `innerText`): after a write the computed
    /// style can see, style the DOM without laying it out (`force_style`). Chrome brings style
    /// up to date for such a read and lays out only for a layout-dependent property of a
    /// rendered box (CSSOM §resolved value). A write to Web Animations' layer alone keeps
    /// today's path: an animation frame over the published boxes answers it without a build
    /// (LAT19), and a build when it cannot.
    ///
    /// `scope` is the element read (and, for `innerText`, its subtree): a container query that
    /// could reach it makes the read lay out (`DomHost::container_reach`).
    pub(crate) fn ensure_fresh_style(host: &SharedDomHost, dirty: &crate::DirtyMark, read: &'static str, scope: &StyleScope) {
        dirty.check_parser_sheets();
        if dirty.style_fresh() {
            // A style-only build has every write, but it answered container queries with the
            // last layout's sizes: under a query container this read needs the layout.
            if host.borrow().container_reach(scope, StyleLines::Styled) {
                Self::force_layout(host, dirty, read, dirty.cause().unwrap_or("other"));
            }
            return;
        }
        if !dirty.needs_style() {
            return;
        }
        if dirty.only_layer_written_since_layout() {
            Self::ensure_fresh_geometry(host, dirty, read);
            return;
        }
        let cause = dirty.cause().unwrap_or("other");
        Self::force_style(host, dirty, read, cause, scope);
    }

    /// Style the page again now, without a layout pass (the engine's forced layout closure in
    /// its style-only mode), whatever was written: `ensure_fresh_style` once it decided to, and
    /// a style read that wants hidden subtrees styled (YAHOO-Y1). Counts against the task's
    /// forced-layout budget like a layout (it is a build), but not as a forced layout: the
    /// report's `styled`. The published geometry stays the last layout's, and a geometry read
    /// after it still lays out (`since_layout` is left set).
    pub(crate) fn force_style(
        host: &SharedDomHost,
        dirty: &crate::DirtyMark,
        read: &'static str,
        cause: &'static str,
        scope: &StyleScope,
    ) {
        // Container queries need the layout's container sizes: under a query container in the
        // last built styles, a forced layout, as on develop.
        if host.borrow().container_reach(scope, StyleLines::LastBuilt) {
            Self::force_layout(host, dirty, read, cause);
            return;
        }
        let forced = {
            let mut h = host.borrow_mut();
            let spent = h.forced_in_task >= FORCED_LAYOUTS_PER_TASK;
            match (h.forced_layout.clone(), spent) {
                (Some(_), true) => {
                    h.note_forced_decline("budget spent");
                    None
                }
                (forced, _) => forced,
            }
        };
        let Some(forced) = forced else {
            return;
        };
        let started = std::time::Instant::now();
        let mut writes = {
            let mut h = host.borrow_mut();
            ControlWrites {
                values: std::mem::take(&mut h.value_writes),
                checked: std::mem::take(&mut h.checked_writes),
                layer_only: false,
                style_only: true,
                log_since: None,
                probe: ForcedReadProbe {
                    read,
                    cause,
                    read_node: h.forced_read_node.take(),
                    other_write_pending: dirty.beyond_animation_layer(),
                    layout_write_pending: dirty.written_since_layout(),
                },
            }
        };
        let styled = forced(&mut writes);
        let mut h = host.borrow_mut();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        h.forced_ms += ms;
        writes.values.append(&mut h.value_writes);
        h.value_writes = writes.values;
        writes.checked.append(&mut h.checked_writes);
        h.checked_writes = writes.checked;
        let Some(styled) = styled else {
            h.note_forced_decline("build state in use");
            return;
        };
        let old_lines = std::mem::replace(&mut h.style_lines, styled.computed_lines);
        let old_computed = std::mem::take(&mut *h.style_computed.borrow_mut());
        // The build's own styles put a query container above the element (a write this task
        // made one, or a sheet brought the first `@container` rule): its answers are the old
        // sizes' (CQ1). Set it aside and lay out instead.
        if h.container_reach(scope, StyleLines::Styled) {
            h.style_lines = old_lines;
            *h.style_computed.borrow_mut() = old_computed;
            drop(h);
            Self::force_layout(host, dirty, read, cause);
            return;
        }
        h.hidden_retried = false;
        h.forced_in_task += 1;
        h.forced_report.styled += 1;
        h.forced_report.styled_ms += ms;
        dirty.styled();
    }

    /// YAHOO-Y1: before a computed read of an element no build styled,
    /// under a `display: none` element or in `<head>`, ask the engine to
    /// style hidden subtrees and lay the page out again, once per
    /// published layout. A page that never reads such an element never
    /// pays for styling them.
    /// `style_only`: the read needs style alone, and the build is a style-only one
    /// (`force_style`); the element's style is looked up as such a read looks it up.
    fn style_hidden_if_unstyled(host: &SharedDomHost, dirty: &crate::DirtyMark, args: &[JsValue], style_only: bool) {
        let fresh = style_only && dirty.style_fresh();
        let flags = {
            let mut h = host.borrow_mut();
            if h.hidden_retried || h.geometry.is_empty() && h.geometry_source.is_none() {
                return;
            }
            let Some(flags) = h.hidden_styles.clone() else {
                return;
            };
            let Some(node) = h.node(args) else {
                return;
            };
            // Metadata elements are never styled under a hidden ancestor.
            let metadata = node.tag_name().is_some_and(|t| {
                matches!(
                    t.to_ascii_lowercase().as_str(),
                    "script" | "style" | "meta" | "link" | "title" | "base" | "template" | "noscript"
                )
            });
            if !node.is_element() || metadata || h.style_of(fresh, node.id.raw()).is_some_and(|l| !svg_paint_rows_only(&l)) {
                return;
            }
            match h.under_unstyled_hidden(&node, fresh) {
                None => return,
                // The published layout styled the hidden subtrees: what it left
                // unstyled (a `<script>` in `<head>`, a detached tree) no build
                // styles. A forced build per read would buy nothing (#1670: 127
                // forced builds a run on yahoo).
                Some(None) if flags.walked.get() => return,
                Some(None) => flags.wanted.set(true),
                // SVG-CHILD-COMPUTED-STYLE: this svg's content alone.
                Some(Some(svg)) => flags.svg_wanted.borrow_mut().push(svg),
            }
            h.hidden_retried = true;
            (flags, node)
        };
        let (_flags, node) = flags;
        match style_only {
            true => Self::force_style(host, dirty, "computed_style", "hidden_style", &StyleScope { node: Some(node), subtree: false }),
            false => Self::force_layout(host, dirty, "computed_style", "hidden_style"),
        }
    }

    /// Whether `node` (an element with no published style) is in `<head>`,
    /// under an element whose published style is `display: none`, or under an
    /// inline `<svg>` (SVG-CHILD-COMPUTED-STYLE): the first ancestor with a
    /// published style, other than svg content's paint rows, decides. Elements
    /// of no document, or of another document's tree, are not.
    /// `Some(None)` for a hidden subtree's element, `Some(Some(svg))` for an inline svg's content
    /// (the svg's raw NodeId), `None` otherwise.
    fn under_unstyled_hidden(&self, node: &Rc<Node>, fresh: bool) -> Option<Option<usize>> {
        let Some(document) = self.document.as_ref() else {
            return None;
        };
        let in_document = |n: &Rc<Node>| {
            let mut top = n.clone();
            while let Some(p) = top.parent() {
                top = p;
            }
            Rc::ptr_eq(document.root(), &top)
        };
        let mut up = node.parent();
        while let Some(n) = up {
            if n.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("head")) {
                let head = n.parent().is_some_and(|p| document.document_element().is_some_and(|html| Rc::ptr_eq(&p, &html)));
                return head.then_some(None);
            }
            if let Some(lines) = self.style_of(fresh, n.id.raw()) {
                // SVG-CHILD-COMPUTED-STYLE: svg content not styled yet reads its paint rows alone;
                // look past it. The inline `<svg>` above it (a replaced box: its descendants have no
                // boxes) has its content styled the way a hidden subtree is, on demand.
                if svg_paint_rows_only(&lines) {
                    up = n.parent();
                    continue;
                }
                if lines.lines().any(|l| l == "display\tnone") {
                    // Hidden: and in this document's tree.
                    return in_document(&n).then_some(None);
                }
                let svg = n.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("svg"));
                return (svg && in_document(&n)).then_some(Some(n.id.raw()));
            }
            up = n.parent();
        }
        None
    }

    /// A read that wanted a forced layout answers from the last layout:
    /// one log line per script task (until `take_forced_layouts`).
    fn note_forced_decline(&mut self, why: &'static str) {
        if !std::mem::replace(&mut self.forced_declined, true) {
            tracing::info!(
                why,
                forced_layouts = self.forced_in_task,
                forced_ms = self.forced_ms,
                "Forced layout declined; reads answer from the last layout"
            );
        }
    }

    /// A new budget for forced layouts: the engine took the task's count,
    /// or published a layout of its own.
    pub(crate) fn renew_forced_budget(&mut self) {
        self.forced_in_task = 0;
        self.forced_ms = 0.0;
        self.forced_declined = false;
    }

    /// The forced layouts since the last call, which starts a new task's
    /// count and budget.
    pub(crate) fn take_forced_layouts(&mut self) -> u64 {
        self.renew_forced_budget();
        self.forced_report = crate::ForcedLayoutReport::default();
        std::mem::take(&mut self.forced_layouts)
    }

    /// `take_forced_layouts`, with the causes and time of the layouts.
    pub(crate) fn take_forced_report(&mut self) -> crate::ForcedLayoutReport {
        let report = std::mem::take(&mut self.forced_report);
        let count = self.take_forced_layouts();
        crate::ForcedLayoutReport { count, ..report }
    }

    pub(crate) fn note_scroll(&mut self, offset: (f32, f32)) {
        self.scroll = offset;
    }

    pub(crate) fn set_hit_tester(&mut self, tester: Option<HitTester>) {
        self.hit_tester = tester;
    }

    pub(crate) fn wants_wheel(&self) -> bool {
        self.wants_wheel.get()
    }

    pub(crate) fn wheel_blocking(&self) -> bool {
        self.wheel_blocking.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn wheel_blocking_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        self.wheel_blocking.clone()
    }

    /// A wheel handler attribute was written or parsed: something can hear
    /// and cancel the wheel.
    pub(crate) fn note_wheel_handler_attribute(&self, name: &str) {
        if name.eq_ignore_ascii_case("onwheel") || name.eq_ignore_ascii_case("onmousewheel") {
            self.wheel_handler_attribute.set(true);
            self.wants_wheel.set(true);
            self.wheel_blocking.store(true, std::sync::atomic::Ordering::Release);
        }
    }

    pub(crate) fn set_text_rects(&mut self, rects: Option<TextRects>) {
        self.text_rects = rects;
    }

    /// Bind `document`, returning the new generation.
    pub(crate) fn bind(&mut self, document: Rc<Document>) -> u32 {
        // A new document: what can hear the wheel is learned again, from
        // its handler attributes now and its listeners as they come.
        self.wants_wheel.set(false);
        self.wheel_blocking = Default::default();
        self.wheel_handler_attribute.set(false);
        let mut pending = vec![document.root().clone()];
        while let Some(node) = pending.pop() {
            if let NodeType::Element { attributes, .. } = &node.node_type {
                for name in attributes.keys() {
                    self.note_wheel_handler_attribute(name);
                }
            }
            pending.extend(node.children());
        }
        let templates = self.templates.get_mut();
        templates.clear();
        // The page's own document owns itself and every node it has; what
        // is made or moved in later takes its document from there.
        document.root().set_owner(document.root().id.raw());
        adopt_template_contents(&document, document.root(), templates);
        self.document = Some(document);
        self.generation += 1;
        // The engine installs one for the new document with its first layout.
        self.forced_layout = None;
        self.values.clear();
        self.value_writes.clear();
        self.checked_writes.clear();
        self.checked.clear();
        self.submit_requests.clear();
        self.navigation_requests.clear();
        self.stop_requested = false;
        self.parser_stopped = false;
        self.stopped_writes.clear();
        self.navigation_initiators.clear();
        self.navigation_policies.clear();
        self.taken_policy = None;
        self.submit_frames.clear();
        self.taken_initiators = (None, None);
        self.inserted_scripts.clear();
        self.image_writes.get_mut().clear();
        self.image_loading.get_mut().clear();
        self.generation
    }

    /// Record the value the user typed into a control, so script reads it.
    pub(crate) fn sync_value(&mut self, node: usize, value: String) {
        self.values.insert(node, value);
    }

    pub(crate) fn take_value_writes(&mut self) -> Vec<(usize, String)> {
        std::mem::take(&mut self.value_writes)
    }

    pub(crate) fn take_checked_writes(&mut self) -> Vec<(usize, Option<bool>)> {
        std::mem::take(&mut self.checked_writes)
    }

    pub(crate) fn take_submit_requests(&mut self) -> Vec<(usize, Option<usize>)> {
        if !self.submit_requests.is_empty() {
            self.taken_initiators.1 = std::mem::take(&mut self.submit_frames).pop();
        }
        std::mem::take(&mut self.submit_requests)
    }

    /// `window.stop()`: every navigation script asked for and the embedder has not taken (a
    /// `location` write, a submitted form) is dropped, and the engine is told to stop the load.
    pub(crate) fn stop_script_navigations(&mut self) {
        self.navigation_requests.clear();
        self.navigation_initiators.clear();
        self.navigation_policies.clear();
        self.submit_requests.clear();
        self.submit_frames.clear();
        self.stop_requested = true;
        // What was written and has not settled: not only what the engine has yet to take (a
        // `stop()` from a handler or a timer comes turns after the engine took the write).
        let mut writes: HashSet<usize> = self.image_writes.get_mut().drain().collect();
        writes.extend(self.image_loading.get_mut().drain());
        let mut writes: Vec<usize> = writes.into_iter().collect();
        writes.sort_unstable();
        self.stopped_writes.extend(writes);
    }

    pub(crate) fn take_stopped_writes(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.stopped_writes)
    }

    pub(crate) fn mark_parser_stopped(&mut self) {
        self.parser_stopped = true;
    }

    pub(crate) fn parser_stopped(&self) -> bool {
        self.parser_stopped
    }

    pub(crate) fn take_stop_request(&mut self) -> bool {
        std::mem::take(&mut self.stop_requested)
    }

    /// The initiators of the requests the last takes took (see `taken_initiators`).
    pub(crate) fn take_navigation_initiators(
        &mut self,
    ) -> (Option<(String, Vec<rustkit_js::ScriptFrame>)>, Option<Vec<rustkit_js::ScriptFrame>>) {
        std::mem::take(&mut self.taken_initiators)
    }

    pub(crate) fn navigation_requested(&self) -> bool {
        !self.navigation_requests.is_empty()
    }

    pub(crate) fn take_navigation_requests(&mut self) -> Vec<(String, bool)> {
        if !self.navigation_requests.is_empty() {
            self.taken_initiators.0 = std::mem::take(&mut self.navigation_initiators).pop();
            self.taken_policy = std::mem::take(&mut self.navigation_policies).pop().filter(|p| !p.is_empty());
        }
        std::mem::take(&mut self.navigation_requests)
    }

    /// The own referrer policy of the last navigation request taken, once (None: the page's).
    pub(crate) fn take_navigation_referrer_policy(&mut self) -> Option<String> {
        self.taken_policy.take()
    }

    pub(crate) fn take_inserted_scripts(&mut self) -> Vec<crate::InsertedScript> {
        std::mem::take(&mut self.inserted_scripts)
    }

    /// DOM-NODE-TABLE: no detached root is waiting on Rust's hold.
    pub(crate) fn held_roots_empty(&self) -> bool {
        self.held_roots.borrow().is_empty()
    }

    /// DOM-NODE-TABLE: whether the bound document made nodes since the last sweep.
    pub(crate) fn nursery_pending(&self) -> bool {
        self.document.as_ref().is_some_and(|d| d.nursery_pending())
    }

    fn document_for(&self, generation: &JsValue) -> Option<&Rc<Document>> {
        match generation {
            JsValue::Number(n) if *n == self.generation as f64 => self.document.as_ref(),
            _ => None,
        }
    }

    /// The NodeId of the node `args[0]` (generation) and `args[1]` name,
    /// if it is in the bound document.
    pub(crate) fn node_of(host: &SharedDomHost, args: &[JsValue]) -> Option<usize> {
        host.borrow().node(args).map(|n| n.id.raw())
    }

    /// The `src` and `srcset` attributes of the bound document's node
    /// `node` as they are now, when it is an `<img>` element.
    pub(crate) fn img_sources(&self, node: usize) -> Option<(Option<String>, Option<String>)> {
        let node = self.document.as_ref()?.get_node(NodeId::new(node))?;
        if !node.tag_name().is_some_and(|tag| tag.eq_ignore_ascii_case("img")) {
            return None;
        }
        Some((node.get_attribute("src").map(str::to_string), node.get_attribute("srcset").map(str::to_string)))
    }

    /// Whether the bound document's media element `node` was made with a `muted`
    /// attribute (rustkit-dom `Document::default_muted`): its `muted` starts true.
    pub(crate) fn default_muted(&self, node: usize) -> bool {
        self.document.as_ref().is_some_and(|d| d.default_muted(NodeId::new(node)))
    }

    /// The `sandbox` attribute of the bound document's node `node`, as it
    /// is now (`None`: no such attribute, or no such node).
    pub(crate) fn frame_sandbox(&self, node: usize) -> Option<String> {
        let node = self.document.as_ref()?.get_node(NodeId::new(node))?;
        node.get_attribute("sandbox").map(str::to_string)
    }

    /// The bound document's iframes that have a `sandbox` attribute, with
    /// its value, by NodeId.
    pub(crate) fn frames_with_sandbox(&self) -> HashMap<usize, String> {
        let mut found = HashMap::new();
        if let Some(document) = &self.document {
            for frame in document.get_elements_by_tag_name("iframe") {
                if let Some(value) = frame.get_attribute("sandbox") {
                    found.insert(frame.id.raw(), value.to_string());
                }
            }
        }
        found
    }

    /// The node named by `args[0]` (generation) and `args[1]` (NodeId).
    fn node(&self, args: &[JsValue]) -> Option<Rc<Node>> {
        self.node_at(args, 1)
    }

    /// The node whose NodeId is `args[index]`, in the generation `args[0]`.
    fn node_at(&self, args: &[JsValue], index: usize) -> Option<Rc<Node>> {
        let document = self.document_for(args.first()?)?;
        match args.get(index)? {
            JsValue::Number(n) if *n >= 0.0 && n.fract() == 0.0 => {
                document.get_node(NodeId::new(*n as usize))
            }
            _ => None,
        }
    }
}

/// The elements under `node` a query asks the matcher about, in document
/// order, into `out`: all of them while `inside`, else only those under an
/// element whose id is `anchor`. With `first`, stops at the first match and
/// answers true.
fn query_walk(
    node: &Rc<Node>,
    anchor: Option<&str>,
    inside: bool,
    first: bool,
    test: &dyn Fn(&Rc<Node>) -> bool,
    out: &mut Vec<Rc<Node>>,
) -> bool {
    for child in node.children() {
        let element = child.is_element();
        if element && inside && test(&child) {
            out.push(child.clone());
            if first {
                return true;
            }
        }
        let child_inside = inside || (element && anchor.is_some_and(|id| has_id_like(&child, id)));
        if query_walk(&child, anchor, child_inside, first, test, out) {
            return true;
        }
    }
    false
}

/// The id a selector is anchored to: `#id` then a descendant or child
/// combinator (`#a p`, `#a > p .b`), so every match is under an element
/// with that id. None for anything else: a list, a sibling combinator after
/// the id, a compound with more than the id (`#a.b p`), an escape in it.
fn query_id_anchor(selector: &str) -> Option<&str> {
    let s = selector.trim();
    if s.contains(',') {
        return None;
    }
    let rest = s.strip_prefix('#')?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(rest.len());
    let (id, after) = rest.split_at(end);
    if id.is_empty() || id.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let combinator = after.trim_start();
    if combinator.is_empty() || after.len() == combinator.len() && !combinator.starts_with('>') {
        return None;
    }
    (!combinator.starts_with(['+', '~', '|'])).then_some(id)
}

/// Does `node`'s id equal `id`, ignoring ASCII case? A superset of what
/// matches (quirks-mode documents compare ids that way): the matcher still
/// decides each element.
fn has_id_like(node: &Rc<Node>, id: &str) -> bool {
    node.get_attribute("id").is_some_and(|v| v.eq_ignore_ascii_case(id))
}

/// Is `node` in `document`'s tree? Removed nodes stay in the Document's
/// node table (their wrappers keep working), so tables that predate the
/// removal, like the id index, need this check.
fn is_connected(node: &Rc<Node>, document: &Document) -> bool {
    let root = document.root().id;
    let mut current = Some(node.clone());
    while let Some(n) = current {
        if n.id == root {
            return true;
        }
        current = n.parent();
    }
    false
}

/// The first element in tree order whose id is `id`.
fn first_with_id(document: &Document, id: &str) -> Option<Rc<Node>> {
    let mut found = None;
    document.traverse(|n| {
        if found.is_none() && n.get_attribute("id") == Some(id) {
            found = Some(n.clone());
        }
    });
    found
}

/// DOM §4.2.2.1 "host-including inclusive ancestor": is `ancestor` `node`
/// or one of its ancestors, climbing from a shadow root to its host, so a
/// host cannot be inserted into its own shadow tree?
fn is_host_including_inclusive_ancestor(ancestor: &Rc<Node>, node: &Rc<Node>) -> bool {
    // A new leaf cannot contain the destination. A childless host
    // can still contain it through its shadow root.
    if ancestor.first_child().is_none() && ancestor.shadow_root().is_none() {
        return ancestor.id == node.id;
    }
    let mut current = Some(node.clone());
    while let Some(n) = current {
        if n.id == ancestor.id {
            return true;
        }
        current = n.parent().or_else(|| n.shadow_host());
    }
    false
}

fn is_child_of(node: &Rc<Node>, parent: &Rc<Node>) -> bool {
    node.parent().is_some_and(|p| p.id == parent.id)
}

/// DOM §4.2.3 "pre-insert" `node` into `parent` before `child` (`None`
/// appends). Returns the DOMException name on a failed validity check,
/// before anything is touched. `replacing`: the caller takes `child` out
/// next (replaceChild, replaceWith), so a Document is checked by the
/// "replace" rules, which do not count `child` itself.
fn pre_insert(
    parent: &Rc<Node>,
    node: &Rc<Node>,
    child: Option<Rc<Node>>,
    replacing: bool,
) -> Result<(), &'static str> {
    let document = matches!(parent.node_type, NodeType::Document);
    if !document && !parent.is_element() && !is_fragment(parent) {
        return Err("HierarchyRequestError");
    }
    if is_host_including_inclusive_ancestor(node, parent) || node.is_shadow_root() {
        return Err("HierarchyRequestError");
    }
    if child.as_ref().is_some_and(|c| !is_child_of(c, parent)) {
        return Err("NotFoundError");
    }
    match node.node_type {
        NodeType::Document => return Err("HierarchyRequestError"),
        NodeType::DocumentType { .. } if !document => return Err("HierarchyRequestError"),
        NodeType::Text(_) if document => return Err("HierarchyRequestError"),
        _ => {}
    }
    if document {
        document_child_check(parent, node, child.as_ref(), replacing)?;
    }
    // Inserting a node before itself inserts it before its next sibling.
    let child = match child {
        Some(c) if c.id == node.id => node.next_sibling(),
        other => other,
    };
    // Inserting a fragment inserts its children, in order, and empties it.
    let insert = |node: Rc<Node>| {
        node.remove_from_parent();
        match &child {
            Some(c) => parent.insert_before(node, c.clone()),
            None => parent.append_child(node),
        }
    };
    if is_fragment(node) {
        node.children().into_iter().for_each(insert);
    } else {
        insert(node.clone());
    }
    Ok(())
}

/// DOM §4.2.3 step 6 of "ensure pre-insert validity" (and step 6 of
/// "replace"): a Document has at most one element child and one doctype,
/// the doctype before the element.
fn document_child_check(
    document: &Rc<Node>,
    node: &Rc<Node>,
    child: Option<&Rc<Node>>,
    replacing: bool,
) -> Result<(), &'static str> {
    let is_doctype = |n: &Rc<Node>| matches!(n.node_type, NodeType::DocumentType { .. });
    let kids = document.children();
    // When replacing, `child` is about to leave and does not count.
    let counted = |n: &&Rc<Node>| !(replacing && child.is_some_and(|c| c.id == n.id));
    let has_element = kids.iter().filter(counted).any(|n| n.is_element());
    let has_doctype = kids.iter().filter(counted).any(is_doctype);
    let at = child.and_then(|c| kids.iter().position(|k| k.id == c.id));
    let doctype_after = at.is_some_and(|i| kids[i + 1..].iter().any(is_doctype));
    let element_before = at.is_some_and(|i| kids[..i].iter().any(|n| n.is_element()));
    let before_doctype = !replacing && child.is_some_and(is_doctype);
    let one_element = |elements: usize| {
        elements == 1 && (has_element || before_doctype || doctype_after)
    };
    let bad = match node.node_type {
        NodeType::DocumentFragment => {
            let inner = node.children();
            let elements = inner.iter().filter(|n| n.is_element()).count();
            elements > 1
                || inner.iter().any(|n| matches!(n.node_type, NodeType::Text(_)))
                || one_element(elements)
        }
        NodeType::Element { .. } => one_element(1),
        NodeType::DocumentType { .. } => {
            has_doctype || element_before || (child.is_none() && has_element)
        }
        _ => false,
    };
    match bad {
        true => Err("HierarchyRequestError"),
        false => Ok(()),
    }
}

fn is_fragment(node: &Node) -> bool {
    matches!(node.node_type, NodeType::DocumentFragment)
}

fn is_template(node: &Node) -> bool {
    is_html_element(node) && node.tag_name() == Some("template")
}

/// HTML §4.12.3: a parsed `<template>`'s children belong to its content,
/// a DocumentFragment outside the tree, not to the element. Gives every
/// template in `root`'s subtree (`root` included, and templates nested in
/// the moved content) a content fragment and moves its children there.
/// Run on freshly parsed nodes only: children script appends to a
/// template later stay real children, as in the spec.
/// Where the table of template contents keeps the inert document that
/// owns them all (HTML §4.12.3 "template contents owner document"). No
/// node has NodeId 0.
const TEMPLATE_OWNER: usize = 0;

/// The document that owns every template's contents, made on first use.
fn template_owner(document: &Document, templates: &mut HashMap<usize, Rc<Node>>) -> usize {
    templates
        .entry(TEMPLATE_OWNER)
        .or_insert_with(|| {
            let doc = document.create_node(NodeType::Document);
            doc.set_owner(doc.id.raw());
            doc
        })
        .id
        .raw()
}

fn adopt_template_contents(
    document: &Document,
    root: &Rc<Node>,
    templates: &mut HashMap<usize, Rc<Node>>,
) {
    let owner = template_owner(document, templates);
    let mut pending = vec![root.clone()];
    while let Some(node) = pending.pop() {
        if is_template(&node) {
            let content = templates
                .entry(node.id.raw())
                .or_insert_with(|| {
                    // A template's contents are in the inert document that
                    // holds every template's contents (its owner document).
                    let fragment = document.create_node(NodeType::DocumentFragment);
                    fragment.set_owner(owner);
                    fragment
                })
                .clone();
            for child in node.children() {
                child.remove_from_parent();
                content.append_child(child);
            }
            pending.push(content);
        }
        pending.extend(node.shadow_root());
        pending.extend(node.children());
    }
}

/// Whether this insertion can skip the frame hook. The common element
/// arrives empty or carrying just its text. Fragments need the hook even
/// after they have emptied into their destination.
fn mutate(host: &DomHost, args: &[JsValue]) -> Result<bool, &'static str> {
    let (Some(parent), Some(node)) = (host.node_at(args, 2), host.node_at(args, 3)) else {
        return Err("NotFoundError");
    };
    match string_arg(args, 1) {
        Some("insert") => {
            let child = match args.get(4) {
                None | Some(JsValue::Null) | Some(JsValue::Undefined) => None,
                Some(_) => Some(host.node_at(args, 4).ok_or("NotFoundError")?),
            };
            let replacing = matches!(args.get(5), Some(JsValue::Boolean(true)));
            pre_insert(&parent, &node, child, replacing)?;
            Ok(node.tag_name().is_some_and(|tag| !tag.eq_ignore_ascii_case("iframe"))
                && node.first_child().is_none_or(|c| c.is_text() && c.next_sibling().is_none()))
        }
        Some("remove") if is_child_of(&node, &parent) => {
            node.remove_from_parent();
            Ok(false)
        }
        Some("remove") => Err("NotFoundError"),
        _ => Err("NotSupportedError"),
    }
}

/// Is `name` usable as an element or attribute name? A simplified XML
/// `Name` check: non-empty, and none of the characters that end a name in
/// the HTML tokenizer. Failing it is DOM's InvalidCharacterError.
fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(|c| {
            c.is_ascii_whitespace() || matches!(c, '\0' | '/' | '>' | '=' | '"' | '\'' | '<')
        })
}

/// `write(gen, op, id, a, b)`: one write to a node's own data, or a node
/// creation. `Ok` carries what to return to script (a new node's id, or
/// null) and the §3 bucket the write dirtied.
fn write(host: &DomHost, args: &[JsValue]) -> Result<(JsValue, DomDirty), &'static str> {
    let document = args
        .first()
        .and_then(|g| host.document_for(g))
        .ok_or("NotFoundError")?;
    let op = string_arg(args, 1).ok_or("NotSupportedError")?;
    if let Some(kind) = op.strip_prefix("create:") {
        let data = string_arg(args, 2).unwrap_or("").to_string();
        // DOMParser (HTML §8.5.1): parse `data` as a whole HTML document,
        // then copy it under a detached Document node here. Its nodes share
        // this Document's node table (so wrappers and tree moves work on
        // them) but are in no rendered tree.
        // Range.createContextualFragment: the fragment parsing algorithm
        // with `data` as the context element's tag and the HTML in the
        // next argument. The fragment is detached. Script marks its
        // `<script>` elements so they run when the fragment is inserted.
        if kind == "fragmentHTML" {
            let context = if data.is_empty() { "body" } else { data.as_str() };
            let html = string_arg(args, 3).unwrap_or("");
            // The fragment is the range's document's (`args[4]`, its
            // Document node) and is parsed with that document's scripting
            // flag: on only for the page's own document when it runs
            // script; off for any other, or when the document is unknown.
            let owner = number_arg(args, 4)
                .filter(|n| *n >= 0.0)
                .and_then(|n| document.get_node(NodeId::new(n as usize)))
                .filter(|n| matches!(n.node_type, NodeType::Document))
                .map_or(0, |n| n.owner_document_id());
            let scripting = document.scripting() && owner == document.root().id.raw();
            let nodes = document
                .parse_fragment_scripted(html, context, true, false, scripting)
                .map_err(|_| "SyntaxError")?;
            let fragment = document.create_node(NodeType::DocumentFragment);
            fragment.set_owner(owner);
            let templates = &mut host.templates.borrow_mut();
            for child in nodes {
                adopt_template_contents(document, &child, templates);
                fragment.append_child(child);
            }
            return Ok((node_id(Some(fragment)), DomDirty::Clean));
        }
        if kind == "document" {
            let parsed = Document::parse_html(&data).map_err(|_| "SyntaxError")?;
            let doc = document.create_node(NodeType::Document);
            // Scripting is off in it: what is put in it is its.
            doc.set_owner(doc.id.raw());
            let templates = &mut host.templates.borrow_mut();
            for child in parsed.root().children() {
                // The parsed tree's NodeIds are its own: clone with an
                // empty template table, then give its templates content.
                doc.append_child(clone_node(document, &child, true, &mut HashMap::new()));
            }
            // An HTML document always has a body, but rustkit-html drops
            // it (and the text) for text-only input; supply an empty one.
            // A frameset document's body element is its frameset (§3.1.3).
            if let Some(html) = doc
                .children()
                .into_iter()
                .find(|n| n.tag_name() == Some("html"))
            {
                if !html.children().iter().any(|n| matches!(n.tag_name(), Some("body") | Some("frameset"))) {
                    html.append_child(document.create_node(NodeType::Element {
                        tag_name: String::from("body"),
                        namespace: String::from("http://www.w3.org/1999/xhtml"),
                        attributes: Default::default(),
                    }));
                }
            }
            adopt_template_contents(document, &doc, templates);
            return Ok((node_id(Some(doc)), DomDirty::Clean));
        }
        let node_type = match kind {
            "element" if is_valid_name(&data) => NodeType::Element {
                // An HTML document lowercases the name it is given.
                tag_name: data.to_ascii_lowercase(),
                namespace: String::from("http://www.w3.org/1999/xhtml"),
                attributes: Default::default(),
            },
            "element" => return Err("InvalidCharacterError"),
            "text" => NodeType::Text(data),
            "comment" => NodeType::Comment(data),
            "fragment" => NodeType::DocumentFragment,
            _ => return Err("NotSupportedError"),
        };
        // A detached node is in no tree, so nothing needs a restyle yet.
        let node = document.create_node(node_type);
        if let Some(owner_id) = number_arg(args, 3).filter(|n| *n >= 0.0) {
            if let Some(owner) = document.get_node(NodeId::new(owner_id as usize)) {
                if matches!(owner.node_type, NodeType::Document) {
                    node.set_owner(owner.owner_document_id());
                }
            }
        }
        adopt_template_contents(document, &node, &mut host.templates.borrow_mut());
        return Ok((node_id(Some(node)), DomDirty::Clean));
    }
    let node = host.node_at(args, 2).ok_or("NotFoundError")?;
    match (op, &node.node_type) {
        (
            "setAttr" | "removeAttr",
            NodeType::Element {
                tag_name,
                namespace,
                attributes,
            },
        ) => {
            let name = string_arg(args, 3).ok_or("InvalidCharacterError")?;
            if !is_valid_name(name) {
                return Err("InvalidCharacterError");
            }
            let name = if is_html_element(&node) {
                name.to_ascii_lowercase()
            } else {
                name.to_string()
            };
            // An `<img>` in a template's contents is in an inert document:
            // Chrome does not fetch it, so the engine is not told of it.
            if op == "setAttr" && tag_name == "img" && matches!(name.as_str(), "src" | "srcset") {
                let mut top = node.clone();
                while let Some(parent) = top.parent() {
                    top = parent;
                }
                let in_template = host.templates.borrow().values().any(|content| Rc::ptr_eq(content, &top));
                if !in_template {
                    host.image_writes.borrow_mut().insert(node.id.raw());
                    host.image_loading.borrow_mut().insert(node.id.raw());
                }
            }
            let mut attributes = attributes.clone();
            let changed = if op == "setAttr" {
                let value = string_arg(args, 4).unwrap_or("").to_string();
                attributes.insert(name, value.clone()) != Some(value)
            } else {
                attributes.remove(&name).is_some()
            };
            if !changed {
                return Ok((JsValue::Null, DomDirty::Clean));
            }
            document.replace_node_data(
                node.id,
                NodeType::Element {
                    tag_name: tag_name.clone(),
                    namespace: namespace.clone(),
                    attributes,
                },
            );
            // Pin §3.3 restyles `style`/`class`/`id`; any other attribute
            // restyles too, since attribute selectors can match on it.
            Ok((JsValue::Null, DomDirty::Style))
        }
        ("setText", NodeType::Text(old) | NodeType::Comment(old)) => {
            let data = string_arg(args, 3).unwrap_or("").to_string();
            // LAT7: the same data again changes nothing.
            if *old == data {
                return Ok((JsValue::Null, DomDirty::Clean));
            }
            let (node_type, bucket) = match node.node_type {
                // Pin §3.3: a text change relayouts.
                NodeType::Text(_) => (NodeType::Text(data), DomDirty::Layout),
                // A comment is never styled or laid out.
                _ => (NodeType::Comment(data), DomDirty::Clean),
            };
            document.replace_node_data(node.id, node_type);
            Ok((JsValue::Null, bucket))
        }
        // DOM §4.4 textContent setter on an element or fragment: replace
        // all children with one Text node (none for the empty string).
        ("setText", NodeType::Element { .. } | NodeType::DocumentFragment) => {
            let removed: usize = node.children().iter().map(|child| child.subtree_len()).sum();
            let tag = node.tag_name().unwrap_or("-").to_string();
            let id = node.get_attribute("id").unwrap_or("").to_string();
            rustkit_dom::note_large_clear(&tag, &id, removed);
            for child in node.children() {
                child.remove_from_parent();
            }
            let data = string_arg(args, 3).unwrap_or("");
            if !data.is_empty() {
                node.append_child(document.create_node(NodeType::Text(data.to_string())));
            }
            Ok((JsValue::Null, DomDirty::Style))
        }
        // Documents and doctypes ignore textContent writes.
        ("setText", _) => Ok((JsValue::Null, DomDirty::Clean)),
        // Cloning a document needs a second Document; not yet.
        ("clone", NodeType::Document) => Err("NotSupportedError"),
        // The clone is detached, so nothing needs a restyle yet.
        ("clone", _) => {
            let deep = matches!(args.get(3), Some(JsValue::Boolean(true)));
            let templates = &mut host.templates.borrow_mut();
            let copy = clone_node(document, &node, deep, templates);
            Ok((node_id(Some(copy)), DomDirty::Clean))
        }
        // `adoptTo(doc)`: the node (just made by, adopted by or imported
        // into the document `doc`) takes that document's scripting state.
        ("adoptTo", _) => {
            let owner = number_arg(args, 3)
                .filter(|n| *n >= 0.0)
                .and_then(|n| document.get_node(NodeId::new(n as usize)))
                .ok_or("NotFoundError")?;
            if !matches!(owner.node_type, NodeType::Document) {
                return Err("NotSupportedError");
            }
            // Every Document node owns itself, the page's included.
            node.set_owner(owner.owner_document_id());
            Ok((JsValue::Null, DomDirty::Clean))
        }
        // HTML §8.5 innerHTML setter: parse as the element's contents (the
        // fragment parsing algorithm), then replace all children with it.
        // A template's innerHTML is its content's (HTML §4.12.3).
        ("setHTML", NodeType::Element { tag_name, .. }) => {
            let html = string_arg(args, 3).unwrap_or("");
            // The fragment's scripting flag is its context element's
            // document's (HTML §13.4): off in a template's contents and in
            // a document `DOMParser` or `createHTMLDocument` made, whose
            // nodes live in this Document under a Document node of their
            // own, so `<noscript>` content there is elements.
            let mut top = node.clone();
            while let Some(parent) = top.parent() {
                top = parent;
            }
            let inert = tag_name.eq_ignore_ascii_case("template")
                || node.owner_document_id() != document.root().id.raw()
                || (matches!(top.node_type, NodeType::Document) && !Rc::ptr_eq(&top, document.root()));
            let nodes = document
                .parse_fragment_scripted(
                    html,
                    tag_name,
                    is_in_html_content(&node),
                    node.holds_svg_content(),
                    document.scripting() && !inert,
                )
                .map_err(|_| "SyntaxError")?;
            let templates = &mut host.templates.borrow_mut();
            let target = templates
                .get(&node.id.raw())
                .cloned()
                .unwrap_or(node.clone());
            let removed: usize = target.children().iter().map(|child| child.subtree_len()).sum();
            let tag = target.tag_name().unwrap_or("-").to_string();
            let id = target.get_attribute("id").unwrap_or("").to_string();
            rustkit_dom::note_large_clear(&tag, &id, removed);
            for child in target.children() {
                child.remove_from_parent();
            }
            for child in nodes {
                adopt_template_contents(document, &child, templates);
                target.append_child(child);
            }
            Ok((JsValue::Null, DomDirty::Style))
        }
        ("setInnerText", NodeType::Element { .. }) => {
            inner_text::set_inner_text(document, &node, string_arg(args, 3).unwrap_or(""));
            Ok((JsValue::Null, DomDirty::Style))
        }
        _ => Err("NotSupportedError"),
    }
}

/// The per-node record a `write` op makes (the `MutationLog`), read before
/// the write so `class` and `id` keep their old value. `None` for an op
/// that writes no connected data (creation, clone) or an unknown node.
fn holds_sheet_owner(node: &Rc<Node>) -> bool {
    matches!(node.tag_name().map(str::to_ascii_lowercase).as_deref(), Some("style" | "link"))
        || node.children().iter().any(holds_sheet_owner)
}

fn write_record(host: &DomHost, args: &[JsValue]) -> Option<MutationRecord> {
    let node = host.node_at(args, 2)?;
    let record = |kind, attr: Option<String>, old: Option<String>| MutationRecord {
        node: node.id.raw(),
        kind,
        attr,
        old,
        child: None,
        gap: None,
    };
    match (string_arg(args, 1)?, &node.node_type) {
        ("setAttr" | "removeAttr", NodeType::Element { .. }) => {
            let name = string_arg(args, 3)?;
            // Every attribute write passes here: a wheel handler attribute
            // can hear and cancel the wheel (`note_wheel_handler_attribute`).
            if string_arg(args, 1) == Some("setAttr") {
                host.note_wheel_handler_attribute(name);
            }
            let name = if is_html_element(&node) {
                name.to_ascii_lowercase()
            } else {
                name.to_string()
            };
            let old = matches!(name.as_str(), "class" | "id" | "style")
                .then(|| node.get_attribute(&name).map(str::to_string))
                .flatten();
            let kind = match name.as_str() {
                "style" => MutationKind::Style,
                _ => MutationKind::Attribute,
            };
            Some(record(kind, Some(name), old))
        }
        ("setText", NodeType::Text(_) | NodeType::Comment(_)) => Some(record(MutationKind::Text, None, None)),
        // The element's children are replaced.
        // A write that replaces every child says in `old` when it takes a `<style>` or `<link>` away: the
        // old children are gone by flush time, and a sheet leaving body restyles the whole page.
        ("setText" | "setHTML" | "setInnerText", _) => {
            let held_sheet = node.children().iter().any(holds_sheet_owner);
            Some(record(MutationKind::ChildList, None, held_sheet.then(|| "sheet".to_string())))
        }
        _ => None,
    }
}

/// The per-node records a `mutate` op makes: the parent with the node it
/// gained or lost. A move also records the parent it left; a fragment
/// inserts its children, not itself.
fn mutate_records(host: &DomHost, args: &[JsValue]) -> Vec<MutationRecord> {
    let (Some(parent), Some(node)) = (host.node_at(args, 2), host.node_at(args, 3)) else {
        return Vec::new();
    };
    let record = |parent: usize, child: usize, gap: Option<Gap>| MutationRecord {
        node: parent,
        kind: MutationKind::ChildList,
        attr: None,
        old: None,
        child: Some(child),
        gap,
    };
    // Where `node` sits now, as the place it leaves: the element before it.
    let gap = || {
        let mut at = node.previous_sibling();
        while let Some(prev) = at.clone().filter(|p| !p.is_element()) {
            at = prev.previous_sibling();
        }
        Some(Gap { after: at.map(|p| p.id.raw()) })
    };
    match string_arg(args, 1) {
        Some("insert") if matches!(node.node_type, NodeType::DocumentFragment) => node
            .children()
            .iter()
            .map(|c| record(parent.id.raw(), c.id.raw(), None))
            .collect(),
        Some("insert") => node
            .parent()
            .map(|old| record(old.id.raw(), node.id.raw(), gap()))
            .into_iter()
            .chain([record(parent.id.raw(), node.id.raw(), None)])
            .collect(),
        Some("remove") => vec![record(parent.id.raw(), node.id.raw(), gap())],
        _ => Vec::new(),
    }
}

/// Diagnostic (`RUST_LOG=rustkit_bindings::dom=trace`): the write that
/// dirtied the page, and whether its node (the parent, for a tree write) is
/// in the document at all.
fn trace_dirty(host: &DomHost, args: &[JsValue], bucket: DomDirty) {
    if bucket == DomDirty::Clean || !tracing::enabled!(tracing::Level::TRACE) {
        return;
    }
    let node = host.node_at(args, 2);
    let connected = match (&node, args.first().and_then(|g| host.document_for(g))) {
        (Some(node), Some(document)) => is_connected(node, document),
        _ => false,
    };
    let tag = node.as_ref().and_then(|n| n.tag_name()).unwrap_or("").to_string();
    let detail: String = string_arg(args, 3).unwrap_or("").chars().take(48).collect();
    tracing::trace!(op = string_arg(args, 1).unwrap_or(""), %tag, connected, %detail, ?bucket, "DOM write dirtied the page");
}

/// The kind of a dirtying `write` op, for the relayout cause log.
fn write_kind(args: &[JsValue]) -> MutationKind {
    match string_arg(args, 1) {
        Some("setAttr" | "removeAttr")
            if string_arg(args, 3).is_some_and(|name| name.eq_ignore_ascii_case("style")) =>
        {
            MutationKind::Style
        }
        Some("setAttr" | "removeAttr") => MutationKind::Attribute,
        Some("setText" | "setInnerText") => MutationKind::Text,
        _ => MutationKind::ChildList,
    }
}

/// The most characters of a tag name or an id the node label keeps.
const LABEL_PART_MAX: usize = 48;

/// `part` as the relayout log may print it: at most `LABEL_PART_MAX`
/// characters (an ellipsis marks the cut) and no control characters (each
/// becomes `?`). The page chooses its ids, so the log line it lands in must
/// not grow with them or take a newline from them.
fn label_part(part: &str) -> String {
    let mut out: String = part
        .chars()
        .take(LABEL_PART_MAX)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if part.chars().nth(LABEL_PART_MAX).is_some() {
        out.push('…');
    }
    out
}

/// `tag#id` of the node at `args[index]` (the tag alone without an id,
/// empty for a non-element or a stale id): the relayout log's node label,
/// each part clipped by `label_part`.
fn node_label(host: &DomHost, args: &[JsValue], index: usize) -> String {
    let Some(node) = host.node_at(args, index) else {
        return String::new();
    };
    let NodeType::Element {
        tag_name,
        attributes,
        ..
    } = &node.node_type
    else {
        return String::new();
    };
    match attributes.get("id") {
        Some(id) if !id.is_empty() => format!("{}#{}", label_part(tag_name), label_part(id)),
        _ => label_part(tag_name),
    }
}

/// Whether a script write can change a box of the published layout, which
/// decides whether a geometry read after it lays the page out again (LAT7).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reach {
    /// It can: the read forces a layout.
    Seen,
    /// It cannot: the node is in no document, or inside a `display: none`
    /// subtree the write cannot show. The engine still lays it out when
    /// script settles (the bucket and the mutation log are kept), so what
    /// it builds next is the same; only the read in between is spared.
    Unseen,
    /// TREE-REUSE step (2): an inline `style` write that changed only paint properties
    /// (`paint_style_reads`, the read bits it carries). No box moves: only a read that sees
    /// the values (`getComputedStyle`, and a hit test after `opacity`) lays the page out.
    Paint(u8),
}

impl Reach {
    fn mark(self, dirty: &crate::DirtyMark, bucket: DomDirty, cause: &'static str, logged: crate::Logged) {
        match self {
            Reach::Seen => dirty.mark(bucket, cause, logged),
            Reach::Unseen => dirty.mark_unseen(bucket, logged),
            Reach::Paint(reads) => dirty.mark_paint_style(bucket, cause, reads, logged),
        }
    }
}

/// Inline style properties a change of which moves no box (TREE-REUSE step (2)), with the reads
/// that see the change beyond `getComputedStyle`. Longhands and the one colour shorthand only:
/// `background` and `border` also set what lays out.
const PAINT_STYLE_PROPERTIES: &[(&str, u8)] = &[
    ("color", crate::LAYER_PAINT),
    ("background-color", crate::LAYER_PAINT),
    ("border-color", crate::LAYER_PAINT),
    ("border-top-color", crate::LAYER_PAINT),
    ("border-right-color", crate::LAYER_PAINT),
    ("border-bottom-color", crate::LAYER_PAINT),
    ("border-left-color", crate::LAYER_PAINT),
    ("outline-color", crate::LAYER_PAINT),
    ("text-decoration-color", crate::LAYER_PAINT),
    ("caret-color", crate::LAYER_PAINT),
    ("opacity", crate::LAYER_PAINT | crate::LAYER_STACKING),
    // STYLE-PAINT-CHECK: the background longhands draw inside the box they belong to
    // (`background-attachment` is left out: `fixed` paints against the viewport). An image that
    // must be fetched (`url(`) is not taken, in the written value or in a custom property's.
    ("background-image", crate::LAYER_PAINT),
    ("background-position", crate::LAYER_PAINT),
    ("background-position-x", crate::LAYER_PAINT),
    ("background-position-y", crate::LAYER_PAINT),
    ("background-size", crate::LAYER_PAINT),
    ("background-repeat", crate::LAYER_PAINT),
    ("background-origin", crate::LAYER_PAINT),
    ("background-clip", crate::LAYER_PAINT),
    ("fill", crate::LAYER_PAINT),
    ("stroke", crate::LAYER_PAINT),
    ("stop-color", crate::LAYER_PAINT),
    ("flood-color", crate::LAYER_PAINT),
    ("lighting-color", crate::LAYER_PAINT),
];

/// STYLE-PAINT-CHECK: the transform properties. A transform moves no box in the layout, but the
/// rects, hit tests and scroll extents see it (`LAYER_TRANSFORM`); and one that comes or goes
/// changes what the box establishes (a containing block for fixed and absolute descendants, a
/// stacking context), so only a change between two transforms is taken.
const TRANSFORM_STYLE_PROPERTIES: &[&str] = &["transform", "translate", "rotate", "scale", "transform-origin"];

/// STYLE-PAINT-CHECK, the shared check: the read bits of a change of `property` from `old` to
/// `new` (`None`: not declared) when it moves no box ([`crate::LAYER_PAINT`], with
/// [`crate::LAYER_STACKING`] for `opacity` and [`crate::LAYER_TRANSFORM`] for a transform), or
/// `None` when it may. A custom property is not answered here (its uses decide:
/// `custom_property_uses`). The forced-read path and the engine's own uses of custom properties
/// ask the same table.
pub fn paint_property_reads(property: &str, old: Option<&str>, new: Option<&str>) -> Option<u8> {
    let fetches = |v: Option<&str>| v.is_some_and(|v| v.to_ascii_lowercase().contains("url("));
    if fetches(old) || fetches(new) {
        return None;
    }
    if TRANSFORM_STYLE_PROPERTIES.contains(&property) {
        let establishes = |v: Option<&str>| {
            v.is_some_and(|v| {
                let v = v.trim().to_ascii_lowercase();
                !v.is_empty() && v != "none" && !v.contains("var(") && !v.contains("inherit") && !v.contains("unset")
                    && !v.contains("initial") && !v.contains("revert")
            })
        };
        return (property == "transform-origin" || (establishes(old) && establishes(new)))
            .then_some(crate::LAYER_TRANSFORM | crate::LAYER_PAINT);
    }
    PAINT_STYLE_PROPERTIES.iter().find(|(p, _)| *p == property).map(|(_, bits)| *bits)
}

/// The read bits of a property that uses a custom property's value (`var(--x)` in its value):
/// as [`paint_property_reads`], for a value that is a transform on both sides; `None` when it
/// may move a box (a custom property's own declarations are not asked).
pub fn var_use_reads(property: &str) -> Option<u8> {
    match TRANSFORM_STYLE_PROPERTIES.contains(&property) {
        true => Some(crate::LAYER_TRANSFORM | crate::LAYER_PAINT),
        false => paint_property_reads(property, None, None),
    }
}

/// An inline style's declarations as `name -> value` (ordinary names ASCII-lowercased, the last of a name
/// wins), or `None` when the text holds anything a split on `;` and `:` could misread: a quote, an
/// escape, a comment, a brace, or brackets left open across a `;`.
fn plain_declarations(text: &str) -> Option<HashMap<String, String>> {
    if text.contains(['"', '\'', '\\', '{', '}']) || text.contains("/*") {
        return None;
    }
    let mut declarations = HashMap::new();
    for declaration in text.split(';') {
        let declaration = declaration.trim();
        if declaration.is_empty() {
            continue;
        }
        if declaration.matches('(').count() != declaration.matches(')').count() {
            return None;
        }
        let (name, value) = declaration.split_once(':')?;
        // Keep case-distinct declarations separate until their changes are
        // classified. Otherwise a later --a can hide a write to --A.
        let name = name.trim();
        let name = if name.starts_with("--") { name.to_owned() } else { name.to_ascii_lowercase() };
        declarations.insert(name, value.trim().to_string());
    }
    Some(declarations)
}

/// Cheap admission check for keeping a layout after repeated measurements.
/// The engine still checks selector dependencies and the computed styles.
pub fn inline_size_change(old: Option<&str>, new: Option<&str>) -> bool {
    let (Some(old), Some(new)) = (plain_declarations(old.unwrap_or("")), plain_declarations(new.unwrap_or(""))) else {
        return false;
    };
    let mut changed = false;
    for name in old.keys().chain(new.keys()) {
        if old.get(name) != new.get(name) {
            if !matches!(name.as_str(), "width" | "height") {
                return false;
            }
            changed = true;
        }
    }
    changed
}

/// The read bits of a write of `node`'s `style` attribute from `old` to `new` (`None`: removed)
/// when every declaration it adds, removes or changes is a paint property
/// (`PAINT_STYLE_PROPERTIES`); `None` when one may move a box, or when the page has a rule that
/// reads the attribute or a `:has()` (`DomHost::style_attr_rules`), through which the write can
/// change which rules match.
fn paint_style_reads(host: &DomHost, node: &Rc<Node>, old: Option<&str>, new: Option<&str>) -> Option<u8> {
    if host.style_attr_rules.as_ref().is_none_or(|rules| rules(node, old, new)) {
        return None;
    }
    let old = plain_declarations(old.unwrap_or(""))?;
    let new = plain_declarations(new.unwrap_or(""))?;
    let mut reads = 0;
    for name in old.keys().chain(new.keys()) {
        let (was, is) = (old.get(name).map(String::as_str), new.get(name).map(String::as_str));
        if was == is {
            continue;
        }
        reads |= match name.starts_with("--") {
            // STYLE-PAINT-CHECK: a custom property reads as its uses do. One that comes or goes
            // can turn a `var()` without a fallback invalid, and a transform then `none`.
            true => {
                let probe = host.custom_property_uses.as_ref()?;
                let uses = probe(node, name)?;
                let fetches = |v: Option<&str>| v.is_some_and(|v| v.to_ascii_lowercase().contains("url("));
                // A transform use is inside a transform function (a whole-value use moves boxes:
                // `custom_property_uses`). There the value stays valid, and the transform a
                // transform, when both sides are one number of the same unit; `none`, a keyword or
                // a change of unit can make it invalid, so `none`, and the box stops establishing
                // a containing block.
                if fetches(was) || fetches(is) || (uses & crate::LAYER_TRANSFORM != 0 && !same_numeric_kind(was, is)) {
                    return None;
                }
                // The computed style sees the value, used or not.
                uses | crate::LAYER_PAINT
            }
            false => paint_property_reads(name, was, is)?,
        };
    }
    (reads != 0).then_some(reads)
}

/// Both values one number with the same unit (`1.2` and `0.5`, `10px` and `-3px`).
fn same_numeric_kind(was: Option<&str>, is: Option<&str>) -> bool {
    fn unit(v: &str) -> Option<String> {
        let v = v.trim();
        let digits = v.trim_start_matches(['+', '-']);
        let rest = digits.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        if rest.len() == digits.len() || digits.matches('.').count() > 1 {
            return None;
        }
        let unit = rest.to_ascii_lowercase();
        (unit.is_empty() || unit == "%" || unit.chars().all(|c| c.is_ascii_alphabetic())).then_some(unit)
    }
    match (was.and_then(unit), is.and_then(unit)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// C2X-ROOT-CLASS-PAINT: whether a write of an element's `class` from `old` to `new` (`None`:
/// removed) changes only classes whose rules declare colours only (`DomHost::paint_classes`), so
/// no box moves. A write that changes no class is not one (it marks nothing anyway).
fn paint_class_write(host: &DomHost, old: Option<&str>, new: Option<&str>) -> bool {
    let Some(paint) = host.paint_classes.as_ref() else {
        return false;
    };
    // Shadow trees' sheets and `:host-context()` are outside the engine's index.
    if host.document.as_ref().is_none_or(|d| d.has_shadow_roots()) {
        return false;
    }
    fn split(v: Option<&str>) -> std::collections::HashSet<&str> {
        v.unwrap_or("").split_ascii_whitespace().collect()
    }
    let (before, after) = (split(old), split(new));
    let mut changed = before.symmetric_difference(&after).peekable();
    changed.peek().is_some() && changed.all(|class| paint(class))
}

/// Elements a write under or to which may change something outside its
/// box even when hidden: sheets, metadata, scripts, templates and slots,
/// what a select or a picture draws from, replaced and embedded content,
/// and the root elements.
const UNSEEN_DENIED: &[&str] = &[
    "html", "head", "body", "style", "link", "meta", "base", "title", "script", "noscript", "template",
    "slot", "select", "option", "optgroup", "datalist", "picture", "source", "track", "img", "video",
    "audio", "canvas", "iframe", "frame", "object", "embed", "input", "textarea", "label", "form",
    "details", "summary", "dialog", "svg", "math",
];

/// In the document, a shadow tree's nodes through their host.
pub(super) fn rendered_connected(node: &Rc<Node>, document: &Document) -> bool {
    let root = document.root().id;
    let mut current = Some(node.clone());
    while let Some(n) = current {
        if n.id == root {
            return true;
        }
        current = n.parent().or_else(|| n.shadow_host());
    }
    false
}

/// Whether a write to `container` itself (its attributes, children or
/// text) is inside a `display: none` subtree of the published layout that
/// it cannot show: a strict ancestor of `container` computed `display:
/// none`, and every element from `container` up to it a plain HTML element
/// (`UNSEEN_DENIED`). Only answered from what is already known: the
/// layout must be current (no write since it), its computed styles built
/// or formattable (a read built them; LAT8 formats each on its read), the page without `:has()` rules or shadow roots.
/// Anything else answers no, and the read lays out as before.
fn under_hidden(host: &DomHost, container: &Rc<Node>, dirty: &crate::DirtyMark) -> bool {
    if dirty.written_since_layout()
        || host.geometry_source.is_some()
        || (host.computed_lines.is_none() && host.computed.borrow().is_empty())
    {
        return false;
    }
    // #1670 R1: while the view holds a hidden subtree's style note (the last
    // build walked, or a restyle kept notes from an earlier walk), a write
    // here can make a note a read would find stale; the write must reach the
    // next read. With no note held a read styles them afresh
    // (`style_hidden_if_unstyled`), so LAT7 keeps its saving on pages that
    // never read a hidden style.
    if host.hidden_styles.as_ref().is_some_and(|h| h.walked.get() || h.held.get()) {
        return false;
    }
    if host.document.as_ref().is_none_or(|d| d.has_shadow_roots()) {
        return false;
    }
    if host.has_rules.as_ref().is_none_or(|has| has()) {
        return false;
    }
    let plain = |n: &Rc<Node>| {
        is_html_element(n) && n.tag_name().is_some_and(|t| !UNSEEN_DENIED.iter().any(|d| t.eq_ignore_ascii_case(d)))
    };
    let display_none = |lines: &str| lines.lines().any(|l| l == "display\tnone");
    if !plain(container) {
        return false;
    }
    // A box of its own: shown.
    if host.geometry.contains_key(&container.id.raw()) {
        return false;
    }
    // Up to the first ancestor with a box (shown) or computed `display:
    // none` (hidden). A box-less ancestor in between is styled but not
    // decisive: `display: contents`, a dropped empty box, or (YAHOO-Y1)
    // an element under the hidden one, which now publishes its own style.
    let mut up = container.parent();
    while let Some(n) = up {
        if !plain(&n) {
            return false;
        }
        if host.geometry.contains_key(&n.id.raw()) {
            return false;
        }
        if host.computed_of(n.id.raw()).is_some_and(|l| display_none(&l)) {
            return true;
        }
        up = n.parent();
    }
    false
}

/// What a `write` op would reach, and its cause name for the forced-layout
/// log, read before the write (a `textContent` write takes the children
/// out).
fn write_reach(host: &DomHost, args: &[JsValue], dirty: &crate::DirtyMark) -> (Reach, &'static str) {
    let Some(node) = host.node_at(args, 2) else {
        return (Reach::Seen, "other");
    };
    let op = string_arg(args, 1).unwrap_or("");
    let cause = match op {
        "setAttr" | "removeAttr" => match string_arg(args, 3).map(str::to_ascii_lowercase).as_deref() {
            Some("class") => "class",
            Some("style") => "style",
            _ => "attribute",
        },
        "setHTML" => "html",
        _ => "text",
    };
    let Some(document) = args.first().and_then(|g| host.document_for(g)) else {
        return (Reach::Seen, cause);
    };
    if !rendered_connected(&node, document) {
        return (Reach::Unseen, cause);
    }
    let container = if node.is_element() { Some(node.clone()) } else { node.parent() };
    match container {
        Some(c) if under_hidden(host, &c, dirty) => (Reach::Unseen, cause),
        _ if cause == "class" && is_html_element(&node) => {
            let new = (op == "setAttr").then(|| string_arg(args, 4).unwrap_or(""));
            let old = node.get_attribute("class");
            match paint_class_write(host, old.as_deref(), new) {
                true => (Reach::Paint(crate::LAYER_PAINT), cause),
                false => (Reach::Seen, cause),
            }
        }
        _ if cause == "style" && is_html_element(&node) => {
            let new = (op == "setAttr").then(|| string_arg(args, 4).unwrap_or(""));
            let old = node.get_attribute("style");
            match paint_style_reads(host, &node, old.as_deref(), new) {
                Some(reads) => (Reach::Paint(reads), cause),
                None => (Reach::Seen, cause),
            }
        }
        _ if cause == "attribute" && unread_metadata_attribute(host, &node, document, args) => (Reach::Unseen, cause),
        _ => (Reach::Seen, cause),
    }
}

/// CNN-REPLAY-30S: whether a `data-*` attribute write on `node` changes no style: no rule of the
/// document's sheets reads the name (`DomHost::attr_rules`). A `data-*` attribute has no
/// presentational hint and no user-agent rule, so only the page's rules can read it. A document
/// with shadow roots is left out (a shadow tree's `:host([..])`, `::slotted([..])` or
/// `:host-context([..])` can read a light-tree element's attribute, and the probe knows the
/// document's sheets only). cnn marks each article link `data-zion-processed` and then reads its
/// `innerText`: every write forced a whole-page build.
fn unread_metadata_attribute(host: &DomHost, node: &Rc<Node>, document: &Document, args: &[JsValue]) -> bool {
    let Some(name) = string_arg(args, 3).map(str::to_ascii_lowercase) else {
        return false;
    };
    if !node.is_element() || document.has_shadow_roots() {
        return false;
    }
    // The accessibility tree observes ARIA independently of geometry.
    // Do not leave a pending layout for the next observer's rect read.
    if !name.starts_with("data-")
        && !(name.starts_with("aria-") && is_in_html_content(node)
            && node.get_attribute("style").is_none_or(|s| !s.contains(['(', '\\'])))
    {
        return false;
    }
    host.attr_rules.as_ref().is_some_and(|reads| !reads(&name))
}

/// `write_reach` for a `mutate` op: an insert of a node from no document
/// into none, or into a hidden subtree, and a removal from either.
fn mutate_reach(host: &DomHost, args: &[JsValue], dirty: &crate::DirtyMark) -> (Reach, &'static str) {
    let cause = match string_arg(args, 1) {
        Some("remove") => "remove",
        _ => "insert",
    };
    let (Some(parent), Some(node), Some(document)) = (
        host.node_at(args, 2),
        host.node_at(args, 3),
        args.first().and_then(|g| host.document_for(g)),
    ) else {
        return (Reach::Seen, cause);
    };
    let node_in = cause == "insert" && rendered_connected(&node, document);
    if node_in {
        // A move takes it out of where it was laid out.
        return (Reach::Seen, cause);
    }
    if !rendered_connected(&parent, document) || under_hidden(host, &parent, dirty) {
        return (Reach::Unseen, cause);
    }
    (Reach::Seen, cause)
}

/// `__rustkit_dom_write(gen, op, id, a, b)`: the write, its mutation record, its trace and its dirty
/// mark. A string answer is the DOMException name to throw. The inline style's native write
/// (`__rustkit_style_write`) takes this same path.
/// Push a [`MutationKind::Tree`] record on `shadow_host` (#2950), when the page has a log.
pub(super) fn log_tree(host: &DomHost, shadow_host: &Rc<Node>) -> crate::Logged {
    match host.mutation_log.as_ref() {
        Some(log) => {
            log.borrow_mut().push(MutationRecord {
                node: shadow_host.id.raw() as usize,
                kind: MutationKind::Tree,
                attr: None,
                old: None,
                child: None,
                gap: None,
            });
            crate::Logged::Yes
        }
        None => crate::Logged::No,
    }
}

fn dom_write(
    h: &SharedDomHost,
    d: &crate::DirtyMark,
    m: &RefCell<ScriptMutations>,
    l: &RefCell<MutationLog>,
    args: &[JsValue],
) -> JsValue {
    let host = h.borrow();
    let record = write_record(&host, args);
    let (reach, cause) = write_reach(&host, args, d);
    match write(&host, args) {
        Ok((result, bucket)) => {
            let logged = match record.filter(|_| bucket != DomDirty::Clean) {
                Some(record) => {
                    l.borrow_mut().push(record);
                    crate::Logged::Yes
                }
                None => crate::Logged::No,
            };
            trace_dirty(&host, args, bucket);
            note_mutation(m, bucket, write_kind(args), || node_label(&host, args, 2));
            reach.mark(d, bucket, cause, logged);
            result
        }
        Err(name) => JsValue::String(name.to_string()),
    }
}

/// Record a write that dirtied the page (`bucket` not `Clean`).
fn note_mutation(
    mutations: &RefCell<ScriptMutations>,
    bucket: DomDirty,
    kind: MutationKind,
    label: impl FnOnce() -> String,
) {
    if bucket != DomDirty::Clean {
        mutations.borrow_mut().record(kind, label);
    }
}

/// The `MutationLog` record of a control value (`attr` `None`) or
/// checkedness (`checked`) write.
fn control_record(node: usize, attr: Option<&str>) -> MutationRecord {
    MutationRecord {
        node,
        kind: MutationKind::FormValue,
        attr: attr.map(str::to_string),
        old: None,
        child: None,
        gap: None,
    }
}

/// `value(gen, id[, v])`: a text control's value (HTML §4.10.5.4, value
/// mode "value"). With `v` a string, sets it; with `v` null, resets the
/// control to its default (form reset). Answers the value, or null when
/// the node is stale or not an `<input>`/`<textarea>`. A write marks
/// `Layout`: the engine repaints the control from its edit state.
fn control_value(host: &mut DomHost, args: &[JsValue]) -> (JsValue, DomDirty) {
    let Some(node) = host.node(args) else {
        return (JsValue::Null, DomDirty::Clean);
    };
    let textarea = match node.tag_name() {
        Some(t) if t.eq_ignore_ascii_case("textarea") => true,
        Some(t) if t.eq_ignore_ascii_case("input") => false,
        _ => return (JsValue::Null, DomDirty::Clean),
    };
    let default = || {
        if textarea {
            node.text_content()
        } else {
            node.get_attribute("value").unwrap_or("").to_string()
        }
    };
    let raw = node.id.raw();
    let value = match args.get(2) {
        Some(JsValue::String(v)) => {
            // The value sanitization algorithms: a text input drops line
            // breaks; a textarea normalizes them to LF.
            let v = if textarea {
                v.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                v.chars().filter(|c| !matches!(c, '\r' | '\n')).collect()
            };
            host.values.insert(raw, v.clone());
            v
        }
        Some(JsValue::Null) => {
            host.values.remove(&raw);
            default()
        }
        _ => {
            let v = host.values.get(&raw).cloned().unwrap_or_else(default);
            return (JsValue::String(v), DomDirty::Clean);
        }
    };
    host.value_writes.push((raw, value.clone()));
    (JsValue::String(value), DomDirty::Layout)
}

/// `checked(gen, id, v)`: an input's checkedness (HTML §4.10.5.4) became
/// `v`, or with `v` null follows its `checked` attribute again (form
/// reset). Script keeps the state; this tells the engine, which styles
/// (`:checked`) and paints the control from it.
fn control_checked(host: &mut DomHost, args: &[JsValue]) -> DomDirty {
    let Some(node) = host.node(args) else {
        return DomDirty::Clean;
    };
    let state = match args.get(2) {
        Some(JsValue::Boolean(checked)) => Some(*checked),
        _ => None,
    };
    host.checked_writes.push((node.id.raw(), state));
    match state {
        Some(checked) => host.checked.insert(node.id.raw(), checked),
        None => host.checked.remove(&node.id.raw()),
    };
    DomDirty::Style
}

/// `indeterminate(gen, id, v)`: a checkbox's `indeterminate` property became `v` (HTML §4.10.5.1.15). Script keeps
/// the state. The engine takes it with the checkedness writes, under [`INDETERMINATE_KEY_BIT`] so one side table
/// (its fingerprint, snapshots and per-document clear) carries both.
fn control_indeterminate(host: &mut DomHost, args: &[JsValue]) -> DomDirty {
    let Some(node) = host.node(args) else {
        return DomDirty::Clean;
    };
    let on = matches!(args.get(2), Some(JsValue::Boolean(true)));
    host.checked_writes.push((node.id.raw() | INDETERMINATE_KEY_BIT, Some(on)));
    // Script queries (`matches`, `querySelector`) read the same table.
    host.checked.insert(node.id.raw() | INDETERMINATE_KEY_BIT, on);
    DomDirty::Style
}

/// `submit(gen, form, submitter)`: the form's `submit` event ran and no
/// listener cancelled it. The engine builds the submission and navigates.
fn form_submit(host: &mut DomHost, args: &[JsValue], frames: Vec<rustkit_js::ScriptFrame>) {
    let Some(form) = host.node(args) else {
        return;
    };
    let submitter = host.node_at(args, 2).map(|n| n.id.raw());
    host.submit_requests.push((form.id.raw(), submitter));
    host.submit_frames.push(frames);
}

/// DOM §4.4 "clone a node": a detached copy with fresh NodeIds, its
/// descendants copied too when `deep`. A template's copy gets a content
/// fragment of its own, holding copies of the content when `deep`.
fn clone_node(
    document: &Document,
    node: &Rc<Node>,
    deep: bool,
    templates: &mut HashMap<usize, Rc<Node>>,
) -> Rc<Node> {
    let copy = document.create_node(node.node_type.clone());
    if deep {
        for child in node.children() {
            copy.append_child(clone_node(document, &child, true, templates));
        }
    }
    // A clone is in its original's document.
    copy.set_owner(node.owner_document_id());
    if let Some(content) = templates.get(&node.id.raw()).cloned() {
        let content = clone_node(document, &content, deep, templates);
        // A template's contents are always the template contents' document's.
        content.set_owner(template_owner(document, templates));
        templates.insert(copy.id.raw(), content);
    }
    copy
}

/// DOM-NODE-TABLE: what a wrapper's native handle owns: a pin on its node in the document (by
/// id, so it follows `replace_node_data`'s swap), released when the wrapper is collected.
struct NodeHandle(std::rc::Weak<Document>, rustkit_dom::NodeId);

impl Drop for NodeHandle {
    fn drop(&mut self) {
        if let Some(document) = self.0.upgrade() {
            document.unpin(self.1);
        }
    }
}

fn node_id(node: Option<Rc<Node>>) -> JsValue {
    node.map_or(JsValue::Null, |n| JsValue::Number(n.id.raw() as f64))
}

fn id_list(nodes: impl IntoIterator<Item = Rc<Node>>) -> JsValue {
    let ids: Vec<String> = nodes.into_iter().map(|n| n.id.raw().to_string()).collect();
    JsValue::String(ids.join(" "))
}

/// A UTF-16 offset in a text node's data as the two character counts the
/// layout numbers a run by: the characters before it, and those characters
/// after white-space collapsing (each run of white space as one).
fn text_offsets(data: &str, offset: usize) -> (usize, usize) {
    let (mut units, mut chars, mut collapsed, mut in_space) = (0, 0, 0, false);
    for c in data.chars() {
        if units >= offset {
            break;
        }
        units += c.len_utf16();
        chars += 1;
        let space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}');
        if !(space && in_space) {
            collapsed += 1;
        }
        in_space = space;
    }
    (chars, collapsed)
}

fn number_arg(args: &[JsValue], index: usize) -> Option<f32> {
    match args.get(index) {
        Some(JsValue::Number(n)) if n.is_finite() => Some(*n as f32),
        _ => None,
    }
}

/// The deepest element whose published box contains the document point
/// `viewport + scroll`. A later node wins a tie.
fn box_hit(host: &DomHost, x: f32, y: f32) -> Option<usize> {
    let document = host.document.as_ref()?;
    let px = x + host.scroll.0;
    let py = y + host.scroll.1;
    let mut best: Option<(usize, usize)> = None;
    for (&id, g) in &host.geometry {
        if g.width <= 0.0 || g.height <= 0.0 {
            continue;
        }
        if px < g.x || py < g.y || px >= g.x + g.width || py >= g.y + g.height {
            continue;
        }
        let mut depth = 0usize;
        let mut node = document.get_node(NodeId::new(id));
        while let Some(n) = node {
            depth += 1;
            node = n.parent();
        }
        let replace = match best {
            None => true,
            Some((d, _)) if depth > d => true,
            Some((d, prev)) if depth == d && id > prev => true,
            _ => false,
        };
        if replace {
            best = Some((depth, id));
        }
    }
    best.map(|(_, id)| id)
}

fn string_arg(args: &[JsValue], index: usize) -> Option<&str> {
    match args.get(index) {
        Some(JsValue::String(s)) => Some(s),
        _ => None,
    }
}

fn is_html_element(node: &Node) -> bool {
    matches!(&node.node_type, NodeType::Element { namespace, .. }
        if namespace.is_empty() || namespace == "http://www.w3.org/1999/xhtml")
}

/// Is `node` an HTML element for the fragment parser? The parser gives an
/// element in `<math>` the HTML namespace, so one there (and not under a
/// `foreignObject`) is foreign by its ancestors.
fn is_in_html_content(node: &Node) -> bool {
    if !is_html_element(node) {
        return false;
    }
    let mut up = node.parent();
    while let Some(ancestor) = up {
        match ancestor.tag_name().map(str::to_ascii_lowercase).as_deref() {
            Some("foreignobject") => return true,
            Some("svg") | Some("math") => return false,
            _ => {}
        }
        up = ancestor.parent();
    }
    true
}

/// Is `node` a descendant of `scope` (not `scope` itself)?
fn is_descendant(node: &Rc<Node>, scope: &Rc<Node>) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.id == scope.id {
            return true;
        }
        current = parent.parent();
    }
    false
}

/// HTML void elements: serialized with no end tag and no children.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

/// Elements whose Text children serialize unescaped, wherever they are.
/// `noscript` is one more only where scripting is on for the node
/// (`noscript_is_raw`).
const RAW_TEXT_ELEMENTS: &[&str] = &["style", "script", "xmp", "iframe", "noembed", "noframes", "plaintext"];

/// Whether a `<noscript>` under `node` writes its text children as they
/// are (HTML §13.3: when scripting is enabled for the node). That is when
/// the node's document is the page's own and the page runs script, in the
/// tree or not (HTML2, Chrome for Testing 148). Its text is escaped like
/// any other when its document is one `DOMParser` or `createHTMLDocument`
/// made, or a template's contents, and when no path has given the node a
/// document (`Node::owner_document_id`, which follows the node through
/// creation, insertion, adoption, import, cloning and data writes).
fn noscript_is_raw(node: &Rc<Node>, page: Option<&Rc<Document>>) -> bool {
    let Some(page) = page.filter(|d| d.scripting()) else {
        return false;
    };
    // Only a node positively of the page's own document: one of another
    // document, or one no path has given a document, is escaped.
    node.owner_document_id() == page.root().id.raw()
}

/// HTML §13.3 "serializing HTML fragments" for one node (`outerHTML`).
/// Attributes come out in the element's own order (the order they were
/// written or set in), as Chrome writes them.
///
/// `raw_noscript`: `noscript_is_raw` for this tree.
fn serialize_node(node: &Rc<Node>, out: &mut String, templates: &HashMap<usize, Rc<Node>>, raw_noscript: bool) {
    match &node.node_type {
        NodeType::Element {
            tag_name,
            attributes,
            ..
        } => {
            out.push('<');
            out.push_str(tag_name);
            for (name, value) in attributes.iter() {
                out.push(' ');
                out.push_str(name);
                out.push_str("=\"");
                escape_into(value, true, out);
                out.push('"');
            }
            out.push('>');
            if !VOID_ELEMENTS.contains(&tag_name.as_str()) {
                serialize_children(node, out, templates, raw_noscript);
                out.push_str("</");
                out.push_str(tag_name);
                out.push('>');
            }
        }
        NodeType::Text(data) => {
            let raw = node
                .parent()
                // HTML elements only: an SVG or MathML `style`, `script`
                // or `noscript` writes its text escaped (Chrome for Testing 148).
                .filter(|p| is_html_element(p))
                .and_then(|p| p.tag_name().map(|t| RAW_TEXT_ELEMENTS.contains(&t) || (raw_noscript && t == "noscript")))
                .unwrap_or(false);
            if raw {
                out.push_str(data);
            } else {
                escape_into(data, false, out);
            }
        }
        NodeType::Comment(data) => {
            out.push_str("<!--");
            out.push_str(data);
            out.push_str("-->");
        }
        NodeType::ProcessingInstruction { target, data } => {
            out.push_str("<?");
            out.push_str(target);
            out.push(' ');
            out.push_str(data);
            out.push('>');
        }
        NodeType::DocumentType { name, .. } => {
            out.push_str("<!DOCTYPE ");
            out.push_str(name);
            out.push('>');
        }
        NodeType::Document | NodeType::DocumentFragment => serialize_children(node, out, templates, raw_noscript),
    }
}

/// The children of `node`, serialized (`innerHTML`); a template's are
/// its content's children.
fn serialize_children(node: &Rc<Node>, out: &mut String, templates: &HashMap<usize, Rc<Node>>, raw_noscript: bool) {
    // A template's contents are in an inert document: scripting is off.
    let (source, raw_noscript) = match templates.get(&node.id.raw()) {
        Some(contents) => (contents, false),
        None => (node, raw_noscript),
    };
    for child in source.children() {
        serialize_node(&child, out, templates, raw_noscript);
    }
}

/// HTML §13.3 "escaping a string": `&`, NBSP, `<` and `>` always, and `"`
/// in attribute mode. (`<`/`>` in attribute values too, as Chrome 138+ does.)
fn escape_into(s: &str, attribute: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// `info(gen, id, field)`: one read of one node.
fn node_info(
    node: &Rc<Node>,
    field: &str,
    templates: &HashMap<usize, Rc<Node>>,
    page: Option<&Rc<Document>>,
) -> JsValue {
    match field {
        "type" => JsValue::Number(match node.node_type {
            NodeType::Element { .. } => 1.0,
            NodeType::Text(_) => 3.0,
            NodeType::ProcessingInstruction { .. } => 7.0,
            NodeType::Comment(_) => 8.0,
            NodeType::Document => 9.0,
            NodeType::DocumentType { .. } => 10.0,
            NodeType::DocumentFragment => 11.0,
        }),
        "name" => JsValue::String(match &node.node_type {
            NodeType::Element { tag_name, .. } if is_html_element(node) => {
                tag_name.to_ascii_uppercase()
            }
            NodeType::Element { tag_name, .. } => tag_name.clone(),
            NodeType::Text(_) => "#text".to_string(),
            NodeType::Comment(_) => "#comment".to_string(),
            NodeType::Document => "#document".to_string(),
            NodeType::DocumentType { name, .. } => name.clone(),
            NodeType::ProcessingInstruction { target, .. } => target.clone(),
            NodeType::DocumentFragment => "#document-fragment".to_string(),
        }),
        "local" => match &node.node_type {
            NodeType::Element { tag_name, .. } => JsValue::String(tag_name.clone()),
            _ => JsValue::Null,
        },
        // DOM §4.4 textContent: null for documents and doctypes, the data
        // of character data, and the concatenated Text descendants of an
        // element (comments excluded).
        "text" => match &node.node_type {
            NodeType::Document | NodeType::DocumentType { .. } => JsValue::Null,
            NodeType::Text(data) | NodeType::Comment(data) => JsValue::String(data.clone()),
            NodeType::ProcessingInstruction { data, .. } => JsValue::String(data.clone()),
            NodeType::Element { .. } | NodeType::DocumentFragment => {
                JsValue::String(node.text_content())
            }
        },
        "parent" => node_id(node.parent()),
        // web_cssom.js: the lifetime of a <style>'s sheet (new children or
        // a move make a new one); a sheet's `disabled` belongs to one.
        "sheetGen" if page.is_some_and(|d| d.sheet_waits_for_parser(node.id) || d.link_sheet_needs_refresh(node)) => {
            JsValue::Null
        }
        "sheetGen" => JsValue::Number(node.sheet_generation() as f64),
        // web_net_bridge.js: the document's <meta name=referrer> policy, set when a valid one was
        // connected or changed and never reverted (META-REFERRER-STICKY); '' when none was set.
        "metaReferrer" => JsValue::String(node.meta_referrer_policy().unwrap_or("").to_string()),
        // web_forms.js: the generation of what can move a form control
        // (`rustkit_dom::form_generation`), for `form.elements`' cached walk.
        "formGen" => JsValue::Number(rustkit_dom::form_generation() as f64),
        // web_forms.js: whether any element in the node's tree has a `form` attribute
        // (a control naming its form by id), so `form.elements` walks the document only
        // then. A native walk: the page's selector matcher is not needed for it.
        "anyFormAttr" => {
            let mut root = node.clone();
            while let Some(parent) = root.parent() {
                root = parent;
            }
            let mut stack = vec![root];
            let mut any = false;
            while let Some(n) = stack.pop() {
                if n.get_attribute("form").is_some() {
                    any = true;
                    break;
                }
                stack.extend(n.children());
            }
            JsValue::Boolean(any)
        }
        // web_cssom.js: a `<link>`'s loaded sheet (LINK-STYLESHEET-CSSRULES):
        // its number, 0 for none, then its text, null when the sheet is
        // another origin's.
        "linkSheet" => JsValue::Number(page.and_then(|d| d.link_sheet(node)).map_or(0.0, |(serial, _)| serial as f64)),
        "linkSheetText" => match page.and_then(|d| d.link_sheet(node)) {
            Some((_, Some(text))) => JsValue::String(text.to_string()),
            _ => JsValue::Null,
        },
        "first" => node_id(node.first_child()),
        "last" => node_id(node.last_child()),
        "next" => node_id(node.next_sibling()),
        "prev" => node_id(node.previous_sibling()),
        "children" => id_list(node.children()),
        // Space-separated (a name never holds whitespace), in the element's
        // own order.
        "attrNames" => match &node.node_type {
            NodeType::Element { attributes, .. } => {
                let names: Vec<&str> = attributes.keys().map(String::as_str).collect();
                JsValue::String(names.join(" "))
            }
            _ => JsValue::Null,
        },
        "innerHTML" => {
            let mut out = String::new();
            serialize_children(node, &mut out, templates, noscript_is_raw(node, page));
            JsValue::String(out)
        }
        "outerHTML" => {
            let mut out = String::new();
            serialize_node(node, &mut out, templates, noscript_is_raw(node, page));
            JsValue::String(out)
        }
        "content" => node_id(templates.get(&node.id.raw()).cloned()),
        // The NodeId of the node's Document node, 0 for the page's (HTML2).
        "owner" => JsValue::Number(node.owner_document_id() as f64),
        _ => JsValue::Undefined,
    }
}

/// Register the host functions and install the wrapper layer over the
/// stub `document`. Call after the stub globals exist. Tree writes mark
/// `dirty`.
pub(crate) fn install(
    runtime: &mut JsRuntime,
    host: &SharedDomHost,
    dirty: &Rc<crate::DirtyMark>,
    mutations: &Rc<RefCell<ScriptMutations>>,
    log: &Rc<RefCell<MutationLog>>,
) -> Result<(), JsError> {
    host.borrow_mut().mutation_log = Some(log.clone());
    // `__rustkit_dom_resolve(base, relative)`: the absolute URL `relative`
    // names against `base`, or null when either does not parse. Backs the
    // URL-reflecting attributes (`script.src`).
    runtime.register_host_function(
        "__rustkit_dom_resolve",
        2,
        Box::new(|args| {
            let (Some(base), Some(relative)) = (string_arg(args, 0), string_arg(args, 1)) else {
                return JsValue::Null;
            };
            match url::Url::parse(base).and_then(|b| b.join(relative)) {
                Ok(u) => JsValue::String(u.to_string()),
                Err(_) => JsValue::Null,
            }
        }),
    )?;

    // DOM-NODE-TABLE. `__rustkit_dom_handle(gen, id)`: the native handle a wrapper keeps, which
    // holds its node alive while the wrapper lives (the node table holds nodes weakly).
    let h = host.clone();
    runtime.register_handle_function(
        "__rustkit_dom_handle",
        2,
        Box::new(move |args| {
            let host = h.borrow();
            let node = host.node(args)?;
            let document = host.document.as_ref()?;
            if !document.pin(node.id) {
                return None;
            }
            node.set_wrapped();
            Some(Box::new(NodeHandle(Rc::downgrade(document), node.id)))
        }),
    )?;
    // `__rustkit_dom_sweep(gen, cache, tokens, slot, existing)`: moves the wrappers of each
    // detached tree of this document that only script holds into the tree's token (see
    // `JsRuntime::register_group_function`; the token's handle pins the root). Answers the new
    // tokens as `[root, token, ...]`. A root something in Rust holds (template content, an
    // engine reference) is kept for the next sweep.
    let h = host.clone();
    runtime.register_group_function(
        "__rustkit_dom_sweep",
        5,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(document) = args.first().and_then(|g| host.document_for(g)) else {
                return Vec::new();
            };
            // The turn's new nodes have their wrappers (or tree) by now; the nursery lets go of
            // them, and the ones still without a parent are detached roots.
            let made = document.take_nursery();
            let mut candidates = rustkit_dom::take_detached();
            let mut seen: std::collections::HashSet<*const Node> =
                candidates.iter().map(|(n, _)| Rc::as_ptr(n)).collect();
            for node in &made {
                // A node whose data was replaced since it was made is no longer the one its id
                // names (`replace_node_data` put the new `Rc` in the nursery too): let it go.
                let current = document.get_node(node.id).is_some_and(|n| Rc::ptr_eq(&n, node));
                if current && node.parent().is_none() && seen.insert(Rc::as_ptr(node)) {
                    candidates.push((node.clone(), 0));
                }
            }
            drop(made);
            for root in host.held_roots.borrow_mut().drain(..).filter_map(|w| w.upgrade()) {
                if seen.insert(Rc::as_ptr(&root)) {
                    candidates.push((root, 0));
                }
            }
            let (mut out, mut foreign, mut held) = (Vec::new(), Vec::new(), Vec::new());
            for (root, passes) in candidates {
                let ours = document.get_node(root.id).is_some_and(|n| Rc::ptr_eq(&n, &root));
                if !ours {
                    foreign.push((root, passes));
                    continue;
                }
                if root.parent().is_some()
                    || root.shadow_host().is_some()
                    || matches!(root.node_type, NodeType::Document)
                {
                    continue;
                }
                let ids = root.wrapped_ids();
                if ids.is_empty() {
                    continue;
                }
                // Held from Rust, or holding a node with pending activity (an image whose load
                // is out, or whose `src` write the engine has not taken yet): strong, and looked
                // at again at the next sweep.
                let loading = || {
                    let writes = host.image_writes.borrow();
                    document.tree_holds_any(&root, writes.iter().map(|&raw| NodeId::new(raw)))
                };
                if document.held_from_rust(&root) > 0 || document.tree_has_busy(&root) || loading() {
                    held.push(Rc::downgrade(&root));
                    continue;
                }
                // The token's handle pins the root, whose tree holds the rest.
                if !document.pin(root.id) {
                    continue;
                }
                out.push(rustkit_js::HandleGroup {
                    key: root.id.raw() as u32,
                    members: ids.iter().map(|i| i.raw() as u32).collect(),
                    payload: Box::new(NodeHandle(Rc::downgrade(document), root.id)),
                });
            }
            // Another document's roots wait for its own sweep.
            for (root, passes) in &foreign {
                rustkit_dom::pass_detached(root, *passes);
            }
            host.held_roots.borrow_mut().extend(held);
            out
        }),
    )?;
    // `__rustkit_dom_tree_root(gen, id)`: the root of the detached tree the node is in, or -1.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_tree_root",
        2,
        Box::new(move |args| {
            let node = h.borrow().node(args);
            JsValue::Number(node.and_then(|n| n.detached_root()).map_or(-1.0, |r| r.id.raw() as f64))
        }),
    )?;
    // `__rustkit_dom_note_detached(gen, id)`: look at this detached root again at the next sweep.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_note_detached",
        2,
        Box::new(move |args| {
            if let Some(node) = h.borrow().node(args) {
                rustkit_dom::note_detached(&node);
            }
            JsValue::Undefined
        }),
    )?;

    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_root",
        2,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(document) = args.first().and_then(|g| host.document_for(g)) else {
                return JsValue::Null;
            };
            match string_arg(args, 1) {
                Some("document") => node_id(Some(document.root().clone())),
                Some("documentElement") => node_id(document.document_element()),
                Some("head") => node_id(document.head()),
                Some("body") => node_id(document.body()),
                _ => JsValue::Null,
            }
        }),
    )?;

    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_by_id",
        2,
        Box::new(move |args| {
            let host = h.borrow();
            match (
                args.first().and_then(|g| host.document_for(g)),
                string_arg(args, 1),
            ) {
                // The id table is first-come and keeps removed nodes, so a
                // stale entry (say, content replaced by innerHTML that
                // reuses the id) falls back to the first match in tree order.
                // A connected hit is trusted: with duplicate ids (invalid
                // HTML) it may not be the first in tree order.
                (Some(document), Some(id)) if !id.is_empty() => node_id(
                    document
                        .get_element_by_id(id)
                        .filter(|n| is_connected(n, document))
                        .or_else(|| first_with_id(document, id)),
                ),
                _ => JsValue::Null,
            }
        }),
    )?;

    // collect(gen, scopeId, kind, arg): elements in document order, limited
    // to the descendants of `scopeId` (the document root means all).
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_collect",
        4,
        Box::new(move |args| {
            let host = h.borrow();
            let (Some(document), Some(scope)) = (
                args.first().and_then(|g| host.document_for(g)),
                host.node(args),
            ) else {
                return JsValue::Null;
            };
            let arg = string_arg(args, 3).unwrap_or("");
            // Whether the injected selector matcher is set (web_frames.js: a detached scope is queried
            // only with one; without it the query below walks the document).
            if string_arg(args, 2) == Some("hasMatcher") {
                return JsValue::Boolean(host.matcher.is_some());
            }
            if let (Some(kind @ ("selector" | "selector1")), Some(matcher)) =
                (string_arg(args, 2), host.matcher.as_ref())
            {
                // One query: the matcher may share what it derives from the tree between the
                // elements it is asked about, and nothing past it (NODE-MATCHES-NO-COPY).
                let _query = rustkit_dom::QueryScope::enter();
                // The scope itself decides validity, so an invalid selector
                // throws even where nothing could match. Matching reads each
                // element's whole ancestor chain, so `.outer p` scoped to
                // an inner element still sees `.outer` above the scope.
                if matcher(&scope, arg, &host.checked).is_none() {
                    return JsValue::Boolean(false);
                }
                // QUERY-SCOPE: `selector1` (querySelector) stops at the first
                // match, and a selector led by `#id` and a descendant or
                // child combinator is asked only about elements under an
                // element with that id (one above the scope covers it all).
                let anchor = query_id_anchor(arg);
                let inside = anchor.is_some_and(|id| {
                    std::iter::successors(Some(scope.clone()), |n| n.parent()).any(|n| has_id_like(&n, id))
                });
                let mut found = Vec::new();
                let test = |n: &Rc<Node>| matcher(n, arg, &host.checked) == Some(true);
                query_walk(&scope, anchor, anchor.is_none() || inside, kind == "selector1", &test, &mut found);
                return id_list(found.into_iter());
            }
            // HTML §7.2.2.3 named access on the Window object: the elements
            // whose id is `arg`, or whose name is `arg` on an embed, form,
            // img or object, in tree order. "frame" when none is but an
            // iframe/frame is named `arg` (a browsing-context name, which
            // is not supported). The spec gives a child browsing context's
            // name precedence over element matches; with iframe access
            // unsupported, an element match wins over a same-named iframe.
            // Shadow trees and template contents are not children here, so
            // only document-tree elements are seen (pinned in the tests).
            if string_arg(args, 2) == Some("windowNamed") {
                if arg.is_empty() {
                    return JsValue::String(String::new());
                }
                let (all, frame) = named_lookup(document, arg);
                if all.is_empty() && frame {
                    return JsValue::String("frame".into());
                }
                return id_list(all.into_iter().filter(|n| is_connected(n, document)));
            }
            // A scope the bound document's walk does not reach (a flat frame's document, whose
            // nodes sit apart from the root's tree) is searched through its own subtree: the
            // walk below would find the root's elements and drop them all as not under it.
            // IFRAME-BLANK-DOC-HEAD. A detached element or a fragment's child takes the same
            // path (jQuery 1.8's support test; DETACHED-SUBTREE-QUERIES).
            if matches!(string_arg(args, 2), Some("tag" | "class")) && !is_connected(&scope, document) {
                let tag = string_arg(args, 2) == Some("tag");
                let mut under = Vec::new();
                let mut stack: Vec<Rc<Node>> = scope.children().into_iter().rev().collect();
                while let Some(n) = stack.pop() {
                    stack.extend(n.children().into_iter().rev());
                    let hit = n.is_element()
                        && if tag {
                            arg == "*" || n.tag_name().is_some_and(|t| t.eq_ignore_ascii_case(arg))
                        } else {
                            // Every token of `arg` (Chrome: 'x y' needs both; none matches nothing).
                            let wanted: Vec<&str> = arg.split_whitespace().collect();
                            !wanted.is_empty()
                                && n.get_attribute("class")
                                    .is_some_and(|c| wanted.iter().all(|w| c.split_whitespace().any(|cls| cls == *w)))
                        };
                    if hit {
                        under.push(n);
                    }
                }
                return id_list(under.into_iter());
            }
            let found = match string_arg(args, 2) {
                Some("tag") if arg == "*" => {
                    let mut all = Vec::new();
                    document.traverse(|n| {
                        if n.is_element() {
                            all.push(n.clone());
                        }
                    });
                    all
                }
                Some("tag") => document.get_elements_by_tag_name(arg),
                Some("class") => document.get_elements_by_class_name(arg),
                Some("selector" | "selector1") => QuerySelector::select(document, arg),
                _ => return JsValue::Null,
            };
            if scope.id == document.root().id {
                // `#id` selectors read the id table, which keeps removed nodes.
                id_list(found.into_iter().filter(|n| is_connected(n, document)))
            } else {
                id_list(found.into_iter().filter(|n| is_descendant(n, &scope)))
            }
        }),
    )?;

    // matches(gen, id, selector): a boolean, null for a stale node, or
    // "SyntaxError" for an invalid selector.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_matches",
        3,
        Box::new(move |args| {
            let host = h.borrow();
            let (Some(node), Some(selector)) = (host.node(args), string_arg(args, 2)) else {
                return JsValue::Null;
            };
            let _query = rustkit_dom::QueryScope::enter();
            let matched = match (&host.matcher, &host.document) {
                (Some(matcher), _) => matcher(&node, selector, &host.checked),
                (None, Some(document)) => Some(
                    QuerySelector::select(document, selector)
                        .iter()
                        .any(|n| n.id == node.id),
                ),
                (None, None) => return JsValue::Null,
            };
            match matched {
                Some(b) => JsValue::Boolean(b),
                None => JsValue::String("SyntaxError".to_string()),
            }
        }),
    )?;

    let h = host.clone();
    let d = dirty.clone();
    runtime.register_host_function_by_op(
        "__rustkit_dom_info",
        3,
        2,
        Box::new(move |args| {
            // innerText reads computed display/visibility (CH2.E13).
            // `geom:<read>` names the geometry read for the forced-layout log.
            let (field, why) = match string_arg(args, 2) {
                Some(f) => match f.split_once(':') {
                    Some((f, why)) => (Some(f), Some(why)),
                    None => (Some(f), None),
                },
                None => (None, None),
            };
            let read = match (field, why) {
                (Some("offsetWidth" | "offsetHeight"), _) | (Some("geom"), Some("offset")) => Some("offset"),
                (Some("geom"), Some("client")) => Some("client"),
                (Some("geom"), Some("scroll_size")) => Some("scroll_size"),
                (Some("geom"), _) => Some("rect"),
                (Some("laidout"), _) => Some("laid_out"),
                (Some("computed"), _) => Some("computed_style"),
                (Some("scroll"), _) => Some("element_scroll"),
                (Some("scrollChain"), _) => Some("scroll_chain"),
                _ => None,
            };
            // REBUILD-AUDIT-READS: reads of computed style alone style the DOM without laying it
            // out: `cstyle` (a property outside `getComputedStyle`'s layout-dependent set) and
            // `innerText` (it reads `display`, `visibility` and `white-space`, never a box). An
            // element in no document is in no build: nothing to bring up to date.
            let style_read = match field {
                Some("cstyle") => Some("computed_style"),
                Some("innerText") => Some("inner_text"),
                _ => None,
            };
            if let Some(read) = style_read {
                let (in_document, node) = {
                    let mut host = h.borrow_mut();
                    let node = host.node(args);
                    host.forced_read_node = node.as_ref().map(|n| n.id.raw());
                    (node.as_ref().is_some_and(|n| host.in_bound_document(n)), node)
                };
                if in_document {
                    let scope = StyleScope { node, subtree: read == "inner_text" };
                    DomHost::ensure_fresh_style(&h, &d, read, &scope);
                }
                let mut host = h.borrow_mut();
                host.forced_read_node = None;
                // Read from the last layout: built from its source as a layout read builds it (a
                // layout published with its styles in the source has them only then).
                if !d.style_fresh() {
                    host.ensure_geometry();
                }
            }
            if let Some(read) = read {
                // LAT22 probe: which element the read is of.
                let node = h.borrow().node(args).map(|n| n.id.raw());
                h.borrow_mut().forced_read_node = node;
                // The force consumes the probe, so retain the requesting node locally.
                DomHost::force_layout_if_written(&h, &d, read);
                let mut host = h.borrow_mut();
                host.forced_read_node = None;
                if matches!(field, Some("offsetWidth" | "offsetHeight")) {
                    // A synchronous flush still runs above. A known single
                    // box needs neither the scroller chain nor fragment unions.
                    if let Some((id, width, height)) = host.geometry_source.as_ref().and_then(|p| p.offset_size) {
                        if node == Some(id) {
                            let size = if field == Some("offsetWidth") { width } else { height };
                            return JsValue::Number(size as f64);
                        }
                    }
                }
                host.ensure_geometry();
            }
            match field {
                Some("computed") => DomHost::style_hidden_if_unstyled(&h, &d, args, false),
                Some("cstyle") => DomHost::style_hidden_if_unstyled(&h, &d, args, true),
                _ => {}
            }
            let fresh = d.style_fresh();
            let host = h.borrow();
            match (host.node(args), field) {
                // DOM-NODE-TABLE: the bindings make a wrapper for this node. Its type, plus 256
                // when the node is not in the bound document's tree (detached, or another
                // document's): only such a wrapper needs a handle of its own.
                (Some(node), Some("wrap")) => {
                    node.set_wrapped();
                    let mut top = node.clone();
                    while let Some(up) = top.parent().or_else(|| top.shadow_host()) {
                        top = up;
                    }
                    let in_page = host.document.as_ref().is_some_and(|d| Rc::ptr_eq(d.root(), &top));
                    let JsValue::Number(t) = node_info(&node, "type", &host.templates.borrow(), None) else {
                        return JsValue::Null;
                    };
                    JsValue::Number(if in_page { t } else { t + 256.0 })
                }
                // `stale:style`: for the rows a read of style alone took (`cstyle`), which a
                // style-only build since the write brought up to date.
                (Some(_), Some("stale")) => {
                    let stale = d.written_since_layout() && !(why == Some("style") && fresh);
                    JsValue::String(if stale { "1".into() } else { String::new() })
                }
                // `laidout` without bringing anything up to date (a read of style alone).
                (Some(_), Some("haslayout")) => {
                    let laid = !host.geometry.is_empty() || host.geometry_source.is_some();
                    JsValue::String(if laid { "1".into() } else { String::new() })
                }
                (Some(node), Some("cstyle")) => JsValue::String(host.style_of(fresh, node.id.raw()).unwrap_or_default()),
                (Some(_), Some("laidout")) => {
                    JsValue::String(if host.geometry.is_empty() { String::new() } else { "1".into() })
                }
                (Some(node), Some("computed")) => JsValue::String(
                    host.computed_of(node.id.raw()).unwrap_or_default(),
                ),
                (Some(node), Some("offsetWidth" | "offsetHeight")) => {
                    let value = host.geometry.get(&node.id.raw()).map_or(0.0, |g| {
                        if field == Some("offsetWidth") { g.width } else { g.height }
                    });
                    JsValue::Number(value as f64)
                }
                (Some(node), Some("geom")) => match host.geometry.get(&node.id.raw()) {
                    Some(g) => {
                        // A non-finite edge would make getBoundingClientRect
                        // report NaN, and parseInt of that feeds elementFromPoint
                        // a double WebIDL rejects.
                        let n = |v: f32| if v.is_finite() { v } else { 0.0 };
                        // The first two and the last two are for rects: where
                        // the scrollers, sticky boxes and transforms put the
                        // box. The rest, `offsetTop` among them, leave the
                        // scrollers and transforms out.
                        let moved = host.moved_by(g);
                        let (x, y) = (g.x + moved.stuck.0, g.y + moved.stuck.1);
                        let (rx, ry, rw, rh) = host
                            .transformed_rect(g)
                            .unwrap_or((x - moved.scrolled.0, y - moved.scrolled.1, g.width, g.height));
                        // The rect's reader takes the window's scroll off.
                        let page = if g.held { host.window_scroll() } else { (0.0, 0.0) };
                        JsValue::String(format!(
                            "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                            n(rx + page.0), n(ry + page.1), n(g.width), n(g.height), n(g.border_left), n(g.border_top),
                            n(g.client_width), n(g.client_height), n(g.scroll_width), n(g.scroll_height), g.position,
                            n(x), n(y), n(rw), n(rh)
                        ))
                    }
                    None => JsValue::String(String::new()),
                },
                // "x y" of an element that can scroll now, else "".
                (Some(node), Some("scroll")) => {
                    let raw = node.id.raw();
                    if host.geometry.get(&raw).is_some_and(|g| g.scrolls) {
                        let scrolls = host.element_scrolls.borrow();
                        let (x, y) = scrolls.offsets.get(&raw).copied().unwrap_or((0.0, 0.0));
                        JsValue::String(format!("{x} {y}"))
                    } else {
                        JsValue::String(String::new())
                    }
                }
                // What scrolling to this element moves: "w" when the window
                // does ("f" under a fixed box), then the scrollers, innermost
                // first. "" when it has no box.
                (Some(node), Some("scrollChain")) => match host.geometry.get(&node.id.raw()) {
                    Some(g) => {
                        let mut fixed = false;
                        let mut up = Some(node.clone());
                        while let (false, Some(n)) = (fixed, up) {
                            fixed = host.geometry.get(&n.id.raw()).is_some_and(|g| g.position == 2);
                            up = n.parent();
                        }
                        let mut chain = String::from(if fixed { "f" } else { "w" });
                        for scroller in scrolling_chain_ids(&host.geometry, g.scroller) {
                            chain.push_str(&format!(" {scroller}"));
                        }
                        JsValue::String(chain)
                    }
                    None => JsValue::String(String::new()),
                },
                (Some(node), Some("innerText")) if node.is_element() => {
                    let style = |n: &rustkit_dom::Node| {
                        host.style_of(fresh, n.id.raw()).and_then(|l| inner_text::Computed::from_lines(&l))
                    };
                    JsValue::String(inner_text::inner_text(&node, &style))
                }
                (Some(node), Some(field)) => {
                    node_info(&node, field, &host.templates.borrow(), host.document.as_ref())
                }
                _ => JsValue::Null,
            }
        }),
    )?;

    // scroll_element(gen, id, x, y): store where script scrolled an element.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_scroll_element",
        4,
        Box::new(move |args| {
            let host = h.borrow();
            if let (Some(node), Some(x), Some(y)) = (host.node(args), number_arg(args, 2), number_arg(args, 3)) {
                let mut scrolls = host.element_scrolls.borrow_mut();
                scrolls.offsets.insert(node.id.raw(), (x, y));
                scrolls.generation += 1;
                scrolls.unpainted = true;
            }
            JsValue::Undefined
        }),
    )?;

    // animate(gen, id, entries): what Web Animations put on an element's
    // animated-style layer, as JSON `[[property, value, composite], ...]`
    // in animation order, or null to take the layer off. A script write
    // that lays the page out (the layer is read by the build).
    let (h, d, l) = (host.clone(), dirty.clone(), log.clone());
    runtime.register_host_function(
        "__rustkit_dom_animate",
        3,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(node) = host.node(args) else {
                return JsValue::Undefined;
            };
            let entries: Option<Vec<(String, String, String)>> = match args.get(2) {
                Some(JsValue::String(json)) => serde_json::from_str(json).ok(),
                _ => None,
            };
            let mut layer = host.animated.borrow_mut();
            // What the layer held and holds for the element: the reads a
            // change can reach are those of both (LAT7c).
            let (changed, reads) = match entries {
                Some(entries) => {
                    let reads = layer_reads(entries.iter().map(|e| e.0.as_str()));
                    let old = layer.script.insert(node.id.raw(), entries.clone());
                    let old_reads = old.as_ref().map_or(Some(0), |o| layer_reads(o.iter().map(|e| e.0.as_str())));
                    (old.as_ref() != Some(&entries), reads.zip(old_reads).map(|(a, b)| a | b))
                }
                None => match layer.script.remove(&node.id.raw()) {
                    Some(old) => (true, layer_reads(old.iter().map(|e| e.0.as_str()))),
                    None => (false, None),
                },
            };
            if changed {
                layer.generation += 1;
                match reads {
                    // Paint properties only: the boxes did not move.
                    Some(reads) => d.mark_animation_paint(crate::DomDirty::Layout, reads),
                    None => d.mark_animation_layer(crate::DomDirty::Layout, "animation"),
                }
                // The element restyles as if its inline style changed, so
                // the next build walks it rather than keep its box.
                l.borrow_mut().push(MutationRecord {
                    node: node.id.raw(),
                    kind: MutationKind::Style,
                    attr: None,
                    old: None,
                    child: None,
                    gap: None,
                });
            }
            JsValue::Undefined
        }),
    )?;
    // cssAnimations(): the engine's CSS animations and transitions as of
    // the last layout, as JSON, for `getAnimations()`.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_css_animations",
        0,
        Box::new(move |_| {
            let host = h.borrow();
            let layer = host.animated.borrow();
            let items: Vec<String> = layer
                .css
                .iter()
                .map(|a| {
                    format!(
                        "{{\"id\":{},\"node\":{},\"pseudo\":{},\"kind\":{:?},\"index\":{},\"name\":{},\"start\":{},\"paused\":{},\"delay\":{},\
                         \"duration\":{},\"iterations\":{},\"direction\":{:?},\"fill\":{:?},\"easing\":{},\"ended\":{}}}",
                        a.id,
                        a.node,
                        a.pseudo.map_or("null".to_string(), |p| format!("{p:?}")),
                        a.kind,
                        a.index,
                        serde_json::to_string(&a.name).unwrap_or_default(),
                        a.start_ms,
                        a.paused_ms.map_or("null".to_string(), |p| p.to_string()),
                        a.delay_ms,
                        a.duration_ms,
                        if a.iterations.is_infinite() { "null".to_string() } else { a.iterations.to_string() },
                        a.direction,
                        a.fill,
                        serde_json::to_string(&a.easing).unwrap_or_default(),
                        a.ended
                    )
                })
                .collect();
            JsValue::String(format!("[{}]", items.join(",")))
        }),
    )?;
    // animated(gen, id, property): whether the property is animated on the
    // element, by script's layer or by a CSS animation or transition, so a
    // computed read keeps the published (animated) row over the inline
    // text (#861's at-once read of a plain inline value).
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_animated",
        3,
        Box::new(move |args| {
            let host = h.borrow();
            let (Some(node), Some(property)) = (host.node(args), string_arg(args, 2)) else {
                return JsValue::Boolean(false);
            };
            let layer = host.animated.borrow();
            let raw = node.id.raw();
            let by_script = layer
                .script
                .get(&raw)
                .is_some_and(|entries| entries.iter().any(|(p, _, _)| p == property));
            let by_css = layer
                .css_props
                .get(&raw)
                .is_some_and(|props| props.iter().any(|p| p == property));
            JsValue::Boolean(by_script || by_css)
        }),
    )?;
    // cssControl(gen, id, kind, animationId, op): script's pause/play/
    // cancel/finish of one of them, by the engine's animation id; the
    // engine applies it at its next build.
    let (h, d) = (host.clone(), dirty.clone());
    runtime.register_host_function(
        "__rustkit_dom_css_control",
        5,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(node) = host.node(args) else {
                return JsValue::Undefined;
            };
            let (Some(JsValue::String(kind)), Some(id), Some(JsValue::String(op))) =
                (args.get(2), number_arg(args, 3), args.get(4))
            else {
                return JsValue::Undefined;
            };
            host.animated.borrow_mut().controls.push(CssAnimationControl {
                id: id.max(0.0) as u64,
                node: node.id.raw(),
                kind: kind.clone(),
                op: op.clone(),
            });
            d.mark(crate::DomDirty::Layout, "animation", crate::Logged::No);
            JsValue::Undefined
        }),
    )?;

    // noteWheel(listening, blocking): whether a wheel or mousewheel
    // listener or handler is registered now, and whether one of them is
    // not passive. Kept up to date as listeners come and go.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_note_wheel",
        2,
        Box::new(move |args| {
            let host = h.borrow();
            let attribute = host.wheel_handler_attribute.get();
            host.wants_wheel.set(matches!(args.first(), Some(JsValue::Boolean(true))) || attribute);
            host.wheel_blocking.store(matches!(args.get(1), Some(JsValue::Boolean(true))) || attribute, std::sync::atomic::Ordering::Release);
            JsValue::Null
        }),
    )?;

    // wheelAttribute(): a wheel handler attribute was parsed or written.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_wheel_attribute",
        0,
        Box::new(move |_| JsValue::Boolean(h.borrow().wheel_handler_attribute.get())),
    )?;

    // rangeTextRects(gen, "node from to;node from to;..."): where the
    // characters [from, to) of each of those text nodes are (offsets in
    // UTF-16 units, as a Range has them), as a JSON array with one flat
    // [x, y, w, h, ...] array per node, in document coordinates; an empty
    // one before a layout or for a node with no box. One call for a whole
    // range: a selection over a long page asks about thousands of nodes.
    let h = host.clone();
    let d = dirty.clone();
    runtime.register_host_function(
        "__rustkit_dom_range_text_rects",
        2,
        Box::new(move |args| {
            DomHost::ensure_fresh_geometry(&h, &d, "text_rects");
            let host = h.borrow();
            let asks = string_arg(args, 1).unwrap_or("");
            let document = args.first().and_then(|g| host.document_for(g));
            let answers: Vec<String> = asks
                .split(';')
                .filter(|ask| !ask.is_empty())
                .map(|ask| {
                    let mut numbers = ask.split(' ').filter_map(|n| n.parse::<usize>().ok());
                    let (Some(id), Some(from), Some(to)) = (numbers.next(), numbers.next(), numbers.next()) else {
                        return "[]".to_string();
                    };
                    let (Some(rects), Some(node)) =
                        (host.text_rects.as_ref(), document.and_then(|d| d.get_node(NodeId::new(id))))
                    else {
                        return "[]".to_string();
                    };
                    let NodeType::Text(data) = &node.node_type else {
                        return "[]".to_string();
                    };
                    let (from, to) = (text_offsets(data, from), text_offsets(data, to));
                    let flat: Vec<String> = rects(id, (from.0, to.0), (from.1, to.1))
                        .iter()
                        .flat_map(|r| r.iter().map(|v| if v.is_finite() { v.to_string() } else { "0".to_string() }))
                        .collect();
                    format!("[{}]", flat.join(","))
                })
                .collect();
            JsValue::String(format!("[{}]", answers.join(",")))
        }),
    )?;

    // svgHit(gen, svg, x, y, width, height): the shape of an `<svg>` a point
    // is on (from the top left of its content box, whose size is given),
    // as its NodeId; -1 when it is on none.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_svg_hit",
        6,
        Box::new(move |args| {
            let host = h.borrow();
            let number = |i: usize| match args.get(i) {
                Some(JsValue::Number(n)) if n.is_finite() => Some(*n),
                _ => None,
            };
            let (Some(svg), Some(x), Some(y), Some(w), Some(height)) =
                (host.node(args), number(2), number(3), number(4), number(5))
            else {
                return JsValue::Number(-1.0);
            };
            crate::svg_geometry::shape_at(&svg, (x, y), (w, height))
                .map_or(JsValue::Number(-1.0), |id| JsValue::Number(id as f64))
        }),
    )?;

    // hit(x, y): the node under a viewport point, or null before a layout
    // and on a miss. A layout's hit test wins; published boxes are the
    // stand-in when a test wrote them by hand.
    let h = host.clone();
    let d = dirty.clone();
    runtime.register_host_function(
        "__rustkit_dom_hit",
        2,
        Box::new(move |args| {
            DomHost::ensure_fresh_geometry(&h, &d, "hit_test");
            let host = h.borrow();
            if host.geometry.is_empty() {
                return JsValue::Null;
            }
            let (Some(x), Some(y)) = (number_arg(args, 0), number_arg(args, 1)) else {
                return JsValue::Null;
            };
            // With a layout, a point no box is under answers -1: the
            // root element's, in the wrappers.
            if let Some(tester) = host.hit_tester.clone() {
                return tester(x, y, host.window_scroll())
                    .map_or(JsValue::Number(-1.0), |id| JsValue::Number(id as f64));
            }
            box_hit(&host, x, y).map_or(JsValue::Null, |id| JsValue::Number(id as f64))
        }),
    )?;

    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_attr",
        3,
        Box::new(move |args| {
            let host = h.borrow();
            let (Some(node), Some(name)) = (host.node(args), string_arg(args, 2)) else {
                return JsValue::Null;
            };
            // HTML attribute names are matched ASCII-lowercased.
            let name = if is_html_element(&node) {
                name.to_ascii_lowercase()
            } else {
                name.to_string()
            };
            node.get_attribute(&name)
                .map_or(JsValue::Null, |v| JsValue::String(v.to_string()))
        }),
    )?;

    let h = host.clone();
    let d = dirty.clone();
    let m = mutations.clone();
    let l = log.clone();
    runtime.register_host_function(
        "__rustkit_dom_mutate",
        5,
        Box::new(move |args| {
            let host = h.borrow();
            let records = mutate_records(&host, args);
            let (reach, cause) = mutate_reach(&host, args, &d);
            match mutate(&host, args) {
                Ok(no_frames) => {
                    let logged = if records.is_empty() { crate::Logged::No } else { crate::Logged::Yes };
                    let mut log = l.borrow_mut();
                    for record in records {
                        log.push(record);
                    }
                    drop(log);
                    trace_dirty(&host, args, DomDirty::Style);
                    note_mutation(&m, DomDirty::Style, MutationKind::ChildList, || {
                        node_label(&host, args, 2)
                    });
                    // Pin §3.3: a structure insert/remove/move restyles.
                    reach.mark(&d, DomDirty::Style, cause, logged);
                    JsValue::Boolean(no_frames)
                }
                Err(name) => JsValue::String(name.to_string()),
            }
        }),
    )?;

    // write(gen, op, id, a, b): a string answer is the DOMException name
    // to throw; anything else is the result (a new node's id, or null).
    let h = host.clone();
    let d = dirty.clone();
    let m = mutations.clone();
    let l = log.clone();
    runtime.register_host_function_by_op(
        "__rustkit_dom_write",
        5,
        1,
        Box::new(move |args| dom_write(&h, &d, &m, &l, args)),
    )?;

    // NATIVE-SETPROPERTY: an element's inline style (`el.style`) read and written in Rust
    // (`inline_style`). style_read(gen, id, op, arg): `value` / `priority` of the property named `arg`,
    // `item` (`arg` an index), `length`, `text` (cssText). style_write(gen, id, op, name, value,
    // priority): `set` answers whether the attribute was written, `remove` the value the property had
    // (written exactly when it had one); either answers -1 when the element is not found. A write
    // takes `__rustkit_dom_write`'s own path (`dom_write`), as `setAttribute('style', text)` does.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_style_read",
        4,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(node) = host.node(args) else {
                return JsValue::Number(-1.0);
            };
            let raw = node.get_attribute("style");
            let decls = host.style_decls(node.id.raw(), raw.as_deref().unwrap_or(""));
            match string_arg(args, 2).unwrap_or("") {
                "value" | "priority" => {
                    let name = crate::inline_style::property_name(string_arg(args, 3).unwrap_or(""));
                    let found = decls.iter().find(|d| d.name == name.as_ref());
                    JsValue::String(match (string_arg(args, 2), found) {
                        (Some("value"), Some(d)) => d.value.clone(),
                        (_, Some(d)) if d.important => "important".to_string(),
                        _ => String::new(),
                    })
                }
                "item" => {
                    let i = number_arg(args, 3).unwrap_or(0.0);
                    JsValue::String(
                        decls.get(i as usize).filter(|_| i >= 0.0).map(|d| d.name.clone()).unwrap_or_default(),
                    )
                }
                "length" => JsValue::Number(decls.len() as f64),
                // An empty or absent attribute reads as no text at all.
                "text" if raw.as_deref().is_some_and(|t| !t.is_empty()) => {
                    JsValue::String(crate::inline_style::serialize_decls(&decls))
                }
                _ => JsValue::String(String::new()),
            }
        }),
    )?;
    let h = host.clone();
    let d = dirty.clone();
    let m = mutations.clone();
    let l = log.clone();
    runtime.register_host_function(
        "__rustkit_style_write",
        6,
        Box::new(move |args| {
            let found = h.borrow().node(args).map(|node| {
                let raw = node.get_attribute("style");
                (node.id.raw(), h.borrow().style_decls(node.id.raw(), raw.as_deref().unwrap_or("")))
            });
            let Some((id, decls)) = found else {
                return JsValue::Number(-1.0);
            };
            let name = string_arg(args, 3).unwrap_or("");
            let (answer, written) = match string_arg(args, 2).unwrap_or("") {
                "remove" => {
                    let (old, written) = crate::inline_style::remove_property(&decls, name);
                    (JsValue::String(old), written)
                }
                _ => {
                    let written = crate::inline_style::set_property(
                        &decls,
                        name,
                        string_arg(args, 4).unwrap_or(""),
                        string_arg(args, 5).unwrap_or(""),
                    );
                    (JsValue::Boolean(written.is_some()), written)
                }
            };
            if let Some(decls) = written {
                let text = crate::inline_style::serialize_decls(&decls);
                // The next read or write of this text needs no parse, when the list reads back as itself
                // (the JS copy's `exactOf`). Kept before the write: a write the page's own code changes
                // again (a custom element's callback) leaves other text, which is parsed.
                if crate::inline_style::reads_back_as_itself(&decls) {
                    h.borrow().keep_style_decls(id, &text, decls);
                }
                let write_args =
                    [args[0].clone(), JsValue::String("setAttr".into()), JsValue::Number(id as f64), JsValue::String("style".into()), JsValue::String(text)];
                if let JsValue::String(_) = dom_write(&h, &d, &m, &l, &write_args) {
                    return JsValue::Number(-1.0);
                }
            }
            answer
        }),
    )?;

    // Whether script has written to the DOM since the engine last took the
    // mark, i.e. whether the published geometry is stale and a layout is owed.
    let d = dirty.clone();
    runtime.register_host_function(
        "__rustkit_dom_dirty",
        0,
        Box::new(move |_| JsValue::Boolean(d.get() != DomDirty::Clean)),
    )?;

    // `__rustkit_parse_color(text)`: the colour as lowercase `#rrggbb` through the engine's CSS colour parser, or
    // null when it is not an opaque colour (the colour input's value sanitization, web_blob.js).
    runtime.register_host_function(
        "__rustkit_parse_color",
        1,
        Box::new(|args| match string_arg(args, 0).and_then(rustkit_css::parse_color) {
            Some(c) if c.a >= 1.0 => JsValue::String(format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)),
            _ => JsValue::Null,
        }),
    )?;

    let h = host.clone();
    let d = dirty.clone();
    let m = mutations.clone();
    let l = log.clone();
    runtime.register_host_function(
        "__rustkit_dom_value",
        3,
        Box::new(move |args| {
            let (result, bucket) = control_value(&mut h.borrow_mut(), args);
            let mut logged = crate::Logged::No;
            if let Some(node) = h.borrow().node(args).filter(|_| bucket != DomDirty::Clean) {
                l.borrow_mut().push(control_record(node.id.raw(), None));
                logged = crate::Logged::Yes;
            }
            note_mutation(&m, bucket, MutationKind::FormValue, || {
                node_label(&h.borrow(), args, 1)
            });
            d.mark(bucket, "form", logged);
            result
        }),
    )?;

    let h = host.clone();
    let d = dirty.clone();
    let m = mutations.clone();
    let l = log.clone();
    runtime.register_host_function(
        "__rustkit_dom_indeterminate",
        3,
        Box::new(move |args| {
            let bucket = control_indeterminate(&mut h.borrow_mut(), args);
            let mut logged = crate::Logged::No;
            if let Some(node) = h.borrow().node(args).filter(|_| bucket != DomDirty::Clean) {
                l.borrow_mut().push(control_record(node.id.raw(), Some("indeterminate")));
                logged = crate::Logged::Yes;
            }
            note_mutation(&m, bucket, MutationKind::FormValue, || {
                node_label(&h.borrow(), args, 1)
            });
            d.mark(bucket, "form", logged);
            JsValue::Null
        }),
    )?;

    let h = host.clone();
    let d = dirty.clone();
    let m = mutations.clone();
    let l = log.clone();
    runtime.register_host_function(
        "__rustkit_dom_checked",
        3,
        Box::new(move |args| {
            let bucket = control_checked(&mut h.borrow_mut(), args);
            let mut logged = crate::Logged::No;
            if let Some(node) = h.borrow().node(args).filter(|_| bucket != DomDirty::Clean) {
                l.borrow_mut().push(control_record(node.id.raw(), Some("checked")));
                logged = crate::Logged::Yes;
            }
            note_mutation(&m, bucket, MutationKind::FormValue, || {
                node_label(&h.borrow(), args, 1)
            });
            d.mark(bucket, "form", logged);
            JsValue::Null
        }),
    )?;

    // With the page's frames that made the request, for the embedder's log
    // (NAV-FORMS): submissions and navigations are rare, so the walk is cheap.
    let h = host.clone();
    runtime.register_host_function_with_stack(
        "__rustkit_dom_submit",
        3,
        Box::new(move |args, frames| {
            form_submit(&mut h.borrow_mut(), args, frames);
            JsValue::Null
        }),
    )?;

    // `stop()`: window.stop(). Nothing is loading here; the engine takes the flag.
    let h = host.clone();
    runtime.register_host_function(
        "__rustkit_dom_stop",
        0,
        Box::new(move |_args| {
            h.borrow_mut().stop_script_navigations();
            JsValue::Null
        }),
    )?;

    // `navigate(url, replace, kind, policy)`: script asked for another document at this
    // absolute URL, replacing the current history entry or not; `kind` says what
    // asked (`link`, `assign`, `replace`, `reload`, `refresh`); `policy` is a link's
    // own referrer policy, or empty. Nothing navigates here; the embedder takes the request.
    let h = host.clone();
    runtime.register_host_function_with_stack(
        "__rustkit_dom_navigate",
        4,
        Box::new(move |args, frames| {
            if let Some(JsValue::String(url)) = args.first() {
                let replace = matches!(args.get(1), Some(JsValue::Boolean(true)));
                let kind = match args.get(2) {
                    Some(JsValue::String(kind)) => kind.clone(),
                    _ => "assign".to_string(),
                };
                let mut host = h.borrow_mut();
                let policy = match args.get(3) {
                    Some(JsValue::String(policy)) => policy.clone(),
                    _ => String::new(),
                };
                host.navigation_requests.push((url.clone(), replace));
                host.navigation_initiators.push((kind, frames));
                host.navigation_policies.push(policy);
                drop(host);
                crate::note_location(url, replace);
            }
            JsValue::Null
        }),
    )?;

    // `inserted_script(id, url, in_order, crossorigin)`: script inserted this element
    // with this absolute `src`; `in_order` when it is not async (it runs
    // after the in-order scripts inserted before it); its `crossorigin` attribute or null.
    // Nothing is fetched here; the engine takes the queue, with where the page inserted it.
    let h = host.clone();
    runtime.register_host_function_with_caller(
        "__rustkit_dom_inserted_script",
        4,
        Box::new(move |args, caller| {
            if let (Some(JsValue::Number(id)), Some(JsValue::String(url))) = (args.first(), args.get(1)) {
                let in_order = matches!(args.get(2), Some(JsValue::Boolean(true)));
                let mut host = h.borrow_mut();
                // Bounds what a page can park between two engine drains.
                if host.inserted_scripts.len() < 256 {
                    host.inserted_scripts.push(crate::InsertedScript {
                        node: *id as usize,
                        url: url.clone(),
                        in_order,
                        inserted_by: caller,
                        inserted_at: std::time::Instant::now(),
                        crossorigin: match args.get(3) {
                            Some(JsValue::String(value)) => Some(value.clone()),
                            _ => None,
                        },
                    });
                }
            }
            JsValue::Null
        }),
    )?;

    // `set_adopted(gen, id, json)`: CSS text of `node`'s adoptedStyleSheets,
    // a JSON array of strings in array order. An empty string is a disabled
    // sheet. The next layout applies them. Nothing is injected into the tree.
    let h = host.clone();
    let d = dirty.clone();
    runtime.register_host_function(
        "__rustkit_dom_set_adopted",
        3,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(node) = host.node(args) else {
                return JsValue::Null;
            };
            let Some(json) = string_arg(args, 2) else {
                return JsValue::Null;
            };
            let Ok(texts) = serde_json::from_str::<Vec<String>>(json) else {
                return JsValue::Null;
            };
            node.set_adopted_styles(texts);
            // #2950: a shadow root's sheets reach its host's flat subtree only (`:host`, the tree,
            // `::slotted`): logged on the host. The document's reach the page: no record.
            let logged = match node.shadow_host() {
                Some(shadow_host) => log_tree(&host, &shadow_host),
                None => crate::Logged::No,
            };
            d.mark(DomDirty::Style, "sheet", logged);
            JsValue::Null
        }),
    )?;

    // `register_property(name, syntax, inherits, initialValue)`:
    // `CSS.registerProperty()` (css-properties-values-api-1 §3.1). The
    // descriptor is validated here and kept on the document as `@property`
    // text, which the next layout reads after the document's sheets.
    // Answers `''`, or the DOMException name to throw.
    let h = host.clone();
    let d = dirty.clone();
    runtime.register_host_function(
        "__rustkit_dom_register_property",
        4,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(document) = host.document.clone() else {
                return JsValue::String(String::new());
            };
            let name = string_arg(args, 0).unwrap_or("");
            let syntax = string_arg(args, 1).unwrap_or("*");
            let inherits = matches!(args.get(2), Some(JsValue::Boolean(true)));
            let initial = string_arg(args, 3);
            let registration = match rustkit_css::Registration::new(name, syntax, Some(inherits), initial) {
                Ok(r) => r,
                Err(e) => return JsValue::String(e.to_string()),
            };
            let rule = rustkit_css::registered_property::registration_rule(
                &registration.name,
                syntax,
                inherits,
                initial,
            );
            if !document.register_property(name, rule) {
                return JsValue::String("InvalidModificationError".into());
            }
            d.mark(DomDirty::Style, "sheet", crate::Logged::No);
            JsValue::String(String::new())
        }),
    )?;

    // `set_sheet_disabled(gen, id, on)`: an owned sheet's disabled flag.
    // The engine excludes this generation of the style or link sheet.
    let h = host.clone();
    let d = dirty.clone();
    runtime.register_host_function(
        "__rustkit_dom_set_sheet_disabled",
        3,
        Box::new(move |args| {
            let host = h.borrow();
            let Some(node) = host.node(args) else {
                return JsValue::Null;
            };
            let Some(document) = args.first().and_then(|g| host.document_for(g)) else {
                return JsValue::Null;
            };
            let on = matches!(args.get(2), Some(JsValue::Boolean(true)));
            document.set_style_sheet_disabled(&node, on);
            d.mark(DomDirty::Style, "sheet", crate::Logged::No);
            JsValue::Null
        }),
    )?;

    // Its listener and handler errors go to the host natives (`__rk`).
    runtime.install_with_host(WRAPPERS_JS)?;
    shadow::install(runtime, host, dirty)?;
    node_apis::install(runtime, host)
}

/// Wrapper prototypes, the identity cache, and the `document` read
/// surface. `__rk.domReset(gen)` rebinds it to a new document.
#[cfg(test)]
pub(crate) const WRAPPERS_JS_FOR_TESTS: &str = WRAPPERS_JS;

const WRAPPERS_JS: &str = include_str!("wrappers.js");

#[cfg(test)]
mod tests;

/// LAT7c: the reads a Web Animations layer write of `props` reaches, or
/// `None` when one of them is one layout reads (the boxes may move). The
/// paint properties are the engine's paint-only animation frame's
/// (`animations::is_paint_prop`).
fn layer_reads<'a>(props: impl Iterator<Item = &'a str>) -> Option<u8> {
    let mut reads = 0;
    for prop in props {
        reads |= match prop {
            "opacity" | "color" | "background-color" | "border-top-color" | "border-right-color"
            | "border-bottom-color" | "border-left-color" => crate::LAYER_PAINT,
            "transform" | "translate" | "rotate" | "scale" => crate::LAYER_PAINT | crate::LAYER_TRANSFORM,
            _ => return None,
        };
    }
    Some(reads)
}

/// A document's named-access index: each id, and each name on an embed/form/img/object, to its
/// elements in tree order; `true` where an iframe/frame carries the name (and no id says it).
type NamedIndex = HashMap<String, (Vec<std::rc::Weak<Node>>, bool)>;

thread_local! {
    /// How many times named access on the Window walked a whole document (WINDOW-NAMED-INDEX).
    static NAMED_WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The last index built: for which document, at which DOM mutation generation. Weak nodes, so
    /// it keeps no node (and no document) alive.
    static NAMED_INDEX: RefCell<Option<(usize, u64, NamedIndex)>> = const { RefCell::new(None) };
}

/// Named access on the Window object (HTML §7.2.2.3): the elements whose id is `name`, or whose
/// name is `name` on an embed, form, img or object, in tree order, and whether an iframe/frame
/// carries the name. WINDOW-NAMED-INDEX: answered from an index of the whole document built in
/// one walk and kept until any DOM tree on this thread changes (`mutation_generation`), so a page
/// that reads missing globals (or the engine's own dispatch, before STRESS-SPEED's fix) no longer
/// walks the document per read. The answers are the walk's: same matches, same order.
fn named_lookup(document: &Document, name: &str) -> (Vec<Rc<Node>>, bool) {
    let key = (document as *const Document as usize, rustkit_dom::mutation_generation());
    NAMED_INDEX.with(|cell| {
        let mut slot = cell.borrow_mut();
        if !matches!(&*slot, Some((p, g, _)) if (*p, *g) == key) {
            NAMED_WALKS.with(|w| w.set(w.get() + 1));
            let mut index = NamedIndex::new();
            document.traverse(|n| {
                let Some(tag) = n.tag_name() else { return };
                let is = |names: &[&str]| names.iter().any(|k| tag.eq_ignore_ascii_case(k));
                let id = n.get_attribute("id").filter(|v| !v.is_empty());
                if let Some(id) = id {
                    index.entry(id.to_string()).or_default().0.push(Rc::downgrade(n));
                }
                if let Some(nm) = n.get_attribute("name").filter(|v| !v.is_empty() && Some(*v) != id) {
                    if is(&["embed", "form", "img", "object"]) {
                        index.entry(nm.to_string()).or_default().0.push(Rc::downgrade(n));
                    } else if is(&["iframe", "frame"]) {
                        index.entry(nm.to_string()).or_default().1 = true;
                    }
                }
            });
            *slot = Some((key.0, key.1, index));
        }
        match slot.as_ref().and_then(|(_, _, index)| index.get(name)) {
            Some((nodes, frame)) => (nodes.iter().filter_map(std::rc::Weak::upgrade).collect(), *frame),
            None => (Vec::new(), false),
        }
    })
}

/// This thread's count of named-access document walks (a test's count).
#[cfg(test)]
pub(crate) fn named_walks() -> u64 {
    NAMED_WALKS.with(|w| w.get())
}
