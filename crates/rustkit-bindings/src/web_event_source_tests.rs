//! EventSource, the page side (web_event_source.js, and the stream half of web_net_bridge.js). Values
//! are Chrome 148's (tools/parity_oracle/eventsource_log.mjs). The engine half, reconnection included,
//! is event_source_tests.rs there.

use super::*;
use crate::net_bridge::StreamItem;

fn page() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_location(&url::Url::parse("https://a.example/dir/page.html").unwrap()).unwrap();
    b.enable_net_bridge().unwrap();
    b
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

fn message(kind: &str, data: &str, id: &str) -> StreamItem {
    StreamItem::Message { kind: kind.into(), data: data.into(), id: id.into(), origin: "https://b.example".into() }
}

#[test]
fn the_request_is_a_cors_get_the_load_does_not_wait_for() {
    let b = page();
    assert_eq!(ev(&b, "var es = new EventSource('../s?q=1#f'); [es.url, es.readyState, es.withCredentials].join()"), "https://a.example/s?q=1#f,0,false");
    ev(&b, "new EventSource('/c', { withCredentials: 1 }).withCredentials + ''");
    let asked = b.take_net_requests();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].is_event_stream());
    assert_eq!((asked[0].method.as_str(), asked[0].mode.as_str(), asked[0].credentials.as_str()), ("GET", "cors", "same-origin"));
    assert_eq!(asked[0].headers, [("accept", "text/event-stream"), ("cache-control", "no-cache"), ("pragma", "no-cache")].map(|(n, v)| (n.to_string(), v.to_string())));
    assert_eq!(asked[1].credentials, "include");
    assert_eq!(b.pending_net_requests(), 0);
    // The end of a load fails what still waits; a stream is not that.
    b.fail_pending_net_requests("over");
    assert_eq!(ev(&b, "es.readyState + ''"), "0");
}

#[test]
fn items_become_trusted_events_and_states() {
    let b = page();
    ev(&b, r#"
        var log = [], es = new EventSource('/s');
        function hear(e) {
            log.push([e.type, es.readyState, e.constructor.name, e.isTrusted, e.target === es, e.bubbles, e.cancelable].join()
                + (e.data === undefined ? '' : '=' + [e.data, e.lastEventId, e.origin, e.source, e.ports.length].join()));
        }
        es.onopen = es.onerror = es.onmessage = hear;
        es.addEventListener('tick', hear);
        '' "#);
    let id = b.take_net_requests()[0].id;
    for item in [StreamItem::Open, message("message", "a\n\"b\"\u{2028}", "7"), message("tick", "", ""), StreamItem::Reconnecting, StreamItem::Open, StreamItem::Closed] {
        assert!(b.deliver_stream_item(id, &item).unwrap());
    }
    assert!(!b.deliver_stream_item(id, &StreamItem::Open).unwrap(), "nothing after the end");
    assert_eq!(
        ev(&b, "log.join('|')"),
        "open,1,Event,true,true,false,false|\
         message,1,MessageEvent,true,true,false,false=a\n\"b\"\u{2028},7,https://b.example,,0|\
         tick,1,MessageEvent,true,true,false,false=,,https://b.example,,0|\
         error,0,Event,true,true,false,false|open,1,Event,true,true,false,false|error,2,Event,true,true,false,false"
    );
    assert!(b.take_closed_streams().is_empty(), "the engine ended it");
}

#[test]
fn close_is_silent_and_told_to_the_engine_once() {
    let b = page();
    ev(&b, "var log = [], es = new EventSource('/s'); es.onmessage = es.onerror = function (e) { log.push(e.type); }; ''");
    // Not taken yet: it never leaves the page.
    ev(&b, "var early = new EventSource('/early'); early.close(); early.close(); ''");
    let asked = b.take_net_requests();
    assert_eq!(asked.len(), 1);
    assert!(b.take_closed_streams().is_empty());
    assert_eq!(ev(&b, "es.close(); es.close(); es.readyState + ''"), "2");
    assert_eq!(b.take_closed_streams(), [asked[0].id]);
    assert!(b.take_closed_streams().is_empty());
    assert!(!b.deliver_stream_item(asked[0].id, &message("message", "late", "")).unwrap());
    assert_eq!(ev(&b, "log.join()"), "");
}

#[test]
fn an_error_in_a_listener_is_reported_and_the_next_event_still_comes() {
    let b = page();
    ev(&b, "var n = 0, es = new EventSource('/s'); es.onmessage = function () { n++; throw new Error('mine'); }; ''");
    let id = b.take_net_requests()[0].id;
    for _ in 0..2 {
        b.deliver_stream_item(id, &message("message", "x", "")).unwrap();
    }
    assert_eq!(ev(&b, "n + ''"), "2");
    let errors = b.take_reported_errors();
    assert_eq!(errors.len(), 2, "{errors:?}");
}

#[test]
fn the_interface_has_chromes_shape() {
    let b = page();
    assert_eq!(
        ev(&b, r#"
        function threw(f) { try { f(); return 'ok'; } catch (e) { return e.name + ': ' + e.message; } }
        [
            EventSource.length, EventSource.CONNECTING, EventSource.OPEN, EventSource.CLOSED, EventSource.prototype.CLOSED,
            Object.getPrototypeOf(EventSource) === EventTarget, String(new EventSource('/')),
            Object.keys(new EventSource('/')).length,
            threw(function () { EventSource('/'); }), threw(function () { new EventSource(); }), threw(function () { new EventSource('http://'); }),
            threw(function () { new EventSource('/', 1); })
        ].join('\n')"#),
        "1\n0\n1\n2\n2\ntrue\n[object EventSource]\n0\n\
         TypeError: Failed to construct 'EventSource': Please use the 'new' operator, this DOM object constructor cannot be called as a function.\n\
         TypeError: Failed to construct 'EventSource': 1 argument required, but only 0 present.\n\
         SyntaxError: Failed to construct 'EventSource': Cannot open an EventSource to 'http://'. The URL is invalid.\n\
         TypeError: Failed to construct 'EventSource': The provided value is not of type 'EventSourceInit'."
    );
}
