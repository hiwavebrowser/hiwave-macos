//! What the page's scripts write into it while it is parsed (`document.write`): the parser's side is `rustkit_dom::writing`,
//! the scripts that run inside a write are the bindings' (`dom/written.rs`), and here are those the engine runs: the ones the
//! parser waits for, and those that run later. See `docs/design/DOCUMENT_WRITE.md`.

use super::*;
use script_fetch::ScriptFeed;
use std::collections::VecDeque;

/// The page's scripts that are still to run, and the parser script that runs.
pub(crate) struct ScriptRun {
    /// Positions in the feed: those the parser waits for, then `defer` and modules, then `async`.
    pub(crate) rest: VecDeque<usize>,
    /// The page's own script the parser is behind.
    behind: Option<usize>,
    level: Option<usize>,
}

impl ScriptRun {
    pub(crate) fn new(feed: &ScriptFeed) -> Self {
        let mut rest: Vec<usize> = (0..feed.entries.len()).collect();
        rest.sort_by_key(|&position| feed.entries[position].2);
        Self { rest: rest.into(), behind: None, level: None }
    }

    /// The parser stops for script `position`, which may write until `leave`.
    pub(crate) fn enter(&mut self, bindings: Option<&DomBindings>, feed: &ScriptFeed, position: usize) {
        let Some(bindings) = bindings.filter(|_| feed.entries[position].2 == 0) else { return };
        self.behind = Some(feed.page_position(position));
        self.level = bindings.enter_parser_script(feed.node(position));
    }

    pub(crate) fn leave(&mut self, bindings: Option<&DomBindings>) {
        if let (Some(level), Some(bindings)) = (self.level.take(), bindings) {
            bindings.leave_parser_script(Some(level));
        }
    }

    /// The last one has run.
    pub(crate) fn end(&mut self, bindings: Option<&DomBindings>) {
        self.leave(bindings);
        if let Some(bindings) = bindings {
            bindings.end_parser();
        }
    }

    /// The position of `node`, if it is still to run: one that was written, or one of the page's own.
    fn has(&self, feed: &ScriptFeed, node: usize) -> Option<usize> {
        feed.position_of(node).filter(|position| feed.is_written(*position) || self.rest.contains(position))
    }

    /// One that runs later goes behind those of its kind that come before it in the document.
    fn insert(&mut self, feed: &ScriptFeed, position: usize) {
        let order = |at: usize| (feed.entries[at].2, feed.page_position(at));
        let at = self.rest.iter().position(|other| order(*other) > order(position)).unwrap_or(self.rest.len());
        self.rest.insert(at, position);
    }
}

/// What the binding layer's error says, without its own words.
pub(crate) fn message_of(e: rustkit_bindings::BindingError) -> String {
    let message = e.to_string();
    message.strip_prefix("JS error: Execution error: ").map(str::to_string).unwrap_or(message)
}

type Guarded<'a> = &'a dyn Fn(&DomBindings, String, usize, &dyn Fn(&str) -> Result<(), String>) -> ScriptRecord;

/// Reads what the last script wrote up to the next script, in `run` as every script: written scripts run in it. `None` and
/// its record when that was stopped or panicked; else whether there is more.
pub(crate) fn read(bindings: &DomBindings, poisoned: bool, run: Guarded<'_>) -> (Option<bool>, Option<ScriptRecord>) {
    if poisoned || script_js_exhausted() {
        return (None, None);
    }
    let more = Cell::new(false);
    let record = run(bindings, "document.write".into(), 0, &|_| {
        more.set(bindings.read_written().map_err(message_of)?);
        Ok(())
    });
    match record.outcome {
        ScriptOutcome::Ran => (Some(more.get()), None),
        _ => (None, Some(record)),
    }
}

impl Engine {
    /// The script that runs next, with the parser behind the last one: what that one wrote is read first. `read` lets the
    /// bindings read on to the next script inside it, under the guard and the budget of every script: `None` when that
    /// was stopped.
    pub(crate) async fn next_page_script(
        &mut self,
        id: EngineViewId,
        run: &mut ScriptRun,
        feed: &mut ScriptFeed,
        slot: &Option<DomBindings>,
        watch: Option<&NavWatch>,
        read: &mut dyn FnMut(&DomBindings) -> Option<bool>,
    ) -> Option<usize> {
        run.leave(slot.as_ref());
        let Some(bindings) = slot.as_ref() else { return run.rest.pop_front() };
        self.say_if_over(id, bindings);
        while let Some(after) = run.behind.filter(|_| bindings.parser_is_behind()) {
            if nav_cancel::cancelled(watch) {
                break;
            }
            self.take_written_scripts(id, run, feed, bindings, after);
            if let Some(position) = bindings.blocking_script().and_then(|node| run.has(feed, node)) {
                run.rest.retain(|other| *other != position);
                if bindings.take_written_sheet() {
                    self.load_written_sheets(id, feed, bindings, watch).await;
                }
                return Some(position);
            }
            let passed = bindings.pass_blocking_script();
            let more = read(bindings);
            self.say_if_over(id, bindings);
            // Stopped in the middle: the rest of the page is there, and goes on without what was not read. Each turn here
            // reads something or is the last: the parser that waits for nothing and reads nothing has come to its end.
            if more.is_none() || more == Some(false) && !passed && bindings.blocking_script().is_none() {
                bindings.end_parser();
            }
        }
        if bindings.take_written_sheet() {
            self.load_written_sheets(id, feed, bindings, watch).await;
        }
        loop {
            let next = run.rest.pop_front()?;
            if !bindings.is_script_passed(feed.node(next)) {
                return Some(next);
            }
            if let Some(view) = self.views.get(&id) {
                feed.cancel([next], &view.inspector);
            }
        }
    }

    /// A document that wrote as much as it may: the page's console says so, as for a script that is too large.
    fn say_if_over(&self, id: EngineViewId, bindings: &DomBindings) {
        let (Some(note), Some(view)) = (bindings.take_written_over(), self.views.get(&id)) else { return };
        warn!("{note}");
        inspector_glue::console_error(bindings, &view.inspector, &note);
    }

    /// Start what was written and is run here, and look for more to fetch in the text that waits.
    fn take_written_scripts(&mut self, id: EngineViewId, run: &mut ScriptRun, feed: &mut ScriptFeed, bindings: &DomBindings, after: usize) {
        let scripts = bindings.take_written_scripts();
        let Some(last) = scripts.last() else { return };
        let referrer = self.subresource_referrer(id);
        for script in &scripts {
            let element = &script.element;
            if rustkit_dom::script_kind::is_import_map(element) {
                if let Err(message) = bindings.add_import_map(&element.text_content()) {
                    warn!(message, "A written import map is not usable");
                }
                continue;
            }
            let base = feed.base_behind(after, script.base.as_deref());
            let position = feed.add(element, &base, after, referrer.clone());
            if let Some(position) = position.filter(|_| !script.blocks) {
                run.insert(feed, position);
            }
        }
        if bindings.blocking_script().is_some() {
            let waiting = bindings.waiting_text();
            if contains_script(&waiting) {
                let base = feed.base_behind(after, last.base.as_deref());
                feed.look_ahead(&waiting, &base, after, referrer);
            }
        }
    }

    /// A stylesheet that was written holds back the scripts behind it.
    async fn load_written_sheets(&mut self, id: EngineViewId, feed: &mut ScriptFeed, bindings: &DomBindings, watch: Option<&NavWatch>) {
        let known = self.views.get(&id).map_or(0, |view| view.live_sheets.len());
        self.sync_stylesheet_links(id);
        let started = match self.views.get_mut(&id) {
            Some(view) if view.live_sheets.len() > known => view.live_sheets.split_off(known),
            Some(_) => Vec::new(),
            None => return,
        };
        let Some(sheets) = feed.alongside(nav_cancel::unless_cancelled(watch, futures::future::join_all(started))).await else { return };
        let Some(view) = self.views.get_mut(&id) else { return };
        view.fetched_sheets.extend(sheets);
        view.rebuild_link_sheets();
        self.load_local_web_fonts(id);
        if let Err(e) = self.relayout_for(id, RelayoutCause::StylesheetLoaded) {
            warn!(?id, error = %e, "relayout after a written stylesheet failed");
        }
        self.publish_script_layout(id, bindings);
    }
}

fn contains_script(text: &str) -> bool {
    text.as_bytes().windows(7).any(|w| w.eq_ignore_ascii_case(b"<script"))
}
