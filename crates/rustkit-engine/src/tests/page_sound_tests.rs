//! Closing or muting a page silences it at once, while its thread is busy with something else, and
//! leaving it does when the thread does not get to that soon. The page cannot start its sound again
//! before it got to what the window asked.

use crate::{ContentThread, EngineBuilder, LoadState, PageCmd, PageEvent};
use rustkit_media::page_sound::{Clock, PageSound};
use rustkit_viewhost::Bounds;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use url::Url;

#[derive(Default)]
struct Plays(AtomicBool);

impl Clock for Plays {
    fn run(&self, rate: f32, _: f64) {
        self.0.store(rate > 0.0, Ordering::SeqCst);
    }
    fn stop(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

struct Held {
    page: ContentThread,
    sound: Arc<PageSound>,
    plays: Arc<Plays>,
    clock: Arc<dyn Clock>,
    let_go: mpsc::Sender<()>,
}

/// A page that plays a sound, its thread held until `let_go` goes.
fn held() -> Held {
    let page = ContentThread::spawn(EngineBuilder::new(), Bounds { x: 0, y: 0, width: 800, height: 600 }).unwrap();
    let mut loaded = page.load_html("<video id=v></video>");
    until("the page is there", || loaded.try_recv().is_ok());
    let sound = page.sound();
    let plays = Arc::new(Plays::default());
    let clock: Arc<dyn Clock> = plays.clone();
    sound.add(&clock);
    assert!(sound.run(&*clock, 1.0, 0.0), "the page plays");
    let (told, is_held) = mpsc::channel();
    let (let_go, release) = mpsc::channel();
    page.enqueue(PageCmd::HoldUntil { held: told, release, gave_up: Arc::default() });
    is_held.recv_timeout(Duration::from_secs(60)).expect("the page is held");
    Held { page, sound, plays, clock, let_go }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `act` silences the held page, `at_once` or after a while; `again`: the page may play once it got
/// to it.
#[track_caller]
fn silent_while_held(act: impl FnOnce(&ContentThread), at_once: bool, again: bool) {
    let Held { page, sound, plays, clock, let_go } = held();
    act(&page);
    if at_once {
        assert!(!plays.0.load(Ordering::SeqCst), "it plays on while the page is held");
    }
    until("it is silent", || !plays.0.load(Ordering::SeqCst));
    assert!(!sound.run(&*clock, 1.0, 0.0), "started again before the page got to it");
    drop(let_go);
    if again {
        until("the page plays again", || sound.run(&*clock, 1.0, 0.0));
    } else {
        until("the page ends", || page.exited());
        assert!(!sound.run(&*clock, 1.0, 0.0), "a closed page plays");
    }
}

#[test]
fn a_navigation_silences_a_held_page() {
    silent_while_held(|page| drop(page.navigate(Url::parse("data:text/html,next").unwrap())), false, true);
    silent_while_held(|page| drop(page.load_html("next")), false, true);
    silent_while_held(
        |page| {
            page.navigate(Url::parse("data:text/html,one").unwrap());
            page.navigate(Url::parse("data:text/html,two").unwrap());
        },
        false,
        true,
    );
}

/// A download link, or one answered with nothing (204): the page stays, and so does its sound,
/// however long the answer takes.
#[test]
fn a_navigation_that_leaves_the_page_where_it_is_leaves_its_sound() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0; 2048];
            let read = stream.read(&mut request).unwrap_or(0);
            std::thread::sleep(Duration::from_millis(700));
            let answer = if request[..read].starts_with(b"GET /file") {
                "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Disposition: attachment\r\n\
                 Content-Length: 2\r\nConnection: close\r\n\r\nPK"
            } else {
                "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
            };
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    for path in ["file", "nothing"] {
        let Held { page, plays, let_go, .. } = held();
        drop(let_go);
        eval(&page, "1");
        let nav = page.navigate(Url::parse(&format!("http://127.0.0.1:{port}/{path}")).unwrap());
        let mut stopped = false;
        until("the load is over", || {
            stopped |= !plays.0.load(Ordering::SeqCst);
            page.poll().iter().any(|event| {
                matches!(event, PageEvent::LoadState { state: LoadState::Complete, nav_id } if *nav_id == nav)
            })
        });
        assert!(!stopped && plays.0.load(Ordering::SeqCst), "/{path} stopped the sound");
        assert!(eval(&page, "document.getElementById('v') !== null").contains("true"), "/{path}");
    }
}

#[test]
fn closing_silences_a_busy_page_at_once_and_for_good() {
    silent_while_held(ContentThread::shutdown, true, false);
    // The last tab of the view the tabs share.
    silent_while_held(|page| page.enqueue(PageCmd::EmptyView), true, true);
}

#[test]
fn a_mute_silences_a_busy_page_at_once_and_runs_before_the_sound_goes_on() {
    let Held { page, sound, plays, clock, let_go } = held();
    page.mute("document.getElementById('v').muted = true; window.at = 1");
    assert!(!plays.0.load(Ordering::SeqCst), "it plays on while the page is held");
    assert!(!sound.run(&*clock, 1.0, 0.0), "started again before the page is muted");
    drop(let_go);
    until("the page plays again", || sound.run(&*clock, 1.0, 0.0));
    let muted = eval(&page, "document.getElementById('v').muted && window.at === 1");
    assert!(muted.contains("true"), "{muted}");
}

#[test]
fn what_does_not_leave_the_page_leaves_its_sound() {
    let Held { page, plays, let_go, .. } = held();
    let _reply = page.eval("1");
    page.stop();
    page.enqueue(PageCmd::SetVisible { visible: false });
    drop(let_go);
    eval(&page, "2");
    assert!(plays.0.load(Ordering::SeqCst));
}

fn eval(page: &ContentThread, script: &str) -> String {
    let mut reply: oneshot::Receiver<Result<String, String>> = page.eval(script);
    let mut got = None;
    until("an answer", || {
        got = reply.try_recv().ok();
        got.is_some()
    });
    got.unwrap().expect("eval")
}
