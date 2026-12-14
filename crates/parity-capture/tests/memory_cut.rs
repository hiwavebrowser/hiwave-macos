//! REPLAY-INTERRUPT-DEFAULT: a capture whose memory passes `--max-rss-mb` ends as a cut
//! (`"cut": "memory"`), as a timeout cut does, instead of growing until the machine kills it
//! (wordpress's board80 replay reached 16 GB). Run by `cargo test -p parity-capture`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A page whose script keeps every string it builds: about 128 MB more per step.
const PAGE: &str = "<body><p>before</p><script>var kept = []; var s = 'x'; \
    for (;;) { s = s + s; if (s.length >= 67108864) { kept.push(s); s = 'x' + kept.length; } }\
    </script><p>after</p></body>";

fn serve(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(&stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        }
    });
    url
}

#[test]
fn an_endless_allocation_ends_as_a_memory_cut() {
    let url = serve(PAGE);
    let mut child = Command::new(env!("CARGO_BIN_EXE_parity-capture"))
        .args(["--url", &url, "--max-rss-mb", "768", "--timeout-ms", "60000"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Bounded here too, whatever the build under test does.
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut out = String::new();
    std::io::Read::read_to_string(child.stdout.as_mut().unwrap(), &mut out).unwrap();
    assert!(status.is_some(), "the capture was still running after 90 s");
    let last = out.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or("");
    let result: serde_json::Value = serde_json::from_str(last).unwrap_or_default();
    assert_eq!(result["status"], "cut", "stdout: {out}");
    assert_eq!(result["cut"], "memory", "{result}");
    assert_eq!(result["max_rss_mb"], 768, "{result}");
    assert!(result["rss_mb"].as_u64().is_some_and(|mb| mb >= 768), "{result}");
    // A comparison reads it as it reads a cut settle: not comparable.
    assert_eq!(result["settle_stats"]["cut_short"], true, "{result}");
    assert_eq!(result["settle_stats"]["cut"], "memory", "{result}");
}

#[test]
/// #1879 R2 nit 3: digitalocean's board80 replay, a normal capture, peaks at 2967 MB; a 4 GB cap
/// left it 1.38x headroom, under the 1.5x asked for. 6 GB gives it 2.07x.
fn the_memory_cap_is_6_gb_unless_set() {
    let help = Command::new(env!("CARGO_BIN_EXE_parity-capture")).arg("--help").output().unwrap();
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(text.contains("--max-rss-mb"), "{text}");
    assert!(text.contains("[default: 6144]"), "{text}");
}
