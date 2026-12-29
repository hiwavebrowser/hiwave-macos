//! What the engine asks of the program around it: the clock, the local time zone and the locale. The engine has no tables of time
//! zones; the host answers from its system's.
use crate::interp::Halt;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;

/// Which clock a time was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Milliseconds since 1970 began in UTC.
    Utc,
    /// Milliseconds since 1970 began on a local wall clock. A time the clock skipped is read with the offset before
    /// the change; one it showed twice is the first of the two.
    Local,
}

/// The local time zone at one time, and how long the answer holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    /// Milliseconds the local clock is ahead of UTC.
    pub offset: i32,
    /// The zone's long name in English, as `Eastern Daylight Time`. In the zones measured Chrome has one name for
    /// standard time and one for daylight time, and uses them for all of history: Knox in Indiana is on `Central
    /// Standard Time` in January 1995, with the offset of Eastern time, which it kept then.
    pub name: Rc<str>,
    /// The answer is the same for every time in `from..until`, on the side that was asked. A host that does not know
    /// more gives the one millisecond.
    pub from: i64,
    pub until: i64,
}

pub trait Host {
    /// Whether the embedder consumes the promise rejection tracker. Hosts that
    /// never drain it can opt out of retaining promises for notification.
    fn tracks_rejections(&self) -> bool {
        true
    }
    /// Whole milliseconds since 1970 began in UTC.
    fn now(&self) -> f64;
    /// The local time zone at `at`; `None` from a host that has no time zone, which stops a program that asks.
    fn zone(&self, at: i64, side: Side) -> Option<Zone>;
    /// The locale of a program that names none, as `en-US`. The engine never asks the system itself, so the host
    /// decides what a program may learn. `None` stops a program whose answer depends on it.
    fn locale(&self) -> Option<&str> {
        None
    }
    /// The host's default IANA time zone identifier (e.g. `America/New_York`), if known.
    fn time_zone_id(&self) -> Option<&str> {
        None
    }
    /// A call of `console.method` made a message, and this is its text.
    fn console(&self, _method: &str, _text: &str) {}
}

/// The order of two texts in a locale, or `None` where it is not known.
pub type Collate = fn(locale: &str, a: &[u16], b: &[u16]) -> Option<Ordering>;

/// English sort options, supplied by the builtins to the installed collation provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Collation {
    pub locale: &'static str,
    pub sensitivity: &'static str,
    pub case_first: &'static str,
    pub numeric: bool,
    pub ignore_punctuation: bool,
}

/// Locale, granularity and UTF-16 input to increasing segment ends, finishing at input length.
/// Each pair holds the low 16 and high 15 bits of the end, with bit 15 of the second unit for isWordLike.
pub type Segment = fn(&str, &str, &[u16]) -> Option<Vec<u16>>;

pub type SortCompare = fn(Collation, &[u16], &[u16]) -> Option<Ordering>;

/// The forms of a language tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagForm {
    /// The one way to write it: `zh-hant-tw` is `zh-Hant-TW`, and `iw` is `he`.
    Canonical,
    /// With the script and the region it most likely has.
    Likely,
    /// Without the script and the region it would have anyway.
    Short,
}

/// A language tag in one of its forms, or `None` where that is not known.
pub type Retag = fn(form: TagForm, tag: &str) -> Option<String>;

/// Unicode normalization (`NFC`, `NFD`, `NFKC`, `NFKD`) over UTF-16 code units.
pub type Normalize = fn(form: &str, units: &[u16]) -> Option<Vec<u16>>;

/// The host, and its last answer for each side: programs ask about one stretch of time again and again.
#[derive(Default)]
pub(crate) struct Around {
    pub(crate) host: Option<Box<dyn Host>>,
    pub(crate) state: Option<Box<dyn Any>>,
    pub(crate) collate: Cell<Option<Collate>>,
    pub(crate) segment: Cell<Option<Segment>>,
    pub(crate) sort_compare: Cell<Option<SortCompare>>,
    pub(crate) retag: Cell<Option<Retag>>,
    pub(crate) normalize: Cell<Option<Normalize>>,
    pub(crate) refusal: Cell<Option<crate::proxy::Refusal>>,
    pub(crate) allow_global_names: Cell<bool>,
    pub(crate) allow_unworded_messages: Cell<bool>,
    utc: RefCell<Option<Zone>>,
    local: RefCell<Option<Zone>>,
}

impl Around {
    pub(crate) fn now(&self) -> Result<f64, Halt> {
        self.host.as_ref().map(|host| host.now()).ok_or(Halt::Unsupported("the clock: this host has none"))
    }

    /// Hands `read` the zone at `at`.
    pub(crate) fn zone<T>(&self, at: i64, side: Side, read: impl FnOnce(&Zone) -> T) -> Result<T, Halt> {
        let last = match side {
            Side::Utc => &self.utc,
            Side::Local => &self.local,
        };
        if let Some(zone) = &*last.borrow() {
            if (zone.from..zone.until).contains(&at) {
                return Ok(read(zone));
            }
        }
        let zone = self.host.as_ref().and_then(|host| host.zone(at, side)).ok_or(Halt::Unsupported("local time: this host has no time zone"))?;
        let answer = read(&zone);
        *last.borrow_mut() = Some(zone);
        Ok(answer)
    }

    pub(crate) fn console(&self, method: &str, text: &[u16]) {
        if let Some(host) = &self.host {
            host.console(method, &String::from_utf16_lossy(text));
        }
    }

    pub(crate) fn forget(&self) {
        *self.utc.borrow_mut() = None;
        *self.local.borrow_mut() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// An hour ahead from 1000 on; counts what it is asked.
    struct Counting(Rc<Cell<u32>>);

    impl Host for Counting {
        fn now(&self) -> f64 {
            5.0
        }

        fn zone(&self, at: i64, _: Side) -> Option<Zone> {
            self.0.set(self.0.get() + 1);
            let (offset, from, until) = if at < 1000 { (0, i64::MIN, 1000) } else { (3_600_000, 1000, i64::MAX) };
            Some(Zone { offset, name: "Z".into(), from, until })
        }
    }

    #[test]
    fn an_answer_is_asked_for_once_while_it_holds() {
        let asked = Rc::new(Cell::new(0));
        let around = Around { host: Some(Box::new(Counting(asked.clone()))), ..Around::default() };
        let offset = |at, side| around.zone(at, side, |z| z.offset);
        assert_eq!((offset(0, Side::Utc), offset(999, Side::Utc), asked.get()), (Ok(0), Ok(0), 1));
        assert_eq!((offset(1000, Side::Utc), offset(5000, Side::Utc), asked.get()), (Ok(3_600_000), Ok(3_600_000), 2));
        // The other side has an answer of its own.
        assert_eq!((offset(5000, Side::Local), offset(5000, Side::Utc), asked.get()), (Ok(3_600_000), Ok(3_600_000), 3));
        around.forget();
        assert_eq!((offset(5000, Side::Utc), offset(5000, Side::Local), asked.get()), (Ok(3_600_000), Ok(3_600_000), 5));
    }

    #[test]
    fn without_a_host_there_is_no_answer() {
        let around = Around::default();
        assert!(matches!(around.now(), Err(Halt::Unsupported(_))));
        assert!(matches!(around.zone(0, Side::Utc, |z| z.offset), Err(Halt::Unsupported(_))));
    }
}
