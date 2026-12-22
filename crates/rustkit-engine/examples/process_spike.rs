//! PROCESS-SANDBOX spike (docs/design/PROCESS_SANDBOX.md). Not product code, not for develop.
//!
//! What does a page cost in a process of its own, with and without a sandbox, next to a page
//! thread? And what does the boundary cost: a round trip, and a frame's worth of bytes?
//!
//!   process_spike                 run every measurement and print it
//!   process_spike child <mode>    one page process (`plain` or `sandbox`), commands on fd 0/1
#![cfg(target_os = "macos")]

use rustkit_engine::{ContentThread, EngineBuilder, PageEvent};
use rustkit_viewhost::Bounds;
use std::ffi::{c_char, c_int, CStr, CString};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const PAGE: &str = "<!doctype html><title>t</title><style>body{font:16px Georgia}</style><h1>Page</h1><script>document.title='ready'</script>";

/// Deny everything, then what a page process needs once the network, storage and drawing are
/// somebody else's: the system's libraries and fonts, and the font server.
const PROFILE: &str = r#"(version 1)
(deny default)
(allow process-info* (target self))
(allow signal (target self))
(allow sysctl-read)
(allow file-read-metadata)
(allow file-read* (subpath "/System/Library") (subpath "/System/Volumes/Preboot/Cryptexes") (subpath "/usr/lib")
    (subpath "/Library/Fonts") (subpath "/private/var/db/dyld") (literal "/dev/urandom") (literal "/dev/null") (literal "/"))
(allow file-map-executable (subpath "/System/Library") (subpath "/usr/lib"))
(allow mach-lookup (global-name "com.apple.fonts") (global-name "com.apple.FontObjectsServer")
    (global-name "com.apple.system.logger") (global-name "com.apple.logd"))
"#;

extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
}

fn enter_sandbox() {
    let profile = CString::new(PROFILE).unwrap();
    let mut error = std::ptr::null_mut();
    // SAFETY: a NUL-terminated profile and an out pointer the call fills on failure.
    let rc = unsafe { sandbox_init(profile.as_ptr(), 0, &mut error) };
    if rc != 0 {
        let why = if error.is_null() { "?".into() } else { unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned() };
        eprintln!("sandbox_init failed: {why}");
        std::process::exit(3);
    }
}

/// Physical footprint of a process, what Activity Monitor calls Memory.
fn footprint(pid: i32) -> u64 {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    // SAFETY: fills the struct the flavor names.
    let rc = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, (&mut info as *mut libc::rusage_info_v4).cast()) };
    if rc == 0 { info.ri_phys_footprint } else { 0 }
}

fn answer(page: &ContentThread, script: &str) -> String {
    let mut rx = page.eval(script);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match rx.try_recv() {
            Ok(v) => return v.unwrap_or_else(|e| format!("error {e}")),
            Err(_) if Instant::now() > deadline => return "no answer".into(),
            Err(_) => std::thread::sleep(Duration::from_micros(100)),
        }
    }
}

fn page() -> ContentThread {
    let page = ContentThread::spawn(EngineBuilder::new(), Bounds::new(0, 0, 1280, 800)).expect("page thread");
    let _ = page.load_html(PAGE);
    let title = answer(&page, "document.title");
    assert!(title.contains("ready"), "{title}");
    page
}

/// What a page process must not be able to do.
fn denials() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let read = std::fs::read_dir(&home).is_ok() || std::fs::read("/etc/hosts").is_ok();
    let write = std::fs::write("/tmp/hiwave-process-spike", b"x").is_ok();
    let connect = std::net::TcpStream::connect_timeout(&"1.1.1.1:443".parse().unwrap(), Duration::from_secs(2)).is_ok();
    let exec = Command::new("/bin/ls").stdout(Stdio::null()).spawn().map(|mut c| c.wait()).is_ok();
    format!("read={read} write={write} connect={connect} exec={exec}")
}

fn child(mode: &str) {
    if mode == "sandbox" {
        enter_sandbox();
    }
    let page = page();
    let font = answer(&page, "(function(){var s=document.createElement('span');s.style.font='40px Georgia';s.textContent='mmmm';document.body.appendChild(s);var a=s.offsetWidth;s.style.font='40px Menlo';return a+'/'+s.offsetWidth})()");
    println!("ready font={font}");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        match line.as_str() {
            "denials" => println!("{}", denials()),
            "ping" => println!("pong"),
            _ => return,
        }
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn spawn(mode: &str) -> (Child, BufReader<std::process::ChildStdout>, f64, String) {
    let started = Instant::now();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", mode])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    (child, out, started.elapsed().as_secs_f64() * 1e3, line.trim().to_string())
}

fn processes(mode: &str) {
    drop(spawn(mode).0.kill());
    let mut ms = Vec::new();
    let mut mb = Vec::new();
    let mut said = String::new();
    for _ in 0..10 {
        let (mut child, mut out, took, line) = spawn(mode);
        std::thread::sleep(Duration::from_millis(500));
        ms.push(took);
        mb.push(footprint(child.id() as i32) as f64 / 1e6);
        child.stdin.as_mut().unwrap().write_all(b"denials\n").unwrap();
        let mut denied = String::new();
        out.read_line(&mut denied).unwrap();
        said = format!("{line} | {}", denied.trim());
        let _ = child.kill();
        let _ = child.wait();
    }
    println!("process {mode}: spawn to first answer {:.1} ms (median of 10), footprint {:.1} MB; {said}", median(ms), median(mb));
}

fn threads() {
    let me = std::process::id() as i32;
    let warm = page();
    std::thread::sleep(Duration::from_millis(500));
    let mut before = footprint(me) as f64 / 1e6;
    println!("this process with one page: {before:.1} MB");
    let (mut ms, mut mb, mut pages) = (Vec::new(), Vec::new(), vec![warm]);
    for _ in 0..10 {
        let started = Instant::now();
        pages.push(page());
        ms.push(started.elapsed().as_secs_f64() * 1e3);
        std::thread::sleep(Duration::from_millis(500));
        let now = footprint(me) as f64 / 1e6;
        mb.push(now - before);
        before = now;
    }
    println!("page thread: spawn to first answer {:.1} ms (median of 10), footprint +{:.1} MB each", median(ms), median(mb));
}

fn boundary() {
    let (mut a, mut b) = UnixStream::pair().unwrap();
    let echo = std::thread::spawn(move || {
        let mut buf = [0u8; 64];
        while b.read_exact(&mut buf).is_ok() {
            if b.write_all(&buf).is_err() {
                return;
            }
        }
    });
    let mut us = Vec::new();
    let mut buf = [7u8; 64];
    for _ in 0..20_000 {
        let t = Instant::now();
        a.write_all(&buf).unwrap();
        a.read_exact(&mut buf).unwrap();
        us.push(t.elapsed().as_secs_f64() * 1e6);
    }
    us.sort_by(f64::total_cmp);
    println!("socket round trip, 64 bytes: median {:.1} us, p99 {:.1} us", us[us.len() / 2], us[us.len() * 99 / 100]);
    drop(a);
    let _ = echo.join();

    for size in [100_000usize, 1_000_000, 10_000_000] {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        let reader = std::thread::spawn(move || {
            let mut buf = vec![0u8; size];
            for _ in 0..50 {
                b.read_exact(&mut buf).unwrap();
                b.write_all(&[1]).unwrap();
            }
        });
        let data = vec![3u8; size];
        let mut ms = Vec::new();
        for _ in 0..50 {
            let t = Instant::now();
            a.write_all(&data).unwrap();
            a.read_exact(&mut [0u8]).unwrap();
            ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        reader.join().unwrap();
        // Shared memory: the copy in, plus one wake (the round trip above).
        let mut shared = vec![0u8; size];
        let mut copy = Vec::new();
        for _ in 0..50 {
            let t = Instant::now();
            shared.copy_from_slice(std::hint::black_box(&data));
            std::hint::black_box(&shared);
            copy.push(t.elapsed().as_secs_f64() * 1e3);
        }
        println!("{size} bytes: through a socket {:.2} ms, one copy {:.2} ms (medians of 50)", median(ms), median(copy));
    }
}

fn frames() {
    let rows: String = (0..2_000).map(|i| format!("<p style='background:#eef'>Row {i}: the quick brown fox jumps over the lazy dog, <b>twice</b>.</p>")).collect();
    let page = ContentThread::spawn(EngineBuilder::new(), Bounds::new(0, 0, 1280, 800)).expect("page");
    let _ = page.load_html(&format!("<!doctype html><title>rows</title>{rows}"));
    let _ = answer(&page, "document.title");
    std::thread::sleep(Duration::from_secs(1));
    let commands = page
        .poll()
        .into_iter()
        .filter_map(|e| match e {
            PageEvent::Commit(c) => c.list.map(|l| l.commands.iter().count()),
            _ => None,
        })
        .last()
        .unwrap_or(0);
    println!(
        "a page of 2,000 paragraphs: {commands} display commands, {} bytes each before their heap parts",
        std::mem::size_of::<rustkit_layout::DisplayCommand>()
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "child") {
        return child(&args[2]);
    }
    processes("plain");
    processes("sandbox");
    threads();
    boundary();
    frames();
}
