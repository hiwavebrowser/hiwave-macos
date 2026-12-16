# STREAMING-DECODE: design

Status: design only. The code follows after review.

## Today (develop)

- h1 `read_body` and the h2 `collected` loop buffer the whole encoded body.
- Then `decode_content_encoding_capped` decodes it in one pass: gzip, deflate (zlib, then raw), or br.
- `rustkit-net::ResponseBody::Stream` exists, but nothing builds it.
- The engine reads the page with `html_text()`, then runs `Document::parse_html_scripted(&str)` on the whole document.
- So the parser cannot start before the last byte arrives, whatever the decoder does.

## Plan

1. A new `rustkit-http/src/decode.rs` with a push decoder. Its variants are Identity, Gzip, Deflate and Br, built from flate2's `write::{MultiGzDecoder, ZlibDecoder, DeflateDecoder}` and brotli's `DecompressorWriter`. It exposes `push(&[u8])` and `finish()`. Zstd joins once #1944 lands, as a separate small PR, with the same 8 MiB window cap. This PR does not stack on #1944.
2. Caps:
   - A counting sink returns `BodyTooLarge(max)` as soon as decoded output passes `max`. That is the same error as today, only raised earlier.
   - The encoded cap in `read_body` and h2 is unchanged.
3. Errors keep today's meaning and strings:
   - A decode error after some output: a warning, and the prefix is kept.
   - A decode error before any output: `InvalidResponse("Content-Encoding {enc}: {e}")`.
   - Deflate keeps encoded bytes until the first output. If zlib fails before any output, the decoder replays those bytes as raw deflate, exactly as the fallback does today.
4. `read_body` and the h2 loop feed each received chunk to the decoder, so decoding overlaps receiving. The buffered `send_request` collects the decoded output, so callers see the same `Response`, and `encoded_len` and the header removals stay the same.
5. Equivalence proof is a differential test. It runs today's whole-body decoder against the push decoder with 1-byte, fixed and random splits. The inputs are the fixture corpus plus truncated, oversized and garbage bodies. It compares bytes or error, and a mutated comparison is shown red first.
6. Consumer: an opt-in `send_request_streaming` sends decoded chunks over the existing `ResponseBody::Stream`. `bytes()` and `html_text()` drain it, so no caller changes.
7. Limit:
   - The parser is whole-document, so parser start moves only by the decode tail: decode time minus the overlap with receiving. Expect milliseconds per large page, not a step change.
   - The real first-bytes win needs an incremental parser, which is a separate row (INCREMENTAL-PARSE). It is not in this PR.
8. Counters per document, from the request start: `first_encoded_byte`, `first_decoded_byte`, `last_decoded_byte` and `parse_start`.
9. Measurement:
   - Pages: the 3 largest board HTML documents by encoded size, from the board HARs on aftermath.
   - Method: replay, develop vs branch. The counters are the result. Wall-clock is report-only, as paired runs.
   - Chrome 148.0.7778.216 reference first, on the same replay: `responseStart`, `responseEnd` and `domLoading`.
10. Tier full. Tests: rustkit-http and rustkit-net suites, plus the engine navigation filter, all on aftermath lanes.
