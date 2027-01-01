//! The Rust side of the script-network bridge (`web_net_bridge.js`).
//!
//! Bindings hold a queue and a table of callbacks and nothing else: no
//! sockets, no URL policy. The engine enables the bridge, drains the queue,
//! runs every request under its `FetchPolicy` (rustkit-net) and delivers the
//! outcome. A bindings instance that never called [`DomBindings::enable_net_bridge`]
//! has no `__rk.net`, so no network surface can exist on it.

use super::*;

/// A request a page script queued, as plain data (the policy types live in
/// rustkit-net, which bindings do not depend on). `body_b64` is the request
/// body, base64 encoded, so binary bodies survive the JSON hop.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct NetRequest {
    pub id: u64,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body_b64: Option<String>,
    /// `cors`, `no-cors` or `same-origin`.
    pub mode: String,
    /// `omit`, `same-origin` or `include`.
    pub credentials: String,
    /// `follow`, `manual` or `error`.
    pub redirect: String,
    /// `fetch` or `xhr`.
    pub destination: String,
    /// The timers' virtual clock, in whole ms, when the page made it: where in the load's timer
    /// horizon a timer's request started (LOAD-WAITS-ON-TIMER-BEACONS). 0 outside the timers.
    #[serde(default)]
    pub at_ms: u64,
    /// `navigator.sendBeacon`'s request: fire-and-forget (Beacon §3.2). The load never waits
    /// for it, and it is not cancelled when the document goes away.
    #[serde(default)]
    pub beacon: bool,
    /// fetch()'s `referrer`: `about:client` (the page), `""` (none) or a URL of the page's own
    /// origin, as the Request constructor resolved it. `None` (XHR) is the page.
    #[serde(default)]
    pub referrer: Option<String>,
    /// fetch()'s `referrerPolicy`; `""` (the default, and XHR) takes the page's.
    #[serde(default)]
    pub referrer_policy: String,
    /// The document's `<meta name=referrer>` policy when the request was made (the last valid
    /// one), `""` when none: a meta that script inserted applies at once, as in Chrome.
    #[serde(default)]
    pub document_referrer_policy: String,
    /// fetch()'s `integrity`: what the response must match, `""` for nothing.
    #[serde(default)]
    pub integrity: String,
}

/// The outcome of one request, as the engine hands it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetDelivery {
    Response {
        url: String,
        status: u16,
        status_text: String,
        headers: Vec<(String, String)>,
        /// Raw decoded response bytes, delivered directly into the JS runtime's byte stash
        /// without base64 encode/decode overhead.
        body: Vec<u8>,
        /// `basic`, `cors`, `opaque` or `opaqueredirect`.
        kind: String,
        redirected: bool,
    },
    /// A denial or network failure. Script only ever sees "it failed".
    Error(String),
}

/// Minimal standard RFC 4648 base64 encoder used only for synchronous XHR JSON replies.
fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// `__rustkit_integrity_allows(metadata, base64 body)`, for web_fetch.js, which takes it off the global: a `blob:`
/// URL is answered in script, so the engine does not check it. Every realm that runs web_fetch.js needs it.
pub(crate) fn register_integrity(runtime: &mut JsRuntime) -> Result<(), JsError> {
    runtime.register_host_function(
        "__rustkit_integrity_allows",
        2,
        Box::new(|args| {
            let (Some(JsValue::String(metadata)), Some(JsValue::String(body))) = (args.first(), args.get(1)) else {
                return JsValue::Boolean(false);
            };
            JsValue::Boolean(rustkit_common::integrity::check_base64(metadata, body).is_ok())
        }),
    )
}

impl DomBindings {
    /// Install the bridge. Only the engine calls this, and only when it will
    /// drain the queue under a policy.
    pub fn enable_net_bridge(&self) -> Result<(), BindingError> {
        self.enable_net_bridge_with(true)
    }

    /// [`Self::enable_net_bridge`], with or without `WebSocket`.
    pub fn enable_net_bridge_with(&self, web_socket: bool) -> Result<(), BindingError> {
        self.runtime
            .borrow_mut()
            .install_with_host(include_str!("web_net_bridge.js"))?;
        // The surfaces built on the bridge exist only where the bridge does.
        self.runtime
            .borrow_mut()
            .install_with_host(include_str!("web_xhr.js"))?;
        register_integrity(&mut self.runtime.borrow_mut())?;
        self.runtime
            .borrow_mut()
            .install_with_host(include_str!("web_fetch.js"))?;
        if web_socket {
            self.install_web_socket()?;
        }
        Ok(())
    }

    /// Whether [`Self::enable_net_bridge`] ran.
    pub fn net_bridge_enabled(&self) -> bool {
        matches!(
            self.runtime
                .borrow_mut()
                .evaluate_host_turn("return typeof __rk.net === 'object'", &[]),
            Ok(JsValue::Boolean(true))
        )
    }

    /// Take every request queued since the last call, in the order the page
    /// made them. Empty when the bridge is not enabled.
    pub fn take_net_requests(&self) -> Vec<NetRequest> {
        let taken = self.runtime.borrow_mut().evaluate_host_bookkeeping(
            "return __rk.net ? __rk.net.take() : '[]'");
        let requests: Vec<NetRequest> = match taken {
            Ok(JsValue::String(json)) => serde_json::from_str(&json).unwrap_or_default(),
            _ => Vec::new(),
        };
        for r in &requests {
            rustkit_flight::fr_event!(RequestStart, r.id, 0u64, flight_destination(&r.destination));
        }
        requests
    }

    /// Hand a request's outcome to the callback that waits for it. `false`
    /// when nothing waits (the page aborted it, or the bridge is off).
    pub fn deliver_net_response(&self, id: u64, outcome: NetDelivery) -> Result<bool, BindingError> {
        match &outcome {
            NetDelivery::Response { status, .. } => rustkit_flight::fr_event!(RequestResponse, id, *status),
            NetDelivery::Error(_) => rustkit_flight::fr_event!(RequestEnd, id, 0u64, "error"),
        }
        let payload = match outcome {
            NetDelivery::Response {
                url,
                status,
                status_text,
                headers,
                body,
                kind,
                redirected,
            } => {
                // Move raw bytes directly into the host's byte stash so `fetch()`, XHR, and MSE
                // video segments bypass base64 encoding, whitespace filtering, and decoding.
                self.runtime.borrow_mut().stash_bytes(id, body);
                serde_json::json!({
                    "id": id,
                    "ok": true,
                    "url": url,
                    "status": status,
                    "status_text": status_text,
                    "headers": headers,
                    "kind": kind,
                    "redirected": redirected,
                })
            }
            NetDelivery::Error(reason) => serde_json::json!({
                "id": id,
                "ok": false,
                "error": reason,
            }),
        };
        // The JSON document is an argument, not source (IDLE-GROWTH: one script for every
        // response, compiled once).
        let delivered = self
            .runtime
            .borrow_mut()
            .evaluate_host_turn("return __rk.net ? __rk.net.deliver(__a[0]) : false", &[&payload.to_string()]);
        // Nobody was waiting (aborted, navigated away): the body goes too.
        self.runtime.borrow_mut().drop_stashed_bytes(id);
        Ok(matches!(delivered?, JsValue::Boolean(true)))
    }

    /// SYNC-XHR: answer synchronous requests (`__rk.net.requestSync`) with `handler`, for this
    /// document; a frame without one has its page's. The handler runs while page script is running
    /// and blocks it until it returns: it gets the request (its `id` is 0) and returns the
    /// outcome; it must not use these bindings. The body travels inline as base64 (the byte
    /// stash would need the runtime script is using). `None` removes it; a sync request then
    /// fails as a network error.
    pub fn set_sync_net_handler(&self, handler: Option<std::rc::Rc<dyn Fn(NetRequest) -> NetDelivery>>) {
        let wrapped = handler.map(|handler| {
            std::rc::Rc::new(move |json: &str| -> String {
                let outcome = match serde_json::from_str::<NetRequest>(json) {
                    Ok(request) => handler(request),
                    Err(_) => NetDelivery::Error("malformed request".into()),
                };
                let payload = match outcome {
                    NetDelivery::Response { url, status, status_text, headers, body, kind, redirected } => serde_json::json!({
                        "id": 0,
                        "ok": true,
                        "url": url,
                        "status": status,
                        "status_text": status_text,
                        "headers": headers,
                        "kind": kind,
                        "redirected": redirected,
                        "body_b64": encode_base64_standard(&body),
                    }),
                    NetDelivery::Error(reason) => serde_json::json!({ "id": 0, "ok": false, "error": reason }),
                };
                payload.to_string()
            }) as std::rc::Rc<dyn Fn(&str) -> String>
        });
        self.runtime.borrow_mut().set_sync_net_handler(wrapped);
    }

    /// Set `id`'s callback aside so a later [`Self::fail_pending_net_requests`]
    /// does not settle it. The engine delivers the answer on a turn that
    /// still has JavaScript budget. `false` when nothing is waiting for `id`.
    pub fn shelve_net_request(&self, id: u64) -> bool {
        match self
            .runtime
            .borrow_mut()
            .evaluate_host_bookkeeping_with("return __rk.net ? __rk.net.shelve(+__a[0]) : false", &[&id.to_string()])
        {
            Ok(JsValue::Boolean(kept)) => kept,
            _ => false,
        }
    }

    /// Put every shelved callback back. Returns how many.
    pub fn unshelve_net_requests(&self) -> usize {
        match self
            .runtime
            .borrow_mut()
            .evaluate_host_bookkeeping("return __rk.net ? __rk.net.unshelve() : 0")
        {
            Ok(JsValue::Number(n)) => n as usize,
            _ => 0,
        }
    }

    /// Complete every request still waiting with an error (the engine ran out
    /// of rounds or of the network cap). Returns how many were waiting.
    /// A request shelved with [`Self::shelve_net_request`] is not one of them.
    pub fn fail_pending_net_requests(&self, reason: &str) -> usize {
        match self.runtime.borrow_mut().evaluate_host_turn("return __rk.net ? __rk.net.fail_all(__a[0]) : 0", &[reason]) {
            Ok(JsValue::Number(n)) => n as usize,
            _ => 0,
        }
    }

    /// How many requests still wait for a delivery.
    pub fn pending_net_requests(&self) -> usize {
        match self
            .runtime
            .borrow_mut()
            .evaluate_host_bookkeeping("return __rk.net ? __rk.net.waiting() : 0")
        {
            Ok(JsValue::Number(n)) => n as usize,
            _ => 0,
        }
    }
}

/// A request's destination as one of a few static names (FLIGHT-RECORDER events carry no page
/// strings).
fn flight_destination(destination: &str) -> &'static str {
    match destination {
        "fetch" => "fetch",
        "xhr" => "xhr",
        "beacon" => "beacon",
        "script" => "script",
        "style" => "style",
        "image" => "image",
        "document" | "iframe" => "document",
        "" => "",
        _ => "other",
    }
}
