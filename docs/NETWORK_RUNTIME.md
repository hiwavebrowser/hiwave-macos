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

`network::run` boxes the work. A future is as large as all that is inside it, and those of a page's load, which
have a request inside, are made anew for each of its scripts.

## Ends

- Dropping the caller's future aborts the work: an HTTP/2 stream is reset, an HTTP/1.1 connection closed.
  Cookies are kept by the caller, so a dropped request keeps none.
- An answer that came while the caller's thread was held is still the answer. The limit on silence is
  counted on the network's side, and the caller looks for the answer before it looks at a clock.
- A panic goes on in the caller, as if the work had run there (PAGE-RECOVERY).
- The runtime is never ended; what is under way ends with the process.

## Dead connections

`crates/rustkit-http/src/session.rs`. Tests: `session_tests`.

- A request on an HTTP/2 connection on which nothing came in for 10 s goes out with a PING, as in Chrome.
  Nothing at all within 10 s more, and the connection is closed. A GET, HEAD or OPTIONS goes out with the
  PING; any other method waits for the first sign of life, so it is not written to a dead connection.
  A socket that was full and takes bytes again is a sign of life too: a PING waits behind an upload. Linux
  says so only when about a third of the socket's buffer is free. With a large buffer, on a slow line, to a
  server that says nothing while it reads, that can be longer than 10 s, and the connection is closed.
- A connection takes no new requests once a request on it waited for its whole limit and nothing came in
  for about as long, on any stream.
- A connection on which nothing came in for two minutes gets no new requests. A request on it does not
  count, and time the computer slept does, here and for the PING: of the clock for limits and the time
  of day the larger answer counts.
- An idle HTTP/1.1 connection that the server closed is seen before a request is written to it.
- A connection is taken out of the pool by identity: another for the same origin stays.

A request is sent once more, and never twice more, on a new connection:

| What happened | Which methods |
| --- | --- |
| no byte of it was handed to the socket (HTTP/2: its stream was never opened) | all |
| REFUSED_STREAM, or a GOAWAY whose last stream is before it | all |
| a connection that had served others ended, and nothing of an answer had come | GET, HEAD, OPTIONS |
| a timeout, or anything else | none |

**A sink that waits** before it takes a body leaves its HTTP/2 stream full, up to 6 MiB. While it waits
the connection's window is larger by as much, for up to 16 such streams, so the others go on.

## Not changed

Which requests may share a connection (scheme, host, port and address policy, in one pool for all tabs);
a WebSocket's own connection; the largest body.
