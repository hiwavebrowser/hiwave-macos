//! The engine half of `WebSocket` (`web_socket.js` is the page's, `rustkit_net::web_socket` the network's).
//!
//! Each socket is one task on the network runtime (no thread of its own). What comes is queued, bounded,
//! and handed to the page by a live turn, a task each; what the page asks for is taken at the start of a
//! turn and again after its listeners ran, so an answer sent from `onmessage` leaves in the same turn.
//! Dropping a [`Socket`] (its document went) closes the connection with 1001, as Chrome does.
//!
//! Stated limit, as for every script request: what comes waits for the live loop, so a page still loading
//! hears nothing until its load has ended.

use std::sync::Arc;

use rustkit_bindings::{DomBindings, SocketCommand, SocketItem};
use rustkit_net::policy::FetchPolicy;
use rustkit_net::web_socket::{Command, ConnectSrc, Handle, Incoming, WebSocketRequest};
use rustkit_net::ResourceLoader;
use url::Url;

use crate::inspector::{self, Inspector, ResourceType};
use crate::script_net;

/// Most items of all the page's sockets delivered in one live turn; the rest wait for the next.
pub(crate) const ITEMS_PER_TURN: usize = 128;

pub(crate) struct Socket {
    id: u64,
    handle: Handle,
}

/// Do what the page asked of its sockets.
pub(crate) fn run_commands(
    bindings: &DomBindings,
    policy: &Arc<FetchPolicy>,
    loader: &Arc<ResourceLoader>,
    inspector: &Arc<Inspector>,
    sockets: &mut Vec<Socket>,
) {
    let tell = |sockets: &[Socket], id, command| {
        if let Some(socket) = sockets.iter().find(|s| s.id == id) {
            socket.handle.command(command);
        }
    };
    for command in bindings.take_socket_commands() {
        match command {
            SocketCommand::Open { id, url, protocols } => {
                // The page side made it with `URL`: it parses.
                let Ok(url) = Url::parse(&url) else { continue };
                // A script may have put in more of them since the page began.
                let metas = bindings.document().map(|document| document.meta_policies()).unwrap_or_default();
                let metas = ConnectSrc::new(metas.iter().map(String::as_str));
                sockets.push(Socket { id, handle: open(WebSocketRequest { url, protocols, metas }, policy, loader, inspector) });
            }
            SocketCommand::Text { id, text } => tell(sockets, id, Command::Text(text)),
            SocketCommand::Binary { id, bytes } => tell(sockets, id, Command::Binary(bytes)),
            SocketCommand::Close { id, code, reason } => tell(sockets, id, Command::Close { code, reason }),
        }
    }
}

fn open(request: WebSocketRequest, policy: &Arc<FetchPolicy>, loader: &Arc<ResourceLoader>, inspector: &Arc<Inspector>) -> Handle {
    let guard = inspector.begin_request(&request.url, "GET", ResourceType::Other, Some("websocket"));
    let (handle, connection) = policy.clone().start_web_socket(
        loader.clone(),
        request,
        Arc::new(script_net::poke_live_turn),
        move |how| {
            let Some(guard) = guard else { return };
            match how {
                Ok(()) => guard.response(101, None, None, None, false),
                Err(denial) => {
                    let (stage, reason) = inspector::denial_stage(denial);
                    guard.blocked_by(inspector::denial_block_reason(denial)).fail(stage, reason);
                }
            }
        },
    );
    // Without the network runtime the connection is dropped here, and the handle says it failed.
    script_net::spawn_socket(connection);
    handle
}

/// Hand over what has come, at most [`ITEMS_PER_TURN`] items, one from each socket in turn, while
/// `deliver` says to go on (none without `budget_left`). Returns how many were delivered and whether
/// more is waiting.
pub(crate) fn deliver(sockets: &mut Vec<Socket>, budget_left: bool, mut deliver: impl FnMut(u64, SocketItem) -> bool) -> (usize, bool) {
    if sockets.is_empty() {
        return (0, false);
    }
    let mut delivered = 0;
    'turn: while budget_left {
        let before = delivered;
        let mut at = 0;
        while at < sockets.len() {
            if delivered >= ITEMS_PER_TURN {
                break 'turn;
            }
            let id = sockets[at].id;
            // First: what has left is off `bufferedAmount` when the answer to it is heard.
            let sent = sockets[at].handle.take_sent();
            if sent > 0 && !deliver(id, SocketItem::Sent(sent)) {
                break 'turn;
            }
            let Some(item) = sockets[at].handle.next().map(item_of) else {
                at += 1;
                continue;
            };
            if matches!(item, SocketItem::Closed { .. } | SocketItem::Blocked) {
                sockets.remove(at);
            } else {
                at += 1;
            }
            delivered += 1;
            if !deliver(id, item) {
                break 'turn;
            }
        }
        if delivered == before {
            break;
        }
    }
    (delivered, sockets.iter().any(|s| s.handle.has_news()))
}

fn item_of(incoming: Incoming) -> SocketItem {
    match incoming {
        Incoming::Open { protocol } => SocketItem::Open { protocol },
        Incoming::Text(text) => SocketItem::Text(text),
        Incoming::Binary(bytes) => SocketItem::Binary(bytes),
        Incoming::Blocked => SocketItem::Blocked,
        Incoming::Closing => SocketItem::Closing,
        Incoming::Closed { code, reason, clean, failed } => SocketItem::Closed { code, reason, clean, failed },
    }
}

/// What this page's document may connect to: its `Content-Security-Policy` headers, then the
/// `<meta http-equiv>`s in the head of its markup.
pub(crate) fn connect_src(headers: &[String], document: Option<&rustkit_dom::Document>) -> ConnectSrc {
    let metas = document.map(rustkit_dom::Document::meta_policies).unwrap_or_default();
    ConnectSrc::new(headers.iter().chain(&metas).map(String::as_str)).of_response(headers)
}
