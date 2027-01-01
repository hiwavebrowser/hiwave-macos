//! WebSocket, the page side (web_socket.js). Values are Chrome 148's
//! (tools/parity_oracle/websocket_log.mjs, docs/diagnostics/2026-12-21/websocket_cft148.json).

use super::*;

fn page_at(url: &str) -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_location(&url::Url::parse(url).unwrap()).unwrap();
    b.enable_net_bridge().unwrap();
    b
}

fn page() -> DomBindings {
    page_at("http://a.example/dir/page.html")
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

/// What `script` throws, or its value.
fn attempt(b: &DomBindings, script: &str) -> String {
    ev(b, &format!("(function () {{ try {{ return String({script}); }} catch (e) {{ return e.name + ': ' + e.message; }} }})()"))
}

fn tell(b: &DomBindings, id: u64, item: SocketItem) -> bool {
    b.deliver_socket_item(id, item).unwrap()
}

fn opened(b: &DomBindings, id: u64) {
    assert!(tell(b, id, SocketItem::Open { protocol: String::new() }));
}

fn closed(code: u16, reason: &str, clean: bool, failed: bool) -> SocketItem {
    SocketItem::Closed { code, reason: reason.into(), clean, failed }
}

const HEAR: &str = r#"
    var log = [];
    function row(e) {
        var out = [e.type, ws.readyState, e.constructor.name, e.isTrusted, e.bubbles, e.cancelable, e.target === ws].join();
        if (e.type === 'message') out += '=' + [typeof e.data === 'string' ? e.data : e.data.constructor.name + (e.data.byteLength !== undefined ? e.data.byteLength : e.data.size), e.origin, e.lastEventId, e.source, e.ports.length].join();
        if (e.type === 'close') out += '=' + [e.code, e.reason, e.wasClean].join();
        log.push(out);
    }
    function hear(w) { ['open', 'message', 'error', 'close'].forEach(function (t) { w['on' + t] = row; }); return w; }
"#;

#[test]
fn a_page_without_the_network_bridge_has_no_websocket() {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    assert_eq!(ev(&b, "typeof WebSocket + typeof __rustkit_ws + typeof CloseEvent"), "undefinedundefinedfunction");
    assert_eq!(ev(&page(), "typeof WebSocket + typeof __rustkit_ws"), "functionundefined");
}

#[test]
fn the_constructor() {
    let b = page();
    for (script, want) in [
        ("new WebSocket()", "TypeError: Failed to construct 'WebSocket': 1 argument required, but only 0 present."),
        ("WebSocket('ws://b/')", "TypeError: Failed to construct 'WebSocket': Please use the 'new' operator, this DOM object constructor cannot be called as a function."),
        ("new WebSocket('ws://')", "SyntaxError: Failed to construct 'WebSocket': The URL 'ws://' is invalid."),
        ("new WebSocket('ftp://a/')", "SyntaxError: Failed to construct 'WebSocket': The URL's scheme must be either 'http', 'https', 'ws', or 'wss'. 'ftp' is not allowed."),
        ("new WebSocket('mailto:a')", "SyntaxError: Failed to construct 'WebSocket': The URL's scheme must be either 'http', 'https', 'ws', or 'wss'. 'mailto' is not allowed."),
        ("new WebSocket('ws://b/#x')", "SyntaxError: Failed to construct 'WebSocket': The URL contains a fragment identifier ('x'). Fragment identifiers are not allowed in WebSocket URLs."),
        ("new WebSocket('ws://b/#')", "SyntaxError: Failed to construct 'WebSocket': The URL contains a fragment identifier (''). Fragment identifiers are not allowed in WebSocket URLs."),
        ("new WebSocket('http://b:81/a?b').url", "ws://b:81/a?b"),
        ("new WebSocket('https://b/a').url", "wss://b/a"),
        ("new WebSocket('../x/y').url", "ws://a.example/x/y"),
        ("new WebSocket('WS://b:80/').url", "ws://b/"),
        ("new WebSocket('wss://b:443/').url", "wss://b/"),
        ("new WebSocket('ws://b/a b').url", "ws://b/a%20b"),
        ("new WebSocket('ws://b/', ['a', 'a'])", "SyntaxError: Failed to construct 'WebSocket': The subprotocol 'a' is duplicated."),
        ("new WebSocket('ws://b/', ['a', 'A'])", "[object WebSocket]"),
        ("new WebSocket('ws://b/', '')", "SyntaxError: Failed to construct 'WebSocket': The subprotocol '' is invalid."),
        ("new WebSocket('ws://b/', 'a,b')", "SyntaxError: Failed to construct 'WebSocket': The subprotocol 'a,b' is invalid."),
        ("new WebSocket('ws://b/', '\\u00e9')", "SyntaxError: Failed to construct 'WebSocket': The subprotocol '\\u00E9' is invalid."),
        ("new WebSocket('ws://b/', {})", "SyntaxError: Failed to construct 'WebSocket': The subprotocol '[object Object]' is invalid."),
    ] {
        assert_eq!(attempt(&b, script), want, "{script}");
    }
    let asked = |script: &str| {
        b.take_socket_commands();
        ev(&b, &format!("{script}; ''"));
        match b.take_socket_commands().as_slice() {
            [SocketCommand::Open { protocols, .. }] => protocols.join("|"),
            other => format!("{other:?}"),
        }
    };
    assert_eq!(asked("new WebSocket('ws://b/', undefined)"), "");
    assert_eq!(asked("new WebSocket('ws://b/', [])"), "");
    assert_eq!(asked("new WebSocket('ws://b/', null)"), "null");
    assert_eq!(asked("new WebSocket('ws://b/', 5)"), "5");
    assert_eq!(asked("new WebSocket('ws://b/', new Set(['q', 'r']))"), "q|r");
}

#[test]
fn a_secure_page_opens_no_plain_socket_but_to_its_own_computer() {
    let b = page_at("https://a.example/");
    let refused = "SecurityError: Failed to construct 'WebSocket': An insecure WebSocket connection may not be initiated from a page loaded over HTTPS.";
    for url in ["ws://b.test/", "http://b.test/", "ws://localhost.b.test/", "ws://127.0.0.1.b.test/", "ws://172.32.0.1/", "ws://10.b.test/", "ws://local.b.test/", "ws://[fc::1]/"] {
        assert_eq!(attempt(&b, &format!("new WebSocket('{url}')")), refused, "{url}");
    }
    for url in ["wss://b.test/", "ws://127.0.0.1:81/", "ws://localhost:81/", "ws://[::1]:81/",
        // These the network side refuses (`what_never_reaches_the_network` in rustkit-net): `error`, then `close`.
        "ws://10.0.0.1/", "ws://192.168.1.1/", "ws://172.16.0.1/", "ws://169.254.1.1/", "ws://printer.local/", "ws://[fd00::1]/"] {
        assert_eq!(attempt(&b, &format!("new WebSocket('{url}').url")), url);
    }
}

#[test]
fn the_interface() {
    let b = page();
    let shape = ev(
        &b,
        r#"(function () {
            function d(o, k) { var p = Object.getOwnPropertyDescriptor(o, k); return k.toString() + ':' + [typeof (p.value !== undefined ? p.value : p.get), p.set ? 'set' : '', p.enumerable, p.configurable, p.writable === undefined ? '' : p.writable].join(); }
            return Reflect.ownKeys(WebSocket.prototype).sort(function (a, b) { return String(a) < String(b) ? -1 : 1; }).map(function (k) { return d(WebSocket.prototype, k); }).join('\n')
                + '\n' + [d(globalThis, 'WebSocket'), WebSocket.length, WebSocket.name, d(WebSocket, 'OPEN'), d(WebSocket, 'prototype'), Object.getPrototypeOf(WebSocket) === EventTarget, WebSocket.prototype.send.length, WebSocket.prototype.close.length].join('\n');
        })()"#,
    );
    let want = "CLOSED:number,,true,false,false
CLOSING:number,,true,false,false
CONNECTING:number,,true,false,false
OPEN:number,,true,false,false
Symbol(Symbol.toStringTag):string,,false,true,false
binaryType:function,set,true,true,
bufferedAmount:function,,true,true,
close:function,,true,true,true
constructor:function,,false,true,true
extensions:function,,true,true,
onclose:function,set,true,true,
onerror:function,set,true,true,
onmessage:function,set,true,true,
onopen:function,set,true,true,
protocol:function,,true,true,
readyState:function,,true,true,
send:function,,true,true,true
url:function,,true,true,
WebSocket:function,,false,true,true
1
WebSocket
OPEN:number,,true,false,false
prototype:object,,false,false,false
true
1
0";
    assert_eq!(shape, want);
    assert_eq!(ev(&b, "var ws = new WebSocket('ws://b/'); [Object.getOwnPropertyNames(ws).length, ws.readyState, ws.protocol, ws.extensions, ws.bufferedAmount, ws.binaryType].join()"), "0,0,,,0,blob");
    assert_eq!(ev(&b, "ws.binaryType = 'arraybuffer'; ws.binaryType = 'nope'; ws.binaryType"), "arraybuffer");
    assert_eq!(ev(&b, "ws.onopen = 5; var a = ws.onopen; ws.onopen = {}; String(a) + typeof ws.onopen"), "nullobject");
    assert_eq!(attempt(&b, "Object.getOwnPropertyDescriptor(WebSocket.prototype, 'url').get.call({})"), "TypeError: Illegal invocation");
    assert_eq!(attempt(&b, "WebSocket.prototype.send.call({}, 'x')"), "TypeError: Illegal invocation");
    assert_eq!(attempt(&b, "ws.send()"), "TypeError: Failed to execute 'send' on 'WebSocket': 1 argument required, but only 0 present.");
    assert_eq!(attempt(&b, "ws.send(Symbol())"), "TypeError: Failed to execute 'send' on 'WebSocket': Cannot convert a Symbol value to a string");
    assert_eq!(attempt(&b, "ws.send('x')"), "InvalidStateError: Failed to execute 'send' on 'WebSocket': Still in CONNECTING state.");
    let event = |init: &str| ev(&b, &format!("var e = new CloseEvent('x', {init}); [e.wasClean, e.code, e.reason, e.bubbles, e.isTrusted, String(e)].join()"));
    assert_eq!(event("undefined"), "false,0,,false,false,[object CloseEvent]");
    assert_eq!(event("{ wasClean: 1, code: 65537, reason: null, bubbles: true }"), "true,1,null,true,false,[object CloseEvent]");
}

#[test]
fn a_sockets_life() {
    let b = page();
    ev(&b, &format!("{HEAR} var ws = hear(new WebSocket('ws://b.example:81/s', ['p', 'q'])); ''"));
    let asked = b.take_socket_commands();
    assert_eq!(asked, [SocketCommand::Open { id: 1, url: "ws://b.example:81/s".into(), protocols: vec!["p".into(), "q".into()], policies: vec![] }]);
    tell(&b, 1, SocketItem::Open { protocol: "q".into() });
    assert_eq!(ev(&b, "ws.protocol"), "q");
    tell(&b, 1, SocketItem::Text("h\u{e9}\u{20ac}\u{1f600}'\"\\\n".into()));
    tell(&b, 1, SocketItem::Binary(vec![0, 1, 255]));
    ev(&b, "ws.binaryType = 'arraybuffer'; ''");
    tell(&b, 1, SocketItem::Binary(vec![0, 1]));
    tell(&b, 1, SocketItem::Closing);
    assert_eq!(ev(&b, "ws.readyState + ''"), "2");
    tell(&b, 1, closed(1000, "bye", true, false));
    let m = "message,1,MessageEvent,true,false,false,true";
    let want = [
        "open,1,Event,true,false,false,true".to_string(),
        format!("{m}=h\u{e9}\u{20ac}\u{1f600}'\"\\\n,ws://b.example:81,,,0"),
        format!("{m}=Blob3,ws://b.example:81,,,0"),
        format!("{m}=ArrayBuffer2,ws://b.example:81,,,0"),
        "close,3,CloseEvent,true,false,false,true=1000,bye,true".to_string(),
    ];
    assert_eq!(ev(&b, "log.join('|')"), want.join("|"));
    assert!(!tell(&b, 1, SocketItem::Text("late".into())), "nothing hears a socket that is over");
}

#[test]
fn the_bytes_of_a_blob_message_are_the_servers() {
    let b = page();
    ev(&b, "var got; var ws = new WebSocket('ws://b/'); ws.onmessage = function (e) { e.data.arrayBuffer().then(function (d) { got = Array.from(new Uint8Array(d)).join() + e.data.type; }); }; ''");
    opened(&b, 1);
    tell(&b, 1, SocketItem::Binary(vec![0, 127, 128, 255]));
    assert_eq!(ev(&b, "got"), "0,127,128,255");
}

/// Microtasks of one message run before the next one.
#[test]
fn each_message_is_its_own_task() {
    let b = page();
    ev(&b, "var log = []; var ws = new WebSocket('ws://b/'); ws.onmessage = function (e) { log.push(e.data); Promise.resolve().then(function () { log.push('micro'); }); if (e.data === '1') throw new Error('x'); }; ''");
    opened(&b, 1);
    tell(&b, 1, SocketItem::Text("1".into()));
    tell(&b, 1, SocketItem::Text("2".into()));
    assert_eq!(ev(&b, "log.join()"), "1,micro,2,micro");
}

#[test]
fn what_send_takes() {
    let b = page();
    ev(&b, "var ws = new WebSocket('ws://b/'); ''");
    opened(&b, 1);
    b.take_socket_commands();
    let script = "ws.send('\\u00e9\\ud800'); ws.send(new Uint8Array([1, 2, 3, 200]).subarray(1, 4)); ws.send(new Uint16Array([258]).buffer);
        ws.send(new DataView(new ArrayBuffer(3), 1)); ws.send(new Blob(['blob\\u00e9'])); ws.send(5); ws.send(null); ws.send(''); ws.send({ toString: function () { return 'o'; } }); ws.bufferedAmount + ''";
    assert_eq!(ev(&b, script), "24");
    let text = |t: &str| SocketCommand::Text { id: 1, text: t.into() };
    let bytes = |b: &[u8]| SocketCommand::Binary { id: 1, bytes: b.to_vec() };
    assert_eq!(
        b.take_socket_commands(),
        [text("\u{e9}\u{fffd}"), bytes(&[2, 3, 200]), bytes(&[2, 1]), bytes(&[0, 0]), bytes("blob\u{e9}".as_bytes()), text("5"), text("null"), text(""), text("o")]
    );
    tell(&b, 1, SocketItem::Sent(20));
    assert_eq!(ev(&b, "ws.bufferedAmount + ''"), "4");
}

#[test]
fn close_codes_and_reasons() {
    let b = page();
    ev(&b, "var ws = new WebSocket('ws://b/'); ''");
    opened(&b, 1);
    b.take_socket_commands();
    for (args, code) in [("999", "999"), ("1001", "1001"), ("2999", "2999"), ("5000", "5000"), ("undefined, 'r'", "0"), ("NaN", "0"), ("66536", "65535"), ("-3", "0")] {
        let want = format!("InvalidAccessError: Failed to execute 'close' on 'WebSocket': The close code must be either 1000, or between 3000 and 4999. {code} is neither.");
        assert_eq!(attempt(&b, &format!("ws.close({args})")), want, "{args}");
    }
    for reason in ["'x'.repeat(124)", "'\\u00e9'.repeat(62)"] {
        assert_eq!(attempt(&b, &format!("ws.close(1000, {reason})")), "SyntaxError: Failed to execute 'close' on 'WebSocket': The close reason must not be greater than 123 UTF-8 bytes.");
    }
    assert_eq!(b.take_socket_commands(), []);
    assert_eq!(ev(&b, "ws.close(3001, 'x'); ws.close(3002, 'y'); ws.readyState + ''"), "2");
    assert_eq!(b.take_socket_commands(), [SocketCommand::Close { id: 1, code: Some(3001), reason: "x".into() }]);
    ev(&b, "ws = new WebSocket('ws://b/'); ''");
    opened(&b, 2);
    b.take_socket_commands();
    ev(&b, "ws.close(undefined); ''");
    assert_eq!(b.take_socket_commands(), [SocketCommand::Close { id: 2, code: None, reason: String::new() }]);
}

#[test]
fn after_its_own_close_a_page_hears_no_message_and_its_sends_only_count() {
    let b = page();
    ev(&b, &format!("{HEAR} var ws = hear(new WebSocket('ws://b/')); ''"));
    opened(&b, 1);
    ev(&b, "log = []; ws.close(); ws.send('abc\\u00e9'); ws.send(new Uint8Array(4)); ''");
    b.take_socket_commands();
    tell(&b, 1, SocketItem::Text("late".into()));
    assert_eq!(ev(&b, "log.length + ',' + ws.bufferedAmount"), "0,9");
    tell(&b, 1, closed(1005, "", true, false));
    assert_eq!(ev(&b, "ws.send('d'); log.join('|') + ws.bufferedAmount"), "close,3,CloseEvent,true,false,false,true=1005,,true10");
    assert_eq!(b.take_socket_commands(), []);
}

/// Closed while it was connecting: `error`, then `close` with 1006, whatever the connection says.
#[test]
fn closed_before_it_opened() {
    let b = page();
    ev(&b, &format!("{HEAR} var ws = hear(new WebSocket('ws://b/')); ws.close(3005, 'early'); ''"));
    assert_eq!(b.take_socket_commands().len(), 2);
    let want = "error,3,Event,true,false,false,true|close,3,CloseEvent,true,false,false,true=1006,,false";
    // The connection had opened already when the page's close reached it.
    tell(&b, 1, SocketItem::Open { protocol: String::new() });
    assert_eq!(ev(&b, "ws.readyState + log.join()"), "2");
    assert!(matches!(b.take_socket_commands().as_slice(), [SocketCommand::Close { id: 1, .. }]), "it is closed for certain");
    tell(&b, 1, closed(3005, "early", true, false));
    assert_eq!(ev(&b, "log.join('|')"), want);
}

#[test]
fn failed_lost_and_blocked() {
    let b = page();
    let hear = |id: u64, item: SocketItem| {
        ev(&b, &format!("{HEAR} var ws = hear(new WebSocket('ws://b/')); ''"));
        tell(&b, id, item);
        ev(&b, "log.map(function (l) { return l.split(',')[0] + (l.split('=')[1] || ''); }).join() + ws.readyState")
    };
    assert_eq!(hear(1, closed(1006, "", false, true)), "error,close1006,,false3");
    assert_eq!(hear(2, closed(1006, "", false, false)), "close1006,,false3");
    assert_eq!(hear(3, SocketItem::Blocked), "error3");
}

/// A page that sends faster than its server reads: the socket is closed at the cap, not the page's memory spent.
#[test]
fn a_page_cannot_have_more_than_the_cap_waiting() {
    let b = page();
    ev(&b, "var ws = new WebSocket('ws://b/'), other = new WebSocket('ws://b/'); ''");
    opened(&b, 1);
    opened(&b, 2);
    ev(&b, "var big = new ArrayBuffer(100 * 1024 * 1024); ws.send(big); other.send(big); ''");
    b.take_socket_commands();
    assert_eq!(ev(&b, "ws.send(big); [ws.readyState, other.readyState, ws.bufferedAmount === 200 * 1024 * 1024].join()"), "2,1,true");
    assert_eq!(b.take_socket_commands(), [SocketCommand::Close { id: 1, code: None, reason: String::new() }]);
    // What has left makes room.
    tell(&b, 1, SocketItem::Sent(100 * 1024 * 1024));
    assert_eq!(ev(&b, "other.send(big); other.readyState + ''"), "1");
}

/// Page script that replaces the built-ins afterwards changes nothing.
#[test]
fn replaced_built_ins_do_not_reach_a_socket() {
    let b = page();
    ev(
        &b,
        "EventTarget.prototype.addEventListener = EventTarget.prototype.dispatchEvent = function () { throw new Error('mine'); };
         String.prototype.charCodeAt = RegExp.prototype.test = function () { throw new Error('mine'); };
         Blob = null; Object.prototype.code = 7; ''",
    );
    ev(&b, "var log = [], ws = new WebSocket('ws://b/', 'p'); ws.binaryType = 'arraybuffer'; ws.onmessage = function (e) { log.push(e.data.byteLength); }; ws.onclose = function (e) { log.push(e.code); }; ''");
    opened(&b, 1);
    tell(&b, 1, SocketItem::Binary(vec![1, 2]));
    tell(&b, 1, closed(1000, "", true, false));
    assert_eq!(ev(&b, "log.join()"), "2,1000");
}
