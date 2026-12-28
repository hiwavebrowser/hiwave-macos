//! The last log lines, in fixed memory the signal handler can read: atomics only, no lock.
//! Every byte stored has been through [`crate::redact`] already.

use std::fmt::{self, Write};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

use crate::redact::OwnWords;

const LINES: usize = 60;
const WIDTH: usize = 240;

struct Slot {
    len: AtomicU32,
    bytes: [AtomicU8; WIDTH],
}

static RING: [Slot; LINES] =
    [const { Slot { len: AtomicU32::new(0), bytes: [const { AtomicU8::new(0) }; WIDTH] } }; LINES];
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A line being built, cut at [`WIDTH`] on a character boundary.
struct Line {
    buf: [u8; WIDTH],
    len: usize,
    full: bool,
}

impl fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.full {
            return Ok(());
        }
        let mut take = s.len().min(WIDTH - self.len);
        self.full = take < s.len();
        while !s.is_char_boundary(take) {
            take -= 1;
        }
        self.buf[self.len..self.len + take].copy_from_slice(&s.as_bytes()[..take]);
        self.len += take;
        Ok(())
    }
}

fn keep(line: &Line) {
    let slot = &RING[(NEXT.fetch_add(1, Ordering::Relaxed) % LINES as u64) as usize];
    // A reader in between sees an empty line, not half of two.
    slot.len.store(0, Ordering::Release);
    for (to, from) in slot.bytes.iter().zip(&line.buf[..line.len]) {
        to.store(if *from == b'\n' { b' ' } else { *from }, Ordering::Relaxed);
    }
    slot.len.store(line.len as u32, Ordering::Release);
}

/// Each kept line, oldest first, handed to `each`. No allocation and no lock.
pub(crate) fn for_each(mut each: impl FnMut(&[u8])) {
    let next = NEXT.load(Ordering::Acquire);
    for n in next.saturating_sub(LINES as u64)..next {
        let slot = &RING[(n % LINES as u64) as usize];
        let len = (slot.len.load(Ordering::Acquire) as usize).min(WIDTH);
        let mut line = [0u8; WIDTH];
        for (to, from) in line.iter_mut().zip(&slot.bytes[..len]) {
            *to = from.load(Ordering::Relaxed);
        }
        each(&line[..len]);
    }
}

pub(crate) fn text() -> String {
    let mut out = String::new();
    for_each(|line| {
        out.push_str(&String::from_utf8_lossy(line));
        out.push('\n');
    });
    if out.is_empty() {
        out.push_str("(none)\n");
    }
    out
}

/// A `tracing` layer that keeps the last lines for a crash report.
pub struct LogTail;

impl<S: Subscriber> Layer<S> for LogTail {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut line = Line { buf: [0; WIDTH], len: 0, full: false };
        let [_, _, _, h, m, s] = crate::time::civil(crate::time::now());
        let meta = event.metadata();
        let _ = write!(line, "{h:02}:{m:02}:{s:02} {} {}:", meta.level(), meta.target());
        event.record(&mut Fields(&mut line));
        keep(&line);
    }
}

struct Fields<'a>(&'a mut Line);

impl Fields<'_> {
    fn text(&mut self, field: &Field, value: fmt::Arguments<'_>) {
        // Where a `log` record came from: paths, kept out as in backtraces.
        if field.name().starts_with("log.") {
            return;
        }
        let _ = match field.name() {
            "message" => self.0.write_str(" "),
            name => write!(self.0, " {name}="),
        };
        let _ = if crate::full() { self.0.write_fmt(value) } else { OwnWords::new(self.0).write_fmt(value) };
    }

    fn plain(&mut self, field: &Field, value: fmt::Arguments<'_>) {
        if !field.name().starts_with("log.") {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }
}

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.text(field, format_args!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.text(field, format_args!("{value}"));
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.plain(field, format_args!("{value}"));
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.plain(field, format_args!("{value}"));
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.plain(field, format_args!("{value}"));
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.plain(field, format_args!("{value}"));
    }
}
