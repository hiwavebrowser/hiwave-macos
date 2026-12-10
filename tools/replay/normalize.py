"""URL normalisation shared by the replay server and the trace diff.

Method is uppercased by callers. A URL loses its fragment and userinfo,
lowercases its scheme and host, drops a default port, and sorts its query
pairs. Next.js's `_rsc` cache-buster and YouTube's segment-request `cpn` keep their
names and lose their values.
The path is kept as written, including a trailing slash.
"""

from urllib.parse import parse_qsl, urlencode, urlparse, urlunparse


def normalize_url(url: str) -> str:
    raw = (url or "").strip()
    if not raw:
        return raw
    parts = urlparse(raw)
    if not parts.scheme or not parts.hostname:
        return raw.split("#", 1)[0]
    scheme = parts.scheme.lower()
    host = parts.hostname.lower()
    port = parts.port
    if port and not ((scheme == "http" and port == 80) or (scheme == "https" and port == 443)):
        netloc = f"{host}:{port}"
    else:
        netloc = host
    path = parts.path or "/"
    # Next.js's `_rsc` value is a hash of the request's router headers (prefetch, segment, state
    # tree, Next-Url) and differs between runs and browsers, so its value is dropped. The marker
    # stays, so an RSC fetch never shares a key with the document at the same path. Entries that
    # still share a key are picked by the live request's headers (server.HarArchive.take).
    # YouTube's segment requests (googlevideo.com /videoplayback) carry `cpn`, the client
    # playback nonce: random per load, so a replay of a /watch recording asks with another.
    # Its value is dropped there too; `rn` (the request's number in the playback) still
    # tells the segment requests apart.
    nonce = host.endswith(".googlevideo.com") and path == "/videoplayback"
    pairs = [
        (k, "" if k == "_rsc" or (nonce and k == "cpn") else v)
        for k, v in parse_qsl(parts.query, keep_blank_values=True)
    ]
    pairs.sort()
    query = urlencode(pairs)
    return urlunparse((scheme, netloc, path, "", query, ""))
