//! Engine-agnostic HTML module host types and per-realm resolution, integrity, and failure rules.
//!
//! Identity is the URL, within a realm. Each realm has its own import map, element-integrity rules,
//! inserted `<script type=module src=...>` markers, fetch failures, and asked-URL dedup state.
use crate::import_map::ImportMap;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use url::Url;

/// What starts the specifier of the `import()` that stands for a module script element's `src`: a URL, which no
/// import map changes ([`crate::JsRuntime::register_module_script_function`]).
pub(crate) const ELEMENT_SRC: &str = "rk-module-src:";

/// A module the host must fetch.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WantedModule {
    pub url: String,
    /// The integrity metadata its body must match, if any.
    pub integrity: Option<String>,
    /// For a `blob:` URL: what was behind it for the realm when the module was asked for. It may be revoked right after.
    pub blob: Option<BlobBody>,
}

/// The bytes of a Blob and its type.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlobBody {
    pub bytes: Arc<[u8]>,
    pub mime: Arc<str>,
}

impl From<&str> for WantedModule {
    fn from(url: &str) -> Self {
        Self { url: url.to_string(), integrity: None, blob: None }
    }
}

impl From<&WantedModule> for WantedModule {
    fn from(wanted: &WantedModule) -> Self {
        wanted.clone()
    }
}

/// A URL with no integrity rule.
impl PartialEq<&str> for WantedModule {
    fn eq(&self, url: &&str) -> bool {
        self.integrity.is_none() && self.url == *url
    }
}

impl PartialEq<String> for WantedModule {
    fn eq(&self, url: &String) -> bool {
        *self == url.as_str()
    }
}

/// A dynamic `import()` that rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicImportFailure {
    pub specifier: String,
    /// Resolved URL. Empty when the specifier itself could not be resolved.
    pub url: String,
    pub reason: String,
}

/// A module the embedder started ([`crate::JsRuntime::begin_module`]): its URL, its realm, and the runtime, which
/// alone knows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModuleHandle(pub(crate) String, pub(crate) usize, pub(crate) u64);

/// Where a started module is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleState {
    /// Waiting for imports the host has not supplied yet.
    Loading,
    /// Loaded and linked, evaluation not finished (a top-level `await`).
    Evaluating,
    /// Evaluated.
    Done,
    /// The graph could not be loaded or linked: a missing or malformed
    /// dependency, a bare specifier, a link error. No module code ran.
    Failed(String),
    /// The graph loaded and ran, and evaluation threw.
    Threw(String),
}

/// A module's source as the host fetched it.
#[derive(Debug, Clone)]
pub struct FetchedModule {
    /// Where it was finally served from, after redirects: what its imports resolve against.
    pub final_url: String,
    pub source: String,
}

/// `realm`'s entry in a list kept per realm.
pub(crate) fn of_realm<'a, R: PartialEq, T>(list: &'a [(R, T)], realm: &R) -> Option<&'a T> {
    list.iter().find(|(r, _)| r == realm).map(|(_, value)| value)
}

/// Per-realm module host state that does not depend on any JS engine type.
pub(crate) struct RealmModuleRules<R> {
    /// The document's URL, the base for a root module's own imports when it has no path of its own.
    pub(crate) base: RefCell<Option<Url>>,
    /// URLs the graph asked for that the host has not been told about yet, each once while it waits there.
    pub(crate) requested: RefCell<Vec<WantedModule>>,
    /// The realms that have handed each URL to the host (a URL is asked for once per realm).
    pub(crate) asked: RefCell<HashMap<String, Vec<R>>>,
    /// Each realm's import maps, merged.
    pub(crate) import_maps: RefCell<Vec<(R, ImportMap)>>,
    /// The `integrity` attribute of the first element that named each URL, per realm (`None`: it had none).
    pub(crate) elements: RefCell<HashMap<String, Vec<(R, Option<String>)>>>,
    /// The `src` URLs of inserted module scripts ([`ELEMENT_SRC`]).
    pub(crate) sources: RefCell<HashMap<String, Vec<(R, ())>>>,
    /// Why a URL has no module in a realm. It stays so, as in Chrome 148: the URL is not fetched again.
    pub(crate) failed: RefCell<HashMap<String, Vec<(R, String)>>>,
}

impl<R> Default for RealmModuleRules<R> {
    fn default() -> Self {
        Self {
            base: RefCell::new(None),
            requested: RefCell::new(Vec::new()),
            asked: RefCell::new(HashMap::new()),
            import_maps: RefCell::new(Vec::new()),
            elements: RefCell::new(HashMap::new()),
            sources: RefCell::new(HashMap::new()),
            failed: RefCell::new(HashMap::new()),
        }
    }
}

impl<R: PartialEq + Clone> RealmModuleRules<R> {
    pub(crate) fn set_base(&self, url: &str) {
        *self.base.borrow_mut() = Url::parse(url).ok();
    }

    pub(crate) fn add_import_map(&self, realm: R, text: &str) -> Result<Vec<String>, String> {
        let base = self
            .base
            .borrow()
            .clone()
            .ok_or_else(|| "no document URL to resolve the import map against".to_string())?;
        let (map, warnings) = ImportMap::parse(text, &base)?;
        let mut maps = self.import_maps.borrow_mut();
        match maps.iter_mut().find(|(r, _)| *r == realm) {
            Some((_, earlier)) => earlier.merge(map),
            None => maps.push((realm, map)),
        }
        Ok(warnings)
    }

    /// Whether an inserted element of `realm`'s document has the `src` `url`.
    pub(crate) fn is_source(&self, realm: &R, url: &str) -> bool {
        self.sources.borrow().get(url).is_some_and(|list| of_realm(list, realm).is_some())
    }

    /// Record an inserted `<script type=module src=...>` URL for `realm`.
    pub(crate) fn record_source(&self, realm: &R, url: &str) {
        let mut sources = self.sources.borrow_mut();
        let list = sources.entry(url.to_string()).or_default();
        if of_realm(list, realm).is_none() {
            list.push((realm.clone(), ()));
        }
    }

    /// Resolve a module specifier (handling `ELEMENT_SRC` bypass and per-realm import map).
    pub(crate) fn resolve_specifier(&self, realm: &R, specifier: &str, referrer: Option<&str>) -> (String, Result<String, String>) {
        if let Some(url) = specifier.strip_prefix(ELEMENT_SRC).filter(|url| self.is_source(realm, url)) {
            return (url.to_string(), Ok(url.to_string()));
        }
        let document = self.base.borrow().clone();
        let referrer_url = referrer.and_then(|r| Url::parse(r).ok()).or(document);
        let Some(referrer_url) = referrer_url else {
            let res = Url::parse(specifier)
                .map(|u| u.to_string())
                .map_err(|_| format!("Failed to resolve module specifier '{specifier}': no base URL"));
            return (specifier.to_string(), res);
        };
        let maps = self.import_maps.borrow();
        let res = match of_realm(&maps, realm) {
            Some(map) => map.resolve(specifier, &referrer_url, &referrer_url),
            None => ImportMap::default().resolve(specifier, &referrer_url, &referrer_url),
        }
        .map(|u| u.to_string());
        (specifier.to_string(), res)
    }

    pub(crate) fn forget_realm(&self, realm: &R) {
        fn forget<R: PartialEq, T>(lists: &RefCell<HashMap<String, Vec<(R, T)>>>, realm: &R) {
            lists.borrow_mut().retain(|_, list| {
                list.retain(|(r, _)| r != realm);
                !list.is_empty()
            });
        }
        forget(&self.elements, realm);
        forget(&self.failed, realm);
        forget(&self.sources, realm);
        self.import_maps.borrow_mut().retain(|(r, _)| r != realm);
        self.asked.borrow_mut().retain(|_, list| {
            list.retain(|r| r != realm);
            !list.is_empty()
        });
    }
}
