//! The frame parser: Chrome 148's verdicts (websocket_cft148.json), and random streams against a second,
//! simpler parser that sees the whole input at once. `fuzz` runs that comparison for as long as asked:
//! `HIWAVE_FUZZ_SECONDS=600 cargo test --release -p rustkit-http --lib websocket::frame_tests::fuzz -- --ignored`.

use super::frame::*;

const MAX: usize = 1 << 20;

fn all(input: &[u8], max: usize) -> (Vec<Event>, Option<Violation>) {
    split(input, max, || usize::MAX)
}

/// Feeds `input` in pieces of the sizes `size` gives.
fn split(mut input: &[u8], max: usize, mut size: impl FnMut() -> usize) -> (Vec<Event>, Option<Violation>) {
    let mut decoder = Decoder::new(max);
    let mut events = Vec::new();
    while !input.is_empty() {
        let (mut piece, rest) = input.split_at(size().clamp(1, input.len()));
        input = rest;
        loop {
            match decoder.next(&mut piece) {
                Ok(Some(event)) => events.push(event),
                Ok(None) => break,
                Err(violation) => return (events, Some(violation)),
            }
            assert!(decoder.buffered() <= max);
        }
        assert!(piece.is_empty(), "None means all of it was taken");
    }
    (events, None)
}

fn server(first: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = client_header(Opcode::Text, payload.len(), [0; 4]);
    out[0] = first;
    out[1] &= 0x7f;
    out.truncate(out.len() - 4);
    out.extend_from_slice(payload);
    out
}

fn text(s: &str) -> Event {
    Event::Text(s.into())
}

#[test]
fn messages_whole_empty_fragmented_and_with_control_frames_between() {
    let input = [
        server(0x81, "hé€😀".as_bytes()),
        server(0x82, &[0, 1, 255]),
        server(0x81, b""),
        server(0x82, b""),
        server(0x01, b"a"),
        server(0x89, b"ping"),
        server(0x00, b"b"),
        server(0x8a, b"pong"),
        server(0x80, b"c"),
        // One character over two fragments.
        server(0x01, &[0xe2]),
        server(0x80, &[0x82, 0xac]),
        server(0x81, &vec![b'x'; 126]),
        server(0x82, &vec![7; 65536]),
        server(0x88, &[3, 232, b'b', b'y', b'e']),
    ]
    .concat();
    let want = vec![
        text("hé€😀"),
        Event::Binary(vec![0, 1, 255]),
        text(""),
        Event::Binary(vec![]),
        Event::Ping(b"ping".to_vec()),
        Event::Pong,
        text("abc"),
        text("€"),
        text(&"x".repeat(126)),
        Event::Binary(vec![7; 65536]),
        Event::Close { code: Some(1000), reason: "bye".into() },
    ];
    assert_eq!(all(&input, MAX), (want.clone(), None));
    assert_eq!(split(&input, MAX, || 1), (want, None));
}

/// Each server mistake: the Close frame Chrome 148 answers it with (its payload, recorded on the wire).
#[test]
fn what_a_server_gets_wrong_is_answered_as_chrome_does() {
    let mut masked = server(0x81, b"x");
    masked[1] |= 0x80;
    masked.splice(2..2, [0; 4]);
    let long16 = vec![0x81, 126, 0, 1, b'x'];
    let long64 = vec![0x81, 127, 0, 0, 0, 0, 0, 0, 0, 1, b'x'];
    let top_bit = vec![0x81, 127, 0x80, 0, 0, 0, 0, 0, 0, 1, b'x'];
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("bad-utf8", server(0x81, &[0x61, 0xff]), "Invalid UTF-8 in text frame"),
        ("bad-utf8-first-fragment", server(0x01, &[0x61, 0xff]), "Invalid UTF-8 in text frame"),
        ("cut-utf8", server(0x81, &[0xe2, 0x82]), "Invalid UTF-8 in text frame"),
        ("masked", masked, "Masked frame from server"),
        ("rsv1", server(0xc1, b"x"), "Invalid reserved bit"),
        ("bad-opcode", server(0x83, b"x"), "Unknown opcode"),
        ("bad-control-opcode", server(0x8b, b"x"), "Unknown opcode"),
        ("long-ping", server(0x89, &[0; 126]), "WebSocket Protocol Error"),
        ("fragmented-ping", server(0x09, b"x"), "WebSocket Protocol Error"),
        ("stray-continuation", server(0x80, b"x"), "Unexpected continuation"),
        ("text-in-fragments", [server(0x01, b"a"), server(0x81, b"b")].concat(), "Previous data frame unfinished"),
        ("long-form-16", long16, "WebSocket Protocol Error"),
        ("long-form-64", long64, "WebSocket Protocol Error"),
        ("len-top-bit", top_bit, "WebSocket Protocol Error"),
        ("close-one-byte", server(0x88, &[3]), ""),
        ("close-1005", server(0x88, &1005u16.to_be_bytes()), ""),
        ("close-1006", server(0x88, &1006u16.to_be_bytes()), ""),
        ("close-1015", server(0x88, &1015u16.to_be_bytes()), ""),
        ("close-bad-utf8", server(0x88, &[3, 232, 0xff]), "Invalid UTF-8 in Close frame"),
    ];
    for (name, input, reason) in cases {
        let (events, violation) = all(&input, MAX);
        assert_eq!(events, [], "{name}");
        assert_eq!(violation.map(Violation::close), Some((1002, reason)), "{name}");
        assert_eq!(split(&input, MAX, || 1).1, violation, "{name}, a byte at a time");
    }
}

#[test]
fn close_frames() {
    let close = |body: &[u8]| all(&server(0x88, body), MAX);
    assert_eq!(close(b"").0, [Event::Close { code: None, reason: String::new() }]);
    for code in [999u16, 1004, 1011, 1016, 2999, 3000, 4999, 5000] {
        assert_eq!(close(&code.to_be_bytes()), (vec![Event::Close { code: Some(code), reason: String::new() }], None));
    }
    let after = [server(0x88, b""), server(0x81, b"late")].concat();
    assert_eq!(all(&after, MAX).1, Some(Violation::DataAfterClose));
}

/// The limit holds over a message's fragments, and is checked on the announced length: nothing is
/// allocated for bytes that never come.
#[test]
fn a_message_over_the_limit_is_refused_before_it_is_held() {
    assert_eq!(all(&server(0x82, &[0; 100]), 100).1, None);
    assert_eq!(all(&server(0x82, &[0; 101]), 100).1, Some(Violation::TooBig));
    let fragments = [server(0x02, &[0; 60]), server(0x80, &[0; 41])].concat();
    assert_eq!(all(&fragments, 100).1, Some(Violation::TooBig));
    let huge = [&[0x82, 127][..], &(i64::MAX as u64).to_be_bytes()].concat();
    assert_eq!(all(&huge, MAX).1, Some(Violation::TooBig));
    let mut decoder = Decoder::new(MAX);
    let announced = [&[0x82, 127][..], &(MAX as u64).to_be_bytes(), b"abc"].concat();
    assert_eq!(decoder.next(&mut announced.as_slice()), Ok(None));
    assert_eq!(decoder.buffered(), 3);
}

#[test]
fn client_frames_are_masked_and_use_the_shortest_length() {
    let head = |n| client_header(Opcode::Binary, n, [1, 2, 3, 4]);
    assert_eq!(head(0), [0x82, 0x80, 1, 2, 3, 4]);
    assert_eq!(head(125), [0x82, 0x80 | 125, 1, 2, 3, 4]);
    assert_eq!(head(126), [0x82, 0xfe, 0, 126, 1, 2, 3, 4]);
    assert_eq!(head(65535), [0x82, 0xfe, 255, 255, 1, 2, 3, 4]);
    assert_eq!(head(65536), [0x82, 0xff, 0, 0, 0, 0, 0, 1, 0, 0, 1, 2, 3, 4]);
    // RFC 6455 §5.7's example.
    let mut hello = *b"Hello";
    mask(&mut hello, [0x37, 0xfa, 0x21, 0x3d], 0);
    assert_eq!(hello, [0x7f, 0x9f, 0x4d, 0x51, 0x58]);
    // In pieces, from where each one starts.
    let (mut whole, mut pieces) = ([9u8; 23], [9u8; 23]);
    mask(&mut whole, [1, 2, 3, 4], 0);
    mask(&mut pieces[..7], [1, 2, 3, 4], 0);
    mask(&mut pieces[7..], [1, 2, 3, 4], 7);
    assert_eq!(whole, pieces);
}

#[test]
fn a_close_reason_is_cut_at_a_character() {
    assert_eq!(close_payload(None, "x"), b"");
    assert_eq!(close_payload(Some(3001), "é"), [0x0b, 0xb9, 0xc3, 0xa9]);
    assert_eq!(close_payload(Some(1000), &"é".repeat(62)).len(), 2 + 122);
}

/// The same rules over the whole input at once, written the plain way.
fn reference(mut input: &[u8], max: usize) -> (Vec<Event>, Option<Violation>) {
    let mut events = Vec::new();
    let mut message: Option<(bool, Vec<u8>)> = None;
    let mut closed = false;
    let end = loop {
        if input.is_empty() {
            break None;
        }
        if closed {
            break Some(Violation::DataAfterClose);
        }
        if input.len() < 2 {
            break None;
        }
        let (fin, rsv, opcode, masked, short) = (input[0] >= 128, (input[0] >> 4) & 7, input[0] & 15, input[1] >= 128, input[1] & 127);
        let (at, len) = match short {
            126 if input.len() < 4 => break None,
            127 if input.len() < 10 => break None,
            126 => (4, u64::from(u16::from_be_bytes([input[2], input[3]]))),
            127 => (10, u64::from_be_bytes(input[2..10].try_into().unwrap())),
            n => (2, u64::from(n)),
        };
        if (at == 4 && len < 126) || (at == 10 && len < 65536) || len >= 1 << 63 {
            break Some(Violation::Protocol);
        }
        if masked {
            break Some(Violation::Masked);
        }
        if rsv != 0 {
            break Some(Violation::ReservedBit);
        }
        let control = opcode >= 8;
        if !matches!(opcode, 0..=2 | 8..=10) {
            break Some(Violation::UnknownOpcode);
        }
        if control && (!fin || len > 125) {
            break Some(Violation::Protocol);
        }
        if opcode == 0 && message.is_none() {
            break Some(Violation::UnexpectedContinuation);
        }
        if (opcode == 1 || opcode == 2) && message.is_some() {
            break Some(Violation::UnfinishedMessage);
        }
        let held = message.as_ref().map_or(0, |m| m.1.len()) as u64;
        if !control && held + len > max as u64 {
            break Some(Violation::TooBig);
        }
        let here = (len as usize).min(input.len() - at);
        let whole = here as u64 == len;
        let payload = &input[at..at + here];
        input = &input[at + here..];
        if !control {
            let (is_text, data) = message.get_or_insert((opcode == 1, Vec::new()));
            data.extend_from_slice(payload);
            if *is_text {
                match std::str::from_utf8(data) {
                    Err(e) if e.error_len().is_some() || (fin && whole) => break Some(Violation::TextUtf8),
                    _ => {}
                }
            }
        }
        if !whole {
            break None;
        }
        match opcode {
            8 => {
                closed = true;
                if payload.is_empty() {
                    events.push(Event::Close { code: None, reason: String::new() });
                    continue;
                }
                if payload.len() == 1 {
                    break Some(Violation::CloseBody);
                }
                let code = u16::from(payload[0]) * 256 + u16::from(payload[1]);
                if [1005, 1006, 1015].contains(&code) {
                    break Some(Violation::CloseBody);
                }
                match String::from_utf8(payload[2..].to_vec()) {
                    Ok(reason) => events.push(Event::Close { code: Some(code), reason }),
                    Err(_) => break Some(Violation::CloseUtf8),
                }
            }
            9 => events.push(Event::Ping(payload.to_vec())),
            10 => events.push(Event::Pong),
            _ if fin => {
                let (is_text, data) = message.take().unwrap();
                events.push(if is_text { Event::Text(String::from_utf8(data).unwrap()) } else { Event::Binary(data) });
            }
            _ => {}
        }
    };
    (events, end)
}

/// xorshift64*: the runs are the same everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 32) % n
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

/// Mostly well-formed frames, some with one thing wrong, some bytes changed, cut or put in.
fn stream(rng: &mut Rng) -> Vec<u8> {
    const WORDS: [&str; 6] = ["", "a", "é", "€uro", "😀", "plain text"];
    let mut out = Vec::new();
    let mut open = false;
    for _ in 0..rng.below(8) {
        let control = rng.below(4) == 0;
        let fin = control || rng.below(3) != 0;
        let opcode = match (control, open) {
            (true, _) => [9, 10, 9, 8][rng.below(4) as usize],
            (false, true) => 0,
            (false, false) => 1 + rng.below(2) as u8,
        };
        if !control {
            open = !fin;
        }
        let mut payload = match rng.below(4) {
            0 => {
                let n = [0, 1, 2, 3, 124, 125, 126, 127, 300, 65535, 65536][rng.below(if control { 6 } else { 11 }) as usize];
                vec![b'x'; n]
            }
            1 => {
                let n = rng.below(20) as usize;
                rng.bytes(n)
            }
            _ => (0..rng.below(6)).map(|_| WORDS[rng.below(6) as usize]).collect::<String>().into_bytes(),
        };
        if opcode == 8 && rng.below(3) != 0 {
            payload.splice(0..0, (995 + rng.below(25) as u16).to_be_bytes());
        }
        out.extend(server(if fin { 0x80 } else { 0 } | opcode, &payload));
    }
    if rng.below(2) == 0 {
        for _ in 0..=rng.below(3) {
            let at = rng.below(out.len() as u64 + 1) as usize;
            // Where frames begin is where a change says most: near the front.
            let at = if rng.below(2) == 0 { at.min(12) } else { at };
            match rng.below(3) {
                0 if at < out.len() => out[at] = rng.next() as u8,
                1 => out.insert(at, rng.next() as u8),
                _ => out.truncate(at.max(1)),
            }
        }
    }
    out
}

fn compare(seed: u64) -> (usize, bool) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let input = if rng.below(10) == 0 {
        let n = rng.below(64) as usize;
        rng.bytes(n)
    } else {
        stream(&mut rng)
    };
    let max = [16, 1000, MAX][rng.below(3) as usize];
    let want = reference(&input, max);
    assert_eq!(all(&input, max), want, "seed {seed}, whole");
    if input.len() < 4096 {
        assert_eq!(split(&input, max, || 1), want, "seed {seed}, a byte at a time");
    }
    let widest = 1 + rng.below(400);
    assert_eq!(split(&input, max, || rng.below(widest) as usize), want, "seed {seed}, random pieces");
    (want.0.len(), want.1.is_some())
}

#[test]
fn any_stream_in_any_pieces_reads_as_the_reference_reads_it() {
    let (mut events, mut violations) = (0, 0);
    for seed in 0..20_000 {
        let (n, wrong) = compare(seed);
        events += n;
        violations += usize::from(wrong);
    }
    // The streams reach both sides of the parser.
    assert!(events > 10_000 && violations > 2_000 && violations < 15_000, "{events} events, {violations} violations");
}

#[test]
#[ignore = "runs for HIWAVE_FUZZ_SECONDS (60)"]
fn fuzz() {
    let seconds = std::env::var("HIWAVE_FUZZ_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
    let began = std::time::Instant::now();
    let mut runs = 0u64;
    while began.elapsed().as_secs() < seconds {
        for _ in 0..1000 {
            compare(start.wrapping_add(runs));
            runs += 1;
        }
    }
    println!("{runs} streams from seed {start}");
}
