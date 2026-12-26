//! The log of an app nobody started from a terminal: `~/Library/Logs/HiWave`, one file per start.
//!
//! Finder and the Dock give an app `/dev/null` as its output, so its log was lost. Only then is a
//! file written: a terminal, a pipe or a file on stdout gets the log there, as before. People attach
//! these files to reports, so unless `RUST_LOG` asks for a level every line goes through [`scrub`] first.

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// Starts whose log is kept, this one included.
const KEEP: usize = 10;
/// A log file's size. A longer log keeps its last two files' worth, the older one as `*.older.log`.
const CAP: u64 = 8 * 1024 * 1024;
/// The most of one event that is written. A page can make a longer one (the `src` of a font it names).
const LONGEST: usize = 8 * 1024;

/// The file for this start when stdout goes nowhere; `None` leaves the log on stdout.
pub fn open_if_unseen(scrubbed: bool) -> Option<LogFile> {
    let out = File::from(io::stdout().as_fd().try_clone_to_owned().ok()?);
    if !is_null_device(&out) {
        return None;
    }
    let dir = dirs::home_dir()?.join("Library/Logs/HiWave");
    LogFile::create(&dir, &start_name(), CAP, scrubbed).ok()
}

fn is_null_device(file: &File) -> bool {
    let (Ok(ours), Ok(null)) = (file.metadata(), fs::metadata("/dev/null")) else {
        return false;
    };
    ours.file_type().is_char_device() && ours.rdev() == null.rdev()
}

/// `hiwave-2026-12-23T20-57-24-<pid>` (UTC), so names sort by start.
fn start_name() -> String {
    use tracing_subscriber::fmt::{format::Writer, time::FormatTime, time::SystemTime};
    let mut now = String::new();
    let _ = SystemTime.format_time(&mut Writer::new(&mut now));
    let second: String = now.chars().take(19).map(|c| if c == ':' { '-' } else { c }).collect();
    format!("hiwave-{second}-{}", std::process::id())
}

/// The start a file of ours belongs to; `None` for any other file in the folder.
fn start_of(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".log")?;
    let stem = stem.strip_suffix(".older").unwrap_or(stem);
    let rest = stem.strip_prefix("hiwave-")?;
    let ours = rest.len() > 20
        && rest.char_indices().all(|(i, c)| match i {
            4 | 7 | 13 | 16 | 19 => c == '-',
            10 => c == 'T',
            _ => c.is_ascii_digit(),
        });
    ours.then_some(stem)
}

/// Deletes the logs of all but the `keep` newest starts. The folder is not ours alone (names ignore
/// case, so `hiwave` is the same one): only regular files of exactly our name go, no link or folder.
fn prune(dir: &Path, keep: usize) {
    let names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let mut starts: Vec<&str> = names.iter().filter_map(|n| start_of(n)).collect();
    starts.sort_unstable();
    starts.dedup();
    let old = &starts[..starts.len().saturating_sub(keep)];
    for name in names.iter().filter(|n| start_of(n).is_some_and(|s| old.contains(&s))) {
        let _ = fs::remove_file(dir.join(name));
    }
}

struct Inner {
    file: File,
    path: PathBuf,
    written: u64,
    cap: u64,
    scrubbed: bool,
}

/// A handle on the log; every clone writes to the same file.
#[derive(Clone)]
pub struct LogFile(Arc<Mutex<Inner>>);

impl LogFile {
    fn create(dir: &Path, name: &str, cap: u64, scrubbed: bool) -> io::Result<Self> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let path = dir.join(format!("{name}.log"));
        let file = new_file(&path)?;
        prune(dir, KEEP);
        Ok(Self(Arc::new(Mutex::new(Inner { file, path, written: 0, cap, scrubbed }))))
    }

    /// Panics go to stderr, which nobody sees here either. The place is ours and stays; of the
    /// message, only what cannot quote a page or a person.
    pub fn record_panics(&self) {
        let log = self.clone();
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let said = hiwave_crash::panic_message(info.payload());
            let place = info.location().map_or_else(String::new, |l| format!("{}:{}", l.file(), l.line()));
            let thread = std::thread::current();
            let line = format!("thread '{}' panicked at {place}: {}\n", thread.name().unwrap_or("?"), scrub(&said));
            let _ = log.append(line.as_bytes());
            before(info);
        }));
    }

    fn append(&self, line: &[u8]) -> io::Result<()> {
        let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.written > 0 && inner.written + line.len() as u64 > inner.cap {
            fs::rename(&inner.path, inner.path.with_extension("older.log"))?;
            inner.file = new_file(&inner.path)?;
            inner.written = 0;
        }
        let line = &line[..line.len().min(usize::try_from(inner.cap).unwrap_or(usize::MAX))];
        inner.written += line.len() as u64;
        inner.file.write_all(line)
    }
}

fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// The list of requests with host and path (rustkit-http) never goes to the file. `RUST_LOG` cannot
/// change that: this is asked for each event, after its filter.
pub fn may_go_to_the_file(event: &tracing::Metadata<'_>) -> bool {
    event.target() != "rustkit_http::answers"
}

impl Write for LogFile {
    /// One call is one event: the subscriber formats the whole line first.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let scrubbed = self.0.lock().unwrap_or_else(PoisonError::into_inner).scrubbed;
        if scrubbed {
            self.append(scrub(&shortened(line)).as_bytes())?;
        } else {
            self.append(line)?;
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The event as text, cut after [`LONGEST`] bytes. Only at white space: the first part of a host name
/// or an address need not look like one. The note has a line of its own: a path cut off goes to the
/// end of its line.
fn shortened(event: &[u8]) -> Cow<'_, str> {
    if event.len() <= LONGEST {
        return String::from_utf8_lossy(event);
    }
    let end = event[..LONGEST].iter().rposition(u8::is_ascii_whitespace).unwrap_or(0);
    format!("{}\n(cut: {} bytes in all)\n", String::from_utf8_lossy(&event[..end]), event.len()).into()
}

/// `text` without addresses: a URL keeps its scheme only; a word with a host name, an e-mail or IP
/// address or a file name in it, a path and a web font's name are replaced whole. It errs towards
/// taking too much.
pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if ends_word(first) {
            out.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let word = &rest[..rest.find(ends_word).unwrap_or(rest.len())];
        let taken = if let Some(end) = font_name_end(rest) {
            out.push_str("family=[name]");
            end
        } else if let Some((scheme, whole)) = url_start(word) {
            // A data: URL's payload may hold spaces and quotes.
            let end = if whole { rest.find('\n').unwrap_or(rest.len()) } else { address_end(&out, rest) };
            out.push_str(scheme);
            out.push_str("[address]");
            end
        } else if first == '/' && address_end(&out, rest) > 1 {
            let end = address_end(&out, rest);
            out.push_str("[path]");
            end
        } else if names_a_host(word) || holds_ipv6(word) {
            let end = address_end(&out, rest);
            if word.contains('@') {
                drop_name_before(&mut out);
            }
            out.push_str("[address]");
            end
        } else {
            out.push_str(word);
            word.len()
        };
        rest = &rest[taken..];
    }
    out
}

/// Where the address or path at the start of `rest` ends: at white space or `"`, since any other
/// sign can be part of it (`/wiki/Hobson's_choice`, `/s?q=a,b`). In quotes it may hold spaces, and
/// goes on to the closing one, or to the line's end without one. `before` is what was written so far.
fn address_end(before: &str, rest: &str) -> usize {
    let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
    let end = line.find(|c: char| c.is_whitespace() || c == '"').unwrap_or(line.len());
    // Not an apostrophe within a word.
    let closes = |(at, q): &(usize, &str)| !line[at + q.len()..].starts_with(char::is_alphanumeric);
    let quote = ["\"", "'", "`"].into_iter().find(|q| before.ends_with(q));
    quote.map_or(end, |q| line.match_indices(q).find(closes).map_or(line.len(), |(at, _)| end.max(at)))
}

/// The end of a `family=` field at the start of `rest`. A site's own font can bear its name, and it
/// may hold spaces: it goes up to the field that follows it in the engine's lines (engine_fonts.rs).
fn font_name_end(rest: &str) -> Option<usize> {
    rest.strip_prefix("family=")?;
    let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
    Some([" url=", " src=", " path="].iter().filter_map(|field| line.find(field)).min().unwrap_or(line.len()))
}

/// The start of an e-mail address like `o'neil@example.com`, which was taken for a word of its own.
fn drop_name_before(out: &mut String) {
    if let Some(name) = out.strip_suffix('\'') {
        let start = name.trim_end_matches(|c: char| c.is_alphanumeric() || "._-+".contains(c)).len();
        if start < name.len() {
            out.truncate(start);
        }
    }
}

fn ends_word(c: char) -> bool {
    c.is_whitespace() || "\"'`<>()[]{},;=|".contains(c)
}

/// The scheme (kept) of the URL `word` starts or holds, and whether the URL runs to the line's end.
fn url_start(word: &str) -> Option<(&str, bool)> {
    let lower = word.to_ascii_lowercase();
    if lower.len() > 5 && (lower.starts_with("data:") || lower.starts_with("javascript:")) {
        return Some((&word[..=word.find(':')?], true));
    }
    if ["tel:", "sms:", "mailto:"].iter().any(|s| lower.len() > s.len() && lower.starts_with(s)) {
        return Some((&word[..=word.find(':')?], false));
    }
    let at = word.find("://")?;
    let known = ["http", "https", "ws", "wss", "file", "blob", "blob:http", "blob:https", "ftp", "about", "hiwave"];
    Some((if known.contains(&&lower[..at]) { &word[..at + 3] } else { "" }, false))
}

fn names_a_host(word: &str) -> bool {
    word.contains('.') && word.split(['/', ':', '@', '%', '?', '&', '#', '\\', '!', '*', '+', '~', '$']).any(|piece| {
        let labels: Vec<&str> = piece.trim_matches('.').split('.').collect();
        let plain = labels.len() > 1
            && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'));
        let last = labels[labels.len() - 1];
        let named = last.starts_with("xn--") || (last.chars().count() > 1 && last.chars().all(char::is_alphabetic));
        let ipv4 = labels.len() == 4 && labels.iter().all(|l| l.parse::<u8>().is_ok());
        plain && (named || ipv4)
    })
}

/// Also behind a `name:`, before a last `:`, and with a zone or a prefix length.
fn holds_ipv6(word: &str) -> bool {
    word.split(['/', '@', '?', '&', '#', '%']).any(|piece| {
        let starts = std::iter::once(0).chain(piece.match_indices(':').map(|(at, _)| at + 1));
        starts.map(|at| &piece[at..]).any(|part| {
            let is = |p: &str| p != "::" && p.parse::<std::net::Ipv6Addr>().is_ok();
            is(part) || part.strip_suffix(':').is_some_and(is)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_line_keeps_what_happened_and_loses_where() {
        let lines = [
            ("Navigating content to: https://user:pw@news.example.com/a/b?q=secret#x", "Navigating content to: https://[address]"),
            ("Activated tab: TabId(4) (loading https://example.com/a)", "Activated tab: TabId(4) (loading https://[address]"),
            ("Request blocked url=https://ads.example.net list=easylist", "Request blocked url=https://[address] list=easylist"),
            ("Saving credential for example.com", "Saving credential for [address]"),
            ("Blocked domain a-b.example.co.uk and closed tab TabId(1)", "Blocked domain [address] and closed tab TabId(1)"),
            ("from me@example.com at 192.168.1.20:8080", "from [address] at [address]"),
            ("url=/account/42/orders bad", "url=[path] bad"),
            ("Exported data to: \"/Users/someone/My Files/tabs.json\" ok", "Exported data to: \"[path]\" ok"),
            ("url=data:text/html,<p>my \"secret\" page</p>\nnext", "url=data:[address]\nnext"),
            ("source=blob:https://example.com/1f-2 bytes=3", "source=blob:https://[address] bytes=3"),
            ("next=https%3A%2F%2Fexample.com%2Fa", "next=[address]"),
            ("host=xn--bcher-kva.xn--p1ai bücher.example", "host=[address] [address]"),
            ("odd=intent://x", "odd=[address]"),
            ("from 2001:db8::1 and [::1]:8080, fe80::1%en0: refused", "from [address] and [[address] [address] refused"),
            ("peer:2001:db8:0:1:2:3:4:5 ::ffff:192.168.1.20 2001:db8::/32", "[address] [address] [address]"),
            ("can't open '/Users/someone/My Files/tabs.json' now", "can't open '[path]' now"),
            ("href=tel:+15550100 or mailto:me@localhost", "href=tel:[address] or mailto:[address]"),
            ("Loading URL https://example.com/wiki/Hobson's_choice now", "Loading URL https://[address] now"),
            ("open '/wiki/Hobson's_choice' or /wiki/Hobson's_choice", "open '[path] or [path]"),
            ("can't open '/Users/someone/Bob's Files/a b.json' now", "can't open '[path]' now"),
            ("url=\"https://example.com/a b\" x=1", "url=\"https://[address]\" x=1"),
            ("at /search?q=word,two;c|(d) and example.com/s?q=word", "at [path] and [address]"),
            ("[2001:db8::1]:8080/private?q=word", "[[address]"),
            ("from o'neil@example.com", "from [address]"),
            ("can't open '/Users/someone/My Files/tabs", "can't open '[path]"),
            // `.rs` is also a country's domain: a file name goes too.
            ("Error at lib.rs:12:5", "Error at [address]"),
            ("Loading web font family=Example Sans, Bold url=https://example.com/a", "Loading web font family=[name] url=https://[address]"),
            ("source not loadable family=Example's src=\"x\"\nfamily=Example Two", "source not loadable family=[name] src=\"x\"\nfamily=[name]"),
        ];
        let wrong: Vec<_> = lines.iter().map(|(line, want)| (scrub(line), want)).filter(|(got, want)| got != *want).collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn what_a_report_needs_stays() {
        for line in [
            "20:57:24 std::io::Error at line 12:5, a :: b, dead:beef",
            "2026-12-23T20:57:24.123456Z  INFO relayout{id=EngineViewId(4)}: rustkit_engine::layout_build: Root box built width=1280.0 took=16.5ms",
            "HiWave 1.7.0 starting; image/svg+xml, 3/4 done, a / b",
            "canPlayType video/mp4; codecs=\"avc1.64001E, mp4a.40.2\" = probably",
        ] {
            assert_eq!(scrub(line), line);
        }
    }

    #[test]
    fn a_long_event_is_cut_and_shows_no_more_than_a_short_one() {
        // The cut falls inside the host name, inside a quoted path, and into a line without a space.
        let pad = "x ".repeat(LONGEST / 2 - 30);
        for tail in ["at bank.example.com now", "in '/Users/someone/My Private Files/a.json' now", &"private".repeat(LONGEST)] {
            for shift in 0..60 {
                let event = format!("{}{pad}{tail} {}\n", &"y".repeat(shift), "z ".repeat(LONGEST));
                let written = scrub(&shortened(event.as_bytes()));
                assert!(written.len() < LONGEST + 64 && written.ends_with(" bytes in all)\n"), "{shift} {}", written.len());
                for private in ["bank", "example", "someone", "Private", "private", "Files"] {
                    assert!(!written.contains(private), "{shift} {private}");
                }
            }
        }
        assert_eq!(shortened(b"a line\n"), "a line\n");
    }

    #[test]
    fn a_panic_is_written_without_what_it_quotes() {
        let dir = tempfile::tempdir().unwrap();
        let log = LogFile::create(dir.path(), "a", CAP, true).unwrap();
        let before = std::panic::take_hook();
        log.record_panics();
        let text = String::from("a caf\u{e9} and a private sentence");
        let ends = std::thread::Builder::new().name("panics here".into()).spawn(move || text[..6].len()).unwrap().join();
        let value = std::hint::black_box(Err::<(), String>("a private sentence".into()));
        let fails = std::thread::spawn(move || value.unwrap()).join();
        std::panic::set_hook(before);
        assert!(ends.is_err() && fails.is_err());
        let written = read(&dir.path().join("a.log"));
        assert!(written.contains("'panics here' panicked at ") && written.contains("called `Result::unwrap()`"), "{written}");
        assert!(!written.contains("private") && !written.contains("caf"), "{written}");
    }

    #[test]
    fn only_an_output_that_goes_nowhere_gets_a_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_null_device(&OpenOptions::new().write(true).open("/dev/null").unwrap()));
        assert!(!is_null_device(&File::create(dir.path().join("out")).unwrap()));
        assert!(!is_null_device(&File::open("/dev/zero").unwrap()));
    }

    #[test]
    fn the_newest_starts_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let of = |day: u32, end: &str| dir.path().join(format!("hiwave-2026-11-{day}T08-00-00-77{end}"));
        for day in 10..25 {
            fs::write(of(day, ".log"), "x").unwrap();
        }
        fs::write(of(10, ".older.log"), "x").unwrap();
        fs::write(of(24, ".older.log"), "x").unwrap();
        LogFile::create(dir.path(), &start_name(), CAP, true).unwrap();
        assert!(!of(10, ".log").exists() && !of(10, ".older.log").exists() && !of(15, ".log").exists());
        assert!(of(16, ".log").exists() && of(24, ".log").exists() && of(24, ".older.log").exists());
    }

    #[test]
    fn nothing_but_our_own_files_is_ever_deleted() {
        let (dir, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let at = |name: &str| dir.path().join(name);
        let foreign = [
            "live-20261209T1309.log",
            "live-20261220T1730-ct0.log",
            "console-20261209T1309.jsonl",
            "disk-sweep.log",
            "disk-sweep.launchd.log",
            // Close to ours, and not ours.
            "hiwave.log",
            "hiwave-notes.log",
            "hiwave-2026-11-01.log",
            "hiwave-2026-11-01T08-00-00.log",
            "hiwave-2026-11-01T08-00-00-.log",
            "hiwave-2026-11-01T08-00-00-77.txt",
            "hiwave-2026-11-01T08-00-00-77.log.gz",
            "hiwave-2026-11-01T08-00-00-77 copy.log",
            "hiwave-2026-11-01T08-00-00-77.older.older.log",
            "HiWave-2026-11-01T08-00-00-77.log",
            "x-hiwave-2026-11-01T08-00-00-77.log",
        ];
        for name in foreign {
            fs::write(at(name), "x").unwrap();
        }
        fs::create_dir(at("disk-sweep-receipts")).unwrap();
        fs::write(at("disk-sweep-receipts/hiwave-2026-11-01T08-00-00-77.log"), "x").unwrap();
        // A folder and a link of exactly our name.
        fs::create_dir(at("hiwave-2026-11-02T08-00-00-77.log")).unwrap();
        fs::write(at("hiwave-2026-11-02T08-00-00-77.log/kept"), "x").unwrap();
        let target = elsewhere.path().join("target.log");
        fs::write(&target, "x").unwrap();
        std::os::unix::fs::symlink(&target, at("hiwave-2026-11-03T08-00-00-77.log")).unwrap();
        // One of ours, older than every kept start: the prune does run.
        fs::write(at("hiwave-2026-11-04T08-00-00-77.log"), "x").unwrap();

        prune(dir.path(), 0);

        assert!(!at("hiwave-2026-11-04T08-00-00-77.log").exists());
        for name in foreign {
            assert!(at(name).exists(), "{name}");
        }
        assert!(at("disk-sweep-receipts/hiwave-2026-11-01T08-00-00-77.log").exists());
        assert!(at("hiwave-2026-11-02T08-00-00-77.log/kept").exists());
        assert!(fs::symlink_metadata(at("hiwave-2026-11-03T08-00-00-77.log")).is_ok() && target.exists());
    }

    #[test]
    fn only_the_owner_can_read_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("Library/Logs/HiWave");
        let mut log = LogFile::create(&logs, "a", 10, true).unwrap();
        log.write_all(b"first line\n").unwrap();
        log.write_all(b"second line\n").unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
        assert_eq!((mode(&logs), mode(&logs.join("a.log")), mode(&logs.join("a.older.log"))), (0o700, 0o600, 0o600));
    }

    #[test]
    fn a_long_log_keeps_its_end_within_two_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = LogFile::create(dir.path(), "hiwave-2026-12-23T20-57-24-7", 100, true).unwrap();
        for n in 0..50 {
            log.write_all(format!("line number {n:03}\n").as_bytes()).unwrap();
        }
        log.write_all(format!("{}\n", "long ".repeat(200)).as_bytes()).unwrap();
        let (now, older) = (dir.path().join("hiwave-2026-12-23T20-57-24-7.log"), dir.path().join("hiwave-2026-12-23T20-57-24-7.older.log"));
        assert!(read(&older).ends_with("line number 049\n") && read(&now).starts_with("long "));
        assert!(fs::metadata(&now).unwrap().len() <= 100 && fs::metadata(&older).unwrap().len() <= 100);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn an_event_reaches_the_file_scrubbed_unless_rust_log_asks() {
        let dir = tempfile::tempdir().unwrap();
        for (name, scrubbed) in [("a", true), ("b", false)] {
            let log = LogFile::create(dir.path(), name, CAP, scrubbed).unwrap();
            let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || log.clone()).finish();
            tracing::subscriber::with_default(subscriber, || tracing::info!(url = "https://example.com/a", "Loading URL"));
        }
        let (a, b) = (read(&dir.path().join("a.log")), read(&dir.path().join("b.log")));
        assert!(a.contains("Loading URL") && a.contains("https://[address]") && !a.contains("example.com"), "{a}");
        assert!(b.contains("https://example.com/a"), "{b}");
    }
}
