use super::*;

/// Everything a memoized cascade depends on besides the DOM and the sheets.
/// Neither of those can change between the two builds a memo spans: it is
/// armed only inside `load_subresources`, after the sheets are assigned and
/// before any script runs, and it is gone when that returns.
///
/// Retained styles (TREE-REUSE) keep a memo across script writes, so any
/// input a cascade reads that a script write does not record must be here,
/// or must reach the build only through a relayout script did not ask for
/// (which starts the styles over). Not here today, because none can change:
/// - `:target`: the matcher answers it false (`pseudo_class_is_static_false`).
///   When it is implemented, the target element (a hash change records no DOM
///   write) belongs in this key.
/// - `prefers-color-scheme`: the media evaluator answers `light` always
///   (`rustkit-css` `media.rs`); a live scheme belongs in this key.
/// - The device pixel ratio but for page zoom (`scale`): nothing else changes it.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct StyleMemoKey {
    pub(crate) view: Option<EngineViewId>,
    pub(crate) document: *const Document,
    pub(crate) external_sheets: usize,
    pub(crate) viewport: Option<(f32, f32)>,
    /// Page zoom (`rustkit_css::device_scale`): `resolution` queries read it.
    pub(crate) scale: u32,
    pub(crate) focus: Option<rustkit_dom::NodeId>,
    /// CH2.E22: the page's focused element and whether it matches
    /// `:focus-visible`: the focus pseudo-classes style it and the
    /// elements above it.
    pub(crate) page_focus: Option<(usize, bool)>,
    /// The hovered and the pressed element: `:hover` and `:active` style
    /// them and the elements above them.
    pub(crate) hover: Option<usize>,
    pub(crate) active: Option<usize>,
    /// Which web faces the view's font partition has loaded (`FontLoader::set_version`): `ch` lengths
    /// resolve against the element's font, so a face arriving between two
    /// builds can change a cascade.
    pub(crate) fonts: (usize, u64),
    /// CQ1: the laid-out container sizes the build answers `@container`
    /// queries with (`containers_fingerprint`).
    pub(crate) containers: u64,
}

/// A fingerprint of a view's measured container sizes: a build that answers
/// its `@container` queries with other sizes is another cascade. So is one that may not answer them
/// with the same size any more, or may now: a container that a `cq*` unit asked is measured either way.
pub(crate) fn containers_fingerprint(
    sizes: &container_query::MeasuredContainers,
    facts: &container_query::BuildFacts,
) -> u64 {
    if sizes.is_empty() {
        return 0;
    }
    use std::hash::{Hash, Hasher};
    let mut entries: Vec<_> = sizes.iter().map(|(n, (i, b))| (*n, i.to_bits(), b.to_bits(), facts.trusted.contains(n))).collect();
    entries.sort_unstable();
    let mut h = rustkit_layout::hashers::fingerprint_hasher();
    entries.hash(&mut h);
    h.finish()
}

/// What the build in progress does with the memo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MemoUse {
    Record,
    Replay,
    Verify,
}

/// Which of an element's two generated boxes a memoized pseudo style is for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Pseudo {
    Before,
    After,
}

/// Per-element cascade results from one build, for the next build of the
/// same page to replay. `key` is None until a build has recorded into it.
pub(crate) struct StyleMemo {
    pub(crate) verify: bool,
    pub(crate) key: Option<StyleMemoKey>,
    /// Boxed: a `ComputedStyle` is ~1.5 KB, and unboxed tables of them cost
    /// the recording build more in fresh pages and rehash copies than the
    /// replay saves (wikipedia: ~11k entries).
    pub(crate) styles: rustkit_layout::hashers::FxHashMap<rustkit_dom::NodeId, LayoutStyle>,
    /// `::before`/`::after` cascades; None records that no rule matched.
    pub(crate) pseudos: rustkit_layout::hashers::FxHashMap<(rustkit_dom::NodeId, Pseudo), Option<Box<ComputedStyle>>>,
    pub(crate) in_build: Option<MemoUse>,
    pub(crate) hits: usize,
    /// Replay lookups the recording did not cover. Each one cascades in
    /// full, without a rule index (a replaying build does not build one).
    pub(crate) misses: usize,
    pub(crate) mismatches: usize,
    pub(crate) tree_reuse: TreeReuse,
    /// The recording build's finished, not yet laid out box tree.
    pub(crate) tree: Option<LayoutBox>,
    /// `width=`/`height=` of every `<img>` box in `tree`, by the box's
    /// identity: what a reuse needs to resolve its natural size again.
    pub(crate) tree_images: rustkit_layout::hashers::FxHashMap<usize, (Option<f32>, Option<f32>)>,
    /// An `<img>` box the recording could not name. No tree is kept.
    pub(crate) tree_unusable: bool,
    /// Boxes a verifying build found different from the kept tree.
    pub(crate) tree_mismatches: usize,
    /// TREE-REUSE (a): kept across script writes (`RetainedStylesScope`). Its entries are then
    /// replayed only for elements outside `stale` whose parents' styles did not change.
    pub(crate) retained: bool,
    /// Elements script writes reached since their entry was cascaded.
    pub(crate) stale: rustkit_layout::hashers::FxHashSet<rustkit_dom::NodeId>,
    /// Elements this build cascaded to a style other than their entry's (or with no entry): their
    /// children cascade too.
    pub(crate) changed: rustkit_layout::hashers::FxHashSet<rustkit_dom::NodeId>,
    /// Elements this build cascaded (a verifying one: had to): their `::before`/`::after` cascade too.
    pub(crate) recomputed: rustkit_layout::hashers::FxHashSet<rustkit_dom::NodeId>,
    /// Elements this build gave values that no cascade gave them: those an animation lays a value over, with the
    /// properties their children can take of it (`Captured::laid_over`), and what inherited such a value, with all.
    /// Nothing is kept of a style that took one: an animation ends in a frame that no build sees, and an entry would
    /// outlive it.
    pub(crate) unsteady: rustkit_layout::hashers::FxHashMap<rustkit_dom::NodeId, u64>,
    /// The script-set control state (checkedness, values) the entries were cascaded with.
    pub(crate) controls: u64,
    /// Relayouts in a row the styles were not kept across (`RETAINED_IDLE`).
    pub(crate) untrusted_run: u32,
}

/// After this many relayouts in a row that script writes alone did not ask for (an animation, a
/// resize, a load), a view lets its retained styles go and its builds stop recording them, until
/// script writes come again: the memo holds a computed style per element (#1246 R1 item 5), and
/// recording one costs every such build a copy of each.
pub(crate) const RETAINED_IDLE: u32 = 8;

/// The script-set control state a cascade reads (`:checked`, `:placeholder-shown`): retained
/// styles cascaded under other control state are not replayed (TREE-REUSE a).
pub(crate) fn retained_controls_fingerprint(lay: &layout_ctx::ViewLayout) -> u64 {
    let checked_ref = lay.checked_states.borrow();
    let edit_ref = lay.edit_states.borrow();
    if checked_ref.is_empty() && edit_ref.is_empty() {
        return 0;
    }
    use std::hash::{Hash, Hasher};
    let mut h = rustkit_layout::hashers::fingerprint_hasher();
    let mut checked: Vec<(usize, bool)> = checked_ref.iter().map(|(k, v)| (*k, *v)).collect();
    checked.sort_unstable();
    checked.hash(&mut h);
    let mut values: Vec<(usize, String)> = edit_ref.iter().map(|(k, v)| (*k, v.value())).collect();
    values.sort_unstable();
    values.hash(&mut h);
    h.finish()
}

impl StyleMemo {
    /// Whether `style`, of a child or a pseudo-element of `parent`, took a value that an animation laid over `parent`'s.
    fn takes_unsteady(&self, parent: rustkit_dom::NodeId, style: &ComputedStyle) -> bool {
        self.unsteady.get(&parent).is_some_and(|laid| *laid == u64::MAX || style.explicit_inherits & laid != 0)
    }

    /// An empty memo a view keeps across script writes (TREE-REUSE a). It keeps no box tree.
    pub(crate) fn retained(verify: bool) -> Self {
        StyleMemo {
            verify,
            key: None,
            styles: Default::default(),
            pseudos: Default::default(),
            in_build: None,
            hits: 0,
            misses: 0,
            mismatches: 0,
            tree_reuse: TreeReuse::Off,
            tree: None,
            tree_images: Default::default(),
            tree_unusable: false,
            tree_mismatches: 0,
            retained: true,
            stale: Default::default(),
            changed: Default::default(),
            recomputed: Default::default(),
            unsteady: Default::default(),
            controls: 0,
            untrusted_run: 0,
        }
    }

    /// A recording starts: nothing kept for an earlier one describes it.
    pub(crate) fn forget_tree(&mut self) {
        self.tree = None;
        self.tree_images.clear();
        self.tree_unusable = false;
        self.tree_mismatches = 0;
    }


    pub(crate) fn memoized(&self) -> usize {
        self.styles.len() + self.pseudos.len()
    }
}

thread_local! {
    /// Set by `StyleMemoScope` for the span of `load_subresources`.
    pub(crate) static STYLE_MEMO: std::cell::RefCell<Option<StyleMemo>> =
        const { std::cell::RefCell::new(None) };
}

/// Sets a view's build flag (`ViewLayout::retain_script_unlaid_now`, `keep_forced_tree_now`) for
/// one build, and clears it when dropped, also if the build unwinds: a flag left set would make a
/// later build keep a tree it should not.
pub(crate) struct FlagGuard<'a>(&'a Cell<bool>);

impl<'a> FlagGuard<'a> {
    pub(crate) fn set(flag: &'a Cell<bool>) -> Self {
        flag.set(true);
        Self(flag)
    }
}

impl Drop for FlagGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Holds the armed memo aside for one build that must neither replay nor
/// record (a forced layout from script), and puts it back on drop, also
/// when the build unwinds.
pub(crate) struct StyleMemoAside(pub(crate) Option<StyleMemo>);

impl StyleMemoAside {
    pub(crate) fn take() -> Self {
        Self(STYLE_MEMO.with(|m| m.borrow_mut().take()))
    }
}

impl Drop for StyleMemoAside {
    fn drop(&mut self) {
        let memo = self.0.take();
        // try_: a panic inside a memo borrow must not become a double panic.
        STYLE_MEMO.with(|m| {
            if let Ok(mut slot) = m.try_borrow_mut() {
                *slot = memo;
            }
        });
    }
}

/// Arms the memo for the builds inside one `load_subresources`: the first
/// build records, a later one with an equal key replays. Dropping it (also on
/// an early `?` return) discards the memo, so no build outside that span —
/// in particular none after page script has run — can read it.
///
/// The memo is thread-local and the span crosses `load_images(..).await`.
/// That is sound on the engine's `current_thread` runtime. Were the task ever
/// to resume on another thread, its builds would find no memo there and
/// cascade in full: a lost speedup, never a wrong replay.
///
/// Arming inside an armed span joins it: the inner scope keeps the outer
/// recording and leaves discarding it to the outer scope.
pub(crate) struct StyleMemoScope {
    pub(crate) owner: bool,
}

impl StyleMemoScope {
    pub(crate) fn arm() -> Option<Self> {
        Self::arm_with_tree(RestyleMode::Reuse, TreeReuse::Reuse)
    }

    #[cfg(test)]
    pub(crate) fn arm_with(mode: RestyleMode) -> Option<Self> {
        Self::arm_with_tree(mode, TreeReuse::Off)
    }

    pub(crate) fn arm_with_tree(mode: RestyleMode, tree_reuse: TreeReuse) -> Option<Self> {
        if mode == RestyleMode::Off {
            return None;
        }
        if STYLE_MEMO.with(|m| m.borrow().is_some()) {
            return Some(StyleMemoScope { owner: false });
        }
        STYLE_MEMO.with(|m| {
            *m.borrow_mut() = Some(StyleMemo {
                verify: mode == RestyleMode::Verify,
                key: None,
                styles: Default::default(),
                pseudos: Default::default(),
                in_build: None,
                hits: 0,
                misses: 0,
                mismatches: 0,
                tree_reuse,
                tree: None,
                tree_images: Default::default(),
                tree_unusable: false,
                tree_mismatches: 0,
                retained: false,
                stale: Default::default(),
                changed: Default::default(),
                recomputed: Default::default(),
                unsteady: Default::default(),
                controls: 0,
                untrusted_run: 0,
            })
        });
        Some(StyleMemoScope { owner: true })
    }
}

impl Drop for StyleMemoScope {
    fn drop(&mut self) {
        if self.owner {
            STYLE_MEMO.with(|m| *m.borrow_mut() = None);
        }
    }
}

/// One build's use of the memo, decided from its key at build start.
/// Dropping it ends the build: a recording becomes replayable.
pub(crate) struct StyleMemoBuild {
    pub(crate) use_: MemoUse,
}

impl StyleMemoBuild {
    /// True when this build takes its styles from the recording, so it has
    /// no use for a rule index.
    pub(crate) fn replays(&self) -> bool {
        self.use_ == MemoUse::Replay
    }
}

impl StyleMemoBuild {
    pub(crate) fn begin(key: StyleMemoKey) -> Option<Self> {
        STYLE_MEMO.with(|m| {
            let mut slot = m.borrow_mut();
            let memo = slot.as_mut()?;
            let use_ = match &memo.key {
                None => {
                    memo.key = Some(key);
                    memo.forget_tree();
                    MemoUse::Record
                }
                Some(recorded) if *recorded == key => match memo.verify {
                    true => MemoUse::Verify,
                    false => MemoUse::Replay,
                },
                // Something style-relevant moved (a resize, a focus change, a
                // web font): the recording describes a different build. Start
                // over from this one, for a later build with its key.
                Some(_) => {
                    memo.key = Some(key);
                    memo.styles.clear();
                    memo.pseudos.clear();
                    memo.stale.clear();
                    memo.forget_tree();
                    MemoUse::Record
                }
            };
            memo.changed.clear();
            memo.recomputed.clear();
            memo.unsteady.clear();
            memo.in_build = Some(use_);
            memo.hits = 0;
            memo.misses = 0;
            memo.mismatches = 0;
            Some(StyleMemoBuild { use_ })
        })
    }
}

impl Drop for StyleMemoBuild {
    fn drop(&mut self) {
        STYLE_MEMO.with(|m| {
            if let Some(memo) = m.borrow_mut().as_mut() {
                if let Some(use_) = memo.in_build.take() {
                    if use_ != MemoUse::Record {
                        info!(
                            ?use_,
                            hits = memo.hits,
                            misses = memo.misses,
                            mismatches = memo.mismatches,
                            memoized = memo.memoized(),
                            "Incremental restyle"
                        );
                    }
                }
            }
        });
    }
}

/// ROOT-REM: `<html>`'s font-size moved since this view's last build. Retained entries were
/// cascaded under the old `rem` (a `line-height: 1.5rem` is resolved in the cascade), so this
/// build cascades every element afresh and records again.
pub(crate) fn forget_styles_for_root_font() {
    STYLE_MEMO.with(|m| {
        if let Some(memo) = m.borrow_mut().as_mut() {
            if matches!(memo.in_build, Some(MemoUse::Replay | MemoUse::Verify)) {
                memo.in_build = Some(MemoUse::Record);
            }
            memo.styles.clear();
            memo.pseudos.clear();
            memo.stale.clear();
            memo.forget_tree();
        }
    });
}

/// ROOT-REM: absolutize the root element's own `font-size` against the initial value (16px):
/// `em`, `%` and `rem` on `<html>` all refer to it (css-values-4 §6.1.1), viewport units and
/// math functions to the viewport when the build knows it. Returns the px.
pub(crate) fn absolutize_root_font_size(style: &mut ComputedStyle, viewport: Option<(f32, f32)>) -> f32 {
    use rustkit_css::Length;
    const INITIAL: f32 = 16.0;
    let px = match &style.font_size {
        Length::Px(px) => Some(*px),
        Length::Em(v) | Length::Rem(v) => Some(v * INITIAL),
        Length::Percent(p) => Some(p / 100.0 * INITIAL),
        Length::Zero => Some(0.0),
        other @ (Length::Vw(_)
        | Length::Vh(_)
        | Length::Vmin(_)
        | Length::Vmax(_)
        | Length::Min(_)
        | Length::Max(_)
        | Length::Clamp(_) | Length::Round(_)
        | Length::Calc(_)) => viewport.map(|(vw, vh)| {
            other.to_px_with_viewport(INITIAL, INITIAL, INITIAL, vw, vh).max(0.0)
        }),
        other => {
            // Keywords, `smaller`/`larger` and the rest are px or em by now; a form not listed
            // above would keep its length as written and publish 16px.
            debug_assert!(false, "root font-size not absolutized: {other:?}");
            None
        }
    };
    match px {
        Some(px) => {
            style.font_size = Length::Px(px);
            px
        }
        None => INITIAL,
    }
}

/// The cascade for `node`, through the memo when the build in progress has
/// one. `compute` is the full cascade; it runs outside the memo's borrow.
/// Share the memo entry with its layout box until a style write separates them.
#[cfg(test)]
pub(crate) fn memoized_style(
    node: rustkit_dom::NodeId,
    compute: impl FnOnce() -> ComputedStyle,
) -> LayoutStyle {
    memoized_element_style(node, None, || LayoutStyle::from(compute()))
}

/// [`memoized_style`] for an element under `dom_parent`. A retained memo (TREE-REUSE a) replays
/// the element's entry only when no script write reached it and neither its DOM parent nor the
/// element whose children are being built (`RetainParent`) cascaded to a new style this build.
/// Otherwise it cascades, keeps the result, and marks the element changed if the style moved. What took a value from
/// an animation is not kept (`StyleMemo::unsteady`).
pub(crate) fn memoized_element_style(
    node: rustkit_dom::NodeId,
    dom_parent: Option<rustkit_dom::NodeId>,
    compute: impl FnOnce() -> LayoutStyle,
) -> LayoutStyle {
    let style = memoized_element_style_kept(node, dom_parent, compute);
    STYLE_MEMO.with(|m| {
        if let Some(memo) = m.borrow_mut().as_mut().filter(|memo| !memo.unsteady.is_empty()) {
            let built_under = RETAIN_PARENTS.with(|s| s.borrow().last().copied());
            if dom_parent.into_iter().chain(built_under).any(|parent| memo.takes_unsteady(parent, &style)) {
                memo.styles.remove(&node);
                memo.unsteady.insert(node, u64::MAX);
            }
        }
    });
    style
}

fn memoized_element_style_kept(
    node: rustkit_dom::NodeId,
    dom_parent: Option<rustkit_dom::NodeId>,
    compute: impl FnOnce() -> LayoutStyle,
) -> LayoutStyle {
    // In a retained build: Some(true) replays, Some(false) cascades and keeps.
    let retained = STYLE_MEMO.with(|m| {
        let slot = m.borrow();
        let memo = slot.as_ref()?;
        if !memo.retained || !matches!(memo.in_build, Some(MemoUse::Replay | MemoUse::Verify)) {
            return None;
        }
        let parent_changed = |p: Option<rustkit_dom::NodeId>| p.is_some_and(|p| memo.changed.contains(&p));
        let built_under = RETAIN_PARENTS.with(|s| s.borrow().last().copied());
        // Built outside every element's scope (body, under the root): any change may be its parent's.
        let unknown_parent = built_under.is_none() && !memo.changed.is_empty();
        // A replay would serve the element: no write reached it, it has an entry, and no element its
        // style inherits from cascaded to a new style this build.
        let serves = !(memo.stale.contains(&node)
            || parent_changed(dom_parent)
            || parent_changed(built_under)
            || unknown_parent
            || !memo.styles.contains_key(&node));
        Some((serves && !memo.verify, serves))
    });
    match retained {
        None => memoized_style_through_memo(node, compute),
        Some((true, _)) => {
            let hit = STYLE_MEMO.with(|m| {
                let mut slot = m.borrow_mut();
                let memo = slot.as_mut()?;
                memo.hits += 1;
                memo.styles.get(&node).cloned()
            });
            hit.unwrap_or_else(compute)
        }
        Some((false, serves)) => {
            let fresh = compute();
            STYLE_MEMO.with(|m| {
                if let Some(memo) = m.borrow_mut().as_mut() {
                    memo.stale.remove(&node);
                    let differs = memo.styles.get(&node).is_none_or(|old| **old != *fresh);
                    if differs {
                        memo.changed.insert(node);
                    }
                    memo.misses += 1;
                    // A verifying build counts the elements a replay would have served, and wrongly:
                    // not the ones a write reached or whose parent changed, which cascade anyway.
                    if memo.verify && differs && serves {
                        memo.mismatches += 1;
                        #[cfg(test)]
                        RETAINED_MISMATCHES.with(|c| c.set(c.get() + 1));
                        warn!(?node, "Retained styles: a replay would differ from a fresh cascade");
                    }
                    if !serves {
                        memo.recomputed.insert(node);
                    }
                    memo.styles.insert(node, fresh.clone());
                }
            });
            fresh
        }
    }
}

/// In a retained build, `node` animates or may: its children and its pseudos cascade.
///
/// Cost: "may" includes declaring a transition, so `transition: all` (or any
/// transition) on a page wrapper makes its whole subtree cascade on every
/// script relayout, as without retained styles; the retained build saves
/// nothing under it. Telling a transition on a non-inherited property (or one
/// that is not running) apart would recover that; it is left conservative.
///
/// `laid_over`: the properties it has from an animation now and its children can take (`StyleMemo::unsteady`).
pub(crate) fn note_retained_animating(node: rustkit_dom::NodeId, laid_over: u64) {
    STYLE_MEMO.with(|m| {
        if let Some(memo) = m.borrow_mut().as_mut() {
            if memo.retained && memo.in_build.is_some() && laid_over != 0 {
                // Beside what it inherited from another's animation.
                *memo.unsteady.entry(node).or_insert(0) |= laid_over;
            }
            if memo.retained && matches!(memo.in_build, Some(MemoUse::Replay | MemoUse::Verify)) {
                memo.changed.insert(node);
                memo.recomputed.insert(node);
            }
        }
    });
}

thread_local! {
    /// The elements whose children the build is building, innermost last (`RetainParent`).
    pub(crate) static RETAIN_PARENTS: std::cell::RefCell<Vec<rustkit_dom::NodeId>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Names `node` as the element whose children are built inside this scope: a child a retained
/// memo replays must not be under an element whose style changed (TREE-REUSE a).
pub(crate) struct RetainParent(#[allow(dead_code)] TlsVecGuard<rustkit_dom::NodeId>);

impl RetainParent {
    pub(crate) fn enter(node: rustkit_dom::NodeId) -> Self {
        Self(TlsVecGuard::push(&RETAIN_PARENTS, node))
    }
}

pub(crate) fn memoized_style_through_memo(
    node: rustkit_dom::NodeId,
    compute: impl FnOnce() -> LayoutStyle,
) -> LayoutStyle {
    through_memo(
        |m| &mut m.styles,
        node,
        |s| s.clone(),
        |b| b.clone(),
        |b, s| same_computed_style(b, s),
        compute,
    )
}

impl layout_ctx::LayoutCtx {
    /// Checks whether `style` needs animation/transition updates without triggering `Arc::make_mut`
    /// on shared `LayoutStyle`s when no animations/transitions apply.
    pub(crate) fn animate_style_layout(
        &self,
        element: &Node,
        style: &mut LayoutStyle,
        stylesheets: &[rustkit_css::Stylesheet],
    ) -> bool {
        let node = element.id.raw();
        let lay = self.building.borrow().as_ref().and_then(|view| view.lay.clone());
        let Some(lay) = lay else { return false };
        let s: &ComputedStyle = style;
        let has_script = {
            let animated = lay.animated.borrow();
            !animated.script.is_empty() && animated.script.contains_key(&node)
        };
        let named = s
            .animations
            .iter()
            .any(|item| !item.name.trim().is_empty() && !item.name.trim().eq_ignore_ascii_case("none"));
        let may_animate = named
            || !s.transitions.is_empty()
            || has_script
            || lay.animations.borrow().has_records(node);
        if !may_animate {
            lay.animations.borrow_mut().on_plain_style(node);
            return false;
        }
        self.animate_style(element, node, style, stylesheets)
    }

    /// Runs `resolve_computed_values` on `style` only when at least one field will actually change,
    /// keeping shared `LayoutStyle` `Arc`s uncloned on `StyleMemo` and `StyleShare` hits.
    pub(crate) fn resolve_computed_values_layout(
        &self,
        style: &mut LayoutStyle,
        parent_style: Option<&ComputedStyle>,
    ) {
        let s: &ComputedStyle = style;
        let font_needs_resolve = matches!(
            s.font_size,
            rustkit_css::Length::Em(_)
                | rustkit_css::Length::Percent(_)
                | rustkit_css::Length::Rem(_)
                | rustkit_css::Length::Zero
                | rustkit_css::Length::Vw(_)
                | rustkit_css::Length::Vh(_)
                | rustkit_css::Length::Vmin(_)
                | rustkit_css::Length::Vmax(_)
                | rustkit_css::Length::Min(_)
                | rustkit_css::Length::Max(_)
                | rustkit_css::Length::Clamp(_)
                | rustkit_css::Length::Round(_)
                | rustkit_css::Length::Calc(_)
        );
        let fixed_default_changes = !s.font_size_absolute && {
            let mono = s.is_generic_monospace();
            if s.font_size_keyword > 0 {
                s.font_size
                    != rustkit_css::Length::Px(ComputedStyle::font_size_for_keyword(s.font_size_keyword, mono))
            } else {
                matches!(s.font_size, rustkit_css::Length::Px(_))
                    && mono != parent_style.is_some_and(ComputedStyle::is_generic_monospace)
            }
        };
        let line_height_changes = parent_style.is_some_and(|parent| {
            matches!(s.line_height, rustkit_css::LineHeight::Normal)
                && !s.line_height_declared
                && !matches!(parent.line_height, rustkit_css::LineHeight::Normal)
        });
        let text_lengths_change = matches!(s.font_size, rustkit_css::Length::Px(_))
            && (matches!(s.line_height, rustkit_css::LineHeight::Relative { .. })
                || matches!(s.letter_spacing, rustkit_css::Length::Em(_))
                || matches!(s.word_spacing, rustkit_css::Length::Em(_)));
        if font_needs_resolve || fixed_default_changes || line_height_changes || text_lengths_change {
            self.resolve_computed_values(style, parent_style);
        }
    }
}

#[inline]
pub(crate) fn hidden_box_style() -> LayoutStyle {
    static HIDDEN: std::sync::LazyLock<LayoutStyle> =
        std::sync::LazyLock::new(|| LayoutStyle::from(ComputedStyle::new()));
    HIDDEN.clone()
}

#[inline]
pub(crate) fn display_none_box_style() -> LayoutStyle {
    static DISPLAY_NONE: std::sync::LazyLock<LayoutStyle> = std::sync::LazyLock::new(|| {
        let mut none = ComputedStyle::new();
        none.display = rustkit_css::Display::None;
        LayoutStyle::from(none)
    });
    DISPLAY_NONE.clone()
}

/// Applies CSS Display 3 §2.7 / CSS 2.1 §9.7 blockification and out-of-flow float clearing
/// without triggering `Arc::make_mut` on a shared `LayoutStyle` when no field changes.
#[inline]
pub(crate) fn blockify_box_style(
    style: &mut LayoutStyle,
    parent_style: Option<&ComputedStyle>,
    tag_lower: &str,
) -> (bool, bool, bool) {
    let out_of_flow = matches!(style.position, rustkit_css::Position::Absolute | rustkit_css::Position::Fixed);
    if out_of_flow && style.float != rustkit_css::Float::None {
        style.float = rustkit_css::Float::None;
    }
    let is_item = parent_style.is_some_and(ComputedStyle::blockifies_children);
    let floated = style.float != rustkit_css::Float::None;
    if tag_lower == "html" && style.display == rustkit_css::Display::Contents {
        style.display = rustkit_css::Display::Block;
    }
    if out_of_flow {
        let was_inline = style.display.is_inline_level();
        if style.abspos_was_inline_level != was_inline {
            style.abspos_was_inline_level = was_inline;
        }
    }
    if is_item || out_of_flow || floated || tag_lower == "html" {
        let blockified = style.display.blockified();
        if style.display != blockified {
            style.display = blockified;
        }
    }
    (out_of_flow, floated, is_item)
}

/// The `::before`/`::after` cascade for `node`, through the memo like
/// `memoized_style`. Not kept where it took a value from an animation (`StyleMemo::unsteady`).
pub(crate) fn memoized_pseudo_style(
    node: rustkit_dom::NodeId,
    pseudo: Pseudo,
    compute: impl FnOnce() -> Option<ComputedStyle>,
) -> Option<ComputedStyle> {
    // A style is large: where nothing animates it is handed on as it is returned, not moved once more.
    if !STYLE_MEMO.with(|m| m.borrow().as_ref().is_some_and(|memo| memo.unsteady.contains_key(&node))) {
        return memoized_pseudo_style_kept(node, pseudo, compute);
    }
    let style = memoized_pseudo_style_kept(node, pseudo, compute);
    STYLE_MEMO.with(|m| {
        if let Some(memo) = m.borrow_mut().as_mut() {
            if style.as_ref().is_some_and(|style| memo.takes_unsteady(node, style)) {
                memo.pseudos.remove(&(node, pseudo));
            }
        }
    });
    style
}

fn memoized_pseudo_style_kept(
    node: rustkit_dom::NodeId,
    pseudo: Pseudo,
    compute: impl FnOnce() -> Option<ComputedStyle>,
) -> Option<ComputedStyle> {
    // A retained memo (TREE-REUSE a): an element that cascaded this build cascades its pseudos.
    let retained = STYLE_MEMO.with(|m| {
        let slot = m.borrow();
        let memo = slot.as_ref()?;
        if memo.in_build == Some(MemoUse::Record) {
            return Some(true);
        }
        if !memo.retained || !matches!(memo.in_build, Some(MemoUse::Replay | MemoUse::Verify)) {
            return None;
        }
        Some(memo.recomputed.contains(&node) || memo.verify || !memo.pseudos.contains_key(&(node, pseudo)))
    });
    if let Some(must) = retained {
        if !must {
            let hit = STYLE_MEMO.with(|m| {
                m.borrow().as_ref().and_then(|memo| memo.pseudos.get(&(node, pseudo)).map(|s| s.as_deref().cloned()))
            });
            if let Some(hit) = hit {
                return hit;
            }
        }
        return cascade_pseudo_style(node, pseudo, compute);
    }
    through_memo(
        |m| &mut m.pseudos,
        (node, pseudo),
        |s| s.as_ref().map(|s| Box::new(s.clone())),
        |b| b.as_deref().cloned(),
        |b, s| match (b, s) {
            (None, None) => true,
            (Some(b), Some(s)) => same_computed_style(b, s),
            _ => false,
        },
        compute,
    )
}

/// Cascades and records it. Nearly every element has no such pseudo-element: no style is moved for one.
fn cascade_pseudo_style(
    node: rustkit_dom::NodeId,
    pseudo: Pseudo,
    compute: impl FnOnce() -> Option<ComputedStyle>,
) -> Option<ComputedStyle> {
    let fresh = compute();
    let record = |fresh: Option<&ComputedStyle>| STYLE_MEMO.with(|m| {
        if let Some(memo) = m.borrow_mut().as_mut() {
            let before = memo.pseudos.insert((node, pseudo), fresh.map(|s| Box::new(s.clone())));
            // As for the elements: what a replay would have served, and wrongly.
            let differs = |before: Option<Box<ComputedStyle>>| match (&before, fresh) {
                (Some(before), Some(fresh)) => !same_computed_style(before, fresh),
                (before, fresh) => before.is_some() != fresh.is_some(),
            };
            let replayable = memo.in_build != Some(MemoUse::Record);
            if memo.verify && replayable && !memo.recomputed.contains(&node) && before.is_some_and(differs) {
                memo.mismatches += 1;
                #[cfg(test)]
                RETAINED_MISMATCHES.with(|c| c.set(c.get() + 1));
                warn!(?node, ?pseudo, "Retained styles: a pseudo-element's replay would differ from a fresh cascade");
            }
        }
    });
    record(fresh.as_ref());
    // The place for a style is large, filled or not: to return `fresh` copies it.
    fresh.as_ref()?;
    fresh
}

/// Record, replay or verify one memo entry, per the build in progress.
/// Values are stored as `S` (`store`) and handed back as `T` (`load`).
pub(crate) fn through_memo<K: std::hash::Hash + Eq + std::fmt::Debug, T, S>(
    table: fn(&mut StyleMemo) -> &mut rustkit_layout::hashers::FxHashMap<K, S>,
    key: K,
    store: fn(&T) -> S,
    load: fn(&S) -> T,
    same: fn(&S, &T) -> bool,
    compute: impl FnOnce() -> T,
) -> T {
    let use_ = STYLE_MEMO.with(|m| m.borrow().as_ref().and_then(|memo| memo.in_build));
    match use_ {
        None => compute(),
        Some(MemoUse::Record) => {
            let value = compute();
            STYLE_MEMO.with(|m| {
                if let Some(memo) = m.borrow_mut().as_mut() {
                    table(memo).insert(key, store(&value));
                }
            });
            value
        }
        Some(MemoUse::Replay) => {
            let hit = STYLE_MEMO.with(|m| {
                let mut slot = m.borrow_mut();
                let memo = slot.as_mut()?;
                let value = table(memo).get(&key).map(load);
                match value.is_some() {
                    true => memo.hits += 1,
                    false => memo.misses += 1,
                }
                value
            });
            hit.unwrap_or_else(compute)
        }
        Some(MemoUse::Verify) => {
            let fresh = compute();
            STYLE_MEMO.with(|m| {
                if let Some(memo) = m.borrow_mut().as_mut() {
                    let differs = table(memo).get(&key).map(|recorded| !same(recorded, &fresh));
                    if let Some(differs) = differs {
                        memo.hits += 1;
                        if differs {
                            memo.mismatches += 1;
                            warn!(?key, "Incremental restyle: memoized style differs from a fresh cascade");
                        }
                    }
                }
            });
            fresh
        }
    }
}

/// Field-for-field equality through `Debug`, with the custom-property map
/// compared as a map: its `Debug` order depends on each map's hasher seed.
pub(crate) fn same_computed_style(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    if a.custom_properties != b.custom_properties {
        return false;
    }
    let strip = |s: &ComputedStyle| {
        let mut s = s.clone();
        s.custom_properties = Default::default();
        format!("{s:?}")
    };
    strip(a) == strip(b)
}
