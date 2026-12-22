//! The engine half of `EventSource` (HTML §9.2; `web_event_source.js` is the page's).
//!
//! Each source is one task on the network runtime: it opens the connection under the page's
//! [`FetchPolicy`], parses the stream as it arrives, and connects again when it ends. What happens is
//! queued for the page as [`StreamItem`]s, which a live turn delivers one task each. The queue is
//! bounded ([`QUEUE_KIB`]): past it the task stops reading, so a page too busy to listen slows its
//! server instead of filling memory.
//!
//! Dropping an [`EventStream`] (the page closed it, or its document went) closes the connection.
//!
//! Stated limits: items wait for the live loop, so a page still loading hears nothing until its load
//! has ended; cookies go to the page's own origin only, as for every script request.

use std::sync::Arc;
use std::time::Duration;

use http::HeaderValue;
use rustkit_bindings::{DomBindings, NetRequest, StreamItem};
use rustkit_net::event_stream::{EventStreamParser, DEFAULT_RETRY};
use rustkit_net::policy::{Denial, FetchPolicy, OpenEventStream};
use rustkit_net::ResourceLoader;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use crate::inspector::Inspector;
use crate::script_net::{self, AbortOnDrop};

/// The shortest wait before a reconnection, whatever `retry` says. Chrome 148 has none (`retry: 0` made
/// it connect 757 times in 0.4 s); here that would spend the request budget the page's fetches share.
const MIN_RECONNECT_DELAY: Duration = Duration::from_millis(100);

/// What one source may have parsed and the page not yet heard, in KiB. Over the largest event, so that
/// one always fits.
const QUEUE_KIB: usize = 32 * 1024;
const _: () = assert!(QUEUE_KIB > 3 * rustkit_net::event_stream::MAX_EVENT_BYTES / 2 / 1024);

/// Most items of all the page's streams delivered in one live turn; the rest wait for the next.
pub(crate) const ITEMS_PER_TURN: usize = 64;

struct Queued {
    item: StreamItem,
    _room: Option<OwnedSemaphorePermit>,
}

/// One `EventSource`, as long as neither side has closed it.
pub(crate) struct EventStream {
    id: u64,
    items: mpsc::UnboundedReceiver<Queued>,
    _task: Option<AbortOnDrop<()>>,
}

impl EventStream {
    /// Start the stream `request` asks for.
    pub(crate) fn start(
        policy: Arc<FetchPolicy>,
        loader: Arc<ResourceLoader>,
        request: NetRequest,
        inspector: Arc<Inspector>,
    ) -> Self {
        let id = request.id;
        let (send, items) = mpsc::unbounded_channel();
        let out = Outbox { send, room: Arc::new(Semaphore::new(QUEUE_KIB)) };
        let task = script_net::spawn_net_task(async move { run(&policy, &loader, &request, &inspector, &out).await });
        // Without the network runtime (`HIWAVE_NET_RUNTIME=0`) `out` is gone with the task: `next`
        // answers that the stream is closed.
        EventStream { id, items, _task: task }
    }

    /// The next item, if there is one now. A task that ended (it panicked) counts as closed.
    fn next(&mut self) -> Option<StreamItem> {
        match self.items.try_recv() {
            Ok(queued) => Some(queued.item),
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => Some(StreamItem::Closed),
        }
    }

    fn has_items(&self) -> bool {
        !self.items.is_empty() || self.items.is_closed()
    }
}

/// Start the event streams among `requests`, and leave the rest.
pub(crate) fn take_streams(
    requests: &mut Vec<NetRequest>,
    policy: &Arc<FetchPolicy>,
    loader: &Arc<ResourceLoader>,
    inspector: &Arc<Inspector>,
    streams: &mut Vec<EventStream>,
) {
    if !requests.iter().any(NetRequest::is_event_stream) {
        return;
    }
    let (asked, rest): (Vec<_>, Vec<_>) = std::mem::take(requests).into_iter().partition(NetRequest::is_event_stream);
    *requests = rest;
    streams.extend(asked.into_iter().map(|r| EventStream::start(policy.clone(), loader.clone(), r, inspector.clone())));
}

/// Drop what the page has closed; then hand over what has come, at most [`ITEMS_PER_TURN`] items, one
/// from each stream in turn, while `deliver` says to go on (none without `budget_left`). Returns how
/// many were delivered and whether more is waiting.
pub(crate) fn deliver(
    streams: &mut Vec<EventStream>,
    bindings: &DomBindings,
    budget_left: bool,
    mut deliver: impl FnMut(u64, &StreamItem) -> bool,
) -> (usize, bool) {
    if streams.is_empty() {
        return (0, false);
    }
    let mut delivered = 0;
    'turn: while budget_left {
        // A listener may have closed a stream, itself included.
        let closed = bindings.take_closed_streams();
        streams.retain(|s| !closed.contains(&s.id));
        let before = delivered;
        let mut at = 0;
        while at < streams.len() {
            if delivered == ITEMS_PER_TURN {
                break 'turn;
            }
            let Some(item) = streams[at].next() else {
                at += 1;
                continue;
            };
            let id = streams[at].id;
            if item == StreamItem::Closed {
                streams.remove(at);
            } else {
                at += 1;
            }
            delivered += 1;
            if !deliver(id, &item) {
                break 'turn;
            }
        }
        if delivered == before {
            break;
        }
    }
    (delivered, streams.iter().any(EventStream::has_items))
}

struct Outbox {
    send: mpsc::UnboundedSender<Queued>,
    room: Arc<Semaphore>,
}

/// The page side is gone: the task is about to be aborted.
struct Gone;

impl Outbox {
    async fn put(&self, item: StreamItem) -> Result<(), Gone> {
        let room = match &item {
            StreamItem::Message { kind, data, id, .. } => {
                let kib = (kind.len() + data.len() + id.len()) / 1024 + 1;
                // Never over the whole room (three fields of one capped event).
                let kib = kib.min(QUEUE_KIB) as u32;
                Some(match self.room.clone().try_acquire_many_owned(kib) {
                    Ok(room) => room,
                    Err(_) => {
                        // Full: the page must take some before this goes on.
                        script_net::poke_live_turn();
                        self.room.clone().acquire_many_owned(kib).await.map_err(|_| Gone)?
                    }
                })
            }
            _ => None,
        };
        self.send.send(Queued { item, _room: room }).map_err(|_| Gone)
    }
}

enum End {
    /// The connection failed or ended in a way the source gets over.
    Reconnect,
    Failed,
}

/// The source's life: connect, read to the end, wait, connect again.
async fn run(policy: &FetchPolicy, loader: &ResourceLoader, request: &NetRequest, inspector: &Arc<Inspector>, out: &Outbox) {
    let mut last_event_id = String::new();
    let mut delay = DEFAULT_RETRY;
    loop {
        let end = match connect(policy, loader, request, inspector, &last_event_id).await {
            Ok(open) => read(open, &mut last_event_id, &mut delay, out).await,
            Err(end) => Ok(end),
        };
        let Ok(end) = end else { return };
        let item = match end {
            End::Reconnect => StreamItem::Reconnecting,
            End::Failed => StreamItem::Closed,
        };
        let failed = item == StreamItem::Closed;
        if out.put(item).await.is_err() {
            return;
        }
        script_net::poke_live_turn();
        if failed {
            return;
        }
        tokio::time::sleep(delay.max(MIN_RECONNECT_DELAY)).await;
    }
}

/// Which refusals a source gets over: only what may pass on its own. What a policy decided once it
/// decides again.
fn end_of(denial: &Denial) -> End {
    match denial {
        Denial::Network(_) | Denial::Timeout | Denial::BudgetExhausted => End::Reconnect,
        _ => End::Failed,
    }
}

async fn connect(
    policy: &FetchPolicy,
    loader: &ResourceLoader,
    request: &NetRequest,
    inspector: &Arc<Inspector>,
    last_event_id: &str,
) -> Result<OpenEventStream, End> {
    let mut started = script_net::begin_stream(request, inspector).ok_or(End::Failed)?;
    if !last_event_id.is_empty() {
        // Its UTF-8 bytes. One a header cannot carry (a control character) is not sent.
        if let Ok(value) = HeaderValue::from_bytes(last_event_id.as_bytes()) {
            started.script_request.headers.insert("last-event-id", value);
        }
    }
    let opened = policy.open_event_stream(loader, started.script_request.clone()).await;
    let open = match opened {
        Ok(open) => open,
        Err(denial) => {
            let end = end_of(&denial);
            started.denied(&denial);
            return Err(end);
        }
    };
    let head = &open.response;
    let content_type = head.headers.get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
    started.answered(head.status, content_type.as_deref());
    if head.status != 200 || !is_event_stream(content_type.as_deref()) {
        return Err(End::Failed);
    }
    Ok(open)
}

/// `text/event-stream`, with no charset but UTF-8 (Chrome 148 refuses any other).
fn is_event_stream(content_type: Option<&str>) -> bool {
    let mut parts = content_type.unwrap_or("").split(';').map(str::trim);
    let charset = |p: &str| p.split_once('=').filter(|(n, _)| n.trim().eq_ignore_ascii_case("charset")).map(|(_, v)| v.trim().trim_matches('"').to_string());
    parts.next().is_some_and(|essence| essence.eq_ignore_ascii_case("text/event-stream"))
        && parts.find_map(charset).is_none_or(|c| c.eq_ignore_ascii_case("utf-8"))
}

async fn read(mut open: OpenEventStream, last_event_id: &mut String, delay: &mut Duration, out: &Outbox) -> Result<End, Gone> {
    let origin = open.response.url.origin().ascii_serialization();
    out.put(StreamItem::Open).await?;
    script_net::poke_live_turn();
    let mut parser = EventStreamParser::new(last_event_id.clone());
    let mut events = Vec::new();
    loop {
        let Ok(Some(bytes)) = open.body.chunk().await else {
            return Ok(End::Reconnect);
        };
        let parsed = parser.push(&bytes, &mut events);
        parser.last_event_id().clone_into(last_event_id);
        if let Some(retry) = parser.take_retry() {
            *delay = retry;
        }
        if !events.is_empty() {
            for event in events.drain(..) {
                out.put(StreamItem::Message {
                    kind: event.kind,
                    data: event.data,
                    id: event.last_event_id,
                    origin: origin.clone(),
                })
                .await?;
            }
            script_net::poke_live_turn();
        }
        if parsed.is_err() {
            tracing::warn!("An event over the size limit: the event source is closed");
            return Ok(End::Failed);
        }
    }
}
