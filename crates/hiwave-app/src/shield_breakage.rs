//! The shield breakage detector: notices when a page seems to break because the shield blocked
//! something, so the chrome can suggest a per-site exception. It only suggests: it never adds an
//! exception and sends nothing anywhere (design: docs/design/SHIELD_BREAKAGE.md).
//!
//! Signals, for the page a view shows, only once the shield blocked a request on it:
//! - within [`WINDOW`] after a block, the document has lost its `<body>` or `<html>`, or its element
//!   count is below a tenth of the page's peak, on two samples in a row (a `document.open()` or an
//!   app swapping its root passes through an empty state for a moment). Not when a navigation,
//!   `history.pushState`/`replaceState` or a new document came in between (a single-page app that
//!   clears and re-renders is not breaking);
//! - a request to an anti-adblock beacon host (`hiwave_shield::is_anti_adblock_beacon`).
//!
//! Probing is bounded per document: at most [`MAX_PROBES`], and none past [`PAGE_LIMIT`] after its
//! first block, so a long-lived page that keeps blocking is not walked forever.

use std::time::{Duration, Instant};

/// How long after a block a collapse counts.
pub const WINDOW: Duration = Duration::from_secs(15);
/// How often the page is sampled while a block is that recent.
pub const PROBE_EVERY: Duration = Duration::from_millis(750);
/// Below this many elements a page is too small for the count rule (losing its body still counts).
pub const MIN_PEAK: u64 = 10;
/// The most probes one document gets.
pub const MAX_PROBES: u32 = 20;
/// No probe of a document later than this after its first block.
pub const PAGE_LIMIT: Duration = Duration::from_secs(60);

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
/// document.
#[derive(Debug, Default)]
pub struct BreakageWatch {
    last: Option<PageSample>,
    last_at: Option<Instant>,
    peak: u64,
    had_body: bool,
    had_html: bool,
    /// A broken-looking sample waiting for the next one to confirm it.
    pending: Option<Signal>,
    blocked_seen: u64,
    beacons_seen: u64,
    /// This page: its latest and first block, whether it asked a beacon host, probes so far.
    last_block: Option<Instant>,
    first_block: Option<Instant>,
    beacon: bool,
    probes: u32,
    fired: bool,
}

impl BreakageWatch {
    /// The view's shield totals now. A rise in blocks marks a block at `now`. A beacon request is
    /// a signal once the shield has blocked something on the page too.
    pub fn counts(&mut self, blocked: u64, beacons: u64, now: Instant) -> Option<Signal> {
        if blocked > self.blocked_seen {
            self.last_block = Some(now);
            self.first_block.get_or_insert(now);
        }
        self.blocked_seen = blocked;
        if beacons > self.beacons_seen {
            self.beacon = true;
        }
        self.beacons_seen = beacons;
        if self.beacon && self.first_block.is_some() && !self.fired {
            self.fired = true;
            return Some(Signal::Beacon);
        }
        None
    }

    /// Whether the page should be sampled: a block is recent enough for a collapse to count, and
    /// the document's probe budget is not spent.
    pub fn wants_sample(&self, now: Instant) -> bool {
        !self.fired
            && self.probes < MAX_PROBES
            && self.first_block.is_some_and(|at| now.saturating_duration_since(at) <= PAGE_LIMIT)
            && (self.pending.is_some() || self.block_is_recent(now))
    }

    fn block_is_recent(&self, now: Instant) -> bool {
        self.last_block.is_some_and(|at| now.saturating_duration_since(at) <= WINDOW)
    }

    /// A probe reading taken at `now`.
    pub fn sample(&mut self, s: PageSample, now: Instant) -> Option<Signal> {
        self.probes = self.probes.saturating_add(1);
        let prev_at = self.last_at.replace(now);
        let Some(prev) = self.last.take() else {
            self.start_page(&s);
            self.last = Some(s);
            return None;
        };
        if prev.doc != s.doc || prev.url != s.url || prev.history != s.history {
            // A navigation, a new document or a history change: a new page from here. Blocks
            // before the last sample were the old page's; later ones most likely the new one's.
            if prev_at.is_some_and(|at| self.last_block.is_some_and(|b| b <= at)) {
                self.last_block = None;
            }
            if prev.doc != s.doc {
                // A new document: its own signal and probe budget.
                self.fired = false;
                self.probes = 1;
                self.beacon = false;
                self.first_block = self.last_block;
            }
            self.start_page(&s);
            self.last = Some(s);
            return None;
        }
        let broken = if (self.had_body && !s.body) || (self.had_html && !s.html) {
            Some(Signal::ContentRemoved)
        } else if self.peak >= MIN_PEAK && s.elements * 10 < self.peak {
            Some(Signal::Collapsed { peak: self.peak, now: s.elements })
        } else {
            None
        };
        let mut signal = None;
        if self.fired {
            self.pending = None;
        } else if let Some(now_broken) = broken {
            // Seen broken twice in a row: report what the second sample saw.
            if self.pending.take().is_some() {
                signal = Some(now_broken);
            } else if self.block_is_recent(now) {
                self.pending = Some(now_broken);
            }
        } else {
            self.pending = None;
        }
        if broken.is_none() {
            self.peak = self.peak.max(s.elements);
            self.had_body |= s.body;
            self.had_html |= s.html;
        }
        self.last = Some(s);
        if signal.is_some() {
            self.fired = true;
        }
        signal
    }

    fn start_page(&mut self, s: &PageSample) {
        self.peak = s.elements;
        self.had_body = s.body;
        self.had_html = s.html;
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(doc: &str, url: &str, history: u64, body: bool, elements: u64) -> PageSample {
        PageSample { doc: doc.into(), url: url.into(), history, html: true, body, elements }
    }

    fn secs(t: Instant, s: f64) -> Instant {
        t + Duration::from_secs_f64(s)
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
    fn body_removed_soon_after_a_block_fires_once_when_it_stays_removed() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        assert_eq!(w.sample(page("d", "u", 1, true, 500), t), None);
        assert!(!w.wants_sample(t), "no block yet");
        w.counts(1, 0, t);
        assert!(w.wants_sample(t));
        assert_eq!(w.sample(page("d", "u", 1, true, 600), secs(t, 1.0)), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 20), secs(t, 5.0)), None, "seen once");
        assert_eq!(w.sample(page("d", "u", 1, false, 20), secs(t, 5.75)), Some(Signal::ContentRemoved));
        assert!(!w.wants_sample(secs(t, 6.0)), "one signal per page");
        assert_eq!(w.sample(page("d", "u", 1, true, 600), secs(t, 6.0)), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 20), secs(t, 7.0)), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 20), secs(t, 8.0)), None);
    }

    #[test]
    fn a_collapse_below_a_tenth_of_the_peak_fires_when_it_holds() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(3, 0, t);
        w.sample(page("d", "u", 1, true, 100), t);
        w.sample(page("d", "u", 1, true, 1000), secs(t, 1.0));
        assert_eq!(w.sample(page("d", "u", 1, true, 101), secs(t, 2.0)), None, "a tenth and more");
        assert_eq!(w.sample(page("d", "u", 1, true, 99), secs(t, 3.0)), None, "seen once");
        assert_eq!(w.sample(page("d", "u", 1, true, 98), secs(t, 3.75)), Some(Signal::Collapsed { peak: 1000, now: 98 }));
    }

    /// `document.open()` (or a `document.write` after load) keeps the document and its URL, and
    /// passes through an empty one for a moment before the new content is written.
    #[test]
    fn document_open_then_write_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "u", 1, true, 400), t);
        let opened = PageSample { doc: "d".into(), url: "u".into(), history: 1, html: false, body: false, elements: 0 };
        assert_eq!(w.sample(opened, secs(t, 0.75)), None, "open() emptied it");
        assert_eq!(w.sample(page("d", "u", 1, true, 380), secs(t, 1.5)), None, "written again");
        assert_eq!(w.sample(page("d", "u", 1, true, 380), secs(t, 2.25)), None);
    }

    /// An app that swaps its root in place (a loading skeleton, then the content), with no URL change.
    #[test]
    fn an_in_place_root_swap_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "u", 1, true, 300), t);
        assert_eq!(w.sample(page("d", "u", 1, true, 4), secs(t, 0.75)), None, "skeleton");
        assert_eq!(w.sample(page("d", "u", 1, true, 320), secs(t, 1.5)), None, "content");
        assert_eq!(w.sample(page("d", "u", 1, false, 3), secs(t, 2.25)), None, "body swapped out");
        assert_eq!(w.sample(page("d", "u", 1, true, 310), secs(t, 3.0)), None, "and back");
    }

    #[test]
    fn a_removal_after_the_window_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "u", 1, true, 500), t);
        let late = t + WINDOW + Duration::from_millis(1);
        assert_eq!(w.sample(page("d", "u", 1, false, 3), late), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 3), late + PROBE_EVERY), None);
    }

    /// A single-page app clears its tree and renders the next view after `pushState` (or
    /// `replaceState`): the history change makes it a new page, and the blocks before it do not count.
    #[test]
    fn an_spa_that_clears_after_push_state_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "/a", 1, true, 800), t);
        assert_eq!(w.sample(page("d", "/b", 2, true, 5), secs(t, 1.0)), None, "pushState");
        assert_eq!(w.sample(page("d", "/b", 2, true, 700), secs(t, 2.0)), None);
        assert_eq!(w.sample(page("d", "/c", 2, false, 2), secs(t, 3.0)), None, "replaceState");
        assert_eq!(w.sample(page("d", "/c", 2, false, 2), secs(t, 4.0)), None);
        assert_eq!(w.sample(page("d", "/c", 2, false, 2), secs(t, 5.0)), None);
    }

    #[test]
    fn a_new_document_is_a_new_page() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d1", "u", 1, true, 800), t);
        assert_eq!(w.sample(page("d2", "u", 1, false, 2), secs(t, 1.0)), None, "a reload mid-load");
        assert_eq!(w.sample(page("d2", "u", 1, false, 2), secs(t, 2.0)), None);
    }

    /// A block between the old document's last sample and the new one's first is the new page's.
    #[test]
    fn a_block_while_the_next_document_loads_counts_for_it() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d1", "u", 1, true, 800), t);
        w.counts(2, 0, secs(t, 0.5));
        assert_eq!(w.sample(page("d2", "v", 1, true, 600), secs(t, 0.75)), None);
        assert_eq!(w.sample(page("d2", "v", 1, false, 3), secs(t, 1.5)), None);
        assert_eq!(w.sample(page("d2", "v", 1, false, 3), secs(t, 2.25)), Some(Signal::ContentRemoved));
    }

    #[test]
    fn an_empty_page_with_no_blocks_does_not_fire() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        assert_eq!(w.counts(0, 0, t), None);
        assert!(!w.wants_sample(t));
        assert_eq!(w.sample(page("d", "u", 1, true, 3), t), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 1), secs(t, 1.0)), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 1), secs(t, 2.0)), None);
        // A tiny page that blocked something and shrank is under the count rule's floor.
        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "u", 1, false, 9), t);
        assert_eq!(w.sample(page("d", "u", 1, false, 0), secs(t, 1.0)), None);
        assert_eq!(w.sample(page("d", "u", 1, false, 0), secs(t, 2.0)), None);
    }

    /// A site may use a beacon host for its own error reports: without a block it says nothing.
    #[test]
    fn a_beacon_request_fires_once_per_page_and_only_after_a_block() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        assert_eq!(w.counts(0, 1, t), None, "no block on the page");
        assert_eq!(w.counts(1, 1, t), Some(Signal::Beacon), "then a block");
        assert_eq!(w.counts(1, 2, t), None);
        w.sample(page("d", "u", 1, true, 50), t);
        w.sample(page("d2", "u", 1, true, 50), secs(t, 1.0));
        assert_eq!(w.counts(1, 3, secs(t, 1.0)), None, "a new document, no block on it yet");
        assert_eq!(w.counts(2, 3, secs(t, 1.5)), Some(Signal::Beacon));
    }

    /// A long-lived page that keeps blocking is probed at most MAX_PROBES times, and not past
    /// PAGE_LIMIT after its first block: a new block does not reopen the window.
    #[test]
    fn probing_a_page_is_bounded() {
        let t = Instant::now();
        let mut w = BreakageWatch::default();
        let mut probes = 0;
        for i in 0..200u64 {
            let now = t + PROBE_EVERY * i as u32;
            w.counts(i + 1, 0, now);
            if w.wants_sample(now) {
                probes += 1;
                w.sample(page("d", "u", 1, true, 500), now);
            }
        }
        assert_eq!(probes, MAX_PROBES);

        let mut w = BreakageWatch::default();
        w.counts(1, 0, t);
        w.sample(page("d", "u", 1, true, 500), t);
        let late = t + PAGE_LIMIT + Duration::from_secs(1);
        w.counts(2, 0, late);
        assert!(!w.wants_sample(late), "past the page limit");
    }
}
