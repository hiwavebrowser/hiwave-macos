//! The shield breakage detector: notices when a page seems to break because the shield blocked
//! something, so the chrome can suggest a per-site exception. It only suggests: it never adds an
//! exception and sends nothing anywhere (design: docs/design/SHIELD_BREAKAGE.md).
//!
//! Signals, for the page a view shows:
//! - within [`WINDOW`] after the shield blocked a request on it, the document loses its `<body>` or
//!   `<html>`, or its element count falls below a tenth of the page's peak. Not when a navigation,
//!   `history.pushState`/`replaceState` or a new document came in between (a single-page app that
//!   clears and re-renders is not breaking);
//! - a request to an anti-adblock beacon host (`hiwave_shield::is_anti_adblock_beacon`).

use std::time::{Duration, Instant};

/// How long after a block a collapse counts.
pub const WINDOW: Duration = Duration::from_secs(15);
/// How often the page is sampled while a block is that recent.
pub const PROBE_EVERY: Duration = Duration::from_millis(750);
/// Below this many elements a page is too small for the count rule (losing its body still counts).
pub const MIN_PEAK: u32 = 10;

/// Read-only: the document's identity (its time origin: a navigation or reload makes a new one),
/// URL, history length, whether `<html>` and `<body>` are there, and its element count. One line of
/// space-separated fields; the URL is percent-encoded, so no field holds a space or a quote.
pub const PROBE: &str = "(function(){var d=document,e=d.documentElement;\
return [String(performance.timeOrigin),encodeURIComponent(String(location.href)),history.length,e?1:0,d.body?1:0,\
e?e.getElementsByTagName('*').length+1:0].join(' ');})()";

/// One reading of [`PROBE`].
#[derive(Debug, Clone, PartialEq)]
pub struct PageSample {
    pub doc: String,
    pub url: String,
    pub history: u64,
    pub html: bool,
    pub body: bool,
    pub elements: u64,
}

impl PageSample {
    /// The probe's answer as the engine hands it back (`String("...")`, or the bare line).
    pub fn parse(answer: &str) -> Option<Self> {
        let line = answer.strip_prefix("String(\"").and_then(|a| a.strip_suffix("\")")).unwrap_or(answer);
        let mut f = line.split(' ');
        let doc = f.next()?.to_string();
        let url = f.next()?.to_string();
        let history = f.next()?.parse().ok()?;
        let html = f.next()? == "1";
        let body = f.next()? == "1";
        let elements = f.next()?.parse().ok()?;
        if f.next().is_some() || doc.is_empty() {
            return None;
        }
        Some(Self { doc, url, history, html, body, elements })
    }
}

/// Why the detector thinks the page broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// `<body>` or `<html>` was removed.
    ContentRemoved,
    /// The element count fell below a tenth of the page's peak.
    Collapsed { peak: u64, now: u64 },
    /// The page asked an anti-adblock beacon host.
    Beacon,
}

impl Signal {
    /// The name the log line and the console-log line carry.
    pub fn name(&self) -> &'static str {
        match self {
            Signal::ContentRemoved => "content_removed",
            Signal::Collapsed { .. } => "collapsed",
            Signal::Beacon => "beacon",
        }
    }
}

/// One view's detector. Fed the view's shield counts and probe samples; at most one signal per
/// page (a new document or a history change starts a new page).
#[derive(Debug, Default)]
pub struct BreakageWatch {
    last: Option<PageSample>,
    peak: u64,
    blocked_seen: u64,
    beacons_seen: u64,
    last_block: Option<Instant>,
    fired: bool,
}

impl BreakageWatch {
    /// The view's shield totals now. A rise in blocks marks a block at `now`; a rise in beacon
    /// requests is a signal.
    pub fn counts(&mut self, blocked: u64, beacons: u64, now: Instant) -> Option<Signal> {
        if blocked > self.blocked_seen {
            self.last_block = Some(now);
        }
        self.blocked_seen = blocked;
        let beacon = beacons > self.beacons_seen;
        self.beacons_seen = beacons;
        if beacon && !self.fired {
            self.fired = true;
            return Some(Signal::Beacon);
        }
        None
    }

    /// Whether the page should be sampled: a block is recent enough for a collapse to count.
    pub fn wants_sample(&self, now: Instant) -> bool {
        !self.fired && self.block_is_recent(now)
    }

    fn block_is_recent(&self, now: Instant) -> bool {
        self.last_block.is_some_and(|at| now.saturating_duration_since(at) <= WINDOW)
    }

    /// A probe reading taken at `now`.
    pub fn sample(&mut self, s: PageSample, now: Instant) -> Option<Signal> {
        let Some(prev) = self.last.take() else {
            self.peak = s.elements;
            self.last = Some(s);
            return None;
        };
        if prev.doc != s.doc || prev.url != s.url || prev.history != s.history {
            // A navigation, a new document or a history change: a new page from here, and the
            // blocks before it are not its.
            if prev.doc != s.doc {
                self.fired = false;
            }
            self.peak = s.elements;
            self.last_block = None;
            self.last = Some(s);
            return None;
        }
        let mut signal = None;
        if !self.fired && self.block_is_recent(now) {
            if (prev.body && !s.body) || (prev.html && !s.html) {
                signal = Some(Signal::ContentRemoved);
            } else if self.peak >= u64::from(MIN_PEAK) && s.elements * 10 < self.peak {
                signal = Some(Signal::Collapsed { peak: self.peak, now: s.elements });
            }
        }
        self.peak = self.peak.max(s.elements);
        self.last = Some(s);
        if signal.is_some() {
            self.fired = true;
        }
        signal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(doc: &str, url: &str, history: u64, body: bool, elements: u64) -> PageSample {
        PageSample { doc: doc.into(), url: url.into(), history, html: true, body, elements }
    }

    #[test]
    fn the_probe_answer_parses_bare_or_as_the_engine_returns_it() {
        let bare = "1700000000000.5 https%3A%2F%2Fa.example%2F 2 1 0 4";
        let s = PageSample::parse(bare).unwrap();
        assert_eq!(
            s,
            PageSample { doc: "1700000000000.5".into(), url: "https%3A%2F%2Fa.example%2F".into(), history: 2, html: true, body: false, elements: 4 }
        );
        assert_eq!(PageSample::parse(&format!("String({bare:?})")), Some(s));
        assert_eq!(PageSample::parse("Undefined"), None);
        assert_eq!(PageSample::parse("1 2"), None);
        assert_eq!(PageSample::parse("1 u 1 1 1 4 extra"), None);
    }

    #[test]
    fn body_removed_soon_after_a_block_fires_once() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        assert_eq!(w.sample(page("d", "u", 1, true, 500), t), None);
        assert!(!w.wants_sample(t), "no block yet");
        w.counts(1, 0, t);
        assert!(w.wants_sample(t));
        assert_eq!(w.sample(page("d", "u", 1, true, 600), t + Duration::from_secs(1)), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 20), t + Duration::from_secs(5)), Some(Signal::ContentRemoved));
        assert!(!w.wants_sample(t + Duration::from_secs(6)), "one signal per page");
        assert_eq!(w.sample(page("d", "u", 1, true, 600), t + Duration::from_secs(6)), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 20), t + Duration::from_secs(7)), None);
    }

    #[test]
    fn a_collapse_below_a_tenth_of_the_peak_fires() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(3, 0, t);
        w.sample(page("d", "u", 1, true, 100), t);
        w.sample(page("d", "u", 1, true, 1000), t + Duration::from_secs(1));
        assert_eq!(w.sample(page("d", "u", 1, true, 101), t + Duration::from_secs(2)), None, "a tenth and more");
        assert_eq!(
            w.sample(page("d", "u", 1, true, 99), t + Duration::from_secs(3)),
            Some(Signal::Collapsed { peak: 1000, now: 99 })
        );
    }

    #[test]
    fn a_removal_after_the_window_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "u", 1, true, 500), t);
        assert_eq!(w.sample(page("d", "u", 1, false, 3), t + WINDOW + Duration::from_millis(1)), None);
    }

    /// A single-page app clears its tree and renders the next view after `pushState` (or
    /// `replaceState`): the history change makes it a new page, and the blocks before it do not count.
    #[test]
    fn an_spa_that_clears_after_push_state_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "/a", 1, true, 800), t);
        assert_eq!(w.sample(page("d", "/b", 2, true, 5), t + Duration::from_secs(1)), None, "pushState");
        assert_eq!(w.sample(page("d", "/b", 2, true, 700), t + Duration::from_secs(2)), None);
        assert_eq!(w.sample(page("d", "/c", 2, false, 2), t + Duration::from_secs(3)), None, "replaceState");
        assert_eq!(w.sample(page("d", "/c", 2, false, 2), t + Duration::from_secs(4)), None);
    }

    #[test]
    fn a_new_document_is_a_new_page() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d1", "u", 1, true, 800), t);
        assert_eq!(w.sample(page("d2", "u", 1, false, 2), t + Duration::from_secs(1)), None, "a reload mid-load");
    }

    #[test]
    fn an_empty_page_with_no_blocks_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        assert_eq!(w.counts(0, 0, t), None);
        assert!(!w.wants_sample(t));
        assert_eq!(w.sample(page("d", "u", 1, true, 3), t), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 1), t + Duration::from_secs(1)), None);
        // A tiny page that blocked something and shrank is under the count rule's floor.
        w.counts(1, 0, t);
        assert_eq!(w.sample(page("d", "u", 1, false, 1), t + Duration::from_secs(2)), None);
        w.sample(page("d", "u", 1, false, 9), t + Duration::from_secs(3));
        assert_eq!(w.sample(page("d", "u", 1, false, 0), t + Duration::from_secs(4)), None);
    }

    #[test]
    fn a_beacon_request_fires_once_per_page() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        assert_eq!(w.counts(0, 1, t), Some(Signal::Beacon));
        assert_eq!(w.counts(0, 2, t), None);
        w.sample(page("d", "u", 1, true, 50), t);
        w.sample(page("d2", "u", 1, true, 50), t);
        assert_eq!(w.counts(0, 3, t), Some(Signal::Beacon), "a new document");
    }
}
