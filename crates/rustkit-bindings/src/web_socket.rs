//! The Rust side of `WebSocket` (`web_socket.js`): what the page asked of its sockets, queued for the
//! engine, and what happened on them, handed back. No sockets here. As the rest of the script network it
//! exists only on a page whose bridge the engine enabled ([`DomBindings::enable_net_bridge`]).

use super::*;
use std::collections::HashMap;

/// What a page may have waiting to be sent, over all its sockets. Past it the socket that asks for more
/// is closed (the standard's "full" flag); Chrome's renderer has no limit but its memory.
const MAX_WAITING: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketCommand {
    /// `policies`: the document's Content Security Policies at the call.
    Open { id: u64, url: String, protocols: Vec<String>, policies: Vec<String> },
    Text { id: u64, text: String },
    Binary { id: u64, bytes: Vec<u8> },
    Close { id: u64, code: Option<u16>, reason: String },
}

/// One thing that happened on a socket, in the order it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketItem {
    Open { protocol: String },
    Text(String),
    Binary(Vec<u8>),
    /// So many bytes of what the page sent have left.
    Sent(usize),
    /// The server is closing it.
    Closing,
    /// The page's CSP refused it. Nothing follows.
    Blocked,
    /// It is over. `failed`: `error` comes before `close`.
    Closed { code: u16, reason: String, clean: bool, failed: bool },
}

/// The page's commands not yet taken, and the bytes of each socket not yet sent.
#[derive(Default)]
pub(crate) struct SocketQueue {
    last_id: u64,
    commands: Vec<SocketCommand>,
    waiting: HashMap<u64, usize>,
}

pub(crate) type SharedSocketQueue = Rc<RefCell<SocketQueue>>;

impl SocketQueue {
    /// The payload's size, negative when it is one too many: then the socket is closed instead.
    fn send(&mut self, id: u64, size: usize, command: SocketCommand) -> f64 {
        if self.waiting.values().sum::<usize>().saturating_add(size) > MAX_WAITING {
            self.commands.push(SocketCommand::Close { id, code: None, reason: String::new() });
            return -(size as f64);
        }
        *self.waiting.entry(id).or_default() += size;
        self.commands.push(command);
        size as f64
    }
}

fn text_of(args: &[JsValue], at: usize) -> String {
    match args.get(at) {
        Some(JsValue::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Bytes cross as a string with one character for each (`__rk.binaryDecode`).
fn bytes_of(args: &[JsValue]) -> Vec<u8> {
    match args.get(2) {
        Some(JsValue::String(s)) => s.chars().map(|c| c as u8).collect(),
        _ => Vec::new(),
    }
}

/// `__rustkit_ws(op, id, a, b)`, which `web_socket.js` takes off the global.
fn host_call(queue: &SharedSocketQueue, host: &dom::SharedDomHost, args: &[JsValue]) -> f64 {
    let id = match args.get(1) {
        Some(JsValue::Number(n)) if *n >= 0.0 => *n as u64,
        _ => 0,
    };
    let mut queue = queue.borrow_mut();
    match text_of(args, 0).as_str() {
        "open" => {
            queue.last_id += 1;
            let (id, protocols) = (queue.last_id, text_of(args, 3));
            let protocols = protocols.split(',').filter(|p| !p.is_empty()).map(str::to_string).collect();
            let policies = host.borrow().policies();
            queue.commands.push(SocketCommand::Open { id, url: text_of(args, 2), protocols, policies });
            id as f64
        }
        "text" => {
            let text = text_of(args, 2);
            queue.send(id, text.len(), SocketCommand::Text { id, text })
        }
        "bytes" => {
            let bytes = bytes_of(args);
            queue.send(id, bytes.len(), SocketCommand::Binary { id, bytes })
        }
        "close" => {
            let code = match args.get(2) {
                Some(JsValue::Number(n)) if *n >= 0.0 => Some(*n as u16),
                _ => None,
            };
            queue.commands.push(SocketCommand::Close { id, code, reason: text_of(args, 3) });
            0.0
        }
        "measure" => text_of(args, 2).len() as f64,
        "measure-bytes" => bytes_of(args).len() as f64,
        _ => 0.0,
    }
}

impl DomBindings {
    pub(crate) fn install_web_socket(&self) -> Result<(), BindingError> {
        let (queue, host) = (self.sockets.clone(), self.dom_host.clone());
        let mut runtime = self.runtime.borrow_mut();
        runtime.register_host_function("__rustkit_ws", 4, Box::new(move |args| JsValue::Number(host_call(&queue, &host, args))))?;
        runtime.install_with_host(include_str!("web_socket.js"))?;
        Ok(())
    }

    /// What the page asked of its sockets since the last call, in order. Runs no script.
    pub fn take_socket_commands(&self) -> Vec<SocketCommand> {
        std::mem::take(&mut self.sockets.borrow_mut().commands)
    }

    /// Hand one item to the page's socket `id`, as a task of its own. `false` when that one is over.
    pub fn deliver_socket_item(&self, id: u64, item: SocketItem) -> Result<bool, BindingError> {
        /// Socket messages wait in the byte stash under keys no request has.
        const STASH: u64 = 1 << 52;
        let flag = |on: bool| if on { "1" } else { "" }.to_string();
        let args: [String; 5] = match item {
            SocketItem::Open { protocol } => ["open".into(), protocol, String::new(), String::new(), String::new()],
            SocketItem::Text(text) => ["text".into(), text, String::new(), String::new(), String::new()],
            SocketItem::Binary(bytes) => {
                self.runtime.borrow_mut().stash_bytes(STASH + id, bytes);
                ["bytes".into(), (STASH + id).to_string(), String::new(), String::new(), String::new()]
            }
            SocketItem::Sent(n) => {
                if let Some(waiting) = self.sockets.borrow_mut().waiting.get_mut(&id) {
                    *waiting = waiting.saturating_sub(n);
                }
                ["sent".into(), n.to_string(), String::new(), String::new(), String::new()]
            }
            SocketItem::Closing => ["closing".into(), String::new(), String::new(), String::new(), String::new()],
            SocketItem::Blocked => ["blocked".into(), String::new(), String::new(), String::new(), String::new()],
            SocketItem::Closed { code, reason, clean, failed } => {
                self.sockets.borrow_mut().waiting.remove(&id);
                ["closed".into(), code.to_string(), reason, flag(clean), flag(failed)]
            }
        };
        let id_text = id.to_string();
        let [kind, a, b, c, d] = &args;
        let heard = self.runtime.borrow_mut().evaluate_host_turn(
            "return __rk.ws ? __rk.ws.deliver(__a[0], __a[1], __a[2], __a[3], __a[4], __a[5]) : false",
            &[&id_text, kind, a, b, c, d],
        );
        self.runtime.borrow_mut().drop_stashed_bytes(STASH + id);
        Ok(matches!(heard?, JsValue::Boolean(true)))
    }
}
