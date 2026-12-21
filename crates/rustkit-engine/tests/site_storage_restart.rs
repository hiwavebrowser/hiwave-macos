//! SITE-STORAGE: `localStorage` survives a restart of the app, and "clear site data" empties it.
//!
//! A restart is a new process: each phase runs this test binary again as a child (an env var
//! names the phase), against one throwaway profile directory and one page server the parent
//! keeps, so the origin is the same in every phase.
#![cfg(feature = "headless")]

use rustkit_engine::{Engine, EngineConfig};
use rustkit_viewhost::Bounds;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;

const PHASE: &str = "SITE_STORAGE_PHASE";
const DIR: &str = "SITE_STORAGE_DIR";
const PORT: &str = "SITE_STORAGE_PORT";

/// Serves one page on every request until the process ends.
fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = "<!doctype html><body>site storage</body>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

/// Runs `phase` in a new process; its stdout's `RESULT ` line.
fn phase(phase: &str, dir: &Path, port: u16) -> String {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "phase_child", "--nocapture", "--test-threads", "1"])
        .env(PHASE, phase)
        .env(DIR, dir)
        .env(PORT, port.to_string())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "phase {phase} failed:\n{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    // libtest prints `test phase_child ... ` before the line, with no newline.
    stdout.lines().find_map(|l| l.split_once("RESULT ").map(|(_, r)| r)).unwrap_or_default().to_string()
}

#[test]
fn local_storage_survives_a_restart_and_clearing_site_data_empties_it() {
    let dir = std::env::temp_dir().join(format!("hiwave-site-storage-test-{}", std::process::id()));
    let port = serve();
    assert_eq!(phase("write", &dir, port), "open ok");
    assert_eq!(phase("read", &dir, port), "b=2|a=1|n=2", "the items and their order came back from disk");
    assert_eq!(phase("clear", &dir, port), "open ok");
    assert_eq!(phase("read", &dir, port), "n=0", "cleared on disk too");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_damaged_file_leaves_storage_in_memory_and_the_file_untouched() {
    let dir = std::env::temp_dir().join(format!("hiwave-site-storage-damaged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("local_storage.sqlite");
    let junk = b"not a database".repeat(300);
    std::fs::write(&file, &junk).unwrap();
    let port = serve();
    let result = phase("damaged", &dir, port);
    assert!(result.starts_with("open error: site storage is damaged"), "{result}");
    assert!(result.ends_with("|page=v"), "the page still has working localStorage: {result}");
    assert_eq!(std::fs::read(&file).unwrap(), junk, "the user's file is left as it was");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// One phase, in the child process the tests above start; does nothing when run directly.
#[test]
fn phase_child() {
    let Ok(phase) = std::env::var(PHASE) else { return };
    let dir = std::path::PathBuf::from(std::env::var(DIR).unwrap());
    let port: u16 = std::env::var(PORT).unwrap().parse().unwrap();
    let opened = match rustkit_engine::set_site_storage_dir(Some(&dir)) {
        Ok(()) => "open ok".to_string(),
        Err(e) => format!("open error: {e}"),
    };
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = url::Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load");
    let mut js = |script: &str| engine.execute_script(view, script).expect("script");
    let result = match phase.as_str() {
        "write" => {
            js("localStorage.setItem('b', '2'); localStorage.setItem('a', '1'); localStorage.setItem('gone', 'x'); localStorage.removeItem('gone'); ''");
            opened
        }
        "read" => {
            let out = js("var parts = []; for (var i = 0; i < localStorage.length; i++) { var k = localStorage.key(i); parts.push(k + '=' + localStorage.getItem(k)); } parts.push('n=' + localStorage.length); parts.join('|')");
            out.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
        }
        "clear" => {
            rustkit_engine::clear_site_data().expect("cleared");
            opened
        }
        "damaged" => {
            let out = js("localStorage.setItem('k', 'v'); localStorage.getItem('k')");
            format!("{opened}|page={}", out.trim_start_matches("String(\"").trim_end_matches("\")"))
        }
        other => panic!("unknown phase {other}"),
    };
    assert!(rustkit_engine::flush_site_storage(), "writes reached the file");
    println!("RESULT {result}");
}
