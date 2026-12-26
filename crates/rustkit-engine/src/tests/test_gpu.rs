use std::cell::RefCell;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// How long one test may hold the GPU. A test that holds it longer is taken to be hung, and the test
/// run ends naming it ([`end_the_run`]). The limit is on the HOLDER: a waiter waits as long as the
/// test in front of it is within its limit, however slow that test is and however long the queue.
/// On a loaded machine (load 60 to 70) one test held the GPU for 181 s and then passed; with a limit
/// of 120 s on the waiters, the 17 tests queued behind it failed although nothing was wrong.
pub(crate) const HOLD_LIMIT: Duration = Duration::from_secs(600);

/// The test holding the guard, if any, and since when.
static HOLDER: Mutex<Option<(String, Instant)>> = Mutex::new(None);
static RELEASED: Condvar = Condvar::new();

/// A hold longer than this is named in the test log: a test to split before it nears [`HOLD_LIMIT`] on a
/// loaded machine. It fails nothing: how long a hold lasts depends on the load.
const LONG_HOLD: Duration = Duration::from_secs(30);

/// Dropped when the owning thread exits; that is the release.
struct Token(Instant);

impl Drop for Token {
    fn drop(&mut self) {
        let mut holder = HOLDER.lock().unwrap_or_else(|e| e.into_inner());
        let name = holder.take().map(|(name, _)| name);
        RELEASED.notify_all();
        drop(holder);
        if let Some(line) = long_hold(name.as_deref().unwrap_or("?"), self.0.elapsed()) {
            eprintln!("{line}");
        }
    }
}

thread_local! {
    static TOKEN: RefCell<Option<Token>> = const { RefCell::new(None) };
}

fn long_hold(name: &str, held: Duration) -> Option<String> {
    (held > LONG_HOLD).then(|| format!("GPU test guard: `{name}` held it {:.0} s", held.as_secs_f64()))
}

fn this_thread() -> String {
    let t = std::thread::current();
    match t.name() {
        Some(name) => name.to_string(),
        None => format!("{:?}", t.id()),
    }
}

/// Take the guard for the rest of this thread's life, unless it already
/// holds it.
pub(crate) fn hold_for_this_test() {
    if TOKEN.with(|t| t.borrow().is_some()) {
        return;
    }
    let me = this_thread();
    let mut holder = wait_until_free(&HOLDER, &RELEASED, HOLD_LIMIT, end_the_run);
    *holder = Some((me, Instant::now()));
    drop(holder);
    TOKEN.with(|t| *t.borrow_mut() = Some(Token(Instant::now())));
}

/// What a hung holder means. The holder's own thread cannot be made to fail from here, and a test
/// thread that never returns keeps the test binary from ever printing its result; so the run ends,
/// red (an exit before the result is red in every judge), with the hung test's name as its last line.
/// The line goes to the stderr handle itself: `eprintln!` in a test thread lands in libtest's
/// capture, which nobody prints when the program exits early.
fn end_the_run(name: &str, held: Duration, limit: Duration) -> ! {
    use std::io::Write;
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{}", hung(name, held, limit));
    let _ = err.flush();
    std::process::exit(101)
}

fn hung(name: &str, held: Duration, limit: Duration) -> String {
    format!(
        "GPU test guard: `{name}` has held the GPU for {:.1} s, past its limit of {:.1} s: it is hung, or keeps a \
         GPU engine alive while waiting on a helper thread. Ending the test run.",
        held.as_secs_f64(),
        limit.as_secs_f64()
    )
}

/// Wait until nothing holds the guard, and return it locked. A holder that has held it for `limit`
/// (from when IT took the guard, not from when this waiter came) goes to `on_hung`.
fn wait_until_free<'a>(
    holder: &'a Mutex<Option<(String, Instant)>>,
    released: &Condvar,
    limit: Duration,
    on_hung: fn(&str, Duration, Duration) -> !,
) -> std::sync::MutexGuard<'a, Option<(String, Instant)>> {
    let mut holder = holder.lock().unwrap_or_else(|e| e.into_inner());
    while let Some((other, since)) = holder.as_ref() {
        let held = since.elapsed();
        if held >= limit {
            on_hung(other, held, limit);
        }
        holder = released
            .wait_timeout(holder, limit - held)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    holder
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// The tests' `on_hung`: fails the waiter with the line the run would end on.
    fn fails(name: &str, held: Duration, limit: Duration) -> ! {
        panic!("{}", hung(name, held, limit))
    }

    type Holder = Arc<Mutex<Option<(String, Instant)>>>;

    fn held_by(name: &str, since: Instant) -> Holder {
        Arc::new(Mutex::new(Some((name.to_string(), since))))
    }

    /// Hands the guard on every `step` to the next of `count` holders, then frees it.
    fn queue(holder: &Holder, released: &Arc<Condvar>, count: usize, step: Duration) -> std::thread::JoinHandle<()> {
        let (h, r) = (holder.clone(), released.clone());
        std::thread::spawn(move || {
            for next in 1..=count {
                std::thread::sleep(step);
                let mut now = h.lock().unwrap_or_else(|e| e.into_inner());
                *now = (next < count).then(|| (format!("holder-{next}"), Instant::now()));
                r.notify_all();
            }
        })
    }

    #[test]
    fn only_a_long_hold_is_named() {
        assert_eq!(long_hold("t", LONG_HOLD), None);
        assert_eq!(long_hold("t", Duration::from_secs(64)).as_deref(), Some("GPU test guard: `t` held it 64 s"));
    }

    /// In a full run on a loaded machine the GPU tests queue for longer
    /// than the limit although none of them holds the GPU for long. A
    /// waiter must outlast such a queue: six holders of 200 ms each, with
    /// a limit of one second.
    #[test]
    fn a_waiter_outlasts_a_queue_of_short_holders() {
        let holder = held_by("holder-0", Instant::now());
        let released = Arc::new(Condvar::new());
        let queue = queue(&holder, &released, 6, Duration::from_millis(200));
        let free = wait_until_free(&holder, &released, Duration::from_secs(1), fails);
        assert!(free.is_none());
        drop(free);
        queue.join().unwrap();
    }

    /// A slow holder fails no one behind it: the limit is on how long the holder has held the GPU.
    /// The holder took the guard 700 ms before this waiter came and holds it 250 ms more, with a
    /// limit of one second; the waiter waits it out. (With the old limit on the waiters, a test that
    /// held the GPU 181 s on a loaded machine failed the 17 behind it at 120 s.)
    #[test]
    fn a_waiter_outlasts_a_slow_holder() {
        let holder = held_by("slow", Instant::now() - Duration::from_millis(700));
        let released = Arc::new(Condvar::new());
        let queue = queue(&holder, &released, 1, Duration::from_millis(250));
        let free = wait_until_free(&holder, &released, Duration::from_secs(1), fails);
        assert!(free.is_none());
        drop(free);
        queue.join().unwrap();
    }

    /// A stuck holder is named once IT has held the GPU for the limit, not a whole limit after the
    /// waiter came: it took the guard 700 ms before, the limit is one second, so the waiter hears
    /// of it after about 300 ms, well before it has waited a limit of its own.
    #[test]
    fn a_stuck_holder_is_named_at_its_own_limit() {
        let holder = held_by("stuck", Instant::now() - Duration::from_millis(700));
        let released = Arc::new(Condvar::new());
        let started = Instant::now();
        let waiter = std::thread::spawn(move || drop(wait_until_free(&holder, &released, Duration::from_secs(1), fails)));
        let said = waiter.join().expect_err("the stuck holder is reported");
        let said = said.downcast_ref::<String>().expect("a message");
        assert!(said.starts_with("GPU test guard: `stuck` has held the GPU for "), "{said}");
        assert!(said.contains(" s, past its limit of 1.0 s: it is hung"), "{said}");
        let held: f64 = said["GPU test guard: `stuck` has held the GPU for ".len()..].split(' ').next().unwrap().parse().unwrap();
        let waited = started.elapsed().as_secs_f64();
        // The holder's 700 ms head start counts: the waiter waited about 0.7 s less than the holder held.
        assert!(held >= 1.0 && waited < held - 0.5, "held {held} s, waited {waited} s");
    }

    /// A helper thread queues on the guard like any test. The test that
    /// waits for it must not give up while the queue is still moving: six
    /// holders of 200 ms each, a guard limit of 400 ms.
    #[test]
    fn a_caller_outlasts_its_helper_queueing_behind_short_holders() {
        let limit = Duration::from_millis(400);
        let holder = held_by("holder-0", Instant::now());
        let released = Arc::new(Condvar::new());
        let queue = queue(&holder, &released, 6, Duration::from_millis(200));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let helper = std::thread::spawn(move || {
            drop(wait_until_free(&holder, &released, limit, fails));
            let _ = ready_tx.send(());
        });
        assert!(helper_has_its_engine(&ready_rx));
        helper.join().unwrap();
        queue.join().unwrap();
    }

    /// A helper stuck behind one holder past the limit fails in the guard
    /// and never reports; its caller hears of it at once.
    #[test]
    fn a_caller_learns_its_helper_failed_in_the_guard() {
        let limit = Duration::from_millis(200);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let helper = std::thread::spawn(move || {
            let holder = Mutex::new(Some(("stuck".to_string(), Instant::now())));
            let released = Condvar::new();
            drop(wait_until_free(&holder, &released, limit, fails));
            let _ = ready_tx.send(());
        });
        let started = Instant::now();
        assert!(!helper_has_its_engine(&ready_rx));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(helper.join().is_err());
    }

    /// Started only by `a_hung_holder_ends_the_test_run_red_naming_it`, as a test binary of its own:
    /// waits on a holder that never lets go, with the guard's real `on_hung`.
    #[test]
    #[ignore = "a child process of a_hung_holder_ends_the_test_run_red_naming_it"]
    fn a_hung_holder_child() {
        let holder = Mutex::new(Some(("stuck-holder".to_string(), Instant::now())));
        drop(wait_until_free(&holder, &Condvar::new(), Duration::from_millis(300), end_the_run));
        unreachable!("the run ends in the guard");
    }

    /// A hang ends the test run, red and in bounded time, with the hung test's name: this test
    /// binary is run again for `a_hung_holder_child` alone, which must exit with 101 and that line.
    /// The child captures its tests' output as every suite does (no `--nocapture`): the line must
    /// get out all the same, for libtest never prints what it captured from a run that ends early.
    #[test]
    fn a_hung_holder_ends_the_test_run_red_naming_it() {
        let mut child = std::process::Command::new(std::env::current_exe().expect("this test binary"))
            .args(["--exact", "test_gpu::tests::a_hung_holder_child", "--ignored", "--test-threads=1"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("start the child");
        let deadline = Instant::now() + Duration::from_secs(120);
        let status = loop {
            if let Some(status) = child.try_wait().expect("child status") {
                break status;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("the child did not end within 120 s of a 300 ms limit");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let mut said = String::new();
        std::io::Read::read_to_string(&mut child.stderr.take().expect("stderr"), &mut said).expect("child stderr");
        assert_eq!(status.code(), Some(101), "{said}");
        assert!(said.contains("GPU test guard: `stuck-holder` has held the GPU for "), "{said}");
        assert!(said.contains(" s, past its limit of 0.3 s: it is hung"), "{said}");
        assert!(said.trim_end().ends_with("Ending the test run."), "{said}");
    }
}

/// Wait for a helper thread to say it has its engine. False when it never
/// will.
///
/// No limit of its own: the helper queues on the guard, whose limit is per
/// holder, and a limit here would bring back the limit on the whole queue.
/// A helper that fails in the guard panics and drops its sender, which
/// ends this wait at once.
fn helper_has_its_engine(ready: &std::sync::mpsc::Receiver<()>) -> bool {
    ready.recv().is_ok()
}

/// Run `work` against a fresh engine on a helper thread, and fail with
/// `what` if it takes longer than `budget` once that engine EXISTS.
///
/// For tests that bound a possible hang (a style pass that loops) with a
/// timeout. Building the engine takes the GPU guard, which can mean queueing
/// behind other GPU tests; that wait must not count against the hang budget,
/// or a busy parallel run fails a test that did nothing wrong.
pub(crate) fn on_helper_engine<T: Send + 'static>(
    budget: Duration,
    what: &str,
    work: impl FnOnce(&crate::Engine) -> T + Send + 'static,
) -> T {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    rustkit_js::spawn_script_thread("helper-engine", move || {
        let e = crate::Engine::new(crate::EngineConfig::default()).expect("engine");
        let _ = ready_tx.send(());
        let _ = done_tx.send(work(&e));
    })
    .expect("spawn the helper engine thread");
    if !helper_has_its_engine(&ready_rx) {
        panic!("{what}: the helper thread never got an engine");
    }
    match done_rx.recv_timeout(budget) {
        Ok(v) => v,
        Err(_) => panic!("{what}"),
    }
}
