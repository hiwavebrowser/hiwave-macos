//! The `text/event-stream` format (HTML §9.2.6): bytes in, in any split, events out.

use std::time::Duration;

/// The most bytes one event (its unfinished line, data and fields) may hold. Chrome sets no limit; past
/// this one the stream fails rather than grow without end.
pub const MAX_EVENT_BYTES: usize = 16 * 1024 * 1024;

/// The reconnection time until a stream sets one (Chrome 148).
pub const DEFAULT_RETRY: Duration = Duration::from_secs(3);

/// One event a stream dispatched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEvent {
    /// The `event` field; `message` when it was absent or empty.
    pub kind: String,
    pub data: String,
    /// The stream's last event ID when this one was dispatched.
    pub last_event_id: String,
}

/// An event held more than [`MAX_EVENT_BYTES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventTooLarge;

#[derive(Debug, Default)]
pub struct EventStreamParser {
    line: Vec<u8>,
    /// The last byte was a CR: an LF right after it belongs to the same line end.
    after_cr: bool,
    /// The first line was read (a byte order mark is only looked for there).
    started: bool,
    kind: String,
    data: String,
    /// The `id` field's value, the last event ID once its event ends.
    id: String,
    last_event_id: String,
    retry: Option<Duration>,
}

impl EventStreamParser {
    /// A parser for a (re)connection, which goes on from the source's last event ID.
    pub fn new(last_event_id: String) -> Self {
        EventStreamParser { id: last_event_id.clone(), last_event_id, ..Default::default() }
    }

    /// The last event ID as of the last event that ended (one with no data counts).
    pub fn last_event_id(&self) -> &str {
        &self.last_event_id
    }

    /// The reconnection time the stream set since the last call.
    pub fn take_retry(&mut self) -> Option<Duration> {
        self.retry.take()
    }

    /// Parse `bytes`, the next of the stream. The events they complete go to `out`; what is left stays for
    /// the next call (an event the stream ends in the middle of is never dispatched).
    pub fn push(&mut self, mut bytes: &[u8], out: &mut Vec<ServerEvent>) -> Result<(), EventTooLarge> {
        while let Some((&first, _)) = bytes.split_first() {
            if std::mem::take(&mut self.after_cr) && first == b'\n' {
                bytes = &bytes[1..];
                continue;
            }
            let end = bytes.iter().position(|b| matches!(b, b'\r' | b'\n'));
            let part = &bytes[..end.unwrap_or(bytes.len())];
            if self.line.len() + self.data.len() + part.len() > MAX_EVENT_BYTES {
                return Err(EventTooLarge);
            }
            self.line.extend_from_slice(part);
            let Some(end) = end else { break };
            self.after_cr = bytes[end] == b'\r';
            bytes = &bytes[end + 1..];
            let line = std::mem::take(&mut self.line);
            self.end_line(&line, out);
        }
        Ok(())
    }

    fn end_line(&mut self, mut line: &[u8], out: &mut Vec<ServerEvent>) {
        if !std::mem::replace(&mut self.started, true) {
            line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
        }
        if line.is_empty() {
            return self.dispatch(out);
        }
        // A line end is ASCII, so no character spans two lines: decoding by line is decoding the stream.
        let line = String::from_utf8_lossy(line);
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (&*line, ""),
        };
        match field {
            "event" => self.kind = value.to_string(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "id" if !value.contains('\0') => self.id = value.to_string(),
            "retry" => self.set_retry(value),
            _ => {} // A comment (an empty field name), or a field nobody knows.
        }
    }

    fn set_retry(&mut self, value: &str) {
        if value.is_empty() {
            // Back to the default (Chrome 148; the standard ignores the field).
            self.retry = Some(DEFAULT_RETRY);
        } else if value.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(ms) = value.parse() {
                self.retry = Some(Duration::from_millis(ms));
            }
        }
    }

    fn dispatch(&mut self, out: &mut Vec<ServerEvent>) {
        self.last_event_id.clone_from(&self.id);
        let kind = std::mem::take(&mut self.kind);
        let mut data = std::mem::take(&mut self.data);
        if data.pop().is_none() {
            return; // No data field: no event.
        }
        out.push(ServerEvent {
            kind: if kind.is_empty() { "message".into() } else { kind },
            data,
            last_event_id: self.last_event_id.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every event of `stream` and the last event ID it leaves, the same for every split of the bytes.
    fn parse(stream: &[u8]) -> (Vec<(String, String, String)>, String, Option<u64>) {
        let run = |sizes: &[usize]| {
            let mut parser = EventStreamParser::new(String::new());
            let (mut out, mut rest, mut i) = (Vec::new(), stream, 0);
            while !rest.is_empty() {
                let n = sizes[i % sizes.len()].min(rest.len());
                parser.push(&rest[..n], &mut out).unwrap();
                rest = &rest[n..];
                i += 1;
            }
            let events = out.into_iter().map(|e| (e.kind, e.data, e.last_event_id)).collect::<Vec<_>>();
            (events, parser.last_event_id().to_string(), parser.take_retry().map(|d| d.as_millis() as u64))
        };
        let whole = run(&[usize::MAX]);
        for sizes in [&[1][..], &[2], &[3, 1], &[7, 2]] {
            assert_eq!(run(sizes), whole, "split {sizes:?}");
        }
        whole
    }

    fn datas(stream: &str) -> Vec<String> {
        parse(stream.as_bytes()).0.into_iter().map(|e| e.1).collect()
    }

    #[test]
    fn lines_end_in_lf_cr_or_both() {
        assert_eq!(datas("data: a\n\ndata: b\r\rdata: c\r\n\r\ndata:d\r\n\n"), ["a", "b", "c", "d"]);
        // CR LF is one end: the LF does not start an empty line that would end the event.
        assert_eq!(datas("data: a\r\ndata: b\r\n\r\n"), ["a\nb"]);
    }

    #[test]
    fn data_lines_join_and_one_leading_space_goes() {
        assert_eq!(datas("data:  a\ndata:b\ndata\ndata:\n\n"), [" a\nb\n\n"]);
        // An empty data field is an event; no data field is none.
        assert_eq!(datas("data\n\nevent: x\n\ndata:\n\n: comment\n\n"), ["", ""]);
    }

    #[test]
    fn an_unfinished_event_is_dropped() {
        assert_eq!(datas("data: a\n\ndata: b\n"), ["a"]);
        assert_eq!(datas("data: a\n\ndata: b"), ["a"]);
    }

    #[test]
    fn the_event_field_names_one_event() {
        let (events, _, _) = parse(b"event: t\ndata: 1\n\ndata: 2\n\nevent: t\nevent:\ndata: 3\n\nevent: u\n\ndata: 4\n\n");
        let kinds: Vec<_> = events.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(kinds, ["t", "message", "message", "message"]);
    }

    #[test]
    fn ids_stay_until_reset_and_only_count_once_their_event_ends() {
        let (events, last, _) = parse("id: 1\ndata: a\n\ndata: b\n\nid\ndata: c\n\nid: é\n\nid: 2\ndata: d\n".as_bytes());
        let ids: Vec<_> = events.iter().map(|e| e.2.as_str()).collect();
        assert_eq!(ids, ["1", "1", ""]);
        assert_eq!(last, "é", "an event without data still sets it; one cut off does not");
        let (events, _, _) = parse(b"id: 1\nid: 2\0\ndata: a\n\n");
        assert_eq!(events[0].2, "1", "an id with a NUL is ignored");
    }

    #[test]
    fn retry_takes_digits_only() {
        for (value, want) in [("1500", Some(1500)), ("0", Some(0)), ("", Some(3000)), ("1.5", None), ("-1", None), ("10x", None), ("+5", None), ("99999999999999999999999", None)] {
            assert_eq!(parse(format!("retry: {value}\n").as_bytes()).2, want, "{value:?}");
        }
    }

    #[test]
    fn one_byte_order_mark_at_the_start_goes() {
        assert_eq!(datas("\u{feff}data: a\n\n\u{feff}data: b\n\ndata: c\n\n"), ["a", "c"]);
        assert_eq!(datas("\u{feff}\u{feff}data: a\n\n"), Vec::<String>::new());
    }

    #[test]
    fn text_is_utf8_whatever_it_holds() {
        let (events, _, _) = parse(b"data: \xc3\xa9\xff\xe2\x82\ndata: \0ok\n\n");
        assert_eq!(events[0].1, "é\u{fffd}\u{fffd}\n\0ok");
    }

    #[test]
    fn an_event_past_the_cap_fails_and_many_small_ones_do_not() {
        let mut parser = EventStreamParser::new(String::new());
        let mut out = Vec::new();
        let piece = vec![b'x'; 1 << 20];
        parser.push(b"data:", &mut out).unwrap();
        let failed = (0..17).find_map(|_| parser.push(&piece, &mut out).err());
        assert_eq!(failed, Some(EventTooLarge));
        // Split over data lines it counts the same.
        let mut parser = EventStreamParser::new(String::new());
        let line = [b"data:".as_slice(), &piece, b"\n"].concat();
        assert!((0..17).any(|_| parser.push(&line, &mut out).is_err()));
        let mut parser = EventStreamParser::new(String::new());
        let event = [line.as_slice(), b"\n"].concat();
        for _ in 0..20 {
            parser.push(&event, &mut out).unwrap();
        }
        assert_eq!(out.len(), 20);
    }

    #[test]
    fn a_reconnection_keeps_the_id() {
        let mut parser = EventStreamParser::new("7".into());
        let mut out = Vec::new();
        parser.push(b"data: a\n\n", &mut out).unwrap();
        assert_eq!(out[0].last_event_id, "7");
    }
}
