//! HIWAVE PATCH (gc-drop-tls): `finalizer_safe()` answers from a process-wide count of sweeping
//! threads when it is 0, and from the thread's own flag otherwise. Whatever the count, a thread
//! must see `false` only while it is itself sweeping.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;

use boa_macros::{Finalize, Trace};

use super::run_test;
use crate::{Gc, finalizer_safe, force_collect};

/// Records what `finalizer_safe()` said when it was dropped, and runs `during` then.
struct Recorder {
    saw: Rc<Cell<Option<bool>>>,
    during: Option<Box<dyn Fn()>>,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.saw.set(Some(finalizer_safe()));
        if let Some(during) = &self.during {
            during();
        }
    }
}

/// A collected value that drops a `Recorder` when the sweep frees it.
#[derive(Trace, Finalize)]
struct Probe {
    #[unsafe_ignore_trace]
    #[allow(dead_code, reason = "read only by its drop, inside the sweep")]
    recorder: Recorder,
}

#[test]
fn a_value_dropped_by_the_sweep_is_told_the_sweep_is_running() {
    run_test(|| {
        assert!(finalizer_safe(), "outside a sweep");
        let saw = Rc::new(Cell::new(None));
        drop(Gc::new(Probe { recorder: Recorder { saw: saw.clone(), during: None } }));
        force_collect();
        assert_eq!(saw.get(), Some(false), "inside the sweep, finalizers are not safe");
        assert!(finalizer_safe(), "after the sweep");
    });
}

#[test]
fn another_thread_is_safe_while_one_thread_sweeps() {
    let (to_other, other_waits) = mpsc::channel::<()>();
    let (other_answers, answer) = mpsc::channel::<bool>();
    let other = std::thread::spawn(move || {
        other_waits.recv().unwrap();
        other_answers.send(finalizer_safe()).unwrap();
    });
    run_test(move || {
        let saw = Rc::new(Cell::new(None));
        let during: Box<dyn Fn()> = Box::new(move || {
            // This thread is inside its sweep: ask the other thread, which is not.
            to_other.send(()).unwrap();
            assert!(answer.recv().unwrap(), "a thread that is not sweeping must be safe while another sweeps");
        });
        drop(Gc::new(Probe { recorder: Recorder { saw: saw.clone(), during: Some(during) } }));
        force_collect();
        assert_eq!(saw.get(), Some(false));
    });
    other.join().unwrap();
}
