//! A response body read as it arrives ([`Client::with_streamed_body`](crate::Client::with_streamed_body)):
//! server-sent events, whose body never ends, cannot wait for the whole of it.
//!
//! Dropping a [`BodyStream`] closes its connection (HTTP/1.1) or resets its stream (HTTP/2). Nothing is
//! read ahead of the caller beyond the transport's own window, so a slow reader slows the server.

use std::io::Write;

use bytes::Bytes;
use http::HeaderMap;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

use crate::{body_cap, decode_content_encoding_capped, HttpError};

/// What a streamed request accepts: every encoding decoded here as its bytes arrive. No zstd, which the
/// whole-body request offers: ruzstd holds back a window (up to 8 MiB) of output until its frame ends, so
/// an event would wait for megabytes of later ones.
pub(crate) const ACCEPT_ENCODING_STREAMED: &str = "gzip, deflate, br";

/// The most bytes one [`BodyStream::chunk`] reads from the connection.
const READ_MAX: usize = 64 * 1024;

/// The longest chunk-size line (with its extensions) or trailer line accepted.
const LINE_MAX: u64 = 16 * 1024;

/// The most one read may decode to: a small compressed read must not become an unbounded allocation.
const DECODED_READ_MAX: usize = 64 * 1024 * 1024;

/// What a decoder has decoded and the caller not yet taken.
#[derive(Default)]
struct Out(Vec<u8>);

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + buf.len() > DECODED_READ_MAX {
            return Err(std::io::Error::other("decoded body grows too fast"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

enum Source {
    Empty,
    /// A body already in hand.
    Held(Bytes),
    H1 { reader: Box<dyn AsyncBufRead + Send + Unpin>, framing: Framing },
    H2(h2::RecvStream),
}

/// Where an HTTP/1.1 body ends (RFC 9112 §6.3).
enum Framing {
    /// Bytes still to come.
    Length(u64),
    /// Bytes still to come of the current chunk; `started` once a chunk was read (its CRLF is due).
    Chunked { left: u64, started: bool },
    /// The connection's end.
    Eof,
}

enum Decoder {
    Identity,
    Gzip(flate2::write::GzDecoder<Out>),
    /// zlib-wrapped or raw, told apart by the first two bytes (both are served as `deflate`).
    DeflateHead(Vec<u8>),
    Zlib(flate2::write::ZlibDecoder<Out>),
    Deflate(flate2::write::DeflateDecoder<Out>),
    Brotli(Box<brotli_decompressor::DecompressorWriter<Out>>),
    /// An encoding with no incremental decoder here (zstd, sent though not asked for): kept to the end,
    /// capped, and decoded there. The headers say which.
    AtEnd(Vec<u8>, HeaderMap),
    /// The encoded data ended; what follows it is ignored, as in a whole body.
    Ended,
}

/// The rest of a response, read chunk by chunk.
pub struct BodyStream {
    source: Source,
    decoder: Decoder,
    done: bool,
    max_whole: Option<usize>,
}

impl std::fmt::Debug for BodyStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BodyStream").field("done", &self.done).finish_non_exhaustive()
    }
}

impl BodyStream {
    pub(crate) fn empty() -> Self {
        BodyStream { source: Source::Empty, decoder: Decoder::Identity, done: true, max_whole: None }
    }

    /// A body already whole (a `data:` URL's), read through the same interface.
    pub fn held(bytes: Bytes) -> Self {
        BodyStream { source: Source::Held(bytes), decoder: Decoder::Identity, done: false, max_whole: None }
    }

    /// The body after an HTTP/1.1 head. `headers` lose what described the encoded bytes.
    pub(crate) fn h1(reader: Box<dyn AsyncBufRead + Send + Unpin>, headers: &mut HeaderMap, max: Option<usize>) -> Self {
        let length = headers.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        let chunked = headers
            .get("transfer-encoding")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
        // The same order as the whole-body reader (`read_body`).
        let framing = match length {
            Some(n) => Framing::Length(n),
            None if chunked => Framing::Chunked { left: 0, started: false },
            None => Framing::Eof,
        };
        BodyStream { source: Source::H1 { reader, framing }, decoder: Decoder::for_headers(headers), done: false, max_whole: max }
    }

    pub(crate) fn h2(recv: h2::RecvStream, headers: &mut HeaderMap, max: Option<usize>) -> Self {
        BodyStream { source: Source::H2(recv), decoder: Decoder::for_headers(headers), done: false, max_whole: max }
    }

    /// The next decoded bytes, as soon as there are any; `None` at the body's end. A body cut off before
    /// the end its framing promised is an error. Not cancel safe: drop the stream with the future.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, HttpError> {
        while !self.done {
            let raw = self.source.read().await.inspect_err(|_| self.done = true)?;
            let out = match raw {
                Some(raw) => self.decoder.write(raw, self.max_whole),
                None => {
                    self.done = true;
                    self.decoder.finish(self.max_whole)
                }
            };
            let out = out.inspect_err(|_| self.done = true)?;
            if !out.is_empty() {
                return Ok(Some(out));
            }
        }
        // The connection goes as soon as its body has ended, not when the caller drops this.
        self.source = Source::Empty;
        Ok(None)
    }
}

impl Source {
    async fn read(&mut self) -> Result<Option<Bytes>, HttpError> {
        match self {
            Source::Empty => Ok(None),
            Source::Held(bytes) => {
                let bytes = std::mem::take(bytes);
                *self = Source::Empty;
                Ok(Some(bytes))
            }
            Source::H1 { reader, framing } => framing.read(reader).await,
            Source::H2(recv) => match recv.data().await {
                None => Ok(None),
                Some(chunk) => {
                    let chunk = chunk.map_err(|e| HttpError::InvalidResponse(format!("h2 body read: {e}")))?;
                    // The window goes back once the caller has the bytes (it asked for them).
                    let _ = recv.flow_control().release_capacity(chunk.len());
                    Ok(Some(chunk))
                }
            },
        }
    }
}

fn cut_off() -> HttpError {
    std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into()
}

/// One line, `None` when the peer closed first. A line over [`LINE_MAX`] is refused.
async fn read_line(reader: &mut (dyn AsyncBufRead + Send + Unpin)) -> Result<Option<String>, HttpError> {
    let mut line = String::new();
    let read = AsyncReadExt::take(reader, LINE_MAX).read_line(&mut line).await?;
    if read as u64 == LINE_MAX && !line.ends_with('\n') {
        return Err(HttpError::InvalidResponse("chunk header line too long".into()));
    }
    Ok((read > 0).then_some(line))
}

impl Framing {
    async fn read(&mut self, reader: &mut Box<dyn AsyncBufRead + Send + Unpin>) -> Result<Option<Bytes>, HttpError> {
        if let Framing::Chunked { left: left @ 0, started } = self {
            if *started {
                // The CRLF after the last chunk's data.
                read_line(reader).await?.ok_or_else(cut_off)?;
            }
            let line = read_line(reader).await?.ok_or_else(cut_off)?;
            let size = line.split(';').next().unwrap_or("").trim();
            *left = u64::from_str_radix(size, 16)
                .map_err(|_| HttpError::InvalidResponse("Invalid chunk size".to_string()))?;
            *started = true;
            if *left == 0 {
                // Trailers are read past, not kept; the connection is not reused.
                return Ok(None);
            }
        }
        let limit = match self {
            Framing::Length(0) => return Ok(None),
            Framing::Length(left) | Framing::Chunked { left, .. } => usize::try_from(*left).unwrap_or(usize::MAX),
            Framing::Eof => usize::MAX,
        };
        let buffered = reader.fill_buf().await?;
        let n = buffered.len().min(limit).min(READ_MAX);
        if n == 0 {
            return match self {
                Framing::Eof => Ok(None),
                _ => Err(cut_off()),
            };
        }
        let out = Bytes::copy_from_slice(&buffered[..n]);
        reader.consume(n);
        if let Framing::Length(left) | Framing::Chunked { left, .. } = self {
            *left -= n as u64;
        }
        Ok(Some(out))
    }
}

impl Decoder {
    /// The decoder the headers ask for. Decoded, they lose `Content-Encoding` and `Content-Length`.
    fn for_headers(headers: &mut HeaderMap) -> Self {
        let encoding = headers
            .get("content-encoding")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let decoder = match encoding.as_str() {
            "gzip" | "x-gzip" => Decoder::Gzip(flate2::write::GzDecoder::new(Out::default())),
            "deflate" => Decoder::DeflateHead(Vec::new()),
            "br" => Decoder::Brotli(Box::new(brotli_decompressor::DecompressorWriter::new(Out::default(), 4096))),
            "zstd" => Decoder::AtEnd(Vec::new(), headers.clone()),
            // None, `identity`, or one we cannot undo (left as sent, as in a whole body).
            _ => return Decoder::Identity,
        };
        headers.remove("content-encoding");
        headers.remove("content-length");
        decoder
    }

    fn write(&mut self, raw: Bytes, max: Option<usize>) -> Result<Bytes, HttpError> {
        if let Decoder::DeflateHead(head) = self {
            head.extend_from_slice(&raw);
            if head.len() < 2 {
                return Ok(Bytes::new());
            }
            // RFC 1950 §2.2: compression method 8, and the two bytes a multiple of 31.
            let zlib = head[0] & 0x0f == 8 && (u16::from(head[0]) << 8 | u16::from(head[1])) % 31 == 0;
            let raw = Bytes::from(std::mem::take(head));
            *self = if zlib {
                Decoder::Zlib(flate2::write::ZlibDecoder::new(Out::default()))
            } else {
                Decoder::Deflate(flate2::write::DeflateDecoder::new(Out::default()))
            };
            return self.write(raw, max);
        }
        let ended = match self {
            Decoder::Identity => return Ok(raw),
            Decoder::Ended | Decoder::DeflateHead(_) => return Ok(Bytes::new()),
            Decoder::AtEnd(kept, _) => {
                if kept.len() + raw.len() > body_cap(max) {
                    return Err(HttpError::BodyTooLarge(body_cap(max)));
                }
                kept.extend_from_slice(&raw);
                return Ok(Bytes::new());
            }
            Decoder::Gzip(d) => feed(d, &raw),
            Decoder::Zlib(d) => feed(d, &raw),
            Decoder::Deflate(d) => feed(d, &raw),
            Decoder::Brotli(d) => feed(&mut **d, &raw),
        }
        .map_err(|e| HttpError::InvalidResponse(format!("Content-Encoding: {e}")))?;
        let out = match self {
            Decoder::Gzip(d) => std::mem::take(&mut d.get_mut().0),
            Decoder::Zlib(d) => std::mem::take(&mut d.get_mut().0),
            Decoder::Deflate(d) => std::mem::take(&mut d.get_mut().0),
            Decoder::Brotli(d) => std::mem::take(&mut d.get_mut().0),
            _ => Vec::new(),
        };
        if ended {
            *self = Decoder::Ended;
        }
        Ok(Bytes::from(out))
    }

    /// The source ended. What an incremental decoder had decoded is already out.
    fn finish(&mut self, max: Option<usize>) -> Result<Bytes, HttpError> {
        match std::mem::replace(self, Decoder::Ended) {
            Decoder::AtEnd(kept, mut headers) => decode_content_encoding_capped(Bytes::from(kept), &mut headers, max),
            _ => Ok(Bytes::new()),
        }
    }
}

/// Write all of `raw`, then flush what it decoded to. `true` once the encoded data has ended.
fn feed<W: Write>(decoder: &mut W, mut raw: &[u8]) -> std::io::Result<bool> {
    while !raw.is_empty() {
        match decoder.write(raw)? {
            0 => {
                decoder.flush()?;
                return Ok(true);
            }
            n => raw = &raw[n..],
        }
    }
    decoder.flush()?;
    Ok(false)
}
