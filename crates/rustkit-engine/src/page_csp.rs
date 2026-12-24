//! A document's Content Security Policy in the engine: read from the response and the `<meta>`s in its head,
//! and put on every request the document makes. What a policy allows is `rustkit_net::csp`'s to say.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use rustkit_dom::{Document, Node, NodeId};
use rustkit_net::csp::{Csp, CspContext, ElementFetch};
use rustkit_net::RequestDestination;
use url::Url;

/// A document's policies, and which of its markup came before which of them.
#[derive(Debug, Clone, Default)]
pub(crate) struct PageCsp {
    policies: Option<Arc<Csp>>,
    /// The elements in the markup before the last `<meta>` policy, and how many policies hold for each: a
    /// policy holds from its `<meta>` on.
    before_a_meta: Arc<HashMap<NodeId, usize>>,
}

impl PageCsp {
    /// The policies of `document`, answered from `url` with `headers`. Metas a script adds later join them.
    pub(crate) fn of_response(url: &Url, headers: &http::HeaderMap, document: &Document) -> Self {
        Self::over(Csp::from_headers(url, headers), document)
    }

    /// The policies of a `document` that has no response (`about:blank`, `srcdoc`): its creator's, then its metas.
    /// `url`: the creator's, for a creator without policies.
    pub(crate) fn inherited(creator: &PageCsp, url: &Url, document: &Document) -> Self {
        let csp = creator.policies.as_ref().map(|csp| csp.inherited());
        Self::over(csp.unwrap_or_else(|| Csp::from_headers(url, &Default::default())), document)
    }

    fn over(csp: Csp, document: &Document) -> Self {
        let csp = Arc::new(csp);
        let mut before = HashMap::new();
        let mut early = Vec::new();
        document.traverse(|node| {
            if let Some(content) = rustkit_dom::meta_csp(node) {
                early.append(&mut before.drain().collect());
                csp.add_meta(content);
            } else if matches!(node.tag_name(), Some(tag) if ["script", "link", "style"].iter().any(|t| tag.eq_ignore_ascii_case(t))) {
                before.insert(node.id, csp.len());
            }
        });
        let sink = csp.clone();
        document.on_meta_csp(move |content| sink.add_meta(content));
        PageCsp { policies: Some(csp), before_a_meta: Arc::new(early.into_iter().collect()) }
    }

    /// The policies, for a request whose element has no say in it. `None` when there are none.
    pub(crate) fn policies(&self) -> Option<&Arc<Csp>> {
        self.policies.as_ref()
    }

    /// What `node` says about its own request. `parsed`: it came with the markup.
    pub(crate) fn element(&self, node: &Node, parsed: bool) -> ElementFetch {
        let attribute = |name: &str| node.get_attribute(name).unwrap_or_default().to_string();
        ElementFetch {
            nonce: attribute("nonce"),
            integrity: attribute("integrity"),
            parser_inserted: parsed,
            in_force: self.before_a_meta.get(&node.id).copied().filter(|_| parsed),
        }
    }

    pub(crate) fn context(&self, element: ElementFetch) -> Option<CspContext> {
        let csp = self.policies.clone().filter(|csp| !csp.is_empty())?;
        Some(CspContext { element, ..CspContext::new(csp) })
    }
}

/// Have `bindings` ask `csp` about what they load without a request, and tell it of their module scripts.
pub(crate) fn install(csp: &Arc<Csp>, bindings: &rustkit_bindings::DomBindings) -> Result<(), rustkit_bindings::BindingError> {
    let (csp, modules) = (csp.clone(), csp.clone());
    bindings.set_csp_hooks(
        std::rc::Rc::new(move |directive, url| allows(&csp, directive, url)),
        std::rc::Rc::new(move |url, nonce| modules.note_script(url, &ElementFetch { nonce: nonce.into(), ..Default::default() })),
    )
}

/// The bindings' question: may the page load `url` (a `blob:` or `data:` one no request is made for)?
fn allows(csp: &Csp, directive: &str, url: &str) -> bool {
    use rustkit_net::csp::FetchDirective;
    let directive = match directive {
        "connect-src" => FetchDirective::Connect,
        "worker-src" => FetchDirective::Worker,
        _ => return false,
    };
    Url::parse(url).is_ok_and(|url| csp.check(directive, &url, false, &ElementFetch::default()).is_ok())
}

/// Which images a view's document may show. The image cache is every page's, so what is in it is asked about too.
#[derive(Debug, Default)]
pub(crate) struct ImagePolicy {
    csp: Option<Arc<Csp>>,
    /// The document its images are upgraded for: a policy is asked about the URL that would go out.
    document: Option<Url>,
    /// The answers so far, under this many policies.
    known: RefCell<(usize, HashMap<String, bool>)>,
}

impl ImagePolicy {
    pub(crate) fn new(csp: Option<Arc<Csp>>, document: Option<Url>) -> Self {
        ImagePolicy { csp, document, known: RefCell::default() }
    }

    /// `hops`: where the image came from, when it is in the cache.
    pub(crate) fn refuses(&self, url: &str, hops: impl FnOnce(&Url) -> Vec<Url>) -> bool {
        let Some(csp) = self.csp.as_ref().filter(|csp| !csp.is_empty()) else { return false };
        let mut known = self.known.borrow_mut();
        if known.0 != csp.len() {
            *known = (csp.len(), HashMap::new());
        }
        if let Some(refused) = known.1.get(url) {
            return *refused;
        }
        let context = CspContext::new(csp.clone());
        let Ok(parsed) = Url::parse(url) else { return false };
        let allowed = |url: &Url, redirected| context.check(RequestDestination::Image, url, redirected).is_ok();
        let asked = match self.document.as_ref().map(|page| rustkit_net::mixed_content(page, &parsed, RequestDestination::Image, false)) {
            Some(rustkit_net::MixedContent::Upgraded(url)) => url,
            _ => parsed.clone(),
        };
        let refused = !allowed(&asked, false)
            || hops(&parsed).iter().any(|hop| *hop != parsed && *hop != asked && !allowed(hop, true));
        // Only an answer that cannot change is kept: the hops are known once the image is in.
        if refused || parsed.scheme() == "data" {
            known.1.insert(if url.len() > 256 { return refused } else { url.to_string() }, refused);
        }
        refused
    }
}
