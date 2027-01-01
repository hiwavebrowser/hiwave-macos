//! The page's `<script>`s and their fetches: those of the page's own text, started when it is parsed, and those that its
//! scripts write (`script_written.rs`).

use super::*;
use futures::future::{LocalBoxFuture, Shared};
use futures::{stream::StreamExt, FutureExt};

/// Why a script with an `src` that names nothing to fetch is not run. Its element hears `error`.
pub(crate) const EMPTY_SRC: &str = "empty src";
pub(crate) const UNPARSEABLE_SRC: &str = "unparseable src";
const MAX_CONCURRENT_SCRIPT_LOADS: usize = 8;

/// A script element as the parser meets it.
pub(crate) struct ScriptEntry {
    label: String,
    node: usize,
    body: Result<(ScriptTiming, Body), ScriptOutcome>,
    is_module: bool,
    kind: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
enum Body {
    Inline(String),
    External(External),
}

/// The `src`, a classic script's `crossorigin` credentials mode (SCRIPT-CROSSORIGIN-MODE), and the `integrity` attribute.
#[derive(Debug, Clone, PartialEq)]
struct External {
    url: Url,
    cors: Option<rustkit_net::CredentialsMode>,
    integrity: Option<String>,
}

impl ScriptEntry {
    /// `index`: how many scripts came before it, for its name. `None` for a data block.
    fn of(node: &Node, base: &Url, index: usize) -> Option<Self> {
        let timing = script_timing(node)?;
        let is_module = is_module_script(node);
        let kind = match timing {
            _ if is_module => "module",
            Ok(ScriptTiming::Defer) => "defer",
            Ok(ScriptTiming::Async) => "async",
            _ => "parser",
        };
        let src = node.get_attribute("src").map(module_prefetch::without_spaces);
        let label = match src {
            // Not the text itself: what does not parse cannot be reduced
            // to origin and path, and its query may carry a session.
            Some(s) => base.join(s).map(|u| u.to_string()).unwrap_or_else(|_| format!("unparseable#{index}")),
            None => format!("inline#{index}"),
        };
        let body = timing.and_then(|timing| match src {
            // Not the document's own URL: nothing is fetched (HTML, "prepare the script element").
            Some("") => Err(ScriptOutcome::Skipped(EMPTY_SRC)),
            Some(s) => base
                .join(s)
                .map(|url| {
                    let cors = script_cors::credentials(node.get_attribute("crossorigin"));
                    (timing, Body::External(External { url, cors, integrity: node.get_attribute("integrity").map(str::to_string) }))
                })
                .map_err(|_| ScriptOutcome::Skipped(UNPARSEABLE_SRC)),
            None => Ok((timing, Body::Inline(node.text_content()))),
        });
        Some(Self { label, node: node.id.raw(), body, is_module, kind })
    }

    fn external(&self) -> Option<&External> {
        match &self.body {
            Ok((_, Body::External(external))) => Some(external),
            _ => None,
        }
    }

    /// 0 for one that the parser waits for or that is not run, 1 `defer` and module, 2 `async`.
    fn pass(&self) -> u8 {
        match self.body {
            Ok((ScriptTiming::Classic, _)) => 0,
            Ok((ScriptTiming::Defer, _)) => 1,
            Ok((ScriptTiming::Async, _)) => 2,
            // A module that cannot be fetched keeps its place so
            // its `error` fires in order; a classic one is logged
            // in its place.
            Err(_) if self.is_module => 1,
            Err(_) => 0,
        }
    }
}

type SharedModuleFetch = Shared<LocalBoxFuture<'static, Result<(String, String), ScriptOutcome>>>;

/// What the fetch of a script needs of the page.
#[derive(Clone)]
struct ScriptFetcher {
    loader: Arc<ResourceLoader>,
    referrer: SubresourceReferrer,
    policy: Option<Arc<FetchPolicy>>,
    /// The document's address.
    base: Url,
    /// The same, for what each fetched script's errors may say.
    page_url: Option<Url>,
    inspector: Arc<Inspector>,
}

impl ScriptFetcher {
    async fn module(self, url: Url, integrity: Option<String>) -> Result<(String, String), ScriptOutcome> {
        let Some(policy) = self.policy else {
            return Err(ScriptOutcome::FetchFailed(FetchFailure::Transport("no network policy for this page".into())));
        };
        let guard = self
            .inspector
            .begin_request(&url, "GET", ResourceType::Module, Some("parser"))
            .map(|g| g.waits_on(&rustkit_net::policy::SlotWait::new()));
        let wait = guard.as_ref().and_then(|g| g.slot()).cloned();
        let fetch = policy.fetch_module_waited(&self.loader, &url, &self.base, wait.as_ref(), integrity.as_deref());
        let deadline = tokio::time::Instant::now() + SCRIPT_NETWORK_CAP;
        let guard = guard.map(|g| g.deadline(deadline));
        let fetched = tokio::time::timeout_at(deadline, fetch).await;
        inspector::answer_module(guard, &fetched);
        match fetched {
            Ok(Ok(module)) => Ok((module.final_url.to_string(), module.source)),
            Ok(Err(denial)) => Err(ScriptOutcome::FetchFailed(match denial {
                rustkit_net::policy::Denial::BadStatus(status) => FetchFailure::Status(status),
                rustkit_net::policy::Denial::Integrity(why) => FetchFailure::Integrity(why),
                denial => FetchFailure::Transport(format!("{denial}")),
            })),
            Err(_) => Err(ScriptOutcome::FetchFailed(FetchFailure::Transport("timed out".into()))),
        }
    }

    /// The text, and whether its errors are reported without detail.
    async fn classic(&self, External { url, cors, integrity }: External) -> (Result<String, ScriptOutcome>, bool) {
        let mut without_detail = true;
        let page_url = self.page_url.as_ref();
        let deadline = tokio::time::Instant::now() + SCRIPT_NETWORK_CAP;
        let guard = self
            .inspector
            .begin_request(&url, "GET", ResourceType::Script, Some("parser"))
            .map(|g| g.timeout_at(deadline, "timed out"));
        let request = self.referrer.get_for(url, RequestDestination::Script);
        let request = match cors {
            Some(credentials) => script_cors::cors_request(request, credentials),
            None => request,
        };
        let fetched = tokio::time::timeout_at(deadline, self.loader.fetch(request)).await;
        // `<script crossorigin>`: a response the CORS check refuses is a network error.
        let refused = match (&fetched, cors) {
            (Ok(Ok(response)), Some(credentials)) if response.ok() => script_cors::check(page_url, response, credentials).err(),
            _ => None,
        };
        let result = match fetched {
            Ok(Ok(response)) if response.ok() && refused.is_some() => {
                let why = refused.unwrap_or_default();
                if let Some(guard) = guard {
                    guard.received(&response).fail(FailureStage::Cors, "CORS refused");
                }
                Err(ScriptOutcome::FetchFailed(FetchFailure::Cors(why)))
            }
            Ok(Ok(response)) if response.ok() => {
                // A crossorigin script the CORS check allowed is reported in full.
                without_detail = cors.is_none() && script_error_detail::of_response(page_url, &response);
                let eligible = script_cors::integrity_eligible(page_url, &response, cors.is_some());
                let received = guard.map(|g| g.received(&response));
                match response.text_with_integrity(integrity.as_deref(), eligible).await {
                    Ok(text) => {
                        if let Some(received) = received {
                            received.read(text.len());
                        }
                        Ok(text)
                    }
                    Err(rustkit_net::NetError::Integrity(why)) => {
                        if let Some(received) = received {
                            received.fail(FailureStage::Policy, inspector::INTEGRITY_REFUSED);
                        }
                        Err(ScriptOutcome::FetchFailed(FetchFailure::Integrity(why)))
                    }
                    Err(e) => {
                        if let Some(received) = received {
                            received.fail(FailureStage::Decode, "body is not UTF-8");
                        }
                        Err(ScriptOutcome::FetchFailed(FetchFailure::Transport(format!("{e}"))))
                    }
                }
            }
            Ok(Ok(response)) => {
                if let Some(guard) = guard {
                    guard.received(&response).unread();
                }
                Err(ScriptOutcome::FetchFailed(FetchFailure::Status(response.status.as_u16())))
            }
            // CORS-HOP-STOP: a redirect the CORS check refused, before its target
            // was asked, fails the script as the final response's refusal does.
            Ok(Err(rustkit_net::NetError::HttpError(rustkit_http::HttpError::RedirectRefused(why)))) => {
                if let Some(guard) = guard {
                    guard.fail(FailureStage::Cors, "CORS refused");
                }
                Err(ScriptOutcome::FetchFailed(FetchFailure::Cors(why)))
            }
            Ok(Err(e)) => {
                inspector::fail_net(guard, &e);
                Err(ScriptOutcome::FetchFailed(FetchFailure::Transport(format!("{e}"))))
            }
            Err(_) => Err(ScriptOutcome::FetchFailed(FetchFailure::Transport("timed out".into()))),
        };
        (result, without_detail)
    }

    /// `module`: the fetch of a module script's URL, which other elements may share.
    async fn fetch(self, entry: ScriptEntry, module: Option<SharedModuleFetch>) -> FetchedScript {
        let external = entry.external().is_some();
        let requested = entry.external().map(|e| e.url.clone());
        let ScriptEntry { mut label, node, body, is_module, kind } = entry;
        let fetch_started = std::time::Instant::now();
        // An inline script's errors are the page's; a fetched
        // one's are until its response is known to be the
        // document's origin all the way.
        let mut without_detail = external;
        let result = match body {
            Err(outcome) => Err(outcome),
            Ok((timing, Body::Inline(text))) => Ok((timing, text)),
            // A module is fetched through the policy's one
            // module entry point (script destination, CORS,
            // JavaScript MIME, 2xx, shield, budgets); it runs
            // as the URL it ends up at.
            // One fetch per module URL (see `module_fetches`).
            Ok((timing, Body::External(_))) if is_module => match module {
                Some(shared) => shared.await.map(|(final_url, source)| {
                    // CORS let the page read it.
                    without_detail = false;
                    label = final_url;
                    (timing, source)
                }),
                None => Err(ScriptOutcome::Skipped("module fetch not started")),
            },
            Ok((timing, Body::External(external))) => {
                let (text, unnamed) = self.classic(external).await;
                without_detail = unnamed;
                text.map(|text| (timing, text))
            }
        };
        let fetched = ScriptFetched {
            kind,
            requested,
            fetch: external.then(|| fetch_started.elapsed()),
            arrived: external.then(std::time::Instant::now),
            without_detail,
        };
        (label, node, result, is_module, fetched)
    }
}

type Slots = Rc<std::cell::RefCell<Vec<Option<FetchedScript>>>>;

/// The page's `<script>`s as they arrive (LAT17). Each fetch fills its
/// document-order slot when it lands, so the run can start a script as soon
/// as it and the scripts before it are in, instead of after every fetch.
///
/// The driver owns the fetches. Whoever awaits on the load polls it: the
/// subresource phase ([`ScriptFeed::alongside`]), and the script run while
/// it waits for a slot or awaits anything else. Dropping the feed drops
/// every fetch still out.
pub(crate) struct ScriptFeed {
    /// Per script, in document order: its label before any fetch, its
    /// Inspector kind, and its pass (`ScriptEntry::pass`). Behind the page's are those that were written.
    pub(crate) entries: Vec<(String, &'static str, u8)>,
    /// The elements, and for one that was written the page's script it goes behind.
    nodes: Vec<(usize, Option<usize>)>,
    pub(crate) parser_sheets: Rc<rustkit_dom::ParserSheets>,
    slots: Slots,
    driver: Option<LocalBoxFuture<'static, ()>>,
    /// The fetches of the scripts that were written.
    written: futures::stream::FuturesUnordered<LocalBoxFuture<'static, ()>>,
    /// Written scripts that are fetched before the parser comes to them, and how each is asked for.
    ahead: Vec<(External, bool, usize)>,
    fetcher: ScriptFetcher,
    /// The page's `<base href>`, and the first script behind it.
    frozen_base: Option<(usize, Url)>,
    pub(crate) prefetch: module_prefetch::ModulePrefetch,
    pub(crate) rules: Rc<module_prefetch::ModuleRules>,
}

impl ScriptFeed {
    /// Poll the fetches once. `true` once they are all in.
    fn poll_driver(&mut self, cx: &mut std::task::Context<'_>) -> bool {
        if let Some(driver) = self.driver.as_mut() {
            if std::future::Future::poll(driver.as_mut(), cx).is_ready() {
                self.driver = None;
            }
        }
        while let std::task::Poll::Ready(Some(())) = self.written.poll_next_unpin(cx) {}
        self.driver.is_none() && self.written.is_empty()
    }

    /// Script `index`, if it has arrived. A script whose fetch was lost
    /// (the driver ended without it) is reported as skipped.
    pub(crate) fn take(&mut self, index: usize) -> Option<FetchedScript> {
        // The borrow ends with this statement: none is held across a poll.
        let arrived = self.slots.borrow_mut()[index].take();
        if let Some(mut arrived) = arrived {
            // One that was fetched ahead was not yet an element of the page.
            arrived.1 = self.nodes[index].0;
            return Some(arrived);
        }
        if self.driver.is_some() || !self.written.is_empty() {
            return None;
        }
        let (label, kind, _) = &self.entries[index];
        Some((
            label.clone(),
            0,
            Err(ScriptOutcome::Skipped("script fetch lost")),
            false,
            ScriptFetched { kind, requested: None, fetch: None, arrived: None, without_detail: false },
        ))
    }

    fn arrived(&self, index: usize) -> bool {
        self.slots.borrow()[index].is_some()
    }

    /// Wait until script `index` arrives (`true`) or `tick` ends (`false`),
    /// driving every fetch meanwhile.
    pub(crate) async fn wait_for(&mut self, index: usize, tick: impl std::future::Future<Output = ()>) -> bool {
        let mut tick = std::pin::pin!(tick);
        std::future::poll_fn(|cx| {
            let done = self.poll_driver(cx);
            if done || self.arrived(index) {
                return std::task::Poll::Ready(true);
            }
            if std::future::Future::poll(tick.as_mut(), cx).is_ready() {
                return std::task::Poll::Ready(false);
            }
            std::task::Poll::Pending
        })
        .await
    }

    /// Whether every script is in, at the latest when `tick` ends.
    pub(crate) async fn all_in(&mut self, tick: impl std::future::Future<Output = ()>) -> bool {
        let mut tick = std::pin::pin!(tick);
        std::future::poll_fn(|cx| {
            if self.poll_driver(cx) {
                return std::task::Poll::Ready(true);
            }
            std::future::Future::poll(tick.as_mut(), cx).map(|()| false)
        })
        .await
    }

    /// Await `fut`, driving the fetches alongside it, so the network does
    /// not stall while the load awaits something else.
    pub(crate) async fn alongside<F: std::future::Future>(&mut self, fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        std::future::poll_fn(|cx| {
            self.poll_driver(cx);
            std::future::Future::poll(fut.as_mut(), cx)
        })
        .await
    }

    /// Scripts `rest` do not run: each gets its one Inspector record, arrived or not.
    pub(crate) fn cancel(&self, rest: impl IntoIterator<Item = usize>, inspector: &Inspector) {
        for position in rest {
            let taken = self.slots.borrow_mut()[position].take();
            match taken {
                Some((label, _, _, _, facts)) => facts.cancelled(inspector, &label),
                None => {
                    let (label, kind, _) = &self.entries[position];
                    ScriptFetched { kind, requested: None, fetch: None, arrived: None, without_detail: true }.cancelled(inspector, label);
                }
            }
        }
    }

    /// The element of script `position`.
    pub(crate) fn node(&self, position: usize) -> usize {
        self.nodes[position].0
    }

    /// The position of `node`.
    pub(crate) fn position_of(&self, node: usize) -> Option<usize> {
        self.nodes.iter().rposition(|(n, _)| *n == node)
    }

    pub(crate) fn is_written(&self, position: usize) -> bool {
        self.nodes[position].1.is_some()
    }

    /// The script of the page's own text at `position`, or that the one there, being written, goes behind.
    pub(crate) fn page_position(&self, position: usize) -> usize {
        self.nodes[position].1.unwrap_or(position)
    }

    /// The base URL for what is written by the page's script `after`; `written` is a `<base href>` that was written.
    pub(crate) fn base_behind(&self, after: usize, written: Option<&str>) -> Url {
        let address = &self.fetcher.base;
        match &self.frozen_base {
            Some((first, base)) if *first <= after => base.clone(),
            _ => written.and_then(|href| address.join(href.trim()).ok()).unwrap_or_else(|| address.clone()),
        }
    }

    /// A script that was written behind the page's script `after`: its position, or `None` for a data block. Its fetch starts
    /// now, if it is not under way.
    pub(crate) fn add(&mut self, node: &Node, base: &Url, after: usize, referrer: SubresourceReferrer) -> Option<usize> {
        let entry = ScriptEntry::of(node, base, self.entries.len() + 1)?;
        let known = entry.external().and_then(|e| self.ahead.iter().position(|(a, module, _)| a == e && *module == entry.is_module));
        if let Some(known) = known {
            let (_, _, position) = self.ahead.remove(known);
            self.entries[position].2 = entry.pass();
            self.nodes[position] = (entry.node, Some(after));
            return Some(position);
        }
        self.fetcher.referrer = referrer;
        Some(self.start(entry, after))
    }

    fn start(&mut self, entry: ScriptEntry, after: usize) -> usize {
        let position = self.entries.len();
        self.entries.push((entry.label.clone(), entry.kind, entry.pass()));
        self.nodes.push((entry.node, Some(after)));
        self.slots.borrow_mut().push(None);
        let module = entry.external().filter(|_| entry.is_module).map(|external| {
            let integrity = external.integrity.clone().or_else(|| self.rules.integrity(external.url.as_str()));
            self.fetcher.clone().module(external.url.clone(), integrity).boxed_local().shared()
        });
        let (fetch, slots) = (self.fetcher.clone().fetch(entry, module), self.slots.clone());
        self.written.push(async move { slots.borrow_mut()[position] = Some(fetch.await) }.boxed_local());
        position
    }

    /// Fetch the scripts in `text`, which the parser comes to later: as many at a time as of the page's own.
    pub(crate) fn look_ahead(&mut self, text: &str, base: &Url, after: usize, referrer: SubresourceReferrer) {
        let Ok(document) = Document::parse_html_scripted(text, true) else { return };
        let mut base = base.clone();
        let mut based = self.frozen_base.as_ref().is_some_and(|(first, _)| *first <= after);
        let mut under_way: Vec<(External, bool)> = self.ahead.iter().map(|(e, module, _)| (e.clone(), *module)).collect();
        let mut found = Vec::new();
        document.traverse(|node| {
            if let (false, Some("base"), Some(href)) = (based, node.tag_name(), node.get_attribute("href")) {
                base = base.join(href.trim()).unwrap_or_else(|_| base.clone());
                based = true;
            }
            if node.tag_name() != Some("script") || node.get_attribute("src").is_none() {
                return;
            }
            let Some(entry) = ScriptEntry::of(node, &base, 0) else { return };
            let Some(external) = entry.external() else { return };
            match under_way.iter().position(|(e, module)| e == external && *module == entry.is_module) {
                Some(at) => drop(under_way.swap_remove(at)),
                None => found.push(entry),
            }
        });
        self.fetcher.referrer = referrer;
        for entry in found {
            if self.ahead.len() >= MAX_CONCURRENT_SCRIPT_LOADS {
                break;
            }
            let Some(external) = entry.external().cloned() else { continue };
            let is_module = entry.is_module;
            let position = self.start(entry, after);
            // Not an element of the page yet.
            self.nodes[position].0 = usize::MAX;
            self.ahead.push((external, is_module, position));
        }
    }
}

impl Engine {
    /// Collect the document's `<script>`s in document order and start
    /// fetching the external ones. The returned feed borrows nothing from
    /// the engine, so `load_url` drives it alongside `load_subresources`:
    /// script bytes arrive while stylesheets, images and fonts do, instead
    /// of after them. Each script lands in its own slot as it arrives, and
    /// the run takes it from there (LAT17). A fetch that is still waiting
    /// when the network cap runs out fails; that cap is not the script
    /// budget.
    pub(crate) fn fetch_page_scripts(&self, id: EngineViewId, base: &Url, policy: Option<Arc<FetchPolicy>>) -> Option<ScriptFeed> {
        let document = self.views.get(&id).and_then(|v| v.document.clone())?;
        let mut entries: Vec<ScriptEntry> = Vec::new();
        // Inline import maps, for resolving the module graph prefetch.
        let mut import_maps: Vec<String> = Vec::new();
        // The module URLs elements name, in document order.
        let mut named_modules: Vec<(String, Option<String>)> = Vec::new();
        // The base URL in force where the parser meets each script: the first `<base
        // href>` before it in tree order, else the document's address (Chrome 148: a
        // `<script src>` before the `<base>` is fetched from the address, one after it
        // from the base; NAV-FORMS-2). This is `document_base_url` frozen at the script.
        let mut frozen_base: Option<(usize, Url)> = None;
        let mut parser_sheets = rustkit_dom::ParserSheets::default();
        document.traverse(|node| {
            record_parser_sheet(&mut parser_sheets, node, entries.len());
            if frozen_base.is_none() && node.tag_name().is_some_and(|t| t.eq_ignore_ascii_case("base")) {
                if let Some(href) = node.get_attribute("href") {
                    frozen_base = Some((entries.len(), base.join(href.trim()).unwrap_or_else(|_| base.clone())));
                }
            }
            let script_base = frozen_base.as_ref().map_or(base, |(_, base)| base);
            named_modules.extend(module_prefetch::named_module(node, script_base));
            if node.tag_name().map(|t| t.eq_ignore_ascii_case("script")) != Some(true) {
                return;
            }
            if rustkit_dom::script_kind::is_import_map(node) {
                import_maps.push(node.text_content());
            }
            entries.extend(ScriptEntry::of(node, script_base, entries.len() + 1));
        });
        // A document with no scripts still has a lifecycle: `load` fires and
        // the timers run (a `<meta http-equiv=refresh>`'s among them).

        // Each fetch has its own network cap, from when it starts. The
        // script budget is not spent here: a slow script still runs once
        // its body arrives.

        let inspector = self.views.get(&id).map(|v| v.inspector.clone())?;
        let fetcher = ScriptFetcher {
            loader: self.loader.clone(),
            referrer: self.subresource_referrer(id),
            policy: policy.clone(),
            base: base.clone(),
            page_url: self.views.get(&id).and_then(|v| v.url.clone()),
            inspector: inspector.clone(),
        };
        // The module map keys the fetch, not just the evaluation: tags that
        // name one module URL share one request and its answer, as in
        // Chromium. A store page names one component module from each of
        // its instances (S12: 220 tags, 31 URLs); fetching each tag's copy
        // queued the duplicates behind the window below and held the first
        // script back by seconds.
        let mut module_fetches: HashMap<Url, SharedModuleFetch> = HashMap::new();
        // S15: each module script's static import graph is fetched as soon
        // as the script's source is in hand, concurrently with the page's
        // other script fetches (see `module_prefetch`). The walk stops when
        // the scripts are all in; it never holds them. Boa takes the
        // answers (or awaits the one still out) when it asks for those
        // imports at run time.
        let rules = Rc::new(module_prefetch::ModuleRules::new(
            module_prefetch::merged_import_map(&import_maps, base),
            named_modules,
        ));
        let prefetch = module_prefetch::ModulePrefetch::default();
        let (discovered, discoveries) = futures::channel::mpsc::unbounded::<module_prefetch::DiscoveredModule>();
        let walker = match &policy {
            Some(policy) if entries.iter().any(|entry| entry.is_module && entry.body.is_ok()) => Some(module_prefetch::walk(
                discoveries,
                prefetch.clone(),
                policy.clone(),
                self.loader.clone(),
                base.clone(),
                rules.clone(),
                tokio::time::Instant::now() + SCRIPT_NETWORK_CAP,
                inspector,
            )),
            _ => None,
        };
        // What the run needs before anything arrives: the label (for a
        // cancel record), the kind, and the pass the script runs in.
        let meta: Vec<_> = entries.iter().map(|entry| (entry.label.clone(), entry.kind, entry.pass())).collect();
        let nodes = entries.iter().map(|entry| (entry.node, None)).collect();
        let slots: Slots = Rc::new(std::cell::RefCell::new((0..meta.len()).map(|_| None).collect()));
        let (page, module_rules) = (fetcher.clone(), rules.clone());
        // Every external script concurrently, keeping document order.
        let scripts = futures::stream::iter(entries.into_iter().enumerate().map(move |(position, entry)| {
            let module = entry.external().filter(|_| entry.is_module).map(|external| {
                let start = || page.clone().module(external.url.clone(), module_rules.integrity(external.url.as_str())).boxed_local().shared();
                module_fetches.entry(external.url.clone()).or_insert_with(start).clone()
            });
            let (discovered, page) = (discovered.clone(), page.clone());
            async move {
                let document = page.base.clone();
                let fetched = page.fetch(entry, module).await;
                // A module's source is in: its imports start now. An
                // external module's imports resolve against the URL it
                // was served from (its label), an inline one's against
                // the document.
                if let (label, _, Ok((_, text)), true, facts) = &fetched {
                    let base = match &facts.requested {
                        Some(_) => Url::parse(label).ok(),
                        None => Some(document),
                    };
                    if let Some(base) = base {
                        let requested = facts.requested.clone();
                        let _ = discovered.unbounded_send(module_prefetch::DiscoveredModule { requested, base, source: text.clone() });
                    }
                }
                (position, fetched)
            }
        }))
        // Started in document order, at most this many at once. A
        // fetch that lands frees its place at once: a slow early script
        // does not hold back the later fetches.
        .buffer_unordered(MAX_CONCURRENT_SCRIPT_LOADS);
        let filled = slots.clone();
        let driver = async move {
            // The stream (and with it every sender) is gone once drained,
            // which is what lets the walker finish.
            let fill = async move {
                let mut scripts = std::pin::pin!(scripts);
                while let Some((position, fetched)) = scripts.next().await {
                    filled.borrow_mut()[position] = Some(fetched);
                }
            };
            let walk = async move {
                if let Some(walker) = walker {
                    walker.await;
                }
            };
            futures::join!(fill, walk);
        }
        .boxed_local();
        Some(ScriptFeed {
            entries: meta,
            nodes,
            parser_sheets: Rc::new(parser_sheets),
            slots,
            driver: Some(driver),
            written: Default::default(),
            ahead: Vec::new(),
            fetcher,
            frozen_base,
            prefetch,
            rules,
        })
    }
}
