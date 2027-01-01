# The network runtime: requests go on while a page's script runs

`crates/rustkit-http/src/network.rs`. Tests: `rustkit-http`'s `network_tests`, `rustkit-engine`'s
`requests_go_on_tests`.

## What runs where

There is one network runtime for the process (`rustkit-net`, two to four threads). Every shared connection
belongs to it, and a request goes on there while the page's own thread is busy.

| On the network runtime | Where the request was made |
| --- | --- |
| name lookup, connecting, TLS, the HTTP/2 driver | shield and interceptors, cache, integrity |
| one request and its whole answer (`Client::exchange`) | cookies out and in, for each hop |
| the limit on silence (`ClientConfig2::timeout`) | redirects, and the CORS and Referer rules of each hop |
| undoing a `Content-Encoding` | a request with a body sink, except for connecting |

The cut is `Client::send_once`: one hop goes over, and one answer comes back. The decisions before and
after it are made in the order they were always made in. Work that is on the runtime already is not
handed over again.

**A body sink** (a download, a navigation's document) may wait for the user or for a disk. A network
thread must not, so the exchange of such a request stays with its caller, and only the connecting goes
over. Cookies are kept at the head as before, and the window of an HTTP/2 stream opens as the sink takes
the bytes.

**What is handed over** is what the work would otherwise read from the caller's thread or task:

- the exchange the connecting is part of (`exchange::CURRENT`), which notes when a byte last moved;
- the log's subscriber (`tracing`), which a test may set for one thread;
- in tests, the override of the platform roots (`ROOTS_OVERRIDE`).

Address policy, resolver, cookie jar, limits and user agent are fields of the `Client`, which goes along
whole. A new thread-local that this code reads has to be added in `network::run`.

## Ends

- Dropping the caller's future aborts the work: an HTTP/2 stream is reset, an HTTP/1.1 connection closed.
  Cookies are kept by the caller, so a dropped request keeps none.
- An answer that came while the caller's thread was held is still the answer. The limit on silence is
  counted on the network's side, and the caller looks for the answer before it looks at a clock.
- A panic goes on in the caller, as if the work had run there (PAGE-RECOVERY).
- The runtime is never ended; what is under way ends with the process.

## Not changed

Which requests may share a connection (scheme, host, port and address policy, in one pool for all tabs);
a WebSocket's own connection; the largest body; which requests are sent again after an error.
