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

/// A node in an unreachable cycle: when the sweep frees it, dropping its `Gc` field must not touch
/// the other node, which the same sweep may already have freed. `finalizer_safe()` is what stops
/// that decrement.
#[derive(Trace, Finalize)]
struct Node {
    next: crate::GcRefCell<Option<Gc<Node>>>,
    #[unsafe_ignore_trace]
    #[allow(dead_code, reason = "read only by its drop, inside the sweep")]
    recorder: Recorder,
}

#[test]
fn a_cycle_freed_by_the_sweep_drops_its_pointers_without_touching_freed_nodes() {
    run_test(|| {
        let (a_saw, b_saw) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
        let a = Gc::new(Node { next: crate::GcRefCell::new(None), recorder: Recorder { saw: a_saw.clone(), during: None } });
        let b = Gc::new(Node { next: crate::GcRefCell::new(Some(a.clone())), recorder: Recorder { saw: b_saw.clone(), during: None } });
        *a.next.borrow_mut() = Some(b.clone());
        drop((a, b));
        force_collect();
        // Both nodes were freed by the sweep, each dropping a `Gc` to the other while it ran.
        assert_eq!((a_saw.get(), b_saw.get()), (Some(false), Some(false)));
        super::Harness::assert_empty_gc();
    });
}

thread_local! {
    static FINALIZE_SAW: Cell<Option<bool>> = const { Cell::new(None) };
}

/// A node whose finalizer drops its `Gc` field during collection (the finalize phase runs before
/// the sweep frees anything, so that drop must still decrement the count).
#[derive(Trace)]
struct Taker {
    next: crate::GcRefCell<Option<Gc<Taker>>>,
}

impl crate::Finalize for Taker {
    fn finalize(&self) {
        FINALIZE_SAW.with(|saw| saw.set(Some(finalizer_safe())));
        drop(self.next.borrow_mut().take());
    }
}

#[test]
fn a_finalizer_that_drops_a_pointer_during_collection_is_safe_to() {
    run_test(|| {
        let a = Gc::new(Taker { next: crate::GcRefCell::new(None) });
        let b = Gc::new(Taker { next: crate::GcRefCell::new(Some(a.clone())) });
        *a.next.borrow_mut() = Some(b.clone());
        drop((a, b));
        force_collect();
        assert_eq!(FINALIZE_SAW.with(Cell::get), Some(true), "finalizers run before the sweep");
        force_collect();
        super::Harness::assert_empty_gc();
    });
}
