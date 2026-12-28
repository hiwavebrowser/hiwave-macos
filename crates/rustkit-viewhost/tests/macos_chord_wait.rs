//! M1e: a Cmd chord offered to the page first waits for the page's answer
//! only so long.
//!
//! With the keyboard in a page, a Cmd chord Chromium does not reserve
//! (Cmd+L, Cmd+F, Cmd+1..9, ...) goes to the page before the menu
//! (`performKeyEquivalent:`, CH2.E3); the app hands the page's answer back
//! (`finish_key_equivalent`). While a load held the page's thread (an image
//! the server held 8 s) Cmd+L reached the menu 6.4 s after the press, and
//! users pressed twice (M1d #1012's real-window measurement). The view now
//! waits `CHORD_ANSWER_TIMEOUT` (100 ms) for the answer; a page that has not
//! answered by then has not claimed the chord, and it goes to the menu. A
//! late answer is dropped: the menu does not run twice, and a page that
//! claims too late does not get it back.
//!
//! A page that answers in time keeps what it claims (Chromium: only
//! `kReservedCommandIds` -- close/new tab and window, reopen tab, tab
//! switching, quit -- skip the page; IDC_FOCUS_LOCATION and
//! IDC_SELECT_TAB_0..7 are not among them), so a page that cancels Cmd+L
//! or Cmd+2 in time keeps it.
//!
//! The page here is the test itself: it answers when a check says so, or
//! never. The main menu's items count what reaches them.
//!
//! How long a wait may take is judged against a control: a timer of the
//! same 100 ms on the same queue, armed right after the press. Whatever
//! holds the main thread delays both: a busy machine, or the menu run of
//! the chord before (three quick chords reached the menu 102, 204 and
//! 312 ms after their presses on a hosted Mac, each with its control). A
//! view that waits too long delays only the chord.
//! Runs without the
//! test harness: AppKit only makes windows on the main thread. The window is
//! never shown.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use cocoa::appkit::{
        NSApp, NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSWindow,
        NSWindowStyleMask,
    };
    use cocoa::base::{id, nil, NO};
    use cocoa::foundation::{NSAutoreleasePool, NSPoint, NSRect, NSSize, NSString};
    use objc::declare::ClassDecl;
    use objc::runtime::{Object, Sel};
    use objc::{class, msg_send, sel, sel_impl};
    use raw_window_handle::{AppKitWindowHandle, RawWindowHandle};
    use rustkit_viewhost::{drain_input, finish_key_equivalent, Bounds, InputKind, ViewHost};
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    static FOCUS_URL: AtomicUsize = AtomicUsize::new(0);
    static SELECT_TAB_2: AtomicUsize = AtomicUsize::new(0);
    // What the menu ran, in order, with when.
    static RAN: std::sync::Mutex<Vec<(&'static str, Instant)>> = std::sync::Mutex::new(Vec::new());
    extern "C" fn focus_url(_this: &Object, _sel: Sel, _sender: id) {
        FOCUS_URL.fetch_add(1, Ordering::SeqCst);
        RAN.lock().unwrap().push(("l", Instant::now()));
    }
    extern "C" fn select_tab_2(_this: &Object, _sel: Sel, _sender: id) {
        SELECT_TAB_2.fetch_add(1, Ordering::SeqCst);
        RAN.lock().unwrap().push(("2", Instant::now()));
    }

    // The controls: when the timer armed after each press fired.
    static CONTROLS: std::sync::Mutex<Vec<Option<Instant>>> = std::sync::Mutex::new(Vec::new());
    extern "C" {
        static _dispatch_main_q: std::ffi::c_void;
        fn dispatch_time(when: u64, delta: i64) -> u64;
        fn dispatch_after_f(
            when: u64,
            queue: *const std::ffi::c_void,
            context: *mut std::ffi::c_void,
            work: extern "C" fn(*mut std::ffi::c_void),
        );
    }
    extern "C" fn control_fired(context: *mut std::ffi::c_void) {
        CONTROLS.lock().unwrap()[context as usize] = Some(Instant::now());
    }

    const CMD: u64 = 1 << 20;
    // The answer bound the view keeps, and how much later than its control
    // a chord may run: together the real-window gate's 250 ms.
    const BOUND: Duration = Duration::from_millis(100);
    const LATER: Duration = Duration::from_millis(150);
    // Only a hang reaches this.
    const HANG: Duration = Duration::from_secs(20);

    #[derive(Clone, Copy)]
    struct Press {
        token: u64,
        control: usize,
        at: Instant,
    }

    unsafe {
        let _pool = NSAutoreleasePool::new(nil);
        let screens: id = msg_send![class!(NSScreen), screens];
        let screen_count: usize = if screens == nil { 0 } else { msg_send![screens, count] };
        if screen_count == 0 {
            println!("skipped: no display in this session");
            return;
        }
        let app = NSApp();
        app.setActivationPolicy_(NSApplicationActivationPolicy::NSApplicationActivationPolicyAccessory);

        // The menu: Cmd+L focuses the address bar, Cmd+2 selects tab 2.
        let mut decl = ClassDecl::new("M1eMenuTarget", class!(NSObject)).expect("class");
        decl.add_method(sel!(focusUrl:), focus_url as extern "C" fn(&Object, Sel, id));
        decl.add_method(sel!(selectTab2:), select_tab_2 as extern "C" fn(&Object, Sel, id));
        let target_class = decl.register();
        let target: id = msg_send![target_class, new];
        let string = |s: &str| -> id { NSString::alloc(nil).init_str(s) };
        let menu: id = msg_send![class!(NSMenu), alloc];
        let menu: id = msg_send![menu, initWithTitle: string("Main")];
        let sub: id = msg_send![class!(NSMenu), alloc];
        let sub: id = msg_send![sub, initWithTitle: string("File")];
        for (title, action, key) in [("Open Location", sel!(focusUrl:), "l"), ("Tab 2", sel!(selectTab2:), "2")] {
            let item: id = msg_send![class!(NSMenuItem), alloc];
            let item: id = msg_send![item, initWithTitle: string(title) action: action keyEquivalent: string(key)];
            let _: () = msg_send![item, setTarget: target];
            let _: () = msg_send![sub, addItem: item];
        }
        let top: id = msg_send![class!(NSMenuItem), alloc];
        let top: id = msg_send![top, initWithTitle: string("File") action: nil keyEquivalent: string("")];
        let _: () = msg_send![top, setSubmenu: sub];
        let _: () = msg_send![menu, addItem: top];
        let _: () = msg_send![app, setMainMenu: menu];

        let window = NSWindow::alloc(nil).initWithContentRect_styleMask_backing_defer_(
            NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(1280.0, 800.0)),
            NSWindowStyleMask::NSTitledWindowMask | NSWindowStyleMask::NSResizableWindowMask,
            NSBackingStoreType::NSBackingStoreBuffered,
            NO,
        );
        let content_view: id = msg_send![window, contentView];
        let parent = RawWindowHandle::AppKit(AppKitWindowHandle::new(
            NonNull::new(content_view as *mut std::ffi::c_void).expect("content view"),
        ));
        let host = ViewHost::new();
        let _view_id = host.create_view(parent, Bounds::new(0, 80, 1280, 720)).expect("create_view");
        let frame_view: id = msg_send![content_view, superview];
        let page: id = msg_send![frame_view, hitTest: NSPoint::new(10.0, 800.0 - 95.0)];
        assert!(page != nil, "the content view is under the point");
        let _: bool = msg_send![window, makeFirstResponder: page];
        let responder: id = msg_send![window, firstResponder];
        assert!(responder == page, "the content view has the keyboard");

        let chord = |keycode: u16, ch: &str| -> id {
            msg_send![class!(NSEvent),
                keyEventWithType: 10u64 // NSEventTypeKeyDown
                location: NSPoint::new(0.0, 0.0)
                modifierFlags: CMD
                timestamp: 0.0f64
                windowNumber: 0isize
                context: nil
                characters: string(ch)
                charactersIgnoringModifiers: string(ch)
                isARepeat: NO
                keyCode: keycode]
        };
        // The window's turn: AppKit offers the chord to the key view first.
        let press = |keycode: u16, ch: &str| -> Press {
            drain_input();
            let at = Instant::now();
            let taken: bool = msg_send![page, performKeyEquivalent: chord(keycode, ch)];
            assert!(taken, "the view takes the chord for the page");
            let tokens: Vec<u64> = drain_input()
                .into_iter()
                .filter_map(|e| match e.kind {
                    InputKind::KeyEquivalent { token, .. } => Some(token),
                    _ => None,
                })
                .collect();
            assert_eq!(tokens.len(), 1, "one chord to the page: {tokens:?}");
            let control = {
                let mut controls = CONTROLS.lock().unwrap();
                controls.push(None);
                controls.len() - 1
            };
            let when = dispatch_time(0, BOUND.as_nanos() as i64);
            dispatch_after_f(when, std::ptr::addr_of!(_dispatch_main_q), control as *mut std::ffi::c_void, control_fired);
            Press { token: tokens[0], control, at }
        };
        // The main thread's loop for `span`.
        let run = |span: Duration| {
            let until = Instant::now() + span;
            while Instant::now() < until {
                let date: id = msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: 0.002f64];
                let rl: id = msg_send![class!(NSRunLoop), currentRunLoop];
                let _: () = msg_send![rl, runUntilDate: date];
            }
        };
        // Run until `done`; false after `HANG`.
        let run_until = |done: &dyn Fn() -> bool| -> bool {
            let start = Instant::now();
            while !done() {
                if start.elapsed() > HANG {
                    return false;
                }
                run(Duration::from_millis(2));
            }
            true
        };
        let control = |p: Press| CONTROLS.lock().unwrap()[p.control];
        // Run until `p`'s wait is certainly over, whatever the machine does:
        // its control has fired, and then some more for what should not come.
        let run_past = |p: Press| {
            assert!(run_until(&|| control(p).is_some()), "the control timer never fired");
            run(LATER);
        };
        // Whether the menu ran `p`'s chord at `ran`: not before its bound
        // (`SLACK`: a timer may fire a hair early), and not long after the
        // control. Call it when the control has fired.
        const SLACK: Duration = Duration::from_millis(5);
        let on_time = |p: Press, ran: Instant| -> bool {
            ran.saturating_duration_since(p.at) >= BOUND - SLACK && control(p).is_some_and(|c| ran.saturating_duration_since(c) < LATER)
        };
        let told = |p: Press, ran: Instant| -> String {
            format!("{:?} after the press, its control {:?}", ran.saturating_duration_since(p.at), control(p).map(|c| c.saturating_duration_since(p.at)))
        };
        let count = |c: &AtomicUsize| c.load(Ordering::SeqCst);
        let mut failures: Vec<String> = Vec::new();
        let mut check = |ok: bool, what: String| {
            println!("{} {what}", if ok { "ok  " } else { "FAIL" });
            if !ok {
                failures.push(what);
            }
        };

        // A chord the page still has `after` its press. A machine that lets
        // the whole bound go by meanwhile has not asked the question: again.
        // One the menu ran before its bound is no slow machine; it is kept
        // for the last check.
        let early = std::cell::RefCell::new(Vec::<Duration>::new());
        let press_and_wait = |keycode: u16, ch: &str, counter: &AtomicUsize, after: Duration| -> Press {
            for _ in 0..20 {
                let before = count(counter);
                let p = press(keycode, ch);
                run(after);
                if count(counter) != before {
                    let ran = RAN.lock().unwrap().last().expect("the menu ran").1.saturating_duration_since(p.at);
                    if ran < BOUND - SLACK {
                        early.borrow_mut().push(ran);
                    }
                } else if control(p).is_none() {
                    return p;
                }
                run_past(p);
            }
            panic!("{after:?} after a press its wait was over, 20 times: the view does not wait, or the machine is far too busy");
        };
        // Not judged: how long the menu itself takes for a chord. A chord
        // whose wait ends meanwhile runs that much later.
        let menu_runs: Vec<Duration> = (0..3)
            .map(|_| {
                let start = Instant::now();
                let _: bool = msg_send![menu, performKeyEquivalent: chord(37, "l")];
                start.elapsed()
            })
            .collect();
        println!("a menu run by itself takes {menu_runs:?}");
        let last_run = || RAN.lock().unwrap().last().expect("the menu ran").1;

        // 1. In time, not claimed: the menu runs once, at the answer.
        let p = press_and_wait(37, "l", &FOCUS_URL, Duration::from_millis(10));
        let before = count(&FOCUS_URL);
        finish_key_equivalent(p.token, false);
        let at_the_answer = count(&FOCUS_URL) - before;
        run_past(p);
        check(
            at_the_answer == 1 && count(&FOCUS_URL) == before + 1,
            format!("Cmd+L answered unclaimed in 10 ms: the menu ran {at_the_answer} times at the answer, {} in all", count(&FOCUS_URL) - before),
        );

        // 2. In time, claimed: the page keeps Cmd+L (not reserved in Chromium).
        let p = press_and_wait(37, "l", &FOCUS_URL, Duration::from_millis(10));
        let before = count(&FOCUS_URL);
        finish_key_equivalent(p.token, true);
        run_past(p);
        check(
            count(&FOCUS_URL) == before,
            format!("Cmd+L claimed in 10 ms: the page keeps it ({} menu runs)", count(&FOCUS_URL) - before),
        );

        // 3 to 5. Not answered in time (the load holds the page's thread):
        //    the menu runs at the bound, once. An answer after that, claimed
        //    or not, is dropped: it neither runs the menu again nor takes
        //    the chord back.
        let mut alone: Vec<Duration> = Vec::new();
        for late in [None, Some(false), Some(true)] {
            let before = count(&FOCUS_URL);
            let p = press(37, "l");
            let came = run_until(&|| count(&FOCUS_URL) != before);
            run_past(p);
            let in_time = came && on_time(p, last_run());
            if came {
                alone.push(last_run().saturating_duration_since(p.at));
            }
            if let Some(claimed) = late {
                finish_key_equivalent(p.token, claimed);
                run(LATER);
            }
            check(
                in_time && count(&FOCUS_URL) == before + 1,
                format!("Cmd+L not answered (late answer, claimed: {late:?}): the menu ran {}, {} runs",
                    if came { told(p, last_run()) } else { "never".into() }, count(&FOCUS_URL) - before),
            );
        }

        // 6. Every page-first chord, not only Cmd+L: Cmd+2 kept in time,
        //    and bounded when the page is held.
        let p = press_and_wait(19, "2", &SELECT_TAB_2, Duration::from_millis(20));
        let before = count(&SELECT_TAB_2);
        finish_key_equivalent(p.token, true);
        run_past(p);
        check(
            count(&SELECT_TAB_2) == before,
            format!("Cmd+2 claimed in 20 ms: the page keeps it ({} menu runs)", count(&SELECT_TAB_2) - before),
        );
        let before = count(&SELECT_TAB_2);
        let p = press(19, "2");
        let came = run_until(&|| count(&SELECT_TAB_2) != before);
        run_past(p);
        let in_time = came && on_time(p, last_run());
        finish_key_equivalent(p.token, false);
        run(LATER);
        check(
            in_time && count(&SELECT_TAB_2) == before + 1,
            format!("Cmd+2 answered late: the menu ran {}, {} runs", if came { told(p, last_run()) } else { "never".into() }, count(&SELECT_TAB_2) - before),
        );

        // 7. Two chords held at once each get their own bound and one menu run.
        RAN.lock().unwrap().clear();
        let a = press(37, "l");
        let b = press(37, "l");
        run_until(&|| RAN.lock().unwrap().len() >= 2);
        run_past(b);
        finish_key_equivalent(b.token, false);
        finish_key_equivalent(a.token, true);
        let ran = RAN.lock().unwrap().clone();
        check(
            ran.len() == 2 && on_time(a, ran[0].1) && on_time(b, ran[1].1),
            format!("two held Cmd+L: {:?}", ran.iter().zip([a, b]).map(|((_, at), p)| told(p, *at)).collect::<Vec<_>>()),
        );

        // 8. Two quick presses while the page's thread is held (a second
        //    Cmd+2 30 ms after the first, then a Cmd+L): each waits out its
        //    own bound, and the menu runs them in the order pressed, none
        //    before its own bound and each soon after its own control (#1015
        //    R1 nit 4). A later one can run some tens of ms past its bound:
        //    its timer waits on the main thread behind the menu run before
        //    it (measured 102 / 129 / 151 ms after the three presses). The
        //    page's answers, when they come, run nothing more.
        RAN.lock().unwrap().clear();
        let gap = Duration::from_millis(30);
        let first = press(19, "2");
        run(gap);
        let second = press(19, "2");
        run(gap);
        let third = press(37, "l");
        run_until(&|| RAN.lock().unwrap().len() >= 3);
        run_past(third);
        let ran = RAN.lock().unwrap().clone();
        let names: Vec<&str> = ran.iter().map(|(name, _)| *name).collect();
        let pressed = [first, second, third];
        check(
            names == ["2", "2", "l"] && ran.iter().zip(pressed).all(|((_, at), p)| on_time(p, *at)),
            format!("Cmd+2, Cmd+2, Cmd+L 30 ms apart, page held: the menu ran {names:?} in press order: {:?}",
                ran.iter().zip(pressed).map(|((_, at), p)| told(p, *at)).collect::<Vec<_>>()),
        );
        for p in [third, second, first] {
            finish_key_equivalent(p.token, false);
        }
        finish_key_equivalent(first.token, true);
        run(LATER);
        let runs = RAN.lock().unwrap().len();
        check(runs == 3, format!("their late answers run nothing more ({runs} runs)"));

        // 9. The page took the chord (it is running the chord's default)
        //    before the bound, and its answer comes after: the menu does
        //    not run (#1015 R1 nit 1). A chord whose wait ran out is no
        //    longer the page's to take.
        let p = press_and_wait(37, "l", &FOCUS_URL, Duration::from_millis(40));
        let before = count(&FOCUS_URL);
        let took = rustkit_viewhost::claim_key_equivalent(p.token);
        run_past(p);
        finish_key_equivalent(p.token, true);
        check(
            took && count(&FOCUS_URL) == before,
            format!("a chord the page took at 40 ms and answered after its bound: the page's ({} menu runs)", count(&FOCUS_URL) - before),
        );
        let before = count(&FOCUS_URL);
        let p = press(37, "l");
        run_until(&|| count(&FOCUS_URL) != before);
        run_past(p);
        let took = rustkit_viewhost::claim_key_equivalent(p.token);
        finish_key_equivalent(p.token, false);
        check(
            !took && count(&FOCUS_URL) == before + 1,
            format!("a chord whose wait ran out is the menu's, not the page's to take ({} menu runs)", count(&FOCUS_URL) - before),
        );

        // 10. The controls cannot see a view that holds the main thread: it
        //     delays them too. The fastest of the chords held alone can: a
        //     busy machine does not slow every one of them.
        check(
            alone.iter().min().is_some_and(|fastest| *fastest < BOUND + LATER),
            format!("the fastest chord held alone reached the menu within {:?} of its press: {alone:?}", BOUND + LATER),
        );
        check(early.borrow().is_empty(), format!("no chord went to the menu before its bound: {:?}", early.borrow()));

        assert!(failures.is_empty(), "{} failed: {failures:#?}", failures.len());
        println!("ok: a Cmd chord waits at most {BOUND:?} for the page's answer");
    }
}
