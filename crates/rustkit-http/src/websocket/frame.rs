//! WebSocket framing (RFC 6455 §5), without IO: bytes from the server in, events out.
//!
//! The server is not trusted. Nothing is allocated for a length it only announces; a message is bounded
//! by the caller's limit before its bytes are kept; text is checked as it arrives. What fails, and what
//! the client then says in its Close frame, is Chrome 148's (docs/diagnostics/2026-12-21/websocket_cft148.json).

/// Payload of a control frame (§5.5).
pub const MAX_CONTROL_PAYLOAD: usize = 125;
/// A client frame's header: two bytes, eight of length, four of mask.
const MAX_HEADER: usize = 14;

const CONTINUATION: u8 = 0;
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    /// `code` is `None` for a Close frame without a body.
    Close { code: Option<u16>, reason: String },
}

/// What a server did wrong. The connection is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Violation {
    Masked,
    ReservedBit,
    UnknownOpcode,
    /// A length in a longer form than it needs, or a control frame that is long or fragmented.
    Protocol,
    UnexpectedContinuation,
    UnfinishedMessage,
    TextUtf8,
    CloseUtf8,
    CloseBody,
    DataAfterClose,
    /// Over the caller's limit.
    TooBig,
}

impl Violation {
    /// The status code and reason of the Close frame that answers it.
    pub fn close(self) -> (u16, &'static str) {
        match self {
            Violation::Masked => (1002, "Masked frame from server"),
            Violation::ReservedBit => (1002, "Invalid reserved bit"),
            Violation::UnknownOpcode => (1002, "Unknown opcode"),
            Violation::Protocol => (1002, "WebSocket Protocol Error"),
            Violation::UnexpectedContinuation => (1002, "Unexpected continuation"),
            Violation::UnfinishedMessage => (1002, "Previous data frame unfinished"),
            Violation::TextUtf8 => (1002, "Invalid UTF-8 in text frame"),
            Violation::CloseUtf8 => (1002, "Invalid UTF-8 in Close frame"),
            Violation::CloseBody | Violation::DataAfterClose => (1002, ""),
            Violation::TooBig => (1009, "Message too big"),
        }
    }
}

struct Message {
    text: bool,
    data: Vec<u8>,
    /// Bytes from the start known to be whole UTF-8 characters.
    checked: usize,
}

impl Message {
    fn append(&mut self, bytes: &[u8]) -> Result<(), Violation> {
        self.data.extend_from_slice(bytes);
        if !self.text {
            return Ok(());
        }
        match std::str::from_utf8(self.data.get(self.checked..).unwrap_or_default()) {
            Ok(s) => self.checked += s.len(),
            // Cut inside a character: the rest may come.
            Err(e) if e.error_len().is_none() => self.checked += e.valid_up_to(),
            Err(_) => return Err(Violation::TextUtf8),
        }
        Ok(())
    }

    fn finish(self) -> Result<Event, Violation> {
        if self.text {
            String::from_utf8(self.data).map(Event::Text).map_err(|_| Violation::TextUtf8)
        } else {
            Ok(Event::Binary(self.data))
        }
    }
}

struct Payload {
    opcode: u8,
    fin: bool,
    left: u64,
}

pub struct Decoder {
    max_message: usize,
    head: Vec<u8>,
    payload: Option<Payload>,
    control: Vec<u8>,
    message: Option<Message>,
    closed: bool,
}

impl Decoder {
    pub fn new(max_message: usize) -> Self {
        Decoder { max_message, head: Vec::with_capacity(MAX_HEADER), payload: None, control: Vec::new(), message: None, closed: false }
    }

    /// Bytes held for a message not yet whole.
    pub fn buffered(&self) -> usize {
        self.message.as_ref().map_or(0, |m| m.data.len())
    }

    /// Takes bytes off the front of `input` up to the next event. `None`: all were taken.
    pub fn next(&mut self, input: &mut &[u8]) -> Result<Option<Event>, Violation> {
        while !input.is_empty() {
            if self.closed {
                return Err(Violation::DataAfterClose);
            }
            if self.payload.is_none() {
                self.payload = self.header(input)?;
            }
            let Some(mut payload) = self.payload.take() else { return Ok(None) };
            let n = usize::try_from(payload.left).unwrap_or(usize::MAX).min(input.len());
            let (bytes, rest) = input.split_at(n);
            *input = rest;
            payload.left -= n as u64;
            if payload.opcode >= CLOSE {
                self.control.extend_from_slice(bytes);
            } else if let Some(message) = self.message.as_mut() {
                message.append(bytes)?;
            }
            if payload.left > 0 {
                self.payload = Some(payload);
                return Ok(None);
            }
            if let Some(event) = self.frame_end(&payload)? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    /// The next frame's header, once all of it is here.
    fn header(&mut self, input: &mut &[u8]) -> Result<Option<Payload>, Violation> {
        loop {
            let need = match self.head.get(1).map(|b| b & 0x7f) {
                None => 2,
                Some(126) => 4,
                Some(127) => 10,
                Some(_) => 2,
            };
            if self.head.len() == need {
                break;
            }
            let Some((byte, rest)) = input.split_first() else { return Ok(None) };
            self.head.push(*byte);
            *input = rest;
        }
        let head = std::mem::take(&mut self.head);
        let (first, second) = (head[0], head[1]);
        let (opcode, fin) = (first & 0x0f, first & 0x80 != 0);
        let extended = head[2..].iter().fold(0u64, |n, b| (n << 8) | u64::from(*b));
        let left = match second & 0x7f {
            126 if extended < 126 => return Err(Violation::Protocol),
            127 if extended <= 0xffff || extended > i64::MAX as u64 => return Err(Violation::Protocol),
            126 | 127 => extended,
            short => u64::from(short),
        };
        if second & 0x80 != 0 {
            return Err(Violation::Masked);
        }
        if first & 0x70 != 0 {
            return Err(Violation::ReservedBit);
        }
        match opcode {
            CONTINUATION if self.message.is_none() => return Err(Violation::UnexpectedContinuation),
            TEXT | BINARY if self.message.is_some() => return Err(Violation::UnfinishedMessage),
            TEXT | BINARY => self.message = Some(Message { text: opcode == TEXT, data: Vec::new(), checked: 0 }),
            CONTINUATION => {}
            CLOSE | PING | PONG if !fin || left > MAX_CONTROL_PAYLOAD as u64 => return Err(Violation::Protocol),
            CLOSE | PING | PONG => {}
            _ => return Err(Violation::UnknownOpcode),
        }
        // Before any of the payload is kept.
        if opcode < CLOSE && left.saturating_add(self.buffered() as u64) > self.max_message as u64 {
            return Err(Violation::TooBig);
        }
        self.head = head;
        self.head.clear();
        Ok(Some(Payload { opcode, fin, left }))
    }

    fn frame_end(&mut self, frame: &Payload) -> Result<Option<Event>, Violation> {
        match frame.opcode {
            PING => Ok(Some(Event::Ping(std::mem::take(&mut self.control)))),
            PONG => {
                self.control.clear();
                Ok(Some(Event::Pong))
            }
            CLOSE => {
                self.closed = true;
                close_body(&std::mem::take(&mut self.control)).map(Some)
            }
            _ if frame.fin => self.message.take().map(Message::finish).transpose(),
            _ => Ok(None),
        }
    }
}

fn close_body(body: &[u8]) -> Result<Event, Violation> {
    let (code, reason) = match body {
        [] => return Ok(Event::Close { code: None, reason: String::new() }),
        [a, b, reason @ ..] => (u16::from_be_bytes([*a, *b]), reason),
        _ => return Err(Violation::CloseBody),
    };
    // Reserved for "none was sent", "no close at all" and "TLS failed": never on the wire. Any other
    // number is taken, as Chrome does.
    if matches!(code, 1005 | 1006 | 1015) {
        return Err(Violation::CloseBody);
    }
    let reason = std::str::from_utf8(reason).map_err(|_| Violation::CloseUtf8)?;
    Ok(Event::Close { code: Some(code), reason: reason.to_string() })
}

/// What a client sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opcode {
    Text,
    Binary,
    Close,
    Pong,
}

/// A client frame's header, the whole message in one frame. The payload follows, through [`mask`].
pub fn client_header(opcode: Opcode, len: usize, key: [u8; 4]) -> Vec<u8> {
    let opcode = match opcode {
        Opcode::Text => TEXT,
        Opcode::Binary => BINARY,
        Opcode::Close => CLOSE,
        Opcode::Pong => PONG,
    };
    let mut head = Vec::with_capacity(MAX_HEADER);
    head.push(0x80 | opcode);
    match (u8::try_from(len), u16::try_from(len)) {
        (Ok(n), _) if n < 126 => head.push(0x80 | n),
        (_, Ok(n)) => {
            head.push(0x80 | 126);
            head.extend_from_slice(&n.to_be_bytes());
        }
        _ => {
            head.push(0x80 | 127);
            head.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
    head.extend_from_slice(&key);
    head
}

/// Mask `bytes`, which start `at` bytes into the payload (§5.3). Its own inverse.
pub fn mask(bytes: &mut [u8], key: [u8; 4], at: usize) {
    for (byte, key) in bytes.iter_mut().zip(key.iter().cycle().skip(at % 4)) {
        *byte ^= key;
    }
}

/// A Close frame's body. The reason is cut to what a control frame holds, at a character.
pub fn close_payload(code: Option<u16>, reason: &str) -> Vec<u8> {
    let Some(code) = code else { return Vec::new() };
    let mut end = reason.len().min(MAX_CONTROL_PAYLOAD - 2);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    let mut body = code.to_be_bytes().to_vec();
    body.extend_from_slice(&reason.as_bytes()[..end]);
    body
}
